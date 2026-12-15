use crate::{BackendCapability, ProbeEnv};
use novadesk_domain::{
    map_normalized_to_virtual_desktop, DisplayTopology, MonitorGeometry, RemoteInputEvent,
};
use novadesk_host::HostInputInjector;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X11Action {
    MoveAbsolute {
        x: i32,
        y: i32,
    },
    Button {
        button: novadesk_domain::PointerButton,
        pressed: bool,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    Key {
        code: u32,
        pressed: bool,
    },
    ReleaseAll,
}

pub struct X11DisplayBackend {
    display_name: Option<String>,
}

impl X11DisplayBackend {
    pub fn from_env() -> Self {
        Self {
            display_name: std::env::var("DISPLAY").ok().filter(|v| !v.is_empty()),
        }
    }

    pub fn is_available(&self) -> bool {
        self.display_name.is_some()
    }

    pub fn topology(&self) -> DisplayTopology {
        DisplayTopology {
            monitors: vec![MonitorGeometry {
                id: 1,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: 1.0,
                primary: true,
            }],
        }
    }
}

#[derive(Default)]
pub struct X11InputBackend {
    actions: Vec<X11Action>,
}

impl X11InputBackend {
    pub fn actions(&self) -> &[X11Action] {
        &self.actions
    }
}

impl HostInputInjector for X11InputBackend {
    fn inject(
        &mut self,
        event: &RemoteInputEvent,
        topology: &DisplayTopology,
    ) -> Result<(), String> {
        let action = match event {
            RemoteInputEvent::PointerMove {
                norm_x,
                norm_y,
                monitor_id,
            } => {
                let (x, y) =
                    map_normalized_to_virtual_desktop(topology, *monitor_id, *norm_x, *norm_y)
                        .ok_or_else(|| "missing monitor geometry for X11 move".to_string())?;
                X11Action::MoveAbsolute { x, y }
            }
            RemoteInputEvent::PointerButton { button, pressed } => X11Action::Button {
                button: *button,
                pressed: *pressed,
            },
            RemoteInputEvent::PointerScroll { dx, dy } => X11Action::Scroll { dx: *dx, dy: *dy },
            RemoteInputEvent::Key { code, pressed } => X11Action::Key {
                code: *code,
                pressed: *pressed,
            },
            RemoteInputEvent::ReleaseAll => X11Action::ReleaseAll,
        };
        self.actions.push(action);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_backend_translates_multi_monitor_coordinates() {
        let topo = DisplayTopology {
            monitors: vec![
                MonitorGeometry {
                    id: 1,
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    scale_factor: 1.0,
                    primary: true,
                },
                MonitorGeometry {
                    id: 2,
                    x: 1920,
                    y: 0,
                    width: 1280,
                    height: 720,
                    scale_factor: 1.0,
                    primary: false,
                },
            ],
        };
        let mut x11 = X11InputBackend::default();
        x11.inject(
            &RemoteInputEvent::PointerMove {
                norm_x: 0.5,
                norm_y: 0.5,
                monitor_id: 2,
            },
            &topo,
        )
        .unwrap();
        assert_eq!(
            x11.actions(),
            &[X11Action::MoveAbsolute { x: 2560, y: 360 }]
        );
    }
}
