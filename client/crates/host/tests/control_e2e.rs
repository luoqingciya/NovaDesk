use novadesk_domain::{
    map_normalized_to_virtual_desktop, CallDecision, DeviceCapabilities, DeviceId, DisplayTopology,
    MonitorGeometry, PlatformKind, PointerButton, RemoteInputEvent, SessionRole, SessionScope,
};
use novadesk_host::{HostError, HostInputInjector, HostSessionController};
use novadesk_media::codec::{TestPatternFrameSource, VideoFramePacket};
use novadesk_protocol::pb;
use novadesk_transport::{
    ControlPacket, DeviceKeypair, E2EPacket, EncryptedRelayChannel, InputPacket, PeerEndpoint,
    PeerIdentityStore, RelayClient, SignalingClient,
};
use std::time::Duration;

fn env_urls() -> Option<(String, String)> {
    let sig = std::env::var("NOVADESK_SIGNAL_WS_URL").ok()?;
    let rel = std::env::var("NOVADESK_RELAY_WS_URL").ok()?;
    if sig.trim().is_empty() || rel.trim().is_empty() {
        return None;
    }
    Some((sig, rel))
}

fn desktop_caps() -> DeviceCapabilities {
    DeviceCapabilities {
        can_control: true,
        can_host: true,
        platform: PlatformKind::Linux,
    }
}

fn dual_monitor_topology() -> DisplayTopology {
    DisplayTopology {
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
                y: 0,
                width: 1280,
                height: 720,
                scale_factor: 1.5,
                primary: false,
            },
        ],
    }
}

#[derive(Default)]
struct RecordingInjector {
    events: Vec<RemoteInputEvent>,
    mapped_coords: Vec<(i32, i32)>,
}

impl HostInputInjector for RecordingInjector {
    fn inject(
        &mut self,
        event: &RemoteInputEvent,
        topology: &DisplayTopology,
    ) -> Result<(), String> {
        if let RemoteInputEvent::PointerMove {
            norm_x,
            norm_y,
            monitor_id,
        } = event
        {
            if let Some(pt) =
                map_normalized_to_virtual_desktop(topology, *monitor_id, *norm_x, *norm_y)
            {
                self.mapped_coords.push(pt);
            }
        }
        self.events.push(event.clone());
        Ok(())
    }
}

async fn establish_channels(
    sig_url: &str,
    session_id: &str,
    ctrl_id: &DeviceId,
    host_id: &DeviceId,
    ctrl_kp: &DeviceKeypair,
    host_kp: &DeviceKeypair,
    scope: SessionScope,
) -> (
    SignalingClient,
    SignalingClient,
    EncryptedRelayChannel,
    EncryptedRelayChannel,
) {
    let mut ctrl_sig = SignalingClient::connect_and_register(
        sig_url,
        ctrl_id.clone(),
        desktop_caps(),
        ctrl_kp.clone(),
    )
    .await
    .unwrap();
    let mut host_sig = SignalingClient::connect_and_register(
        sig_url,
        host_id.clone(),
        desktop_caps(),
        host_kp.clone(),
    )
    .await
    .unwrap();

    ctrl_sig
        .send_call(session_id, host_id, scope, Duration::from_secs(10))
        .await
        .unwrap();
    let req_env = host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    let caller_pk = match req_env.payload {
        Some(pb::envelope::Payload::CallRequest(r)) => r.caller_public_key,
        other => panic!("expected CallRequest, got {other:?}"),
    };

    let decision = match scope {
        SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
        SessionScope::Control => CallDecision::AcceptControl,
    };
    host_sig
        .send_call_response(session_id, decision, Some(scope), "accepted")
        .await
        .unwrap();
    let _ = ctrl_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();

    let ctrl_grant = match ctrl_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected RelayGrant, got {other:?}"),
    };
    let host_grant = match host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected RelayGrant, got {other:?}"),
    };

    let (ctrl_ws, host_ws) = tokio::join!(
        RelayClient::connect_and_pair(
            &ctrl_grant.relay_url,
            session_id,
            ctrl_id.as_str(),
            &ctrl_grant.role,
            &ctrl_grant.voucher,
            Duration::from_secs(5),
        ),
        RelayClient::connect_and_pair(
            &host_grant.relay_url,
            session_id,
            host_id.as_str(),
            &host_grant.role,
            &host_grant.voucher,
            Duration::from_secs(5),
        ),
    );

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let host_pk = host_kp.public_key_bytes();

    let (ctrl_chan, host_chan) = tokio::join!(
        EncryptedRelayChannel::establish(
            ctrl_ws.unwrap(),
            session_id,
            SessionRole::Controller,
            ctrl_kp,
            PeerEndpoint {
                id: host_id,
                ed25519_pub: &host_pk,
            },
            &mut ctrl_store,
            Duration::from_secs(5),
        ),
        EncryptedRelayChannel::establish(
            host_ws.unwrap(),
            session_id,
            SessionRole::Host,
            host_kp,
            PeerEndpoint {
                id: ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            Duration::from_secs(5),
        ),
    );

    (ctrl_sig, host_sig, ctrl_chan.unwrap(), host_chan.unwrap())
}

