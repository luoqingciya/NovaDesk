use novadesk_domain::{
    map_normalized_to_virtual_desktop, vk_to_evdev_keycode, vk_to_x11_keysym, DisplayTopology,
    PointerButton, RemoteInputEvent,
};
use novadesk_host::HostInputInjector;
use novadesk_media::codec::FrameSource;
use novadesk_media::RawFrame;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::{ConnectionExt as _, GetCursorImageReply};
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt, EventMask, ImageFormat};
use x11rb::protocol::{xtest, Event};
use x11rb::rust_connection::RustConnection;

const IPC_PRIVATE: i32 = 0;
const IPC_CREAT: i32 = 0o1000;
const IPC_RMID: i32 = 0;

extern "C" {
    fn shmget(key: i32, size: usize, shmflg: i32) -> i32;
    fn shmat(shmid: i32, shmaddr: *const c_void, shmflg: i32) -> *mut c_void;
    fn shmdt(shmaddr: *const c_void) -> i32;
    fn shmctl(shmid: i32, cmd: i32, buf: *mut c_void) -> i32;
}

struct ShmCapture {
    seg: u32,
    ptr: *mut u8,
    size: usize,
    width: u16,
    height: u16,
}

// Safety: `ptr` points to a SysV shared memory segment owned exclusively by this
// `ShmCapture` instance and accessed only through `&mut self`.
unsafe impl Send for ShmCapture {}

impl ShmCapture {
    fn create(conn: &RustConnection, width: u16, height: u16) -> Option<Self> {
        let size = usize::from(width)
            .checked_mul(usize::from(height))?
            .checked_mul(4)?;
        if size == 0 {
            return None;
        }
        let shmid = unsafe { shmget(IPC_PRIVATE, size, IPC_CREAT | 0o600) };
        if shmid < 0 {
            return None;
        }
        let raw = unsafe { shmat(shmid, std::ptr::null(), 0) };
        if raw.is_null() || raw as isize == -1 {
            unsafe {
                shmctl(shmid, IPC_RMID, std::ptr::null_mut());
            }
            return None;
        }
        let Ok(seg) = conn.generate_id() else {
            unsafe {
                shmctl(shmid, IPC_RMID, std::ptr::null_mut());
                shmdt(raw);
            }
            return None;
        };
        let attach_ok = shm::attach(conn, seg, shmid as u32, false)
            .ok()
            .and_then(|cookie| cookie.check().ok())
            .is_some();
        // Mark segment for removal immediately so the kernel reclaims it even on crash.
        unsafe {
            shmctl(shmid, IPC_RMID, std::ptr::null_mut());
        }
        if !attach_ok {
            unsafe {
                shmdt(raw);
            }
            return None;
        }
        Some(Self {
            seg,
            ptr: raw.cast::<u8>(),
            size,
            width,
            height,
        })
    }

    fn detach(&mut self, conn: &RustConnection) {
        if self.seg != 0 {
            let _ = shm::detach(conn, self.seg);
            self.seg = 0;
        }
    }
}

