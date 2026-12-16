//! Bidirectional/canonical Win32 Virtual-Key mapping to X11 KeySyms and Linux evdev keycodes.
//!
//! `RemoteInputEvent::Key { code, pressed }` uses Win32 Virtual-Key codes (`u32`) across all platforms.

pub fn vk_to_x11_keysym(vk: u32) -> Option<u32> {
    match vk {
        // Letters A-Z -> X11 lowercase keysym 'a'..'z' (X11 keysyms are ASCII for 0x20..0x7e)
        0x41..=0x5A => Some(vk + 0x20),
        // Digits 0-9 -> '0'..'9'
        0x30..=0x39 => Some(vk),
        // Common control / navigation keys
        0x08 => Some(0xFF08), // BackSpace
        0x09 => Some(0xFF09), // Tab
        0x0D => Some(0xFF0D), // Return
        0x10 => Some(0xFFE1), // Shift_L
        0x11 => Some(0xFFE3), // Control_L
        0x12 => Some(0xFFE9), // Alt_L
        0x14 => Some(0xFFE5), // Caps_Lock
        0x1B => Some(0xFF1B), // Escape
        0x20 => Some(0x0020), // space
        0x21 => Some(0xFF55), // Page_Up (Prior)
        0x22 => Some(0xFF56), // Page_Down (Next)
        0x23 => Some(0xFF57), // End
        0x24 => Some(0xFF50), // Home
        0x25 => Some(0xFF51), // Left
        0x26 => Some(0xFF52), // Up
        0x27 => Some(0xFF53), // Right
        0x28 => Some(0xFF54), // Down
        0x2D => Some(0xFF63), // Insert
        0x2E => Some(0xFFFF), // Delete
        0x5B => Some(0xFFEB), // Super_L (Left Win/Meta)
        0x5C => Some(0xFFEC), // Super_R (Right Win/Meta)
        0xA0 => Some(0xFFE1), // Shift_L
        0xA1 => Some(0xFFE2), // Shift_R
        0xA2 => Some(0xFFE3), // Control_L
        0xA3 => Some(0xFFE4), // Control_R
        0xA4 => Some(0xFFE9), // Alt_L
        0xA5 => Some(0xFFEA), // Alt_R
        // Function keys F1..F12
        0x70..=0x7B => Some(0xFFBE + (vk - 0x70)),
        // OEM punctuation (US layout base keysyms)
        0xBA => Some(b';' as u32),
        0xBB => Some(b'=' as u32),
        0xBC => Some(b',' as u32),
        0xBD => Some(b'-' as u32),
        0xBE => Some(b'.' as u32),
        0xBF => Some(b'/' as u32),
        0xC0 => Some(b'`' as u32),
        0xDB => Some(b'[' as u32),
        0xDC => Some(b'\\' as u32),
        0xDD => Some(b']' as u32),
        0xDE => Some(b'\'' as u32),
        _ => None,
    }
}

