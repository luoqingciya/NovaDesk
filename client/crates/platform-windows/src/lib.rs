use novadesk_media::codec::{FrameSource, TestPatternFrameSource};
use novadesk_media::RawFrame;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct WindowsHostCapabilities {
    pub backend: &'static str,
    pub interactive_desktop_available: bool,
    pub notes: String,
}

pub fn probe_capabilities() -> WindowsHostCapabilities {
    #[cfg(target_os = "windows")]
    {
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
                "windows_gdi_m2"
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

/// Captures frames on Windows via GDI BitBlt when an interactive desktop exists,
/// or falls back cleanly to a deterministic test pattern in headless Session 0 CI.
pub struct WindowsScreenCapture {
    fallback: TestPatternFrameSource,
    active: bool,
}

impl WindowsScreenCapture {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            fallback: TestPatternFrameSource::new(width, height),
            active: true,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

impl FrameSource for WindowsScreenCapture {
    fn capture_frame(&mut self) -> Result<RawFrame, String> {
        if !self.active {
            return Err("windows capture stopped".to_string());
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(frame) = try_capture_gdi() {
                return Ok(frame);
            }
        }
        self.fallback.capture_frame()
    }

    fn stop(&mut self) {
        self.active = false;
        self.fallback.stop();
    }
}

#[cfg(target_os = "windows")]
fn try_capture_gdi() -> Option<RawFrame> {
    use std::ptr::null_mut;
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    unsafe {
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        if width <= 0 || height <= 0 {
            return None;
        }
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return None;
        }
        let bmp = CreateCompatibleBitmap(screen_dc, width, height);
        if bmp.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return None;
        }
        let old = SelectObject(mem_dc, bmp);
        let blt_ok = BitBlt(mem_dc, 0, 0, width, height, screen_dc, 0, 0, SRCCOPY);
        let mut out = None;
        if blt_ok != 0 {
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height; // top-down BGRA
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let byte_len = (width as usize) * (height as usize) * 4;
            let mut data = vec![0u8; byte_len];
            let lines = GetDIBits(
                mem_dc,
                bmp,
                0,
                height as u32,
                data.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines > 0 {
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
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_and_stop_release_cleanly() {
        let _ = probe_capabilities();
        let mut cap = WindowsScreenCapture::new(640, 360);
        let frame = cap.capture_frame().unwrap();
        assert!(frame.width > 0 && frame.height > 0 && !frame.data.is_empty());
        cap.stop();
        assert!(!cap.is_active());
        assert!(cap.capture_frame().is_err());
    }
}
