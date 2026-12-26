//! Check the calling process's session, including non-console RDP sessions.
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED};
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};

const DESKTOP_READOBJECTS: u32 = 0x0001;

/// Fallback desktop check when `WTSINFOEX_LEVEL1.SessionFlags` reports
/// `WTS_SESSIONSTATE_UNKNOWN` (common on Windows 10/11 prior to the first
/// lock/unlock cycle): inspects the active interactive input desktop name.
fn input_desktop_unlocked() -> Option<bool> {
    unsafe {
        let hdesk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if hdesk == 0 {
            // Winlogon / secure lock desktop denies DESKTOP_READOBJECTS to non-SYSTEM processes.
            return if GetLastError() == ERROR_ACCESS_DENIED {
                Some(false)
            } else {
                None
            };
        }
        let mut name_buf = [0u16; 128];
        let mut needed = 0u32;
        let ok = GetUserObjectInformationW(
            hdesk,
            UOI_NAME,
            name_buf.as_mut_ptr().cast(),
            (name_buf.len() * core::mem::size_of::<u16>()) as u32,
            &mut needed,
        );
        CloseDesktop(hdesk);
        if ok == 0 || needed == 0 {
            return None;
        }
        let len = name_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or((needed as usize / 2).min(name_buf.len()));
        let name = String::from_utf16_lossy(&name_buf[..len]);
        match name.trim().to_ascii_lowercase().as_str() {
            "default" => Some(true),
            "winlogon" | "screen-saver" | "disconnect" => Some(false),
            _ => None,
        }
    }
}

pub fn desktop_active() -> Option<bool> {
    let mut buffer = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: WTS owns the result until WTSFreeMemory. Check the byte length
    // and discriminator before copying the level-one union member.
    unsafe {
        if WTSQuerySessionInformationW(
            0,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        ) == 0
            || buffer.is_null()
        {
            return input_desktop_unlocked();
        }
        let info = (size as usize >= std::mem::size_of::<WTSINFOEXW>())
            .then(|| buffer.cast::<WTSINFOEXW>().read_unaligned());
        WTSFreeMemory(buffer.cast());
        let Some(data) = info
            .filter(|v| v.Level == 1)
            .map(|v| v.Data.WTSInfoExLevel1)
        else {
            return input_desktop_unlocked();
        };
        if data.SessionState != WTSActive {
            return Some(false);
        }
        match data.SessionFlags as u32 {
            WTS_SESSIONSTATE_LOCK => Some(false),
            WTS_SESSIONSTATE_UNLOCK => Some(true),
            _ => input_desktop_unlocked(),
        }
    }
}
