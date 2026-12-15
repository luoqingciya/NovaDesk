pub mod decoder;
pub mod keyboard;
pub mod lifecycle;
pub mod touch;

pub use decoder::{AndroidVideoDecoder, DecodedRgbaFrame};
pub use keyboard::{ModifierKey, SoftKeyboardTranslator, SpecialKey};
pub use lifecycle::{AndroidLifecycleManager, AppLifecycleState};
pub use touch::{
    map_touch_to_normalized, Orientation, TouchGesture, TouchInputMapper, TouchTransform,
};

use novadesk_domain::{DeviceCapabilities, PlatformKind, RemoteInputEvent};
use thiserror::Error;

pub const ANDROID_FORBIDDEN_PERMISSIONS: &[&str] = &[
    "BIND_ACCESSIBILITY_SERVICE",
    "FOREGROUND_SERVICE_MEDIA_PROJECTION",
    "SYSTEM_ALERT_WINDOW",
    "CAPTURE_VIDEO_OUTPUT",
    "PROJECT_MEDIA",
    "INJECT_EVENTS",
    "RECORD_AUDIO",
];

pub const ANDROID_ALLOWED_PERMISSIONS: &[&str] = &[
    "android.permission.INTERNET",
    "android.permission.ACCESS_NETWORK_STATE",
];

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AndroidManifestError {
    #[error("forbidden Android permission or capability found: {0}")]
    ForbiddenCapability(String),
    #[error("unexpected <uses-permission> outside allowlist: {0}")]
    UnexpectedPermission(String),
}

pub fn validate_android_manifest_permissions(
    manifest_xml: &str,
) -> Result<(), AndroidManifestError> {
    for forbidden in ANDROID_FORBIDDEN_PERMISSIONS {
        if manifest_xml.contains(forbidden) {
            return Err(AndroidManifestError::ForbiddenCapability(
                (*forbidden).to_string(),
            ));
        }
    }
    if manifest_xml.contains("AccessibilityService") || manifest_xml.contains("mediaProjection") {
        return Err(AndroidManifestError::ForbiddenCapability(
            "AccessibilityService or mediaProjection service declaration".to_string(),
        ));
    }

    let mut rest = manifest_xml;
    while let Some(pos) = rest.find("<uses-permission") {
        let tag_end = rest[pos..].find('>').unwrap_or(rest.len() - pos);
        let tag = &rest[pos..pos + tag_end];
        if let Some(name) = extract_xml_attr(tag, "android:name") {
            if !ANDROID_ALLOWED_PERMISSIONS.contains(&name) {
                return Err(AndroidManifestError::UnexpectedPermission(name.to_string()));
            }
        }
        rest = &rest[pos + tag_end..];
    }
    Ok(())
}

fn extract_xml_attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let idx = tag.find(key)?;
    let after = &tag[idx + key.len()..];
    let eq = after.find('=')?;
    let val_start = after[eq + 1..].trim_start();
    let quote = val_start.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let inner = &val_start[quote.len_utf8()..];
    let end = inner.find(quote)?;
    Some(&inner[..end])
}

pub struct AndroidControllerRuntime {
    pub capabilities: DeviceCapabilities,
    pub touch: TouchInputMapper,
    pub keyboard: SoftKeyboardTranslator,
    pub lifecycle: AndroidLifecycleManager,
    pub decoder: AndroidVideoDecoder,
}

impl Default for AndroidControllerRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl AndroidControllerRuntime {
    pub fn new() -> Self {
        Self {
            capabilities: DeviceCapabilities::controller_only(PlatformKind::Android),
            touch: TouchInputMapper::default(),
            keyboard: SoftKeyboardTranslator::default(),
            lifecycle: AndroidLifecycleManager::default(),
            decoder: AndroidVideoDecoder::default(),
        }
    }

    pub fn validate_controller_only(&self) -> bool {
        self.capabilities.can_control
            && !self.capabilities.can_host
            && self.capabilities.platform == PlatformKind::Android
    }

    pub fn on_background(&mut self) -> Vec<RemoteInputEvent> {
        self.decoder.pause();
        let _ = self.touch.release_active_drag();
        let _ = self.keyboard.release_all_modifiers();
        self.lifecycle.on_background()
    }

