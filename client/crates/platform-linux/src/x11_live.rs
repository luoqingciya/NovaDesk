use novadesk_domain::{
    map_normalized_to_virtual_desktop, vk_to_x11_keysym, DisplayTopology, PointerButton,
    RemoteInputEvent,
};
use novadesk_host::HostInputInjector;
use novadesk_media::codec::FrameSource;
use novadesk_media::RawFrame;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

/// Captures frames from the X11 root window via `GetImage` (`ZPixmap`).
pub struct X11LiveCapture {
    conn: RustConnection,
    root: u32,
    width: u16,
    height: u16,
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
        Ok(Self {
            conn,
            root,
            width,
            height,
            active: true,
        })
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

impl FrameSource for X11LiveCapture {
    fn capture_frame(&mut self) -> Result<RawFrame, String> {
        if !self.active {
            return Err("X11 capture stopped".to_string());
        }
        let geom = self
            .conn
            .get_geometry(self.root)
            .map_err(|e| format!("X11 get_geometry failed: {e}"))?
            .reply()
            .map_err(|e| format!("X11 get_geometry reply failed: {e}"))?;
        self.width = geom.width;
        self.height = geom.height;

        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                0,
                0,
                self.width,
                self.height,
                !0,
            )
            .map_err(|e| format!("X11 get_image failed: {e}"))?
            .reply()
            .map_err(|e| format!("X11 get_image reply failed: {e}"))?;

        let mut data = reply.data;
        let expected = usize::from(self.width) * usize::from(self.height) * 4;
        if data.len() < expected {
            return Err(format!(
                "unexpected X11 image depth {} ({} bytes < {})",
                reply.depth,
                data.len(),
                expected
            ));
        }
        data.truncate(expected);
        // X11 ZPixmap at 24/32bpp is BGRX/BGRA little-endian; force alpha to 255.
        let (pixels, _) = data.as_chunks_mut::<4>();
        for px in pixels {
            px[3] = 255;
        }

        let pts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        Ok(RawFrame {
            width: u32::from(self.width),
            height: u32::from(self.height),
            pts_ms,
            data,
        })
    }

    fn stop(&mut self) {
        self.active = false;
    }
}

/// Injects pointer & keyboard input on X11 via the XTest extension.
pub struct X11LiveInjector {
    conn: RustConnection,
    root: u32,
    keysym_to_keycode: HashMap<u32, u8>,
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
            keysym_to_keycode,
        })
    }

    fn fake_button(&self, detail: u8, pressed: bool) -> Result<(), String> {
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
        self.conn
            .flush()
            .map_err(|e| format!("X11 flush failed: {e}"))?;
        Ok(())
    }

    fn fake_key(&self, keycode: u8, pressed: bool) -> Result<(), String> {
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
        self.conn
            .flush()
            .map_err(|e| format!("X11 flush failed: {e}"))?;
        Ok(())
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
                self.fake_button(btn, *pressed)?;
            }
            RemoteInputEvent::PointerScroll { dx, dy } => {
                // Positive dy = wheel up (X11 button 4), negative dy = wheel down (button 5).
                let v_steps = dy.unsigned_abs().min(8);
                if v_steps > 0 {
                    let btn = if *dy > 0 { 4 } else { 5 };
                    for _ in 0..v_steps {
                        self.fake_button(btn, true)?;
                        self.fake_button(btn, false)?;
                    }
                }
                let h_steps = dx.unsigned_abs().min(8);
                if h_steps > 0 {
                    let btn = if *dx < 0 { 6 } else { 7 };
                    for _ in 0..h_steps {
                        self.fake_button(btn, true)?;
                        self.fake_button(btn, false)?;
                    }
                }
            }
            RemoteInputEvent::Key { code, pressed } => {
                if let Some(sym) = vk_to_x11_keysym(*code) {
                    if let Some(&kc) = self.keysym_to_keycode.get(&sym) {
                        self.fake_key(kc, *pressed)?;
                    }
                }
            }
            RemoteInputEvent::ReleaseAll => {}
        }
        Ok(())
    }
}
