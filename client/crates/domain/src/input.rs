use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleMode {
    #[default]
    Fit,
    Actual,
    Stretch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteInputEvent {
    PointerMove {
        norm_x: f64,
        norm_y: f64,
        monitor_id: u32,
    },
    PointerButton {
        button: PointerButton,
        pressed: bool,
    },
    PointerScroll {
        dx: i32,
        dy: i32,
    },
    Key {
        code: u32,
        pressed: bool,
    },
    ReleaseAll,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorGeometry {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DisplayTopology {
    pub monitors: Vec<MonitorGeometry>,
}

impl DisplayTopology {
    /// ID 1 remains the full captured surface for existing clients. Additional
    /// IDs describe addressable regions in the same physical pixel space.
    pub fn desktop(
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        mut outputs: Vec<(i32, i32, u32, u32)>,
    ) -> Self {
        let mut monitors = vec![MonitorGeometry {
            id: 1,
            x,
            y,
            width,
            height,
            scale_factor: 1.0,
            primary: true,
        }];
        outputs.retain(|&(left, top, w, h)| {
            w > 0
                && h > 0
                && left >= x
                && top >= y
                && i64::from(left) + i64::from(w) <= i64::from(x) + i64::from(width)
                && i64::from(top) + i64::from(h) <= i64::from(y) + i64::from(height)
        });
        outputs.sort_unstable();
        outputs.dedup();
        if outputs.len() > 1 {
            for (x, y, width, height) in outputs {
                monitors.push(MonitorGeometry {
                    id: monitors.len() as u32 + 1,
                    x,
                    y,
                    width,
                    height,
                    scale_factor: 1.0,
                    primary: false,
                });
            }
        }
        Self { monitors }
    }

    pub fn primary(&self) -> Option<&MonitorGeometry> {
        self.monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| self.monitors.first())
    }

    pub fn monitor(&self, id: u32) -> Option<&MonitorGeometry> {
        self.monitors.iter().find(|m| m.id == id)
    }

    /// Returns `(min_x, min_y, total_width, total_height)` bounding all monitors
    /// in the same scaled physical coordinate space used by `map_normalized_to_virtual_desktop`.
    pub fn virtual_bounds(&self) -> Option<(i32, i32, u32, u32)> {
        let scaled_span = |m: &MonitorGeometry| -> (i32, i32) {
            let scale = if m.scale_factor.is_finite() && m.scale_factor > 0.0 {
                m.scale_factor
            } else {
                1.0
            };
            let w = ((m.width as f64) * scale).round().max(1.0) as i32;
            let h = ((m.height as f64) * scale).round().max(1.0) as i32;
            (m.x.saturating_add(w), m.y.saturating_add(h))
        };
        let first = self.monitors.first()?;
        let mut min_x = first.x;
        let mut min_y = first.y;
        let (mut max_x, mut max_y) = scaled_span(first);
        for m in self.monitors.iter().skip(1) {
            min_x = min_x.min(m.x);
            min_y = min_y.min(m.y);
            let (rx, ry) = scaled_span(m);
            max_x = max_x.max(rx);
            max_y = max_y.max(ry);
        }
        let width = max_x.saturating_sub(min_x).max(1) as u32;
        let height = max_y.saturating_sub(min_y).max(1) as u32;
        Some((min_x, min_y, width, height))
    }
}

/// Maps normalized `[0.0, 1.0]` coordinates on `monitor_id` to virtual desktop pixels
/// (accounting for negative secondary monitor offsets and HiDPI scale factor).
pub fn map_normalized_to_virtual_desktop(
    topology: &DisplayTopology,
    monitor_id: u32,
    norm_x: f64,
    norm_y: f64,
) -> Option<(i32, i32)> {
    if !norm_x.is_finite() || !norm_y.is_finite() {
        return None;
    }
    let monitor = topology
        .monitor(monitor_id)
        .or_else(|| topology.primary())?;
    if monitor.width == 0 || monitor.height == 0 {
        return None;
    }
    let nx = norm_x.clamp(0.0, 1.0);
    let ny = norm_y.clamp(0.0, 1.0);
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor
    } else {
        1.0
    };
    let phys_w = (monitor.width as f64 * scale).max(1.0);
    let phys_h = (monitor.height as f64 * scale).max(1.0);
    let px = monitor.x + ((nx * (phys_w - 1.0)).round() as i32);
    let py = monitor.y + ((ny * (phys_h - 1.0)).round() as i32);
    Some((px, py))
}

/// Converts a controller viewport click `(click_x, click_y)` into `[0.0, 1.0]` normalized
/// coordinates under `ScaleMode::Fit`, `ScaleMode::Actual`, or `ScaleMode::Stretch`.
/// Returns `None` when the click falls inside letterbox/pillarbox margins or outside the frame.
pub fn viewport_to_normalized(
    click_x: f64,
    click_y: f64,
    viewport_w: f64,
    viewport_h: f64,
    src_w: u32,
    src_h: u32,
    mode: ScaleMode,
) -> Option<(f64, f64)> {
    if viewport_w <= 0.0 || viewport_h <= 0.0 || src_w == 0 || src_h == 0 {
        return None;
    }
    let sw = src_w as f64;
    let sh = src_h as f64;
    let (draw_x, draw_y, draw_w, draw_h) = match mode {
        ScaleMode::Stretch => (0.0, 0.0, viewport_w, viewport_h),
        ScaleMode::Actual => {
            let x = ((viewport_w - sw) * 0.5).max(0.0);
            let y = ((viewport_h - sh) * 0.5).max(0.0);
            (x, y, sw, sh)
        }
        ScaleMode::Fit => {
            let ratio = (viewport_w / sw).min(viewport_h / sh);
            let w = sw * ratio;
            let h = sh * ratio;
            ((viewport_w - w) * 0.5, (viewport_h - h) * 0.5, w, h)
        }
    };

    if click_x < draw_x
        || click_y < draw_y
        || click_x > draw_x + draw_w
        || click_y > draw_y + draw_h
    {
        return None;
    }
    let nx = ((click_x - draw_x) / draw_w).clamp(0.0, 1.0);
    let ny = ((click_y - draw_y) / draw_h).clamp(0.0, 1.0);
    Some((nx, ny))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_negative_offset_and_hidpi_monitors() {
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
                    x: -1280,
                    y: 100,
                    width: 1280,
                    height: 720,
                    scale_factor: 1.5,
                    primary: false,
                },
            ],
        };

        assert_eq!(
            map_normalized_to_virtual_desktop(&topo, 1, 0.5, 0.5),
            Some((960, 540))
        );
        // Monitor 2 physical size = 1920 x 1080, origin (-1280, 100)
        assert_eq!(
            map_normalized_to_virtual_desktop(&topo, 2, 0.0, 1.0),
            Some((-1280, 100 + 1079))
        );
        // Clamping out-of-range coordinates
        assert_eq!(
            map_normalized_to_virtual_desktop(&topo, 1, 1.5, -0.2),
            Some((1919, 0))
        );
        assert_eq!(topo.virtual_bounds(), Some((-1280, 0, 3200, 1180)));
        assert_eq!(
            map_normalized_to_virtual_desktop(&topo, 1, f64::NAN, 0.5),
            None
        );
        assert_eq!(
            map_normalized_to_virtual_desktop(&topo, 1, 0.5, f64::INFINITY),
            None
        );
    }

    #[test]
    fn viewport_coordinate_scaling_modes() {
        // 16:9 source in 1000x1000 viewport -> Fit draws 1000x562.5 centered vertically (y in [218.75, 781.25])
        assert_eq!(
            viewport_to_normalized(500.0, 50.0, 1000.0, 1000.0, 1920, 1080, ScaleMode::Fit),
            None
        );
        let center_fit =
            viewport_to_normalized(500.0, 500.0, 1000.0, 1000.0, 1920, 1080, ScaleMode::Fit)
                .unwrap();
        assert!((center_fit.0 - 0.5).abs() < 1e-6);
        assert!((center_fit.1 - 0.5).abs() < 1e-6);

        // Stretch covers full viewport
        let top_right =
            viewport_to_normalized(1000.0, 0.0, 1000.0, 1000.0, 1920, 1080, ScaleMode::Stretch)
                .unwrap();
        assert_eq!(top_right, (1.0, 0.0));

        // Actual 1:1 on 1920x1080 viewport for 1280x720 centered at (320, 180)
        let origin_actual =
            viewport_to_normalized(320.0, 180.0, 1920.0, 1080.0, 1280, 720, ScaleMode::Actual)
                .unwrap();
        assert_eq!(origin_actual, (0.0, 0.0));
    }
}

#[test]
fn desktop_regions_handle_negative_origins_and_clones() {
    let left = (-1200, 160, 1200, 900);
    let topo = DisplayTopology::desktop(
        -1200,
        0,
        3120,
        1080,
        vec![(0, 0, 1920, 1080), left, left, (-2000, 0, 20, 20)],
    );
    assert_eq!(topo.monitors.len(), 3);
    assert_eq!(topo.virtual_bounds(), Some((-1200, 0, 3120, 1080)));
    assert_eq!(
        map_normalized_to_virtual_desktop(&topo, 2, 1.0, 1.0),
        Some((-1, 1059))
    );
    assert_eq!(
        map_normalized_to_virtual_desktop(&topo, 3, 0.0, 0.0),
        Some((0, 0))
    );
    assert_eq!(
        DisplayTopology::desktop(-1200, 160, 1200, 900, vec![left, left])
            .monitors
            .len(),
        1
    );
}
