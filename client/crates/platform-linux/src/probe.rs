use crate::{wayland, x11, DisplayServer, LinuxHostCapabilityReport, ProbeEnv};
use std::path::Path;

pub struct LinuxHostProbe;

impl LinuxHostProbe {
    pub fn from_system() -> LinuxHostCapabilityReport {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").ok();
        let pipewire_socket_present = runtime_dir
            .as_deref()
            .is_some_and(|dir| Path::new(dir).join("pipewire-0").exists());
        let portal_service_present = [
            "/usr/libexec/xdg-desktop-portal",
            "/usr/lib/xdg-desktop-portal",
            "/usr/bin/xdg-desktop-portal",
        ]
        .iter()
        .any(|p| Path::new(p).exists())
            || std::path::Path::new(
                "/usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service",
            )
            .exists();
        let x11_socket_present = std::fs::read_dir("/tmp/.X11-unix").ok().is_some_and(|rd| {
            rd.flatten().any(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with('X') && name.len() > 1)
            })
        });

        let env = ProbeEnv {
            xdg_session_type: std::env::var("XDG_SESSION_TYPE").ok(),
            wayland_display: std::env::var("WAYLAND_DISPLAY").ok(),
            display: std::env::var("DISPLAY").ok(),
            xdg_current_desktop: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            pipewire_runtime_dir: runtime_dir,
            pipewire_socket_present,
            portal_service_present,
            x11_socket_present,
        };
        Self::evaluate(&env)
    }

    pub fn evaluate(env: &ProbeEnv) -> LinuxHostCapabilityReport {
        let session_type = env
            .xdg_session_type
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let display_server = if session_type == "wayland"
            || env
                .wayland_display
                .as_deref()
                .is_some_and(|v| !v.is_empty())
        {
            DisplayServer::Wayland
        } else if session_type == "x11" || env.display.as_deref().is_some_and(|v| !v.is_empty()) {
            DisplayServer::X11
        } else {
            DisplayServer::Headless
        };

        let x11_cap = x11::inspect_x11(env);
        let wayland_cap = wayland::inspect_wayland(env);

        let recommended_host_backend = match display_server {
            DisplayServer::Wayland if wayland_cap.available => "portal_pipewire",
            DisplayServer::Wayland if x11_cap.available => "xwayland_fallback_limited",
            DisplayServer::X11 if x11_cap.available => "x11_xtest",
            _ => "none_headless",
        };

        LinuxHostCapabilityReport {
            display_server,
            desktop_env: env.xdg_current_desktop.clone(),
            x11: x11_cap,
            wayland: wayland_cap,
            recommended_host_backend,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_wayland_portal_pipewire_when_ready() {
        let env = ProbeEnv {
            xdg_session_type: Some("wayland".to_string()),
            wayland_display: Some("wayland-0".to_string()),
            display: Some(":0".to_string()),
            xdg_current_desktop: Some("GNOME".to_string()),
            pipewire_runtime_dir: Some("/run/user/1000".to_string()),
            pipewire_socket_present: true,
            portal_service_present: true,
            x11_socket_present: true,
        };
        let report = LinuxHostProbe::evaluate(&env);
        assert_eq!(report.display_server, DisplayServer::Wayland);
        assert!(report.wayland.available);
        assert_eq!(report.recommended_host_backend, "portal_pipewire");
    }

    #[test]
    fn handles_headless_ci_without_panicking() {
        let report = LinuxHostProbe::evaluate(&ProbeEnv::default());
        assert_eq!(report.display_server, DisplayServer::Headless);
        assert!(!report.x11.available);
        assert!(!report.wayland.available);
        assert_eq!(report.recommended_host_backend, "none_headless");
    }

    #[test]
    fn system_probe_runs_safely() {
        let _ = LinuxHostProbe::from_system();
    }
}
