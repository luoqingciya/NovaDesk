//! Read-only status probe for the optional pre-login NovaDesk presence service.
#[cfg(target_os = "linux")]
fn valid_linux_user(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(any(target_os = "linux", test))]
fn parse_systemd_state(text: &str, binary_exists: bool) -> &'static str {
    let has = |line: &str| text.lines().any(|s| s == line);
    if !has("LoadState=loaded") {
        return if binary_exists {
            "disabled"
        } else {
            "not_installed"
        };
    }
    if has("ActiveState=active") {
        "running"
    } else if has("UnitFileState=enabled") {
        "stopped"
    } else {
        "disabled"
    }
}

#[cfg(target_os = "linux")]
pub fn status() -> &'static str {
    use std::process::Command;
    let binary_exists = std::path::Path::new("/usr/local/libexec/novadesk-service").is_file();
    let Ok(user) = std::env::var("USER") else {
        return "unavailable";
    };
    let user = user.trim();
    if !valid_linux_user(user) {
        return "unavailable";
    }
    let unit = format!("novadesk-presence@{user}.service");
    match Command::new("/usr/bin/systemctl")
        .args([
            "show",
            &unit,
            "--property=ActiveState,UnitFileState,LoadState",
        ])
        .output()
    {
        Ok(out) if out.status.success() => {
            parse_systemd_state(&String::from_utf8_lossy(&out.stdout), binary_exists)
        }
        _ => "unavailable",
    }
}

#[cfg(windows)]
pub fn status() -> &'static str {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return "unavailable";
    };
    let mut cmd = Command::new(
        std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    let script = r#"
        $ErrorActionPreference = 'SilentlyContinue'
        $svc = Get-CimInstance Win32_Service -Filter "Name='NovaDeskPresence'"
        if (!$svc) { 'not_installed' }
        elseif ($svc.State -eq 'Running') { 'running' }
        elseif ($svc.StartMode -eq 'Disabled') { 'disabled' }
        else { 'stopped' }
    "#;
    match cmd
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
    {
        Ok(out) if out.status.success() => match String::from_utf8_lossy(&out.stdout).trim() {
            "not_installed" => "not_installed",
            "running" => "running",
            "disabled" => "disabled",
            "stopped" => "stopped",
            _ => "unavailable",
        },
        _ => "unavailable",
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn status() -> &'static str {
    "unavailable"
}

#[cfg(test)]
mod tests {
    use super::parse_systemd_state;

    #[test]
    fn maps_systemd_presence_states() {
        assert_eq!(
            parse_systemd_state("LoadState=not-found", false),
            "not_installed"
        );
        assert_eq!(parse_systemd_state("LoadState=not-found", true), "disabled");
        assert_eq!(
            parse_systemd_state(
                "LoadState=loaded\nActiveState=active\nUnitFileState=enabled",
                true
            ),
            "running"
        );
        assert_eq!(
            parse_systemd_state(
                "LoadState=loaded\nActiveState=inactive\nUnitFileState=enabled",
                true
            ),
            "stopped"
        );
        assert_eq!(
            parse_systemd_state(
                "LoadState=loaded\nActiveState=inactive\nUnitFileState=disabled",
                true
            ),
            "disabled"
        );
    }
}