impl Drop for ShmCapture {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                shmdt(self.ptr.cast::<c_void>());
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

#[inline]
fn set_opaque_alpha(data: &mut [u8]) {
    #[cfg(target_endian = "little")]
    {
        const ALPHA_MASK: u64 = 0xFF00_0000_FF00_0000;
        let (chunks, rem) = data.as_chunks_mut::<8>();
        for chunk in chunks {
            *chunk = (u64::from_ne_bytes(*chunk) | ALPHA_MASK).to_ne_bytes();
        }
        let (tail, _) = rem.as_chunks_mut::<4>();
        for px in tail {
            px[3] = 255;
        }
    }
    #[cfg(not(target_endian = "little"))]
    {
        let (pixels, _) = data.as_chunks_mut::<4>();
        for px in pixels {
            px[3] = 255;
        }
    }
}

/// Captures frames from the X11 root window via MIT-SHM `ShmGetImage` + `XDamage`
/// event-driven dirty detection + `XFixes` cursor compositing, falling back transparently
/// to `GetImage` (`ZPixmap`).
pub struct X11LiveCapture {
    conn: RustConnection,
    root: u32,
    width: u16,
    height: u16,
    shm_supported: bool,
    shm: Option<ShmCapture>,
    shm_valid_dims: Option<(u16, u16)>,
    damage: Option<u32>,
    damage_dirty: bool,
    structure_notify: bool,
    xfixes_supported: bool,
    last_crop: Option<(i16, i16, u16, u16)>,
    last_desktop: Option<(u16, u16, Vec<u8>)>,
    recycled_buf: Option<Vec<u8>>,
    last_cursor_sig: Option<(i16, i16, u32)>,
    active: bool,
}

impl X11LiveCapture {
    pub fn connect() -> Result<Self, String> {
        let (conn, screen_num) =
            RustConnection::connect(None).map_err(|e| format!("X11 connect failed: {e}"))?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| "X11 screen not found".to_string())?;
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;
        let shm_supported = conn
            .shm_query_version()
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some();
        let xfixes_supported = conn
            .xfixes_query_version(4, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some();
        let structure_notify = conn
            .change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
            )
            .ok()
            .and_then(|c| c.check().ok())
            .is_some();
        // On XWayland (`WAYLAND_DISPLAY` present), the X11 root window does not reliably
        // emit DamageNotify events for Wayland surfaces, so skip XDamage gating there.
        let is_xwayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let damage = if is_xwayland {
            None
        } else {
            conn.damage_query_version(1, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|_| {
                    let id = conn.generate_id().ok()?;
                    conn.damage_create(id, root, damage::ReportLevel::NON_EMPTY)
                        .ok()?
                        .check()
                        .ok()?;
                    Some(id)
                })
        };
        Ok(Self {
            conn,
            root,
            width,
            height,
            shm_supported,
            shm: None,
            shm_valid_dims: None,
            damage,
            damage_dirty: true,
            structure_notify,
            xfixes_supported,
            last_crop: None,
            last_desktop: None,
            recycled_buf: None,
            last_cursor_sig: None,
            active: true,
        })
    }

    pub fn has_event_driven_damage(&self) -> bool {
        self.damage.is_some()
    }

    pub fn recycle_buffer(&mut self, buf: Vec<u8>) {
        self.recycled_buf = Some(buf);
    }

    fn take_output_buf(&mut self, expected: usize) -> Vec<u8> {
        if let Some(mut buf) = self.recycled_buf.take() {
            if buf.len() == expected {
                return buf;
            }
            if buf.capacity() >= expected {
                buf.resize(expected, 0);
                return buf;
            }
        }
        vec![0u8; expected]
    }

    fn composite_cursor_image(
        data: &mut [u8],
        rect: (i16, i16, u16, u16),
        img: &GetCursorImageReply,
    ) -> Option<(i16, i16, u32)> {
        let (rx, ry, rw, rh) = rect;
        let sig = (img.x, img.y, img.cursor_serial);
        let cx = i32::from(img.x) - i32::from(img.xhot) - i32::from(rx);
        let cy = i32::from(img.y) - i32::from(img.yhot) - i32::from(ry);
        let cw = usize::from(img.width);
        let ch = usize::from(img.height);
        if cw == 0 || ch == 0 || img.cursor_image.len() < cw * ch {
            return Some(sig);
        }
        let fw = i32::from(rw);
        let fh = i32::from(rh);
        if cx + (cw as i32) <= 0 || cy + (ch as i32) <= 0 || cx >= fw || cy >= fh {
            return None;
        }
        let stride = usize::from(rw) * 4;
        for row in 0..ch {
            let dy = cy + row as i32;
            if dy < 0 || dy >= fh {
                continue;
            }
            let src_row = &img.cursor_image[row * cw..(row + 1) * cw];
            let dst_row_off = (dy as usize) * stride;
            for (col, &px) in src_row.iter().enumerate() {
                let dx = cx + col as i32;
                if dx < 0 || dx >= fw {
                    continue;
                }
                let sa = (px >> 24) & 0xFF;
                if sa == 0 {
                    continue;
                }
                let off = dst_row_off + (dx as usize) * 4;
                let sr = ((px >> 16) & 0xFF) as u16;
                let sg = ((px >> 8) & 0xFF) as u16;
                let sb = (px & 0xFF) as u16;
                if sa == 255 {
                    data[off] = sb as u8;
                    data[off + 1] = sg as u8;
                    data[off + 2] = sr as u8;
                    data[off + 3] = 255;
                } else {
                    // XFixes cursor_image uses premultiplied ARGB.
                    let inv = (255 - sa) as u16;
                    data[off] = (sb + (u16::from(data[off]) * inv + 127) / 255).min(255) as u8;
                    data[off + 1] =
                        (sg + (u16::from(data[off + 1]) * inv + 127) / 255).min(255) as u8;
                    data[off + 2] =
                        (sr + (u16::from(data[off + 2]) * inv + 127) / 255).min(255) as u8;
                    data[off + 3] = 255;
                }
            }
        }
        Some(sig)
    }