/// Maps Win32 Virtual-Key codes to Linux `input-event-codes.h` evdev hardware keycodes
/// (used by `org.freedesktop.portal.RemoteDesktop.NotifyKeyboardKeycode`).
pub fn vk_to_evdev_keycode(vk: u32) -> Option<u32> {
    let code = match vk {
        0x1B => 1,         // KEY_ESC
        0x31 => 2,         // KEY_1
        0x32 => 3,         // KEY_2
        0x33 => 4,         // KEY_3
        0x34 => 5,         // KEY_4
        0x35 => 6,         // KEY_5
        0x36 => 7,         // KEY_6
        0x37 => 8,         // KEY_7
        0x38 => 9,         // KEY_8
        0x39 => 10,        // KEY_9
        0x30 => 11,        // KEY_0
        0xBD => 12,        // KEY_MINUS
        0xBB => 13,        // KEY_EQUAL
        0x08 => 14,        // KEY_BACKSPACE
        0x09 => 15,        // KEY_TAB
        0x51 => 16,        // KEY_Q
        0x57 => 17,        // KEY_W
        0x45 => 18,        // KEY_E
        0x52 => 19,        // KEY_R
        0x54 => 20,        // KEY_T
        0x59 => 21,        // KEY_Y
        0x55 => 22,        // KEY_U
        0x49 => 23,        // KEY_I
        0x4F => 24,        // KEY_O
        0x50 => 25,        // KEY_P
        0xDB => 26,        // KEY_LEFTBRACE
        0xDD => 27,        // KEY_RIGHTBRACE
        0x0D => 28,        // KEY_ENTER
        0x11 | 0xA2 => 29, // KEY_LEFTCTRL
        0x41 => 30,        // KEY_A
        0x53 => 31,        // KEY_S
        0x44 => 32,        // KEY_D
        0x46 => 33,        // KEY_F
        0x47 => 34,        // KEY_G
        0x48 => 35,        // KEY_H
        0x4A => 36,        // KEY_J
        0x4B => 37,        // KEY_K
        0x4C => 38,        // KEY_L
        0xBA => 39,        // KEY_SEMICOLON
        0xDE => 40,        // KEY_APOSTROPHE
        0xC0 => 41,        // KEY_GRAVE
        0x10 | 0xA0 => 42, // KEY_LEFTSHIFT
        0xDC => 43,        // KEY_BACKSLASH
        0x5A => 44,        // KEY_Z
        0x58 => 45,        // KEY_X
        0x43 => 46,        // KEY_C
        0x56 => 47,        // KEY_V
        0x42 => 48,        // KEY_B
        0x4E => 49,        // KEY_N
        0x4D => 50,        // KEY_M
        0xBC => 51,        // KEY_COMMA
        0xBE => 52,        // KEY_DOT
        0xBF => 53,        // KEY_SLASH
        0xA1 => 54,        // KEY_RIGHTSHIFT
        0x12 | 0xA4 => 56, // KEY_LEFTALT
        0x20 => 57,        // KEY_SPACE
        0x14 => 58,        // KEY_CAPSLOCK
        0x70 => 59,        // KEY_F1
        0x71 => 60,        // KEY_F2
        0x72 => 61,        // KEY_F3
        0x73 => 62,        // KEY_F4
        0x74 => 63,        // KEY_F5
        0x75 => 64,        // KEY_F6
        0x76 => 65,        // KEY_F7
        0x77 => 66,        // KEY_F8
        0x78 => 67,        // KEY_F9
        0x79 => 68,        // KEY_F10
        0x7A => 87,        // KEY_F11
        0x7B => 88,        // KEY_F12
        0xA3 => 97,        // KEY_RIGHTCTRL
        0xA5 => 100,       // KEY_RIGHTALT
        0x24 => 102,       // KEY_HOME
        0x26 => 103,       // KEY_UP
        0x21 => 104,       // KEY_PAGEUP
        0x25 => 105,       // KEY_LEFT
        0x27 => 106,       // KEY_RIGHT
        0x23 => 107,       // KEY_END
        0x28 => 108,       // KEY_DOWN
        0x22 => 109,       // KEY_PAGEDOWN
        0x2D => 110,       // KEY_INSERT
        0x2E => 111,       // KEY_DELETE
        0x5B => 125,       // KEY_LEFTMETA
        0x5C => 126,       // KEY_RIGHTMETA
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters_digits_modifiers_arrows_and_fkeys() {
        assert_eq!(vk_to_x11_keysym(0x41), Some(b'a' as u32));
        assert_eq!(vk_to_x11_keysym(0x35), Some(b'5' as u32));
        assert_eq!(vk_to_x11_keysym(0x0D), Some(0xFF0D));
        assert_eq!(vk_to_x11_keysym(0x70), Some(0xFFBE));
        assert_eq!(vk_to_x11_keysym(0x26), Some(0xFF52));

        assert_eq!(vk_to_evdev_keycode(0x41), Some(30)); // KEY_A
        assert_eq!(vk_to_evdev_keycode(0x11), Some(29)); // KEY_LEFTCTRL
        assert_eq!(vk_to_evdev_keycode(0x28), Some(108)); // KEY_DOWN
        assert_eq!(vk_to_evdev_keycode(0x7B), Some(88)); // KEY_F12
        assert_eq!(vk_to_evdev_keycode(0xFFFF), None);
    }
}
