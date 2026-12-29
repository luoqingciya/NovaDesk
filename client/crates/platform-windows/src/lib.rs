#[cfg(target_os = "windows")]
mod dxgi;
#[cfg(windows)]
pub mod session;
use novadesk_domain::{
    map_normalized_to_virtual_desktop, DisplayTopology, MonitorGeometry, PointerButton,
    RemoteInputEvent,
};
use novadesk_host::HostInputInjector;
use novadesk_media::codec::{FrameSource, TestPatternFrameSource};
use novadesk_media::RawFrame;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize)]
pub struct WindowsHostCapabilities {
    pub backend: &'static str,
    pub interactive_desktop_available: bool,
    pub notes: String,
}

/// RAII guard requesting 1ms system timer granularity on Windows (`timeBeginPeriod(1)`)
/// so 60 FPS capture pacing and sub-15ms async timers do not suffer 15.6ms jitter.
pub struct HighResTimerGuard {
    #[cfg(target_os = "windows")]
    active: bool,
}

impl HighResTimerGuard {
    pub fn new() -> Self {
        #[cfg(target_os = "windows")]
        {
            let active = unsafe {
                windows_sys::Win32::Media::timeBeginPeriod(1)
                    == windows_sys::Win32::Media::TIMERR_NOERROR
            };
            Self { active }
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self {}
        }
    }
}

impl Default for HighResTimerGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.active {
            unsafe {
                let _ = windows_sys::Win32::Media::timeEndPeriod(1);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn ensure_dpi_aware() {
    use std::sync::Once;
    static DPI_ONCE: Once = Once::new();
    DPI_ONCE.call_once(|| unsafe {
        // Prefer Per-Monitor V2 DPI awareness (-4isize) via dynamic lookup so older
        // Windows 10/Server builds cleanly fall back to SetProcessDPIAware().
        let user32 = windows_sys::Win32::System::LibraryLoader::GetModuleHandleA(
            c"user32.dll".as_ptr().cast::<u8>(),
        );
        let mut ok = false;
        if user32 != 0 {
            if let Some(proc) = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                user32,
                c"SetProcessDpiAwarenessContext".as_ptr().cast::<u8>(),
            ) {
                let set_ctx: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(proc);
                if set_ctx(-4isize) != 0 {
                    ok = true;
                }
            }
        }
        if !ok {
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware();
        }
    });
}

pub fn probe_capabilities() -> WindowsHostCapabilities {
    #[cfg(target_os = "windows")]
    {
        ensure_dpi_aware();
        let width = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
            )
        };
        let height = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
            )
        };
        let interactive = width > 0 && height > 0;
        WindowsHostCapabilities {
            backend: if interactive {
                "windows_gdi_sendinput_m3"
            } else {
                "windows_headless_fallback"
            },
            interactive_desktop_available: interactive,
            notes: format!("GetSystemMetrics={width}x{height}"),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        WindowsHostCapabilities {
            backend: "unavailable_non_windows",
            interactive_desktop_available: false,
            notes: "platform-windows host capture is only active on Windows targets".to_string(),
        }
    }
}

pub fn enumerate_topology() -> DisplayTopology {
    #[cfg(target_os = "windows")]
    {
        ensure_dpi_aware();
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
            SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        };
        unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            let w = if vw > 0 {
                vw
            } else {
                GetSystemMetrics(SM_CXSCREEN)
            };
            let h = if vh > 0 {
                vh
            } else {
                GetSystemMetrics(SM_CYSCREEN)
            };
            if w > 0 && h > 0 {
                use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::EnumDisplayMonitors};
                type Outputs = Vec<(i32, i32, u32, u32)>;
                unsafe extern "system" fn collect(
                    _: isize,
                    _: isize,
                    rect: *mut RECT,
                    context: isize,
                ) -> i32 {
                    // EnumDisplayMonitors invokes the callback synchronously.
                    let r = unsafe { &*rect };
                    let outputs = unsafe { &mut *(context as *mut Outputs) };
                    outputs.push((
                        r.left,
                        r.top,
                        (r.right - r.left) as u32,
                        (r.bottom - r.top) as u32,
                    ));
                    1
                }
                let mut outputs = Outputs::new();
                if EnumDisplayMonitors(
                    0,
                    std::ptr::null(),
                    Some(collect),
                    &mut outputs as *mut Outputs as isize,
                ) == 0
                {
                    outputs.clear();
                }
                return DisplayTopology::desktop(x, y, w as u32, h as u32, outputs);
            }
        }
    }
    DisplayTopology {
        monitors: vec![MonitorGeometry {
            id: 1,
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            scale_factor: 1.0,
            primary: true,
        }],
    }
}