    fn composite_cursor(
        &self,
        data: &mut [u8],
        rect: (i16, i16, u16, u16),
    ) -> Option<(i16, i16, u32)> {
        if !self.xfixes_supported {
            return None;
        }
        let img = self
            .conn
            .xfixes_get_cursor_image()
            .ok()
            .and_then(|c| c.reply().ok())?;
        Self::composite_cursor_image(data, rect, &img)
    }

    fn try_capture_shm_rect(&mut self, x: i16, y: i16, width: u16, height: u16) -> Option<Vec<u8>> {
        if !self.shm_supported {
            return None;
        }
        let needs_alloc = self
            .shm
            .as_ref()
            .is_none_or(|s| s.width != width || s.height != height);
        if needs_alloc {
            self.shm_valid_dims = None;
            if let Some(mut old) = self.shm.take() {
                old.detach(&self.conn);
            }
            self.shm = ShmCapture::create(&self.conn, width, height);
            self.shm.as_ref()?;
        }
        let (seg_id, seg_ptr, seg_size) = {
            let seg = self.shm.as_ref()?;
            (seg.seg, seg.ptr, seg.size)
        };
        let reply = self
            .conn
            .shm_get_image(
                self.root,
                x,
                y,
                width,
                height,
                !0,
                ImageFormat::Z_PIXMAP.into(),
                seg_id,
                0,
            )
            .ok()?
            .reply()
            .ok()?;
        let expected = usize::from(width) * usize::from(height) * 4;
        if (reply.size as usize) < expected || seg_size < expected {
            self.shm_valid_dims = None;
            return None;
        }
        // Normalize alpha in-place inside our private SysV SHM buffer so the SHM segment
        // serves directly as the clean cursor-free desktop cache (zero extra 8-33 MB clone).
        let shm_slice = unsafe { std::slice::from_raw_parts_mut(seg_ptr, expected) };
        set_opaque_alpha(shm_slice);
        self.shm_valid_dims = Some((width, height));
        self.last_desktop = None;
        let mut data = self.take_output_buf(expected);
        data.copy_from_slice(shm_slice);
        Some(data)
    }

    fn copy_clean_cache(&mut self, rw: u16, rh: u16) -> Option<Vec<u8>> {
        let expected = usize::from(rw) * usize::from(rh) * 4;
        if self.shm_valid_dims == Some((rw, rh)) {
            if let Some(seg) = self.shm.as_ref() {
                if seg.size >= expected {
                    let seg_ptr = seg.ptr;
                    let mut data = self.take_output_buf(expected);
                    let src = unsafe { std::slice::from_raw_parts(seg_ptr, expected) };
                    data.copy_from_slice(src);
                    return Some(data);
                }
            }
        }
        if let Some((cw, ch, _)) = self.last_desktop {
            if cw == rw && ch == rh {
                let mut data = self.take_output_buf(expected);
                if let Some((_, _, ref clean)) = self.last_desktop {
                    data.copy_from_slice(clean);
                    return Some(data);
                }
            }
        }
        None
    }

