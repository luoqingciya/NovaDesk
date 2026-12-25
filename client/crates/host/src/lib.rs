use novadesk_domain::{DisplayTopology, PointerButton, RemoteInputEvent, SessionScope};
use novadesk_media::codec::FrameSource;
use novadesk_media::{BoundedFrameQueue, RawFrame};
use novadesk_transport::InputPacket;
use std::collections::BTreeSet;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HostError {
    #[error("remote input blocked: session is view-only or revoked")]
    ReadOnlyBlocked,
    #[error("session has ended")]
    SessionEnded,
    #[error("non-monotonic input sequence {got}, last was {last}")]
    NonMonotonicInput { got: u64, last: u64 },
    #[error("frame capture failed: {0}")]
    Capture(String),
    #[error("input injection failed: {0}")]
    Injection(String),
}

pub trait HostInputInjector {
    fn inject(
        &mut self,
        event: &RemoteInputEvent,
        topology: &DisplayTopology,
    ) -> Result<(), String>;
}

/// Tracks every key and pointer button currently held down so that
/// downgrading to view-only, revoking, or disconnecting never leaves stuck keys.
#[derive(Debug, Default, Clone)]
pub struct PressedInputTracker {
    held_keys: BTreeSet<u32>,
    held_buttons: BTreeSet<PointerButton>,
}

const MAX_HELD_KEYS: usize = 64;

fn canonical_tracked_vk(code: u32) -> Option<u32> {
    if !(1..=0xFE).contains(&code) {
        return None;
    }
    Some(code)
}

fn modifier_alias(code: u32) -> Option<u32> {
    match code {
        0x10 => Some(0xA0),
        0xA0 => Some(0x10),
        0x11 => Some(0xA2),
        0xA2 => Some(0x11),
        0x12 => Some(0xA4),
        0xA4 => Some(0x12),
        _ => None,
    }
}

impl PressedInputTracker {
    pub fn record(&mut self, event: &RemoteInputEvent) {
        match event {
            RemoteInputEvent::Key {
                code,
                pressed: true,
            } => {
                if let Some(vk) = canonical_tracked_vk(*code) {
                    if self.held_keys.len() < MAX_HELD_KEYS || self.held_keys.contains(&vk) {
                        self.held_keys.insert(vk);
                    }
                }
            }
            RemoteInputEvent::Key {
                code,
                pressed: false,
            } => {
                self.held_keys.remove(code);
                if let Some(alias) = modifier_alias(*code) {
                    self.held_keys.remove(&alias);
                }
            }
            RemoteInputEvent::PointerButton {
                button,
                pressed: true,
            } => {
                self.held_buttons.insert(*button);
            }
            RemoteInputEvent::PointerButton {
                button,
                pressed: false,
            } => {
                self.held_buttons.remove(button);
            }
            RemoteInputEvent::ReleaseAll => {
                self.held_keys.clear();
                self.held_buttons.clear();
            }
            RemoteInputEvent::PointerMove { .. } | RemoteInputEvent::PointerScroll { .. } => {}
        }
    }

    pub fn held_count(&self) -> usize {
        self.held_keys.len() + self.held_buttons.len()
    }

    pub fn drain_release_events(&mut self) -> Vec<RemoteInputEvent> {
        let mut events = Vec::with_capacity(self.held_count());
        for button in std::mem::take(&mut self.held_buttons) {
            events.push(RemoteInputEvent::PointerButton {
                button,
                pressed: false,
            });
        }
        for code in std::mem::take(&mut self.held_keys) {
            events.push(RemoteInputEvent::Key {
                code,
                pressed: false,
            });
        }
        events
    }
}

pub fn release_all_held<I: HostInputInjector>(
    injector: &mut I,
    tracker: &mut PressedInputTracker,
    topology: &DisplayTopology,
) -> usize {
    let releases = tracker.drain_release_events();
    let count = releases.len();
    for evt in releases {
        let _ = injector.inject(&evt, topology);
    }
    count
}

