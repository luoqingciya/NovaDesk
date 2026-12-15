use crate::{BackendCapability, ProbeEnv};

pub fn inspect_x11(env: &ProbeEnv) -> BackendCapability {
    let has_display = env.display.as_deref().is_some_and(|v| !v.trim().is_empty());
    if has_display || env.x11_socket_present {
        let disp = env.display.as_deref().unwrap_or(":?");
        BackendCapability {
            available: true,
            notes: format!("DISPLAY={disp} present; X11/XTest backend selectable"),
        }
    } else {
        BackendCapability {
            available: false,
            notes: "No DISPLAY or X11 socket detected".to_string(),
        }
    }
}