    /// Captures the full root window or an optional cropped monitor rectangle `(x, y, w, h)`.
    /// When `XDamage` is available and `!force`, returns `Ok(None)` without invoking `ShmGetImage`
    /// whenever no pixels changed since the previous capture.
    pub fn capture_region(
        &mut self,
        crop: Option<(i32, i32, u32, u32)>,
        force: bool,
    ) -> Result<Option<RawFrame>, String> {
        if !self.active {
            return Err("X11 capture stopped".to_string());
        }
        while let Ok(Some(ev)) = self.conn.poll_for_event() {
            match ev {
                Event::DamageNotify(_) => {
                    self.damage_dirty = true;
                }
                Event::ConfigureNotify(cfg)
                    if cfg.window == self.root
                        && (cfg.width != self.width || cfg.height != self.height) =>
                {
                    self.width = cfg.width;
                    self.height = cfg.height;
                    self.damage_dirty = true;
                    self.shm_valid_dims = None;
                    self.last_desktop = None;
                }
                _ => {}
            }
        }

        let need_geom = force || self.last_crop.is_none() || !self.structure_notify;
        if need_geom {
            let geom = self
                .conn
                .get_geometry(self.root)
                .map_err(|e| format!("X11 get_geometry failed: {e}"))?
                .reply()
                .map_err(|e| format!("X11 get_geometry reply failed: {e}"))?;
            if geom.width != self.width || geom.height != self.height {
                self.width = geom.width;
                self.height = geom.height;
                self.damage_dirty = true;
                self.shm_valid_dims = None;
                self.last_desktop = None;
            }
        }

        let rect = clamp_x11_rect(self.width, self.height, crop);
        if self.damage.is_some() && !force && !self.damage_dirty && self.last_crop == Some(rect) {
            if self.xfixes_supported {
                let (rx, ry, rw, rh) = rect;
                let has_clean = self.shm_valid_dims == Some((rw, rh))
                    || self
                        .last_desktop
                        .as_ref()
                        .is_some_and(|(cw, ch, _)| *cw == rw && *ch == rh);
                if has_clean {
                    if let Ok(Ok(img)) = self.conn.xfixes_get_cursor_image().map(|c| c.reply()) {
                        let cx = i32::from(img.x) - i32::from(img.xhot) - i32::from(rx);
                        let cy = i32::from(img.y) - i32::from(img.yhot) - i32::from(ry);
                        let visible = cx + i32::from(img.width) > 0
                            && cy + i32::from(img.height) > 0
                            && cx < i32::from(rw)
                            && cy < i32::from(rh);
                        let cur_sig = visible.then_some((img.x, img.y, img.cursor_serial));
                        if cur_sig != self.last_cursor_sig {
                            if let Some(mut data) = self.copy_clean_cache(rw, rh) {
                                self.last_cursor_sig =
                                    Self::composite_cursor_image(&mut data, rect, &img);
                                let pts_ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis()
                                    as u64;
                                return Ok(Some(RawFrame {
                                    width: u32::from(rw),
                                    height: u32::from(rh),
                                    pts_ms,
                                    data,
                                }));
                            }
                        }
                    }
                }
            }
            return Ok(None);
        }

        if let Some(dmg) = self.damage {
            let _ = self.conn.damage_subtract(dmg, 0u32, 0u32);
            self.damage_dirty = false;
        }

        let (rx, ry, rw, rh) = rect;
        let data = if let Some(mut shm_data) = self.try_capture_shm_rect(rx, ry, rw, rh) {
            if self.xfixes_supported {
                self.last_cursor_sig = self.composite_cursor(&mut shm_data, rect);
            }
            shm_data
        } else {
            self.shm_valid_dims = None;
            let reply = self
                .conn
                .get_image(ImageFormat::Z_PIXMAP, self.root, rx, ry, rw, rh, !0)
                .map_err(|e| format!("X11 get_image failed: {e}"))?
                .reply()
                .map_err(|e| format!("X11 get_image reply failed: {e}"))?;

            let mut clean = reply.data;
            let expected = usize::from(rw) * usize::from(rh) * 4;
            if clean.len() < expected {
                return Err(format!(
                    "unexpected X11 image depth {} ({} bytes < {})",
                    reply.depth,
                    clean.len(),
                    expected
                ));
            }
            clean.truncate(expected);
            set_opaque_alpha(&mut clean);
            if self.xfixes_supported {
                let mut composited = self.take_output_buf(expected);
                composited.copy_from_slice(&clean);
                self.last_desktop = Some((rw, rh, clean));
                self.last_cursor_sig = self.composite_cursor(&mut composited, rect);
                composited
            } else {
                clean
            }
        };

        self.last_crop = Some(rect);
        let pts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        Ok(Some(RawFrame {
            width: u32::from(rw),
            height: u32::from(rh),
            pts_ms,
            data,
        }))
    }

    pub fn topology(&self) -> DisplayTopology {
        use x11rb::protocol::randr::ConnectionExt as _;
        let outputs = self
            .conn
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| {
                reply
                    .monitors
                    .into_iter()
                    .map(|m| (m.x.into(), m.y.into(), m.width.into(), m.height.into()))
                    .collect()
            })
            .unwrap_or_default();
        DisplayTopology::desktop(0, 0, self.width.into(), self.height.into(), outputs)
    }
}

