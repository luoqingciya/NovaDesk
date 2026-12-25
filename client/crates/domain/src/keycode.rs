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
        0x13 => Some(0xFF13), // Pause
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
        0x2C => Some(0xFF61), // Print (PrintScreen)
        0x2D => Some(0xFF63), // Insert
        0x2E => Some(0xFFFF), // Delete
        0x5B => Some(0xFFEB), // Super_L (Left Win/Meta)
        0x5C => Some(0xFFEC), // Super_R (Right Win/Meta)
        0x5D => Some(0xFF67), // Menu (Apps / ContextMenu)
        // Numpad 0..9 and operators
        0x60..=0x69 => Some(0xFFB0 + (vk - 0x60)), // KP_0..KP_9
        0x6A => Some(0xFFAA),                      // KP_Multiply
        0x6B => Some(0xFFAB),                      // KP_Add
        0x6D => Some(0xFFAD),                      // KP_Subtract
        0x6E => Some(0xFFAE),                      // KP_Decimal
        0x6F => Some(0xFFAF),                      // KP_Divide
        // Function keys F1..F24
        0x70..=0x87 => Some(0xFFBE + (vk - 0x70)),
        // Lock keys
        0x90 => Some(0xFF7F), // Num_Lock
        0x91 => Some(0xFF14), // Scroll_Lock
        // Side-specific modifiers
        0xA0 => Some(0xFFE1), // Shift_L
        0xA1 => Some(0xFFE2), // Shift_R
        0xA2 => Some(0xFFE3), // Control_L
        0xA3 => Some(0xFFE4), // Control_R
        0xA4 => Some(0xFFE9), // Alt_L
        0xA5 => Some(0xFFEA), // Alt_R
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
        0xE2 => Some(b'<' as u32), // ISO OEM_102 (< > |)
        _ => None,
    }
}

/// Maps Win32 Virtual-Key codes to Linux `input-event-codes.h` evdev hardware keycodes
/// (used by `org.freedesktop.portal.RemoteDesktop.NotifyKeyboardKeycode` and X11 evdev fallback).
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
        0x6A => 55,        // KEY_KPASTERISK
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
        0x90 => 69,        // KEY_NUMLOCK
        0x91 => 70,        // KEY_SCROLLLOCK
        0x67 => 71,        // KEY_KP7
        0x68 => 72,        // KEY_KP8
        0x69 => 73,        // KEY_KP9
        0x6D => 74,        // KEY_KPMINUS
        0x64 => 75,        // KEY_KP4
        0x65 => 76,        // KEY_KP5
        0x66 => 77,        // KEY_KP6
        0x6B => 78,        // KEY_KPPLUS
        0x61 => 79,        // KEY_KP1
        0x62 => 80,        // KEY_KP2
        0x63 => 81,        // KEY_KP3
        0x60 => 82,        // KEY_KP0
        0x6E => 83,        // KEY_KPDOT
        0xE2 => 86,        // KEY_102ND (ISO < > |)
        0x7A => 87,        // KEY_F11
        0x7B => 88,        // KEY_F12
        0xA3 => 97,        // KEY_RIGHTCTRL
        0x6F => 98,        // KEY_KPSLASH
        0x2C => 99,        // KEY_SYSRQ (PrintScreen)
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
        0x13 => 119,       // KEY_PAUSE
        0x5B => 125,       // KEY_LEFTMETA
        0x5C => 126,       // KEY_RIGHTMETA
        0x5D => 127,       // KEY_COMPOSE (ContextMenu / Apps)
        0x7C => 183,       // KEY_F13
        0x7D => 184,       // KEY_F14
        0x7E => 185,       // KEY_F15
        0x7F => 186,       // KEY_F16
        0x80 => 187,       // KEY_F17
        0x81 => 188,       // KEY_F18
        0x82 => 189,       // KEY_F19
        0x83 => 190,       // KEY_F20
        0x84 => 191,       // KEY_F21
        0x85 => 192,       // KEY_F22
        0x86 => 193,       // KEY_F23
        0x87 => 194,       // KEY_F24
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters_digits_modifiers_arrows_fkeys_numpad_and_system_keys() {
        assert_eq!(vk_to_x11_keysym(0x41), Some(b'a' as u32));
        assert_eq!(vk_to_x11_keysym(0x35), Some(b'5' as u32));
        assert_eq!(vk_to_x11_keysym(0x0D), Some(0xFF0D));
        assert_eq!(vk_to_x11_keysym(0x70), Some(0xFFBE));
        assert_eq!(vk_to_x11_keysym(0x26), Some(0xFF52));
        assert_eq!(vk_to_x11_keysym(0x2C), Some(0xFF61)); // PrintScreen
        assert_eq!(vk_to_x11_keysym(0x6B), Some(0xFFAB)); // KP_Add
        assert_eq!(vk_to_x11_keysym(0x90), Some(0xFF7F)); // Num_Lock
        assert_eq!(vk_to_x11_keysym(0x5D), Some(0xFF67)); // Menu

        assert_eq!(vk_to_evdev_keycode(0x41), Some(30)); // KEY_A
        assert_eq!(vk_to_evdev_keycode(0x11), Some(29)); // KEY_LEFTCTRL
        assert_eq!(vk_to_evdev_keycode(0x28), Some(108)); // KEY_DOWN
        assert_eq!(vk_to_evdev_keycode(0x7B), Some(88)); // KEY_F12
        assert_eq!(vk_to_evdev_keycode(0x2C), Some(99)); // KEY_SYSRQ
        assert_eq!(vk_to_evdev_keycode(0x6B), Some(78)); // KEY_KPPLUS
        assert_eq!(vk_to_evdev_keycode(0x90), Some(69)); // KEY_NUMLOCK
        assert_eq!(vk_to_evdev_keycode(0xE2), Some(86)); // KEY_102ND
        assert_eq!(vk_to_evdev_keycode(0xFFFF), None);
    }
}
