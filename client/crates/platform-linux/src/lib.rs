#[cfg(target_os = "linux")]
pub mod session;
use serde::Serialize;

pub mod portal;
pub mod probe;
pub mod wayland;
#[cfg(target_os = "linux")]
pub mod wayland_live;
pub mod x11;
#[cfg(target_os = "linux")]
pub mod x11_live;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayServer {
    Wayland,
    X11,
    Headless,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendCapability {
    pub available: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinuxHostCapabilityReport {
    pub display_server: DisplayServer,
    pub desktop_env: Option<String>,
    pub x11: BackendCapability,
    pub wayland: BackendCapability,
    pub recommended_host_backend: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct ProbeEnv {
    pub xdg_session_type: Option<String>,
    pub wayland_display: Option<String>,
    pub display: Option<String>,
    pub xdg_current_desktop: Option<String>,
    pub pipewire_runtime_dir: Option<String>,
    pub pipewire_socket_present: bool,
    pub portal_service_present: bool,
    pub x11_socket_present: bool,
}