fn clamp_x11_rect(
    root_w: u16,
    root_h: u16,
    crop: Option<(i32, i32, u32, u32)>,
) -> (i16, i16, u16, u16) {
    if let Some((cx, cy, cw, ch)) = crop {
        let x0 = cx.clamp(0, i32::from(root_w).saturating_sub(1));
        let y0 = cy.clamp(0, i32::from(root_h).saturating_sub(1));
        let max_w = (i32::from(root_w) - x0).max(1) as u32;
        let max_h = (i32::from(root_h) - y0).max(1) as u32;
        let rw = cw.clamp(1, max_w).min(u32::from(u16::MAX)) as u16;
        let rh = ch.clamp(1, max_h).min(u32::from(u16::MAX)) as u16;
        return (x0 as i16, y0 as i16, rw, rh);
    }
    (0, 0, root_w.max(1), root_h.max(1))
}

impl Drop for X11LiveCapture {
    fn drop(&mut self) {
        if let Some(dmg) = self.damage.take() {
            let _ = self.conn.damage_destroy(dmg);
        }
        if let Some(mut seg) = self.shm.take() {
            seg.detach(&self.conn);
        }
    }
}

impl FrameSource for X11LiveCapture {
    fn capture_frame(&mut self) -> Result<RawFrame, String> {
        self.capture_region(None, true)?
            .ok_or_else(|| "X11 capture returned no frame".to_string())
    }

    fn stop(&mut self) {
        self.active = false;
    }
}

/// Injects pointer & keyboard input on X11 via the XTest extension.
pub struct X11LiveInjector {
    conn: RustConnection,
    root: u32,
    min_keycode: u8,
    max_keycode: u8,
    keysym_to_keycode: HashMap<u32, u8>,
    held_keys: HashSet<u8>,
    held_buttons: HashSet<u8>,
}

impl X11LiveInjector {
    pub fn connect() -> Result<Self, String> {
        let (conn, screen_num) =
            RustConnection::connect(None).map_err(|e| format!("X11 connect failed: {e}"))?;
        let setup = conn.setup();
        let min_keycode = setup.min_keycode;
        let max_keycode = setup.max_keycode;
        let root = setup
            .roots
            .get(screen_num)
            .ok_or_else(|| "X11 screen not found".to_string())?
            .root;

        let count = max_keycode.saturating_sub(min_keycode).saturating_add(1);
        let mapping = conn
            .get_keyboard_mapping(min_keycode, count)
            .map_err(|e| format!("X11 get_keyboard_mapping failed: {e}"))?
            .reply()
            .map_err(|e| format!("X11 get_keyboard_mapping reply failed: {e}"))?;

        let per = usize::from(mapping.keysyms_per_keycode.max(1));
        let mut keysym_to_keycode = HashMap::new();
        for (idx, chunk) in mapping.keysyms.chunks_exact(per).enumerate() {
            let keycode = min_keycode.saturating_add(idx as u8);
            for &sym in chunk {
                if sym != 0 {
                    keysym_to_keycode.entry(sym).or_insert(keycode);
                }
            }
        }

        Ok(Self {
            conn,
            root,
            min_keycode,
            max_keycode,
            keysym_to_keycode,
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
        })
    }

    fn queue_button(&self, detail: u8, pressed: bool) -> Result<(), String> {
        let ev_type = if pressed {
            x11rb::protocol::xproto::BUTTON_PRESS_EVENT
        } else {
            x11rb::protocol::xproto::BUTTON_RELEASE_EVENT
        };
        xtest::fake_input(
            &self.conn,
            ev_type,
            detail,
            x11rb::CURRENT_TIME,
            self.root,
            0,
            0,
            0,
        )
        .map_err(|e| format!("XTest fake button failed: {e}"))?;
        Ok(())
    }

    fn fake_button(&self, detail: u8, pressed: bool) -> Result<(), String> {
        self.queue_button(detail, pressed)?;
        self.conn
            .flush()
            .map_err(|e| format!("X11 flush failed: {e}"))?;
        Ok(())
    }

    fn queue_key(&self, keycode: u8, pressed: bool) -> Result<(), String> {
        let ev_type = if pressed {
            x11rb::protocol::xproto::KEY_PRESS_EVENT
        } else {
            x11rb::protocol::xproto::KEY_RELEASE_EVENT
        };
        xtest::fake_input(
            &self.conn,
            ev_type,
            keycode,
            x11rb::CURRENT_TIME,
            self.root,
            0,
            0,
            0,
        )
        .map_err(|e| format!("XTest fake key failed: {e}"))?;
        Ok(())
    }

