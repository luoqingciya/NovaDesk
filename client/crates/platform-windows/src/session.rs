//! Check the calling process's session, including non-console RDP sessions.
use windows_sys::Win32::System::RemoteDesktop::*;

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
            return None;
        }
        let info = (size as usize >= std::mem::size_of::<WTSINFOEXW>())
            .then(|| buffer.cast::<WTSINFOEXW>().read_unaligned());
        WTSFreeMemory(buffer.cast());
        let data = info.filter(|v| v.Level == 1)?.Data.WTSInfoExLevel1;
        if data.SessionState != WTSActive {
            return Some(false);
        }
        match data.SessionFlags as u32 {
            WTS_SESSIONSTATE_LOCK => Some(false),
            WTS_SESSIONSTATE_UNLOCK => Some(true),
            _ => None,
        }
    }
}
