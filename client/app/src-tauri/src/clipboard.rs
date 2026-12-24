//! Opt-in desktop clipboard text synchronization helper (UTF-8, max 64 KiB, SHA-256 loop guard).
#[cfg(desktop)]
use sha2::{Digest, Sha256};

pub const MAGIC: &[u8] = b"NDC1";
pub const TEXT_PREFIX: &[u8] = b"NDC1T";
pub const ENABLE: &[u8] = b"NDC1+";
pub const DISABLE: &[u8] = b"NDC1-";
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

#[cfg(desktop)]
pub fn text_hash(text: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    h.finalize().into()
}

#[cfg(target_os = "windows")]
pub fn read_text() -> Option<String> {
    novadesk_platform_windows::read_clipboard_text()
}

#[cfg(target_os = "windows")]
pub fn write_text(text: &str) -> Result<(), String> {
    novadesk_platform_windows::write_clipboard_text(text)
}

#[cfg(target_os = "linux")]
pub fn read_text() -> Option<String> {
    use std::process::{Command, Stdio};
    let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let attempts: &[(&str, &[&str])] = if is_wayland {
        &[
            ("wl-paste", &["--no-newline", "--type", "text/plain"]),
            ("xclip", &["-o", "-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--output"]),
        ]
    } else {
        &[
            ("xclip", &["-o", "-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--output"]),
            ("wl-paste", &["--no-newline", "--type", "text/plain"]),
        ]
    };
    for &(bin, args) in attempts {
        let Ok(out) = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if out.status.success() && !out.stdout.is_empty() && out.stdout.len() <= MAX_TEXT_BYTES {
            if let Ok(text) = String::from_utf8(out.stdout) {
                return Some(text);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
pub fn write_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if text.len() > MAX_TEXT_BYTES {
        return Err("clipboard text too large".to_string());
    }
    let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let attempts: &[(&str, &[&str])] = if is_wayland {
        &[
            ("wl-copy", &["--type", "text/plain"]),
            ("xclip", &["-i", "-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ]
    } else {
        &[
            ("xclip", &["-i", "-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
            ("wl-copy", &["--type", "text/plain"]),
        ]
    };
    for &(bin, args) in attempts {
        let Ok(mut child) = Command::new(bin)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        // wl-copy forks/stays alive to serve clipboard; xclip -i forks unless closed; wait only briefly
        if bin == "xsel" {
            let _ = child.wait();
        }
        return Ok(());
    }
    Err("no clipboard utility available (install wl-clipboard, xclip, or xsel)".to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn read_text() -> Option<String> {
    None
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn write_text(_text: &str) -> Result<(), String> {
    Err("clipboard sync unsupported on this platform".to_string())
}

pub fn encode_packet(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || text.len() > MAX_TEXT_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(TEXT_PREFIX.len() + text.len());
    out.extend_from_slice(TEXT_PREFIX);
    out.extend_from_slice(text.as_bytes());
    Some(out)
}

pub fn decode_packet(frame: &[u8]) -> Option<&str> {
    let body = frame.strip_prefix(TEXT_PREFIX)?;
    if body.is_empty() || body.len() > MAX_TEXT_BYTES {
        return None;
    }
    std::str::from_utf8(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_decodes_and_enforces_size_limit() {
        let pkt = encode_packet("hello NovaDesk").unwrap();
        assert_eq!(decode_packet(&pkt), Some("hello NovaDesk"));
        assert!(encode_packet("").is_none());
        assert!(encode_packet(&"a".repeat(MAX_TEXT_BYTES + 1)).is_none());
        assert!(decode_packet(b"BAD!hello").is_none());
    }
}