#[tokio::test]
async fn e2e_bidirectional_control_and_mid_hold_revoke_releases_keys() {
    let Some((sig_url, _)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("ctl-t1-ctrl").unwrap();
    let host_id = DeviceId::new("ctl-t1-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([141u8; 32]);
    let host_kp = DeviceKeypair::from_seed([142u8; 32]);

    let (_ctrl_sig, _host_sig, mut ctrl_chan, mut host_chan) = establish_channels(
        &sig_url,
        "sess-ctl-t1",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
        SessionScope::Control,
    )
    .await;

    let topo = dual_monitor_topology();
    let mut host_ctrl = HostSessionController::new(
        SessionScope::Control,
        topo.clone(),
        TestPatternFrameSource::new(1280, 720),
        RecordingInjector::default(),
    );

    // 1. Host sends DisplayTopology + 1 encrypted video frame
    host_chan
        .send_packet(&E2EPacket::Control(ControlPacket::DisplayTopology(
            topo.clone(),
        )))
        .await
        .unwrap();
    let frame = host_ctrl.capture_and_enqueue().unwrap().unwrap();
    let encoded = VideoFramePacket::encode(&frame).unwrap();
    host_chan
        .send_packet(&E2EPacket::Video(encoded))
        .await
        .unwrap();

    assert!(matches!(
        ctrl_chan.recv_packet(Duration::from_secs(3)).await.unwrap(),
        E2EPacket::Control(ControlPacket::DisplayTopology(_))
    ));
    assert!(matches!(
        ctrl_chan.recv_packet(Duration::from_secs(3)).await.unwrap(),
        E2EPacket::Video(_)
    ));

    // 2. Controller sends pointer move on monitor 2 (negative offset + 1.5x HiDPI) + holds key & left button
    let inputs = [
        InputPacket {
            seq: 1,
            event: RemoteInputEvent::PointerMove {
                norm_x: 0.5,
                norm_y: 0.5,
                monitor_id: 2,
            },
        },
        InputPacket {
            seq: 2,
            event: RemoteInputEvent::Key {
                code: 17, // Ctrl
                pressed: true,
            },
        },
        InputPacket {
            seq: 3,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: true,
            },
        },
    ];
    for pkt in &inputs {
        ctrl_chan
            .send_packet(&E2EPacket::Input(pkt.clone()))
            .await
            .unwrap();
        let recv = match host_chan.recv_packet(Duration::from_secs(3)).await.unwrap() {
            E2EPacket::Input(p) => p,
            other => panic!("expected InputPacket, got {other:?}"),
        };
        host_ctrl.handle_input_packet(&recv).unwrap();
    }
    assert_eq!(host_ctrl.held_input_count(), 2);
    assert_eq!(host_ctrl.injector().mapped_coords, vec![(-320, 540)]);

    // 3. Host revokes control -> immediately releases all held inputs (zero stuck keys) & notifies controller
    let released = host_ctrl.switch_to_view_only();
    assert_eq!(released, 2);
    assert_eq!(host_ctrl.held_input_count(), 0);
    host_chan
        .send_packet(&E2EPacket::Control(ControlPacket::ScopeChanged {
            scope: SessionScope::ViewOnly,
        }))
        .await
        .unwrap();

    assert!(matches!(
        ctrl_chan.recv_packet(Duration::from_secs(3)).await.unwrap(),
        E2EPacket::Control(ControlPacket::ScopeChanged {
            scope: SessionScope::ViewOnly
        })
    ));

    // 4. Subsequent input sent while ViewOnly is strictly blocked by HostSessionController
    ctrl_chan
        .send_packet(&E2EPacket::Input(InputPacket {
            seq: 4,
            event: RemoteInputEvent::Key {
                code: 65,
                pressed: true,
            },
        }))
        .await
        .unwrap();
    let blocked_pkt = match host_chan.recv_packet(Duration::from_secs(3)).await.unwrap() {
        E2EPacket::Input(p) => p,
        other => panic!("expected InputPacket, got {other:?}"),
    };
    assert_eq!(
        host_ctrl.handle_input_packet(&blocked_pkt).unwrap_err(),
        HostError::ReadOnlyBlocked
    );
}

#[tokio::test]
async fn e2e_read_only_session_blocks_all_input_from_start() {
    let Some((sig_url, _)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("ctl-t2-ctrl").unwrap();
    let host_id = DeviceId::new("ctl-t2-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([151u8; 32]);
    let host_kp = DeviceKeypair::from_seed([152u8; 32]);

    let (_ctrl_sig, _host_sig, mut ctrl_chan, mut host_chan) = establish_channels(
        &sig_url,
        "sess-ctl-t2",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
        SessionScope::ViewOnly,
    )
    .await;

    let mut host_ctrl = HostSessionController::new(
        SessionScope::ViewOnly,
        dual_monitor_topology(),
        TestPatternFrameSource::new(1280, 720),
        RecordingInjector::default(),
    );

    ctrl_chan
        .send_packet(&E2EPacket::Input(InputPacket {
            seq: 1,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Right,
                pressed: true,
            },
        }))
        .await
        .unwrap();
    let pkt = match host_chan.recv_packet(Duration::from_secs(3)).await.unwrap() {
        E2EPacket::Input(p) => p,
        other => panic!("expected InputPacket, got {other:?}"),
    };
    assert_eq!(
        host_ctrl.handle_input_packet(&pkt).unwrap_err(),
        HostError::ReadOnlyBlocked
    );
    assert!(host_ctrl.injector().events.is_empty());
}

#[tokio::test]
async fn e2e_disconnect_mid_hold_releases_all_keys_and_cleans_up() {
    let Some((sig_url, _)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("ctl-t3-ctrl").unwrap();
    let host_id = DeviceId::new("ctl-t3-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([161u8; 32]);
    let host_kp = DeviceKeypair::from_seed([162u8; 32]);

    let (_ctrl_sig, mut host_sig, mut ctrl_chan, mut host_chan) = establish_channels(
        &sig_url,
        "sess-ctl-t3",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
        SessionScope::Control,
    )
    .await;

    let mut host_ctrl = HostSessionController::new(
        SessionScope::Control,
        dual_monitor_topology(),
        TestPatternFrameSource::new(1280, 720),
        RecordingInjector::default(),
    );

    ctrl_chan
        .send_packet(&E2EPacket::Input(InputPacket {
            seq: 1,
            event: RemoteInputEvent::Key {
                code: 56, // Alt
                pressed: true,
            },
        }))
        .await
        .unwrap();
    let pkt = match host_chan.recv_packet(Duration::from_secs(3)).await.unwrap() {
        E2EPacket::Input(p) => p,
        other => panic!("expected InputPacket, got {other:?}"),
    };
    host_ctrl.handle_input_packet(&pkt).unwrap();
    assert_eq!(host_ctrl.held_input_count(), 1);

    // Controller drops connection abruptly
    drop(ctrl_chan);
    drop(_ctrl_sig);

    let end_env = host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    assert!(matches!(
        end_env.payload,
        Some(pb::envelope::Payload::SessionEnd(e))
            if e.reason == pb::EndReason::PeerOffline as i32
    ));

    let released = host_ctrl.revoke_or_disconnect();
    assert_eq!(released, 1);
    assert_eq!(host_ctrl.held_input_count(), 0);
    assert!(host_ctrl.is_ended());
    assert_eq!(host_ctrl.buffered_frame_bytes(), 0);
    let _ = host_chan.close().await;
}