    pub fn on_foreground(&mut self) {
        self.decoder.resume();
        self.lifecycle.on_foreground();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use novadesk_domain::{PointerButton, ScaleMode};
    use novadesk_media::codec::{FrameSource, TestPatternFrameSource, VideoFramePacket};
    use std::time::Duration;

    #[test]
    fn rotation_zoom_pan_and_touch_gestures_map_accurately() {
        let mut mapper = TouchInputMapper::new(1);

        // Portrait 1080x1920 container with 1920x1080 source in Fit mode:
        // rendered video occupies full width 1080 and height 607.5 centered at y = 656.25..1263.75
        let (vw, vh) = mapper.transform.viewport_dimensions(1920.0, 1080.0);
        assert_eq!((vw, vh), (1080.0, 1920.0));
        assert!(
            map_touch_to_normalized(540.0, 100.0, vw, vh, 1920, 1080, &mapper.transform).is_none()
        );

        let tap = mapper.translate_gesture(
            TouchGesture::SingleTap { x: 540.0, y: 960.0 },
            vw,
            vh,
            1920,
            1080,
        );
        assert_eq!(tap.len(), 3);
        match &tap[0] {
            RemoteInputEvent::PointerMove {
                norm_x,
                norm_y,
                monitor_id,
            } => {
                assert_eq!(*monitor_id, 1);
                assert!((*norm_x - 0.5).abs() < 1e-6);
                assert!((*norm_y - 0.5).abs() < 1e-6);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Switch to Landscape -> pan resets and dimensions swap
        mapper.transform.apply_pan(50.0, -30.0);
        mapper.transform.set_orientation(Orientation::Landscape);
        assert_eq!((mapper.transform.pan_x, mapper.transform.pan_y), (0.0, 0.0));
        let (lvw, lvh) = mapper.transform.viewport_dimensions(1080.0, 1920.0);
        assert_eq!((lvw, lvh), (1920.0, 1080.0));

        // 2x pinch zoom around center keeps center at (0.5, 0.5)
        mapper.transform.apply_pinch_zoom(2.0, 0.0, 0.0);
        assert!((mapper.transform.zoom - 2.0).abs() < 1e-6);
        let zoomed_center =
            map_touch_to_normalized(960.0, 540.0, lvw, lvh, 1920, 1080, &mapper.transform).unwrap();
        assert!((zoomed_center.0 - 0.5).abs() < 1e-6);
        assert!((zoomed_center.1 - 0.5).abs() < 1e-6);

        // Actual and Stretch scale modes
        mapper.transform.set_zoom(1.0);
        mapper.transform.scale_mode = ScaleMode::Stretch;
        let corner =
            map_touch_to_normalized(1920.0, 0.0, lvw, lvh, 1280, 720, &mapper.transform).unwrap();
        assert_eq!(corner, (1.0, 0.0));
        mapper.transform.scale_mode = ScaleMode::Actual;
        let actual_origin =
            map_touch_to_normalized(320.0, 180.0, lvw, lvh, 1280, 720, &mapper.transform).unwrap();
        assert_eq!(actual_origin, (0.0, 0.0));

        // DoubleTap, LongPress, Drag, TwoFingerScroll
        let dbl = mapper.translate_gesture(
            TouchGesture::DoubleTap { x: 960.0, y: 540.0 },
            lvw,
            lvh,
            1280,
            720,
        );
        assert_eq!(dbl.len(), 5);
        let long_press = mapper.translate_gesture(
            TouchGesture::LongPress { x: 960.0, y: 540.0 },
            lvw,
            lvh,
            1280,
            720,
        );
        assert!(matches!(
            long_press[1],
            RemoteInputEvent::PointerButton {
                button: PointerButton::Right,
                pressed: true
            }
        ));
        let drag_start = mapper.translate_gesture(
            TouchGesture::DragStart { x: 500.0, y: 500.0 },
            lvw,
            lvh,
            1280,
            720,
        );
        assert!(!drag_start.is_empty());
        assert!(mapper.is_dragging());
        let drag_end = mapper.translate_gesture(
            TouchGesture::DragEnd { x: 600.0, y: 500.0 },
            lvw,
            lvh,
            1280,
            720,
        );
        assert!(!mapper.is_dragging());
        assert!(matches!(
            drag_end.last(),
            Some(RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: false
            })
        ));
        let scroll = mapper.translate_gesture(
            TouchGesture::TwoFingerScroll { dx: 0, dy: -120 },
            lvw,
            lvh,
            1280,
            720,
        );
        assert_eq!(
            scroll,
            vec![RemoteInputEvent::PointerScroll { dx: 0, dy: -120 }]
        );
    }

    #[test]
    fn soft_keyboard_translates_text_and_sticky_modifier_chords() {
        let mut kb = SoftKeyboardTranslator::default();
        assert!(kb.toggle_modifier(ModifierKey::Ctrl));
        assert_eq!(kb.active_modifiers(), vec![ModifierKey::Ctrl]);

        let chord = kb.translate_text("C\n");
        assert!(kb.active_modifiers().is_empty());
        // Expected: Ctrl down -> Shift down -> 'C' down -> 'C' up -> Shift up -> Enter down -> Enter up -> Ctrl up
        assert_eq!(chord.len(), 8);
        assert_eq!(
            chord[0],
            RemoteInputEvent::Key {
                code: ModifierKey::Ctrl.keycode(),
                pressed: true
            }
        );
        assert_eq!(
            chord.last(),
            Some(&RemoteInputEvent::Key {
                code: ModifierKey::Ctrl.keycode(),
                pressed: false
            })
        );

        assert!(kb.toggle_modifier(ModifierKey::Alt));
        let tab = kb.translate_special_key(SpecialKey::Tab);
        assert_eq!(tab.len(), 4);
        assert!(kb.active_modifiers().is_empty());

        assert!(kb.toggle_modifier(ModifierKey::Meta));
        assert_eq!(
            kb.release_all_modifiers(),
            vec![RemoteInputEvent::ReleaseAll]
        );
        assert!(kb.active_modifiers().is_empty());
    }

    #[test]
    fn background_releases_inputs_pauses_decoder_and_backoff_bounds_reconnect() {
        let mut rt = AndroidControllerRuntime::new();
        assert!(rt.validate_controller_only());

        let mut src = TestPatternFrameSource::new(640, 360);
        let pkt = VideoFramePacket::encode(&src.capture_frame().unwrap()).unwrap();
        let decoded = rt.decoder.push_encoded_packet(&pkt).unwrap().unwrap();
        assert_eq!((decoded.width, decoded.height), (640, 360));
        assert_eq!(decoded.rgba.len(), 640 * 360 * 4);
        assert_eq!(rt.decoder.decoded_frames(), 1);

        let _ = rt.touch.translate_gesture(
            TouchGesture::DragStart { x: 540.0, y: 960.0 },
            1080.0,
            1920.0,
            640,
            360,
        );
        assert!(rt.touch.is_dragging());
        rt.keyboard.toggle_modifier(ModifierKey::Ctrl);

        let bg_events = rt.on_background();
        assert_eq!(bg_events, vec![RemoteInputEvent::ReleaseAll]);
        assert!(!rt.touch.is_dragging());
        assert!(rt.keyboard.active_modifiers().is_empty());
        assert!(rt.lifecycle.is_decoder_paused());
        assert!(rt.decoder.is_paused());
        assert_eq!(rt.decoder.buffered_bytes(), 0);
        assert!(rt.decoder.push_encoded_packet(&pkt).unwrap().is_none());

        rt.on_foreground();
        assert!(!rt.decoder.is_paused());
        assert_eq!(rt.lifecycle.state(), AppLifecycleState::Foreground);

        let delays: Vec<Duration> = (0..5)
            .map(|_| rt.lifecycle.on_network_lost().unwrap())
            .collect();
        assert_eq!(
            delays,
            vec![
                Duration::from_millis(250),
                Duration::from_millis(500),
                Duration::from_millis(1000),
                Duration::from_millis(2000),
                Duration::from_millis(4000),
            ]
        );
        assert!(rt.lifecycle.on_network_lost().is_none());
        assert_eq!(rt.lifecycle.state(), AppLifecycleState::Disconnected);

        rt.lifecycle.on_reconnected();
        assert_eq!(rt.lifecycle.reconnect_attempt(), 0);
        assert_eq!(rt.lifecycle.state(), AppLifecycleState::Foreground);
    }

    #[test]
    fn android_manifest_permission_audit_enforces_controller_only_boundary() {
        let checked_in = include_str!("../../../packaging/android/AndroidManifest.xml");
        validate_android_manifest_permissions(checked_in).unwrap();

        let bad_accessibility = r#"<manifest><uses-permission android:name="android.permission.BIND_ACCESSIBILITY_SERVICE"/></manifest>"#;
        assert!(matches!(
            validate_android_manifest_permissions(bad_accessibility),
            Err(AndroidManifestError::ForbiddenCapability(_))
        ));

        let bad_capture = r#"<manifest><uses-permission android:name="android.permission.FOREGROUND_SERVICE_MEDIA_PROJECTION"/></manifest>"#;
        assert!(matches!(
            validate_android_manifest_permissions(bad_capture),
            Err(AndroidManifestError::ForbiddenCapability(_))
        ));

        let bad_extra =
            r#"<manifest><uses-permission android:name="android.permission.CAMERA"/></manifest>"#;
        assert!(matches!(
            validate_android_manifest_permissions(bad_extra),
            Err(AndroidManifestError::UnexpectedPermission(_))
        ));
    }
}
