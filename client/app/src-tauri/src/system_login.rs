//! Native remote login stays separate from the NovaDesk desktop session.
//! Only the address crosses this boundary. The OS client owns authentication.
#[cfg(any(target_os = "linux", windows))]
use std::process::{Command, Stdio};

#[cfg(any(target_os = "linux", windows, test))]
fn endpoint(raw: &str, port: u16) -> Result<String, &'static str> {
    use std::net::IpAddr;
    let host = raw.trim();
    if port == 0 || host.is_empty() || host.len() > 253 {
        return Err("invalid_endpoint");
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(std::net::SocketAddr::new(ip, port).to_string());
    }
    // Reject numeric device IDs, ambiguous IPv4 shorthand, URI credentials and flags.
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || !host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err("invalid_endpoint");
    }
    Ok(format!("{host}:{port}"))
}

#[cfg(any(target_os = "linux", windows))]
fn launch(mut command: Command) -> Result<(), &'static str> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "launch_failed")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_os = "linux")]
fn service_state(text: &str) -> &'static str {
    let has = |line| text.lines().any(|s| s == line);
    if !has("LoadState=loaded") {
        return "unavailable";
    }
    if has("ActiveState=active") {
        if has("UnitFileState=enabled") {
            "running"
        } else {
            "temporary"
        }
    } else if has("UnitFileState=enabled") {
        "stopped"
    } else {
        "disabled"
    }
}

#[cfg(target_os = "linux")]
pub fn status() -> &'static str {
    match Command::new("/usr/bin/systemctl")
        .args([
            "show",
            "gnome-remote-desktop.service",
            "--property=ActiveState,UnitFileState,LoadState",
        ])
        .output()
    {
        Ok(out) if out.status.success() => service_state(&String::from_utf8_lossy(&out.stdout)),
        _ => "unavailable",
    }
}

#[cfg(target_os = "linux")]
pub fn settings() -> Result<(), &'static str> {
    let mut cmd = Command::new("/usr/bin/gnome-control-center");
    cmd.args(["system", "remote-desktop"]);
    launch(cmd)
}

#[cfg(target_os = "linux")]
pub fn connect(host: &str, port: u16) -> Result<(), &'static str> {
    let target = endpoint(host, port)?;
    let uri = format!("rdp://{target}");
    for (path, args) in [
        ("/usr/bin/gnome-connections", vec![uri.as_str()]),
        ("/usr/bin/remmina", vec!["-c", uri.as_str()]),
    ] {
        if std::path::Path::new(path).is_file() {
            let mut cmd = Command::new(path);
            cmd.args(args);
            return launch(cmd);
        }
    }
    Err("client_missing")
}

#[cfg(windows)]
fn system_command(executable: &str) -> Result<Command, &'static str> {
    let root = std::env::var_os("SystemRoot").ok_or("launch_failed")?;
    Ok(Command::new(
        std::path::PathBuf::from(root).join(executable),
    ))
}

#[cfg(windows)]
pub fn status() -> &'static str {
    use std::os::windows::process::CommandExt;
    let Ok(mut cmd) = system_command(r"System32\WindowsPowerShell\v1.0\powershell.exe") else {
        return "unavailable";
    };
    // Fixed, read-only probe. A trigger-start service can run even when RDP is disabled.
    let script = r#"
        $ErrorActionPreference = 'Stop'
        $deny = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server').fDenyTSConnections
        $service = Get-Service TermService
        if ($deny -eq 1 -or $service.StartType -eq 'Disabled') { 'disabled' }
        elseif ($deny -eq 0 -and $service.Status -eq 'Running') { 'running' }
        elseif ($deny -eq 0) { 'stopped' }
    "#;
    match cmd
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
    {
        Ok(out) if out.status.success() => match String::from_utf8_lossy(&out.stdout).trim() {
            "disabled" => "disabled",
            "running" => "running",
            "stopped" => "stopped",
            _ => "unavailable",
        },
        _ => "unavailable",
    }
}

#[cfg(windows)]
pub fn settings() -> Result<(), &'static str> {
    let mut cmd = system_command("explorer.exe")?;
    cmd.arg("ms-settings:remotedesktop");
    launch(cmd)
}

#[cfg(windows)]
pub fn connect(host: &str, port: u16) -> Result<(), &'static str> {
    let mut cmd = system_command(r"System32\mstsc.exe")?;
    cmd.args(["/prompt", &format!("/v:{}", endpoint(host, port)?)]);
    launch(cmd)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn status() -> &'static str {
    "unavailable"
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn settings() -> Result<(), &'static str> {
    Err("unsupported")
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn connect(_: &str, _: u16) -> Result<(), &'static str> {
    Err("unsupported")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_client_accepts_only_a_host_and_port() {
        assert_eq!(
            endpoint(" lab-pc.example ", 3389).unwrap(),
            "lab-pc.example:3389"
        );
        assert_eq!(endpoint("192.0.2.1", 3390).unwrap(), "192.0.2.1:3390");
        assert_eq!(endpoint("2001:db8::1", 3389).unwrap(), "[2001:db8::1]:3389");
        for bad in [
            "",
            "123456789",
            "10.0",
            "user@host",
            "rdp://pc",
            "-flag",
            "pc /admin",
            "x:22",
            "a..b",
            "pc\narg",
            "pc?x",
        ] {
            assert!(endpoint(bad, 3389).is_err());
        }
        assert!(endpoint("pc", 0).is_err());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn distinguishes_boot_enabled_from_running() {
        assert_eq!(service_state("LoadState=not-found"), "unavailable");
        for (active, enabled, expected) in [
            ("active", "enabled", "running"),
            ("active", "disabled", "temporary"),
            ("inactive", "disabled", "disabled"),
            ("failed", "enabled", "stopped"),
        ] {
            assert_eq!(
                service_state(&format!(
                    "LoadState=loaded\nActiveState={active}\nUnitFileState={enabled}"
                )),
                expected
            );
        }
    }
}