pub struct HostSessionController<F, I> {
    granted_scope: SessionScope,
    input_enabled: bool,
    ended: bool,
    last_input_seq: u64,
    topology: DisplayTopology,
    tracker: PressedInputTracker,
    queue: BoundedFrameQueue,
    frame_source: F,
    injector: I,
}

impl<F: FrameSource, I: HostInputInjector> HostSessionController<F, I> {
    pub fn new(
        granted_scope: SessionScope,
        topology: DisplayTopology,
        frame_source: F,
        injector: I,
    ) -> Self {
        Self {
            granted_scope,
            input_enabled: granted_scope == SessionScope::Control,
            ended: false,
            last_input_seq: 0,
            topology,
            tracker: PressedInputTracker::default(),
            queue: BoundedFrameQueue::new(3),
            frame_source,
            injector,
        }
    }

    pub fn granted_scope(&self) -> SessionScope {
        self.granted_scope
    }

    pub fn is_input_enabled(&self) -> bool {
        !self.ended && self.granted_scope == SessionScope::Control && self.input_enabled
    }

    pub fn is_ended(&self) -> bool {
        self.ended
    }

    pub fn held_input_count(&self) -> usize {
        self.tracker.held_count()
    }

    pub fn buffered_frame_bytes(&self) -> usize {
        self.queue.buffered_bytes()
    }

    pub fn topology(&self) -> &DisplayTopology {
        &self.topology
    }

    pub fn injector(&self) -> &I {
        &self.injector
    }

    pub fn capture_and_enqueue(&mut self) -> Result<Option<RawFrame>, HostError> {
        if self.ended {
            return Err(HostError::SessionEnded);
        }
        let frame = self
            .frame_source
            .capture_frame()
            .map_err(HostError::Capture)?;
        self.queue.push(frame);
        Ok(self.queue.pop())
    }

    pub fn handle_input_packet(&mut self, packet: &InputPacket) -> Result<(), HostError> {
        if self.ended {
            return Err(HostError::SessionEnded);
        }
        if !self.is_input_enabled() {
            return Err(HostError::ReadOnlyBlocked);
        }
        if packet.seq <= self.last_input_seq {
            return Err(HostError::NonMonotonicInput {
                got: packet.seq,
                last: self.last_input_seq,
            });
        }
        self.last_input_seq = packet.seq;

        if matches!(packet.event, RemoteInputEvent::ReleaseAll) {
            release_all_held(&mut self.injector, &mut self.tracker, &self.topology);
            return Ok(());
        }

        self.injector
            .inject(&packet.event, &self.topology)
            .map_err(HostError::Injection)?;
        self.tracker.record(&packet.event);
        Ok(())
    }

    /// Downgrades an active control session to ViewOnly and immediately releases all held inputs.
    pub fn switch_to_view_only(&mut self) -> usize {
        self.granted_scope = SessionScope::ViewOnly;
        self.input_enabled = false;
        release_all_held(&mut self.injector, &mut self.tracker, &self.topology)
    }

    /// Releases any currently held keys or pointer buttons when switching transport paths
    /// (e.g., direct <-> relay fallback) while preserving the active authorization scope.
    pub fn on_transport_path_switched(&mut self) -> usize {
        release_all_held(&mut self.injector, &mut self.tracker, &self.topology)
    }

