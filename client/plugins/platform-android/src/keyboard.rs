use novadesk_domain::RemoteInputEvent;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierKey {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

impl ModifierKey {
    pub fn keycode(self) -> u32 {
        match self {
            Self::Shift => 16,
            Self::Ctrl => 17,
            Self::Alt => 18,
            Self::Meta => 91,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialKey {
    Backspace,
    Enter,
    Escape,
    Tab,
    Delete,
    Home,
    End,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
}

impl SpecialKey {
    pub fn keycode(self) -> u32 {
        match self {
            Self::Backspace => 8,
            Self::Tab => 9,
            Self::Enter => 13,
            Self::Escape => 27,
            Self::End => 35,
            Self::Home => 36,
            Self::ArrowLeft => 37,
            Self::ArrowUp => 38,
            Self::ArrowRight => 39,
            Self::ArrowDown => 40,
            Self::Delete => 46,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct SoftKeyboardTranslator {
    sticky_modifiers: BTreeSet<ModifierKey>,
}

impl SoftKeyboardTranslator {
    pub fn toggle_modifier(&mut self, modifier: ModifierKey) -> bool {
        if self.sticky_modifiers.contains(&modifier) {
            self.sticky_modifiers.remove(&modifier);
            false
        } else {
            self.sticky_modifiers.insert(modifier);
            true
        }
    }

    pub fn active_modifiers(&self) -> Vec<ModifierKey> {
        self.sticky_modifiers.iter().copied().collect()
    }

    pub fn translate_text(&mut self, text: &str) -> Vec<RemoteInputEvent> {
        let mut events = Vec::new();
        let active: Vec<ModifierKey> = self.sticky_modifiers.iter().copied().collect();
        let shift_sticky = self.sticky_modifiers.contains(&ModifierKey::Shift);

        for m in &active {
            events.push(RemoteInputEvent::Key {
                code: m.keycode(),
                pressed: true,
            });
        }

        for ch in text.chars() {
            if let Some((code, needs_shift)) = ascii_to_vk(ch) {
                let extra_shift = needs_shift && !shift_sticky;
                if extra_shift {
                    events.push(RemoteInputEvent::Key {
                        code: ModifierKey::Shift.keycode(),
                        pressed: true,
                    });
                }
                events.push(RemoteInputEvent::Key {
                    code,
                    pressed: true,
                });
                events.push(RemoteInputEvent::Key {
                    code,
                    pressed: false,
                });
                if extra_shift {
                    events.push(RemoteInputEvent::Key {
                        code: ModifierKey::Shift.keycode(),
                        pressed: false,
                    });
                }
            }
        }

        for m in active.iter().rev() {
            events.push(RemoteInputEvent::Key {
                code: m.keycode(),
                pressed: false,
            });
        }
        self.sticky_modifiers.clear();
        events
    }

    pub fn translate_special_key(&mut self, key: SpecialKey) -> Vec<RemoteInputEvent> {
        let mut events = Vec::new();
        let active: Vec<ModifierKey> = self.sticky_modifiers.iter().copied().collect();

        for m in &active {
            events.push(RemoteInputEvent::Key {
                code: m.keycode(),
                pressed: true,
            });
        }

        let code = key.keycode();
        events.push(RemoteInputEvent::Key {
            code,
            pressed: true,
        });
        events.push(RemoteInputEvent::Key {
            code,
            pressed: false,
        });

        for m in active.iter().rev() {
            events.push(RemoteInputEvent::Key {
                code: m.keycode(),
                pressed: false,
            });
        }
        self.sticky_modifiers.clear();
        events
    }

    pub fn release_all_modifiers(&mut self) -> Vec<RemoteInputEvent> {
        if self.sticky_modifiers.is_empty() {
            Vec::new()
        } else {
            self.sticky_modifiers.clear();
            vec![RemoteInputEvent::ReleaseAll]
        }
    }
}

fn ascii_to_vk(ch: char) -> Option<(u32, bool)> {
    match ch {
        'a'..='z' => Some((ch.to_ascii_uppercase() as u32, false)),
        'A'..='Z' => Some((ch as u32, true)),
        '0'..='9' => Some((ch as u32, false)),
        ' ' => Some((32, false)),
        '\n' => Some((13, false)),
        '\t' => Some((9, false)),
        ')' => Some((b'0' as u32, true)),
        '!' => Some((b'1' as u32, true)),
        '@' => Some((b'2' as u32, true)),
        '#' => Some((b'3' as u32, true)),
        '$' => Some((b'4' as u32, true)),
        '%' => Some((b'5' as u32, true)),
        '^' => Some((b'6' as u32, true)),
        '&' => Some((b'7' as u32, true)),
        '*' => Some((b'8' as u32, true)),
        '(' => Some((b'9' as u32, true)),
        ';' => Some((186, false)),
        ':' => Some((186, true)),
        '=' => Some((187, false)),
        '+' => Some((187, true)),
        ',' => Some((188, false)),
        '<' => Some((188, true)),
        '-' => Some((189, false)),
        '_' => Some((189, true)),
        '.' => Some((190, false)),
        '>' => Some((190, true)),
        '/' => Some((191, false)),
        '?' => Some((191, true)),
        '`' => Some((192, false)),
        '~' => Some((192, true)),
        '[' => Some((219, false)),
        '{' => Some((219, true)),
        '\\' => Some((220, false)),
        '|' => Some((220, true)),
        ']' => Some((221, false)),
        '}' => Some((221, true)),
        '\'' => Some((222, false)),
        '"' => Some((222, true)),
        _ => None,
    }
}