    fn fake_key(&self, keycode: u8, pressed: bool) -> Result<(), String> {
        self.queue_key(keycode, pressed)?;
        self.conn
            .flush()
            .map_err(|e| format!("X11 flush failed: {e}"))?;
        Ok(())
    }

    fn resolve_keycode(&self, vk: u32) -> Option<u8> {
        if let Some(sym) = vk_to_x11_keysym(vk) {
            if let Some(&kc) = self.keysym_to_keycode.get(&sym) {
                return Some(kc);
            }
        }
        // Fallback to standard Linux Xorg evdev+8 keycode mapping for keys missing
        // from the active keysym layout (e.g. non-US layouts, Numpad, AltGr).
        vk_to_evdev_keycode(vk)
            .and_then(|ev| u8::try_from(ev + 8).ok())
            .filter(|&kc| kc >= self.min_keycode && kc <= self.max_keycode)
    }

    fn release_all_held(&mut self) -> Result<(), String> {
        let keys: Vec<u8> = self.held_keys.drain().collect();
        let buttons: Vec<u8> = self.held_buttons.drain().collect();
        if keys.is_empty() && buttons.is_empty() {
            return Ok(());
        }
        for kc in keys {
            let _ = self.queue_key(kc, false);
        }
        for btn in buttons {
            let _ = self.queue_button(btn, false);
        }
        self.conn
            .flush()
            .map_err(|e| format!("X11 flush failed: {e}"))?;
        Ok(())
    }
}

impl Drop for X11LiveInjector {
    fn drop(&mut self) {
        let _ = self.release_all_held();
    }
}

impl HostInputInjector for X11LiveInjector {
    fn inject(
        &mut self,
        event: &RemoteInputEvent,
        topology: &DisplayTopology,
    ) -> Result<(), String> {
        match event {
            RemoteInputEvent::PointerMove {
                norm_x,
                norm_y,
                monitor_id,
            } => {
                let (x, y) =
                    map_normalized_to_virtual_desktop(topology, *monitor_id, *norm_x, *norm_y)
                        .ok_or_else(|| "missing monitor geometry for X11 move".to_string())?;
                xtest::fake_input(
                    &self.conn,
                    x11rb::protocol::xproto::MOTION_NOTIFY_EVENT,
                    0,
                    x11rb::CURRENT_TIME,
                    self.root,
                    x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    0,
                )
                .map_err(|e| format!("XTest fake motion failed: {e}"))?;
                self.conn
                    .flush()
                    .map_err(|e| format!("X11 flush failed: {e}"))?;
            }
            RemoteInputEvent::PointerButton { button, pressed } => {
                let btn = match button {
                    PointerButton::Left => 1,
                    PointerButton::Middle => 2,
                    PointerButton::Right => 3,
                };
                if *pressed {
                    self.held_buttons.insert(btn);
                } else {
                    self.held_buttons.remove(&btn);
                }
                self.fake_button(btn, *pressed)?;
            }
            RemoteInputEvent::PointerScroll { dx, dy } => {
                // Positive dy = wheel up (X11 button 4), negative dy = wheel down (button 5).
                let v_steps = dy.unsigned_abs().min(8);
                let h_steps = dx.unsigned_abs().min(8);
                if v_steps == 0 && h_steps == 0 {
                    return Ok(());
                }
                if v_steps > 0 {
                    let btn = if *dy > 0 { 4 } else { 5 };
                    for _ in 0..v_steps {
                        self.queue_button(btn, true)?;
                        self.queue_button(btn, false)?;
                    }
                }
                if h_steps > 0 {
                    let btn = if *dx < 0 { 6 } else { 7 };
                    for _ in 0..h_steps {
                        self.queue_button(btn, true)?;
                        self.queue_button(btn, false)?;
                    }
                }
                self.conn
                    .flush()
                    .map_err(|e| format!("X11 flush failed: {e}"))?;
            }
            RemoteInputEvent::Key { code, pressed } => {
                if let Some(kc) = self.resolve_keycode(*code) {
                    if *pressed {
                        if self.held_keys.len() < 64 {
                            self.held_keys.insert(kc);
                        }
                    } else {
                        self.held_keys.remove(&kc);
                    }
                    self.fake_key(kc, *pressed)?;
                }
            }
            RemoteInputEvent::ReleaseAll => {
                self.release_all_held()?;
            }
        }
        Ok(())
    }
}