    /// Revokes sharing or handles disconnect: releases all held inputs, stops capture, clears queue.
    pub fn revoke_or_disconnect(&mut self) -> usize {
        self.ended = true;
        self.input_enabled = false;
        let released = release_all_held(&mut self.injector, &mut self.tracker, &self.topology);
        self.frame_source.stop();
        self.queue.clear();
        released
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use novadesk_domain::MonitorGeometry;
    use novadesk_media::codec::TestPatternFrameSource;

    #[derive(Default)]
    struct MockInjector {
        events: Vec<RemoteInputEvent>,
    }

    impl HostInputInjector for MockInjector {
        fn inject(
            &mut self,
            event: &RemoteInputEvent,
            _topology: &DisplayTopology,
        ) -> Result<(), String> {
            self.events.push(event.clone());
            Ok(())
        }
    }

    fn sample_topology() -> DisplayTopology {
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

    #[test]
    fn view_only_blocks_all_input_events() {
        let mut host = HostSessionController::new(
            SessionScope::ViewOnly,
            sample_topology(),
            TestPatternFrameSource::new(1280, 720),
            MockInjector::default(),
        );
        assert!(!host.is_input_enabled());
        let err = host
            .handle_input_packet(&InputPacket {
                seq: 1,
                event: RemoteInputEvent::Key {
                    code: 65,
                    pressed: true,
                },
            })
            .unwrap_err();
        assert_eq!(err, HostError::ReadOnlyBlocked);
        assert!(host.injector().events.is_empty());
    }

    #[test]
    fn downgrade_and_disconnect_release_all_held_keys_without_stuck_state() {
        let mut host = HostSessionController::new(
            SessionScope::Control,
            sample_topology(),
            TestPatternFrameSource::new(1280, 720),
            MockInjector::default(),
        );

        host.handle_input_packet(&InputPacket {
            seq: 1,
            event: RemoteInputEvent::Key {
                code: 17,
                pressed: true,
            },
        })
        .unwrap();
        host.handle_input_packet(&InputPacket {
            seq: 2,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: true,
            },
        })
        .unwrap();
        assert_eq!(host.held_input_count(), 2);

        // Out-of-order sequence rejected
        assert_eq!(
            host.handle_input_packet(&InputPacket {
                seq: 2,
                event: RemoteInputEvent::Key {
                    code: 30,
                    pressed: true
                },
            })
            .unwrap_err(),
            HostError::NonMonotonicInput { got: 2, last: 2 }
        );

        // Switch to view-only -> releases both held key & button
        let released = host.switch_to_view_only();
        assert_eq!(released, 2);
        assert_eq!(host.held_input_count(), 0);
        assert!(!host.is_input_enabled());
        assert_eq!(
            host.handle_input_packet(&InputPacket {
                seq: 3,
                event: RemoteInputEvent::Key {
                    code: 30,
                    pressed: true
                },
            })
            .unwrap_err(),
            HostError::ReadOnlyBlocked
        );

        // Final revoke/disconnect stops capture & clears queue
        let _ = host.capture_and_enqueue().unwrap();
        assert_eq!(host.revoke_or_disconnect(), 0);
        assert!(host.is_ended());
        assert_eq!(host.buffered_frame_bytes(), 0);
        assert_eq!(
            host.capture_and_enqueue().unwrap_err(),
            HostError::SessionEnded
        );
    }

    #[test]
    fn path_switch_releases_held_keys_while_preserving_scope() {
        let mut host = HostSessionController::new(
            SessionScope::Control,
            sample_topology(),
            TestPatternFrameSource::new(1280, 720),
            MockInjector::default(),
        );
        host.handle_input_packet(&InputPacket {
            seq: 1,
            event: RemoteInputEvent::Key {
                code: 16,
                pressed: true,
            },
        })
        .unwrap();
        host.handle_input_packet(&InputPacket {
            seq: 2,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Right,
                pressed: true,
            },
        })
        .unwrap();
        assert_eq!(host.held_input_count(), 2);

        let released = host.on_transport_path_switched();
        assert_eq!(released, 2);
        assert_eq!(host.held_input_count(), 0);
        assert_eq!(host.granted_scope(), SessionScope::Control);
        assert!(host.is_input_enabled());
        assert!(!host.is_ended());

        // Control remains functional after path switch
        host.handle_input_packet(&InputPacket {
            seq: 3,
            event: RemoteInputEvent::PointerMove {
                norm_x: 0.5,
                norm_y: 0.5,
                monitor_id: 1,
            },
        })
        .unwrap();

        // ViewOnly session stays read-only across path switch
        let mut view_host = HostSessionController::new(
            SessionScope::ViewOnly,
            sample_topology(),
            TestPatternFrameSource::new(1280, 720),
            MockInjector::default(),
        );
        assert_eq!(view_host.on_transport_path_switched(), 0);
        assert_eq!(view_host.granted_scope(), SessionScope::ViewOnly);
        assert!(!view_host.is_input_enabled());
    }
}
