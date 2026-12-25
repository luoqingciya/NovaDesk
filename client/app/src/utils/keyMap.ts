const CODE_TO_VK: Record<string, number> = {
  Backspace: 0x08,
  Tab: 0x09,
  Enter: 0x0d,
  NumpadEnter: 0x0d,
  ShiftLeft: 0x10,
  ShiftRight: 0xa1,
  ControlLeft: 0x11,
  ControlRight: 0xa3,
  AltLeft: 0x12,
  AltRight: 0xa5,
  Pause: 0x13,
  CapsLock: 0x14,
  Escape: 0x1b,
  Space: 0x20,
  PageUp: 0x21,
  PageDown: 0x22,
  End: 0x23,
  Home: 0x24,
  ArrowLeft: 0x25,
  ArrowUp: 0x26,
  ArrowRight: 0x27,
  ArrowDown: 0x28,
  PrintScreen: 0x2c,
  Insert: 0x2d,
  Delete: 0x2e,
  MetaLeft: 0x5b,
  OSLeft: 0x5b,
  MetaRight: 0x5c,
  OSRight: 0x5c,
  ContextMenu: 0x5d,
  NumpadMultiply: 0x6a,
  NumpadAdd: 0x6b,
  NumpadSubtract: 0x6d,
  NumpadDivide: 0x6f,
  NumLock: 0x90,
  ScrollLock: 0x91,
  Semicolon: 0xba,
  Equal: 0xbb,
  Comma: 0xbc,
  Minus: 0xbd,
  Period: 0xbe,
  Slash: 0xbf,
  Backquote: 0xc0,
  BracketLeft: 0xdb,
  Backslash: 0xdc,
  BracketRight: 0xdd,
  Quote: 0xde,
  IntlBackslash: 0xe2,
  F1: 0x70,
  F2: 0x71,
  F3: 0x72,
  F4: 0x73,
  F5: 0x74,
  F6: 0x75,
  F7: 0x76,
  F8: 0x77,
  F9: 0x78,
  F10: 0x79,
  F11: 0x7a,
  F12: 0x7b,
  F13: 0x7c,
  F14: 0x7d,
  F15: 0x7e,
  F16: 0x7f,
  F17: 0x80,
  F18: 0x81,
  F19: 0x82,
  F20: 0x83,
  F21: 0x84,
  F22: 0x85,
  F23: 0x86,
  F24: 0x87,
};

const NUMPAD_NAV_KEY_TO_VK: Record<string, number> = {
  Clear: 0x0c,
  PageUp: 0x21,
  PageDown: 0x22,
  End: 0x23,
  Home: 0x24,
  ArrowLeft: 0x25,
  ArrowUp: 0x26,
  ArrowRight: 0x27,
  ArrowDown: 0x28,
  Insert: 0x2d,
  Delete: 0x2e,
};

export function keyboardEventToVk(code: string, key: string): number | null {
  if (code in CODE_TO_VK) {
    return CODE_TO_VK[code];
  }
  if (code === "NumpadDecimal") {
    return key in NUMPAD_NAV_KEY_TO_VK ? NUMPAD_NAV_KEY_TO_VK[key] : 0x6e;
  }
  if (code.startsWith("Numpad") && code.length === 7) {
    if (key in NUMPAD_NAV_KEY_TO_VK) {
      return NUMPAD_NAV_KEY_TO_VK[key];
    }
    const ch = code.charCodeAt(6);
    if (ch >= 48 && ch <= 57) {
      return 0x60 + (ch - 48);
    }
  }
  if (code.startsWith("Key") && code.length === 4) {
    return code.charCodeAt(3);
  }
  if (code.startsWith("Digit") && code.length === 6) {
    return code.charCodeAt(5);
  }
  if (key.length === 1) {
    const upper = key.toUpperCase().charCodeAt(0);
    if ((upper >= 65 && upper <= 90) || (upper >= 48 && upper <= 57)) {
      return upper;
    }
  }
  return null;
}

export const VK_CODES = {
  ESCAPE: 0x1b,
  TAB: 0x09,
  ENTER: 0x0d,
  SHIFT: 0x10,
  CONTROL: 0x11,
  ALT: 0x12,
  SNAPSHOT: 0x2c,
  DELETE: 0x2e,
  META: 0x5b,
  KEY_A: 0x41,
  KEY_C: 0x43,
  KEY_D: 0x44,
  KEY_V: 0x56,
  KEY_Z: 0x5a,
} as const;
