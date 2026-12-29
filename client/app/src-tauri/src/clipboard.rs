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
#[derive(Clone, Copy)]
enum LinuxClipboardTool {
    WlClipboard,
    Xclip,
    Xsel,
}

#[cfg(target_os = "linux")]
impl LinuxClipboardTool {
    fn read_cmd(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::WlClipboard => ("wl-paste", &["--no-newline", "--type", "text/plain"]),
            Self::Xclip => ("xclip", &["-o", "-selection", "clipboard"]),
            Self::Xsel => ("xsel", &["--clipboard", "--output"]),
        }
    }

    fn write_cmd(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::WlClipboard => ("wl-copy", &["--type", "text/plain"]),
            Self::Xclip => ("xclip", &["-i", "-selection", "clipboard"]),
            Self::Xsel => ("xsel", &["--clipboard", "--input"]),
        }
    }
}

#[cfg(target_os = "linux")]
fn command_exists_in_path(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let candidate = dir.join(bin);
        std::fs::metadata(&candidate).is_ok_and(|m| m.is_file())
    })
}

/// Resolves the preferred Linux clipboard utility once per process so empty/image clipboard
/// states never cascade into spawning 3 subprocesses every 750ms.
#[cfg(target_os = "linux")]
fn cached_linux_tool() -> Option<LinuxClipboardTool> {
    use std::sync::OnceLock;
    static TOOL: OnceLock<Option<LinuxClipboardTool>> = OnceLock::new();
    *TOOL.get_or_init(|| {
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let order = if is_wayland {
            [
                LinuxClipboardTool::WlClipboard,
                LinuxClipboardTool::Xclip,
                LinuxClipboardTool::Xsel,
            ]
        } else {
            [
                LinuxClipboardTool::Xclip,
                LinuxClipboardTool::Xsel,
                LinuxClipboardTool::WlClipboard,
            ]
        };
        order.into_iter().find(|tool| {
            let (read_bin, _) = tool.read_cmd();
            let (write_bin, _) = tool.write_cmd();
            command_exists_in_path(read_bin) && command_exists_in_path(write_bin)
        })
    })
}

#[cfg(target_os = "linux")]
fn run_bounded_read(bin: &str, args: &[&str]) -> Option<Result<Vec<u8>, ()>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::with_capacity(4096);
        let mut limited = (&mut stdout).take((MAX_TEXT_BYTES + 1) as u64);
        let res = limited.read_to_end(&mut buf);
        let _ = tx.send(res.map(|_| buf));
    });

    let deadline = Instant::now() + Duration::from_millis(450);
    let data = match rx.recv_timeout(Duration::from_millis(450)) {
        Ok(Ok(buf)) => buf,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Some(Err(()));
        }
    };
    if data.len() > MAX_TEXT_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Some(Err(()));
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Some(if status.success() { Ok(data) } else { Err(()) });
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(Err(()));
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub fn read_text() -> Option<String> {
    let tool = cached_linux_tool()?;
    let (bin, args) = tool.read_cmd();
    match run_bounded_read(bin, args) {
        Some(Ok(bytes)) if !bytes.is_empty() && bytes.len() <= MAX_TEXT_BYTES => {
            String::from_utf8(bytes).ok()
        }
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub fn write_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    if text.len() > MAX_TEXT_BYTES {
        return Err("clipboard text too large".to_string());
    }
    let tool = cached_linux_tool().ok_or_else(|| {
        "no clipboard utility available (install wl-clipboard, xclip, or xsel)".to_string()
    })?;
    let (bin, args) = tool.write_cmd();
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch {bin}: {e}"))?;
    let write_ok = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
    if !write_ok {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("failed to write clipboard text to {bin}"));
    }
    // Check quickly if the helper failed immediately (e.g. missing display/socket).
    // wl-copy / xclip stay alive or double-fork to own the clipboard; spawn a reaper
    // thread so their exited children never accumulate as zombies (<defunct>).
    let check_until = Instant::now() + Duration::from_millis(60);
    let mut exited_status = None;
    while Instant::now() < check_until {
        match child.try_wait() {
            Ok(Some(status)) => {
                exited_status = Some(status);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    }
    if let Some(status) = exited_status {
        if status.success() {
            return Ok(());
        }
        return Err(format!("{bin} exited with {status}"));
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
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
