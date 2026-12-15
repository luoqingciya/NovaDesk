use novadesk_domain::{viewport_to_normalized, PointerButton, RemoteInputEvent, ScaleMode};
use serde::{Deserialize, Serialize};

const MIN_ZOOM: f64 = 1.0;
const MAX_ZOOM: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TouchTransform {
    pub scale_mode: ScaleMode,
    pub orientation: Orientation,
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Default for TouchTransform {
    fn default() -> Self {
        Self {
            scale_mode: ScaleMode::Fit,
            orientation: Orientation::Portrait,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

impl TouchTransform {
    pub fn set_zoom(&mut self, zoom: f64) {
        if zoom.is_finite() {
            self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        }
    }

    pub fn apply_pinch_zoom(&mut self, scale_delta: f64, focus_x: f64, focus_y: f64) {
        if !scale_delta.is_finite() || scale_delta <= 0.0 {
            return;
        }
        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * scale_delta).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = new_zoom / old_zoom;
        if focus_x.is_finite() {
            self.pan_x = (self.pan_x - focus_x) * ratio + focus_x;
        }
        if focus_y.is_finite() {
            self.pan_y = (self.pan_y - focus_y) * ratio + focus_y;
        }
        self.zoom = new_zoom;
    }

    pub fn apply_pan(&mut self, dx: f64, dy: f64) {
        if dx.is_finite() {
            self.pan_x += dx;
        }
        if dy.is_finite() {
            self.pan_y += dy;
        }
    }

    pub fn set_orientation(&mut self, orientation: Orientation) {
        self.orientation = orientation;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub fn viewport_dimensions(&self, raw_w: f64, raw_h: f64) -> (f64, f64) {
        match self.orientation {
            Orientation::Portrait => (raw_w.min(raw_h), raw_w.max(raw_h)),
            Orientation::Landscape => (raw_w.max(raw_h), raw_w.min(raw_h)),
        }
    }
}

/// Maps Android touch coordinates inside a zoomed/panned viewport to `[0.0, 1.0]` normalized
/// coordinates on the remote desktop frame.
pub fn map_touch_to_normalized(
    touch_x: f64,
    touch_y: f64,
    viewport_w: f64,
    viewport_h: f64,
    src_w: u32,
    src_h: u32,
    transform: &TouchTransform,
) -> Option<(f64, f64)> {
    if !touch_x.is_finite() || !touch_y.is_finite() || viewport_w <= 0.0 || viewport_h <= 0.0 {
        return None;
    }
    let zoom = transform.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let unpanned_x = (touch_x - transform.pan_x - viewport_w * 0.5) / zoom + viewport_w * 0.5;
    let unpanned_y = (touch_y - transform.pan_y - viewport_h * 0.5) / zoom + viewport_h * 0.5;
    viewport_to_normalized(
        unpanned_x,
        unpanned_y,
        viewport_w,
        viewport_h,
        src_w,
        src_h,
        transform.scale_mode,
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum TouchGesture {
    SingleTap { x: f64, y: f64 },
    DoubleTap { x: f64, y: f64 },
    LongPress { x: f64, y: f64 },
    DragStart { x: f64, y: f64 },
    DragMove { x: f64, y: f64 },
    DragEnd { x: f64, y: f64 },
    TwoFingerScroll { dx: i32, dy: i32 },
}

#[derive(Debug, Clone)]
pub struct TouchInputMapper {
    pub monitor_id: u32,
    pub transform: TouchTransform,
    dragging: bool,
}

impl Default for TouchInputMapper {
    fn default() -> Self {
        Self::new(1)
    }
}

impl TouchInputMapper {
    pub fn new(monitor_id: u32) -> Self {
        Self {
            monitor_id,
            transform: TouchTransform::default(),
            dragging: false,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn translate_gesture(
        &mut self,
        gesture: TouchGesture,
        viewport_w: f64,
        viewport_h: f64,
        src_w: u32,
        src_h: u32,
    ) -> Vec<RemoteInputEvent> {
        let mut events = Vec::new();
        let monitor_id = self.monitor_id;
        let map_pos = |x: f64, y: f64| {
            map_touch_to_normalized(x, y, viewport_w, viewport_h, src_w, src_h, &self.transform)
        };

        match gesture {
            TouchGesture::SingleTap { x, y } => {
                if let Some((norm_x, norm_y)) = map_pos(x, y) {
                    events.push(RemoteInputEvent::PointerMove {
                        norm_x,
                        norm_y,
                        monitor_id,
                    });
                    events.push(RemoteInputEvent::PointerButton {
                        button: PointerButton::Left,
                        pressed: true,
                    });
                    events.push(RemoteInputEvent::PointerButton {
                        button: PointerButton::Left,
                        pressed: false,
                    });
                }
            }
            TouchGesture::DoubleTap { x, y } => {
                if let Some((norm_x, norm_y)) = map_pos(x, y) {
                    events.push(RemoteInputEvent::PointerMove {
                        norm_x,
                        norm_y,
                        monitor_id,
                    });
                    for _ in 0..2 {
                        events.push(RemoteInputEvent::PointerButton {
                            button: PointerButton::Left,
                            pressed: true,
                        });
                        events.push(RemoteInputEvent::PointerButton {
                            button: PointerButton::Left,
                            pressed: false,
                        });
                    }
                }
            }
            TouchGesture::LongPress { x, y } => {
                if let Some((norm_x, norm_y)) = map_pos(x, y) {
                    events.push(RemoteInputEvent::PointerMove {
                        norm_x,
                        norm_y,
                        monitor_id,
                    });
                    events.push(RemoteInputEvent::PointerButton {
                        button: PointerButton::Right,
                        pressed: true,
                    });
                    events.push(RemoteInputEvent::PointerButton {
                        button: PointerButton::Right,
                        pressed: false,
                    });
                }
            }
            TouchGesture::DragStart { x, y } => {
                if let Some((norm_x, norm_y)) = map_pos(x, y) {
                    self.dragging = true;
                    events.push(RemoteInputEvent::PointerMove {
                        norm_x,
                        norm_y,
                        monitor_id,
                    });
                    events.push(RemoteInputEvent::PointerButton {
                        button: PointerButton::Left,
                        pressed: true,
                    });
                }
            }
            TouchGesture::DragMove { x, y } => {
                if let Some((norm_x, norm_y)) = map_pos(x, y) {
                    events.push(RemoteInputEvent::PointerMove {
                        norm_x,
                        norm_y,
                        monitor_id,
                    });
                }
            }
            TouchGesture::DragEnd { x, y } => {
                if let Some((norm_x, norm_y)) = map_pos(x, y) {
                    events.push(RemoteInputEvent::PointerMove {
                        norm_x,
                        norm_y,
                        monitor_id,
                    });
                }
                if self.dragging {
                    self.dragging = false;
                    events.push(RemoteInputEvent::PointerButton {
                        button: PointerButton::Left,
                        pressed: false,
                    });
                }
            }
            TouchGesture::TwoFingerScroll { dx, dy } => {
                events.push(RemoteInputEvent::PointerScroll { dx, dy });
            }
        }
        events
    }

    pub fn release_active_drag(&mut self) -> Option<RemoteInputEvent> {
        if self.dragging {
            self.dragging = false;
            Some(RemoteInputEvent::ReleaseAll)
        } else {
            None
        }
    }
}