#[cfg(target_os = "windows")]
pub(crate) struct GdiSurface {
    mem_dc: windows_sys::Win32::Graphics::Gdi::HDC,
    dib_bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    old_obj: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
    bits_ptr: *mut u8,
    width: i32,
    height: i32,
}

#[cfg(target_os = "windows")]
unsafe impl Send for GdiSurface {}

#[cfg(target_os = "windows")]
impl GdiSurface {
    fn create(
        screen_dc: windows_sys::Win32::Graphics::Gdi::HDC,
        width: i32,
        height: i32,
    ) -> Option<Self> {
        use windows_sys::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        };
        unsafe {
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc == 0 {
                return None;
            }
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height; // top-down BGRA
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let dib_bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if dib_bmp == 0 || bits.is_null() {
                if dib_bmp != 0 {
                    DeleteObject(dib_bmp);
                }
                DeleteDC(mem_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, dib_bmp);
            Some(Self {
                mem_dc,
                dib_bmp,
                old_obj,
                bits_ptr: bits.cast::<u8>(),
                width,
                height,
            })
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for GdiSurface {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, SelectObject};
        unsafe {
            SelectObject(self.mem_dc, self.old_obj);
            DeleteObject(self.dib_bmp);
            DeleteDC(self.mem_dc);
        }
    }
}

/// Captures frames on Windows via DXGI Desktop Duplication when an output matches,
/// falling back transparently to GDI BitBlt into a reusable DIBSection when DXGI
/// is unavailable (e.g. multi-monitor spanning, Session 0, or UAC desktop).
pub struct WindowsScreenCapture {
    fallback: TestPatternFrameSource,
    allow_fallback: bool,
    active: bool,
    last_was_dxgi: bool,
    #[cfg(target_os = "windows")]
    surface: Option<GdiSurface>,
    #[cfg(target_os = "windows")]
    recycled_gdi_buf: Option<Vec<u8>>,
    #[cfg(target_os = "windows")]
    dxgi: Option<dxgi::DxgiOutputCapture>,
    #[cfg(target_os = "windows")]
    dxgi_retry_after: Option<std::time::Instant>,
    #[cfg(target_os = "windows")]
    dxgi_failures: u32,
}

impl WindowsScreenCapture {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            fallback: TestPatternFrameSource::new(width, height),
            allow_fallback: true,
            active: true,
            last_was_dxgi: false,
            #[cfg(target_os = "windows")]
            surface: None,
            #[cfg(target_os = "windows")]
            recycled_gdi_buf: None,
            #[cfg(target_os = "windows")]
            dxgi: None,
            #[cfg(target_os = "windows")]
            dxgi_retry_after: None,
            #[cfg(target_os = "windows")]
            dxgi_failures: 0,
        }
    }

    pub fn new_live() -> Self {
        Self {
            fallback: TestPatternFrameSource::new(1280, 720),
            allow_fallback: false,
            active: true,
            last_was_dxgi: false,
            #[cfg(target_os = "windows")]
            surface: None,
            #[cfg(target_os = "windows")]
            recycled_gdi_buf: None,
            #[cfg(target_os = "windows")]
            dxgi: None,
            #[cfg(target_os = "windows")]
            dxgi_retry_after: None,
            #[cfg(target_os = "windows")]
            dxgi_failures: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Returns `true` when the most recent captured frame came from event-driven DXGI
    /// Desktop Duplication (proving pixels or cursor changed without needing full-frame memcmp).
    pub fn last_capture_event_driven(&self) -> bool {
        self.last_was_dxgi
    }

    pub fn recycle_buffer(&mut self, buf: Vec<u8>) {
        #[cfg(target_os = "windows")]
        {
            if let Some(dupl) = self.dxgi.as_mut() {
                dupl.recycle_buffer(buf);
            } else {
                self.recycled_gdi_buf = Some(buf);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = buf;
    }

    /// Captures the full virtual desktop or an optional monitor rectangle `(x, y, w, h)`.
    /// Returns `Ok(None)` when event-driven DXGI reports zero screen changes and `!force`.
    pub fn capture_region(
        &mut self,
        crop: Option<(i32, i32, u32, u32)>,
        force: bool,
    ) -> Result<Option<RawFrame>, String> {
        if !self.active {
            return Err("windows capture stopped".to_string());
        }
        #[cfg(target_os = "windows")]
        {
            let target_rect = resolve_windows_capture_rect(crop);
            if let Some(rect) = target_rect {
                let can_try_dxgi = self
                    .dxgi_retry_after
                    .is_none_or(|at| std::time::Instant::now() >= at);
                if can_try_dxgi {
                    if self.dxgi.as_ref().is_some_and(|d| d.target_rect() != rect) {
                        self.dxgi = None;
                        self.dxgi_failures = 0;
                    }
                    if self.dxgi.is_none() {
                        self.dxgi = dxgi::DxgiOutputCapture::new(rect);
                        if self.dxgi.is_none() {
                            self.dxgi_failures = self.dxgi_failures.saturating_add(1);
                            let backoff_secs = match self.dxgi_failures {
                                1 => 5,
                                2 => 15,
                                _ => 60,
                            };
                            self.dxgi_retry_after = Some(
                                std::time::Instant::now()
                                    + std::time::Duration::from_secs(backoff_secs),
                            );
                        }
                    }
                    if let Some(dupl) = self.dxgi.as_mut() {
                        match dupl.capture(force) {
                            dxgi::DxgiOutcome::Frame(frame) => {
                                self.dxgi_failures = 0;
                                self.last_was_dxgi = true;
                                return Ok(Some(frame));
                            }
                            dxgi::DxgiOutcome::Unchanged => return Ok(None),
                            dxgi::DxgiOutcome::NeedInitialFrame => {
                                // Keep DXGI alive for subsequent frames; serve one GDI bootstrap frame.
                            }
                            dxgi::DxgiOutcome::Fallback => {
                                self.dxgi = None;
                                self.dxgi_failures = self.dxgi_failures.saturating_add(1);
                                let backoff_secs = match self.dxgi_failures {
                                    1 => 1,
                                    2 => 2,
                                    _ => 5,
                                };
                                self.dxgi_retry_after = Some(
                                    std::time::Instant::now()
                                        + std::time::Duration::from_secs(backoff_secs),
                                );
                            }
                        }
                    }
                }
            }
            if let Some(frame) =
                try_capture_gdi_rect(&mut self.surface, &mut self.recycled_gdi_buf, crop)
            {
                self.last_was_dxgi = false;
                return Ok(Some(frame));
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (crop, force);
        self.last_was_dxgi = false;
        if self.allow_fallback {
            self.fallback.capture_frame().map(Some)
        } else {
            Err("Windows screen capture unavailable (no interactive desktop)".to_string())
        }
    }
}

impl FrameSource for WindowsScreenCapture {
    fn capture_frame(&mut self) -> Result<RawFrame, String> {
        self.capture_region(None, true)?
            .ok_or_else(|| "Windows screen capture returned no frame".to_string())
    }

    fn stop(&mut self) {
        self.active = false;
        self.fallback.stop();
        #[cfg(target_os = "windows")]
        {
            self.surface = None;
            self.dxgi = None;
        }
    }
}

#[derive(Default)]
pub struct WindowsInputInjector {
    injected_count: usize,
    held_keys: HashSet<u32>,
    held_buttons: HashSet<PointerButton>,
}

impl WindowsInputInjector {
    pub fn injected_count(&self) -> usize {
        self.injected_count
    }

    fn release_all_held(&mut self) {
        let keys: Vec<u32> = self.held_keys.drain().collect();
        let buttons: Vec<PointerButton> = self.held_buttons.drain().collect();
        #[cfg(target_os = "windows")]
        {
            let dummy = DisplayTopology { monitors: vec![] };
            for code in keys {
                let _ = send_windows_input(
                    &RemoteInputEvent::Key {
                        code,
                        pressed: false,
                    },
                    &dummy,
                );
            }
            for button in buttons {
                let _ = send_windows_input(
                    &RemoteInputEvent::PointerButton {
                        button,
                        pressed: false,
                    },
                    &dummy,
                );
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (keys, buttons);
    }
}

impl Drop for WindowsInputInjector {
    fn drop(&mut self) {
        self.release_all_held();
    }
}

impl HostInputInjector for WindowsInputInjector {
    fn inject(
        &mut self,
        event: &RemoteInputEvent,
        topology: &DisplayTopology,
    ) -> Result<(), String> {
        match event {
            RemoteInputEvent::ReleaseAll => {
                self.release_all_held();
                self.injected_count += 1;
                return Ok(());
            }
            RemoteInputEvent::Key { code, pressed } => {
                if *pressed {
                    if (1..=0xFE).contains(code) && self.held_keys.len() < 64 {
                        self.held_keys.insert(*code);
                    }
                } else {
                    self.held_keys.remove(code);
                }
            }
            RemoteInputEvent::PointerButton { button, pressed } => {
                if *pressed {
                    self.held_buttons.insert(*button);
                } else {
                    self.held_buttons.remove(button);
                }
            }
            _ => {}
        }
        #[cfg(target_os = "windows")]
        {
            send_windows_input(event, topology)?;
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (event, topology, map_normalized_to_virtual_desktop);
            let _ = PointerButton::Left;
        }
        self.injected_count += 1;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn send_windows_input(event: &RemoteInputEvent, topology: &DisplayTopology) -> Result<(), String> {
    ensure_dpi_aware();
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
        MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
        MOUSEEVENTF_WHEEL, MOUSEINPUT,
    };

    let build_mouse = |mi: MOUSEINPUT| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi },
    };
    let build_key = |ki: KEYBDINPUT| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    };

    let mut inputs: Vec<INPUT> = Vec::with_capacity(2);
    match event {
        RemoteInputEvent::PointerMove {
            norm_x,
            norm_y,
            monitor_id,
        } => {
            let (vx, vy, vw, vh) = topology.virtual_bounds().unwrap_or((0, 0, 1280, 720));
            let (px, py) =
                map_normalized_to_virtual_desktop(topology, *monitor_id, *norm_x, *norm_y)
                    .unwrap_or((vx, vy));
            let abs_x = (((px - vx) as f64 / (vw.max(2) - 1) as f64) * 65535.0)
                .clamp(0.0, 65535.0)
                .round() as i32;
            let abs_y = (((py - vy) as f64 / (vh.max(2) - 1) as f64) * 65535.0)
                .clamp(0.0, 65535.0)
                .round() as i32;
            inputs.push(build_mouse(MOUSEINPUT {
                dx: abs_x,
                dy: abs_y,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            }));
        }
        RemoteInputEvent::PointerButton { button, pressed } => {
            let flag = match (button, pressed) {
                (PointerButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (PointerButton::Left, false) => MOUSEEVENTF_LEFTUP,
                (PointerButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (PointerButton::Right, false) => MOUSEEVENTF_RIGHTUP,
                (PointerButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                (PointerButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
            };
            inputs.push(build_mouse(MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flag,
                time: 0,
                dwExtraInfo: 0,
            }));
        }
        RemoteInputEvent::PointerScroll { dx, dy } => {
            if *dy != 0 {
                inputs.push(build_mouse(MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: dy.saturating_mul(120) as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                }));
            }
            if *dx != 0 {
                inputs.push(build_mouse(MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: dx.saturating_mul(120) as u32,
                    dwFlags: MOUSEEVENTF_HWHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                }));
            }
            if inputs.is_empty() {
                return Ok(());
            }
        }
        RemoteInputEvent::Key { code, pressed } => {
            const MAPVK_VK_TO_VSC_EX: u32 = 4;
            let vsc = unsafe { MapVirtualKeyW(*code, MAPVK_VK_TO_VSC_EX) };
            let scan = (vsc & 0xFF) as u16;
            let is_extended = ((vsc & 0xFF00) == 0xE000)
                || matches!(
                    *code,
                    0x21..=0x28
                        | 0x2C
                        | 0x2D
                        | 0x2E
                        | 0x5B
                        | 0x5C
                        | 0x5D
                        | 0x6F
                        | 0x90
                        | 0xA3
                        | 0xA5
                        | 0xA6..=0xB7
                );
            let mut flags = if *pressed { 0 } else { KEYEVENTF_KEYUP };
            if is_extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            inputs.push(build_key(KEYBDINPUT {
                wVk: *code as u16,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            }));
        }
        RemoteInputEvent::ReleaseAll => return Ok(()),
    }

    unsafe {
        let sent = SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
        if sent == 0 {
            // In headless Session 0 CI, SendInput may return 0 due to no interactive desktop.
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn resolve_windows_capture_rect(
    crop: Option<(i32, i32, u32, u32)>,
) -> Option<(i32, i32, u32, u32)> {
    ensure_dpi_aware();
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };
    unsafe {
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let (vx, vy, width, height) = if vw > 0 && vh > 0 {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                vw,
                vh,
            )
        } else {
            (
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            )
        };
        if width <= 0 || height <= 0 {
            return None;
        }
        if let Some((cx, cy, cw, ch)) = crop {
            if cw > 0 && ch > 0 {
                return Some((cx, cy, cw, ch));
            }
        }
        Some((vx, vy, width as u32, height as u32))
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct CachedCursorMetrics {
    hcursor: isize,
    hot_x: i32,
    hot_y: i32,
    patch: i32,
}

#[cfg(target_os = "windows")]
fn cursor_metrics(hcursor: isize) -> (i32, i32, i32) {
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    static CACHE: OnceLock<Mutex<Option<CachedCursorMetrics>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some(m) = *guard {
            if m.hcursor == hcursor {
                return (m.hot_x, m.hot_y, m.patch);
            }
        }
    }

    let mut hot_x = 0i32;
    let mut hot_y = 0i32;
    let mut patch = 96i32;
    unsafe {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(hcursor, &mut info) != 0 {
            hot_x = info.xHotspot as i32;
            hot_y = info.yHotspot as i32;
            let probe_bmp = if info.hbmColor != 0 {
                info.hbmColor
            } else {
                info.hbmMask
            };
            if probe_bmp != 0 {
                let mut bm: BITMAP = std::mem::zeroed();
                if GetObjectW(
                    probe_bmp,
                    std::mem::size_of::<BITMAP>() as i32,
                    (&mut bm as *mut BITMAP).cast(),
                ) != 0
                {
                    let bw = bm.bmWidth.abs();
                    // Monochrome mask bitmaps pack AND+XOR vertically (2x height).
                    let bh = if info.hbmColor != 0 {
                        bm.bmHeight.abs()
                    } else {
                        (bm.bmHeight.abs() / 2).max(1)
                    };
                    patch = bw.max(bh).clamp(32, 128);
                }
            }
            if info.hbmMask != 0 {
                DeleteObject(info.hbmMask);
            }
            if info.hbmColor != 0 {
                DeleteObject(info.hbmColor);
            }
        }
    }
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(CachedCursorMetrics {
            hcursor,
            hot_x,
            hot_y,
            patch,
        });
    }
    (hot_x, hot_y, patch)
}

#[cfg(target_os = "windows")]
fn query_cursor_pos(origin_x: i32, origin_y: i32) -> Option<(i32, i32, isize, i32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorInfo, CURSORINFO, CURSOR_SHOWING};
    unsafe {
        let mut ci: CURSORINFO = std::mem::zeroed();
        ci.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut ci) == 0 || (ci.flags & CURSOR_SHOWING) == 0 || ci.hCursor == 0 {
            return None;
        }
        let (hot_x, hot_y, patch) = cursor_metrics(ci.hCursor);
        let cx = ci.ptScreenPos.x - origin_x - hot_x;
        let cy = ci.ptScreenPos.y - origin_y - hot_y;
        Some((cx, cy, ci.hCursor, patch))
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn current_cursor_sig(
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
) -> Option<(i32, i32, isize)> {
    let (cx, cy, hcursor, patch) = query_cursor_pos(origin_x, origin_y)?;
    let w = width as i32;
    let h = height as i32;
    if cx + patch <= 0 || cy + patch <= 0 || cx >= w || cy >= h {
        return None;
    }
    Some((cx, cy, hcursor))
}

#[cfg(target_os = "windows")]
fn draw_cursor_on_dc(mem_dc: windows_sys::Win32::Graphics::Gdi::HDC, origin_x: i32, origin_y: i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};
    if let Some((cx, cy, hcursor, _)) = query_cursor_pos(origin_x, origin_y) {
        unsafe {
            let _ = DrawIconEx(mem_dc, cx, cy, hcursor, 0, 0, 0, 0, DI_NORMAL);
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn composite_cursor_on_bgra(
    data: &mut [u8],
    width: u32,
    height: u32,
    origin_x: i32,
    origin_y: i32,
    scratch: &mut Option<GdiSurface>,
) -> Option<(i32, i32, isize)> {
    use windows_sys::Win32::Graphics::Gdi::{GdiFlush, GetDC, ReleaseDC};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};

    let (cx, cy, hcursor, patch) = query_cursor_pos(origin_x, origin_y)?;
    let w = width as i32;
    let h = height as i32;
    let x0 = cx.clamp(0, w);
    let y0 = cy.clamp(0, h);
    let x1 = (cx + patch).clamp(0, w);
    let y1 = (cy + patch).clamp(0, h);
    let pw = x1 - x0;
    let ph = y1 - y0;
    if pw <= 0 || ph <= 0 {
        return None;
    }
    let sig = (cx, cy, hcursor);

    unsafe {
        if scratch
            .as_ref()
            .is_none_or(|s| s.width < patch || s.height < patch)
        {
            let alloc = patch.max(96);
            let screen_dc = GetDC(0);
            if screen_dc != 0 {
                *scratch = GdiSurface::create(screen_dc, alloc, alloc);
                ReleaseDC(0, screen_dc);
            }
        }
        let Some(surf) = scratch.as_ref() else {
            return Some(sig);
        };
        let frame_stride = (width as usize) * 4;
        let patch_stride = (surf.width as usize) * 4;
        let row_bytes = (pw as usize) * 4;
        let surf_slice = std::slice::from_raw_parts_mut(
            surf.bits_ptr,
            (surf.width as usize) * (surf.height as usize) * 4,
        );
        for row in 0..(ph as usize) {
            let src_off = ((y0 as usize) + row) * frame_stride + (x0 as usize) * 4;
            let dst_off = row * patch_stride;
            surf_slice[dst_off..dst_off + row_bytes]
                .copy_from_slice(&data[src_off..src_off + row_bytes]);
        }
        let _ = DrawIconEx(
            surf.mem_dc,
            cx - x0,
            cy - y0,
            hcursor,
            0,
            0,
            0,
            0,
            DI_NORMAL,
        );
        let _ = GdiFlush();
        for row in 0..(ph as usize) {
            let src_off = row * patch_stride;
            let dst_off = ((y0 as usize) + row) * frame_stride + (x0 as usize) * 4;
            data[dst_off..dst_off + row_bytes]
                .copy_from_slice(&surf_slice[src_off..src_off + row_bytes]);
            let (dst_pixels, _) = data[dst_off..dst_off + row_bytes].as_chunks_mut::<4>();
            for px in dst_pixels {
                px[3] = 255;
            }
        }
    }
    Some(sig)
}

#[cfg(target_os = "windows")]
#[inline]
pub(crate) fn set_opaque_alpha(data: &mut [u8]) {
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

#[cfg(target_os = "windows")]
fn try_capture_gdi_rect(
    surface_slot: &mut Option<GdiSurface>,
    recycled_buf: &mut Option<Vec<u8>>,
    crop: Option<(i32, i32, u32, u32)>,
) -> Option<RawFrame> {
    let (vx, vy, width_u32, height_u32) = resolve_windows_capture_rect(crop)?;
    let width = i32::try_from(width_u32).ok()?;
    let height = i32::try_from(height_u32).ok()?;
    if width <= 0 || height <= 0 {
        return None;
    }
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, GdiFlush, GetDC, ReleaseDC, CAPTUREBLT, SRCCOPY,
    };

    unsafe {
        let screen_dc = GetDC(0);
        if screen_dc == 0 {
            return None;
        }
        let needs_alloc = surface_slot
            .as_ref()
            .is_none_or(|s| s.width != width || s.height != height);
        if needs_alloc {
            *surface_slot = None;
            *surface_slot = GdiSurface::create(screen_dc, width, height);
        }
        let mut out = None;
        if let Some(surface) = surface_slot.as_ref() {
            let blt_ok = BitBlt(
                surface.mem_dc,
                0,
                0,
                width,
                height,
                screen_dc,
                vx,
                vy,
                SRCCOPY | CAPTUREBLT,
            );
            if blt_ok != 0 {
                draw_cursor_on_dc(surface.mem_dc, vx, vy);
                let _ = GdiFlush();
                let byte_len = (width as usize) * (height as usize) * 4;
                let src = std::slice::from_raw_parts(surface.bits_ptr, byte_len);
                let mut data = if let Some(mut buf) = recycled_buf.take() {
                    if buf.len() == byte_len {
                        buf
                    } else if buf.capacity() >= byte_len {
                        buf.resize(byte_len, 0);
                        buf
                    } else {
                        vec![0u8; byte_len]
                    }
                } else {
                    vec![0u8; byte_len]
                };
                data.copy_from_slice(src);
                set_opaque_alpha(&mut data);
                let pts_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                out = Some(RawFrame {
                    width: width as u32,
                    height: height as u32,
                    pts_ms,
                    data,
                });
            }
        }
        ReleaseDC(0, screen_dc);
        out
    }
}

#[cfg(target_os = "windows")]
fn open_clipboard_with_retry() -> bool {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..5 {
        if unsafe { OpenClipboard(0) } != 0 {
            return true;
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    false
}

/// Reads plain UTF-8 text (up to 64 KiB) from the Windows system clipboard.
#[cfg(target_os = "windows")]
pub fn read_clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    const MAX_UTF8_BYTES: usize = 64 * 1024;

    unsafe {
        if !open_clipboard_with_retry() {
            return None;
        }
        let result = (|| -> Option<String> {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle == 0 {
                return None;
            }
            let max_bytes = GlobalSize(handle as *mut std::ffi::c_void).min(MAX_UTF8_BYTES * 2 + 2);
            let ptr = GlobalLock(handle as *mut std::ffi::c_void) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let max_u16 = max_bytes / 2;
            let mut len = 0usize;
            while len < max_u16 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            GlobalUnlock(handle as *mut std::ffi::c_void);
            if text.is_empty() || text.len() > MAX_UTF8_BYTES {
                None
            } else {
                Some(text)
            }
        })();
        CloseClipboard();
        result
    }
}

/// Writes plain UTF-8 text (up to 64 KiB) to the Windows system clipboard.
#[cfg(target_os = "windows")]
pub fn write_clipboard_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    const CF_UNICODETEXT: u32 = 13;
    const MAX_UTF8_BYTES: usize = 64 * 1024;
    if text.len() > MAX_UTF8_BYTES {
        return Err("clipboard text exceeds 64 KiB limit".to_string());
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * 2;
    unsafe {
        if !open_clipboard_with_retry() {
            return Err("OpenClipboard failed".to_string());
        }
        let res = (|| -> Result<(), String> {
            if EmptyClipboard() == 0 {
                return Err("EmptyClipboard failed".to_string());
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem.is_null() {
                return Err("GlobalAlloc failed".to_string());
            }
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                GlobalFree(hmem);
                return Err("GlobalLock failed".to_string());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, hmem as isize) == 0 {
                GlobalFree(hmem);
                return Err("SetClipboardData failed".to_string());
            }
            Ok(())
        })();
        CloseClipboard();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_topology_and_input_release_work_safely() {
        let _ = probe_capabilities();
        let topo = enumerate_topology();
        assert!(!topo.monitors.is_empty());

        let mut injector = WindowsInputInjector::default();
        injector
            .inject(
                &RemoteInputEvent::PointerMove {
                    norm_x: 0.5,
                    norm_y: 0.5,
                    monitor_id: 1,
                },
                &topo,
            )
            .unwrap();
        injector
            .inject(
                &RemoteInputEvent::Key {
                    code: 0x41,
                    pressed: false,
                },
                &topo,
            )
            .unwrap();
        assert_eq!(injector.injected_count(), 2);

        let mut cap = WindowsScreenCapture::new(640, 360);
        let frame = cap.capture_frame().unwrap();
        assert!(frame.width > 0 && frame.height > 0 && !frame.data.is_empty());
        cap.stop();
        assert!(!cap.is_active());
        assert!(cap.capture_frame().is_err());
    }
}
