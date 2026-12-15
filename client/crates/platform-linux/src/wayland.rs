use crate::{BackendCapability, ProbeEnv};

pub fn inspect_wayland(env: &ProbeEnv) -> BackendCapability {
    let has_wayland = env
        .wayland_display
        .as_deref()
        .is_some_and(|v| !v.trim().is_empty());
    if !has_wayland {
        return BackendCapability {
            available: false,
            notes: "WAYLAND_DISPLAY is unset".to_string(),
        };
    }
    let display = env.wayland_display.as_deref().unwrap_or("wayland-0");
    let pw = if env.pipewire_socket_present {
        "pipewire-0 socket present"
    } else {
        "pipewire-0 socket not detected"
    };
    let portal = if env.portal_service_present {
        "xdg-desktop-portal binary present"
    } else {
        "xdg-desktop-portal binary not found"
    };
    BackendCapability {
        available: env.pipewire_socket_present && env.portal_service_present,
        notes: format!("WAYLAND_DISPLAY={display}; {pw}; {portal}"),
    }
}
