use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, DisplayTopology, EndReason, MonitorGeometry,
    PlatformKind, PointerButton, RemoteInputEvent, SessionScope,
};
use novadesk_host::{HostInputInjector, HostSessionController};
use novadesk_media::codec::{JpegVideoPacket, TestPatternFrameSource};
use novadesk_protocol::{from_pb_scope, pb};
use novadesk_transport::{
    ConnectPolicy, ControlPacket, DeviceKeypair, E2EPacket, InputPacket, PeerEndpoint,
    PeerIdentityStore, SessionConnector, SignalingClient, TransportError,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn env_signal_url() -> Option<String> {
    let sig = std::env::var("NOVADESK_SIGNAL_WS_URL").ok()?;
    if sig.trim().is_empty() {
        return None;
    }
    Some(sig)
}

#[derive(Clone, Default)]
struct RecordingInjector {
    events: Arc<Mutex<Vec<RemoteInputEvent>>>,
}

impl HostInputInjector for RecordingInjector {
    fn inject(
        &mut self,
        event: &RemoteInputEvent,
        _topology: &DisplayTopology,
    ) -> Result<(), String> {
        self.events.lock().unwrap().push(event.clone());
        Ok(())
    }
}

#[tokio::test]
async fn live_two_client_real_protocol_video_and_input_e2e() {
    let Some(sig_url) = env_signal_url() else {
        return;
    };

    let host_id = DeviceId::new("live-e2e-host").unwrap();
    let ctrl_id = DeviceId::new("live-e2e-ctrl").unwrap();
    let host_kp = DeviceKeypair::from_seed([211u8; 32]);
    let ctrl_kp = DeviceKeypair::from_seed([212u8; 32]);

    let mut host_sig = SignalingClient::connect_and_register(
        &sig_url,
        host_id.clone(),
        DeviceCapabilities {
            can_control: true,
            can_host: true,
            platform: PlatformKind::Linux,
        },
        host_kp.clone(),
    )
    .await
    .expect("host register");

    let mut ctrl_sig = SignalingClient::connect_and_register(
        &sig_url,
        ctrl_id.clone(),
        DeviceCapabilities::controller_only(PlatformKind::Android),
        ctrl_kp.clone(),
    )
    .await
    .expect("ctrl register");

    // 1. Controller calls Host requesting full Control
    let session_id = "sess-live-e2e-01";
    ctrl_sig
        .send_call(
            session_id,
            &host_id,
            SessionScope::Control,
            Duration::from_secs(15),
        )
        .await
        .expect("send call");

    let incoming = host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .expect("host recv call");
    let caller_pubkey = match incoming.payload {
        Some(pb::envelope::Payload::CallRequest(req)) => {
            assert_eq!(req.session_id, session_id);
            assert_eq!(req.caller_device_id, ctrl_id.as_str());
            req.caller_public_key
        }
        other => panic!("expected CallRequest, got {other:?}"),
    };
    assert_eq!(caller_pubkey.len(), 32);

    // 2. Host accepts Control -> Signal forwards CalleePublicKey + RelayGrants to both sides
    host_sig
        .send_call_response(
            session_id,
            CallDecision::AcceptControl,
            Some(SessionScope::Control),
            "accepted",
        )
        .await
        .expect("host accept");

    let call_resp = ctrl_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .expect("ctrl recv CallResponse");
    let (callee_pubkey, granted_scope) = match call_resp.payload {
        Some(pb::envelope::Payload::CallResponse(resp)) => {
            assert_eq!(resp.session_id, session_id);
            (
                resp.callee_public_key,
                from_pb_scope(resp.granted_scope).expect("valid scope"),
            )
        }
        other => panic!("expected CallResponse, got {other:?}"),
    };
    assert_eq!(callee_pubkey.len(), 32);
    assert_eq!(granted_scope, SessionScope::Control);

    let host_grant = match host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected host RelayGrant, got {other:?}"),
    };
    let ctrl_grant = match ctrl_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected ctrl RelayGrant, got {other:?}"),
    };

    // 3. Negotiate E2E encrypted session via SessionConnector using ONLY signaled public keys
    let mut host_store = PeerIdentityStore::new();
    let mut ctrl_store = PeerIdentityStore::new();
    let policy = ConnectPolicy::default();
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    let (host_res, ctrl_res) = tokio::join!(
        SessionConnector::connect_as_host(
            &mut host_sig,
            &host_grant,
            bind_addr,
            None,
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pubkey,
            },
            &mut host_store,
            &policy,
        ),
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &callee_pubkey,
            },
            &mut ctrl_store,
            &policy,
        )
    );
    let host_est = host_res.expect("host connect");
    let ctrl_est = ctrl_res.expect("ctrl connect");
    assert_eq!(
        host_est.status.short_auth_code,
        ctrl_est.status.short_auth_code
    );

    // 4. Split both channels for concurrent full-duplex JPEG video + RemoteInputEvent traffic
    let (mut host_tx, mut host_rx) = host_est.channel.split();
    let (mut ctrl_tx, mut ctrl_rx) = ctrl_est.channel.split();

    let topo = DisplayTopology {
        monitors: vec![MonitorGeometry {
            id: 1,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            primary: true,
        }],
    };
    let injector = RecordingInjector::default();
    let mut host_ctrl = HostSessionController::new(
        SessionScope::Control,
        topo.clone(),
        TestPatternFrameSource::new(1280, 720),
        injector.clone(),
    );

    host_tx
        .send_packet(&E2EPacket::Control(ControlPacket::DisplayTopology(topo)))
        .await
        .expect("send topology");

    // Host sends 3 real compressed NDVJ JPEG frames while Controller sends pointer+key inputs
    for idx in 0..3u64 {
        let raw = host_ctrl.capture_and_enqueue().unwrap().unwrap();
        let pkt = JpegVideoPacket::encode_bgra(&raw, 960, 72).unwrap();
        host_tx
            .send_packet(&E2EPacket::Video(pkt))
            .await
            .expect("host send video");

        ctrl_tx
            .send_packet(&E2EPacket::Input(InputPacket {
                seq: idx + 1,
                event: RemoteInputEvent::Key {
                    code: 0x41 + idx as u32,
                    pressed: true,
                },
            }))
            .await
            .expect("ctrl send input");
    }

    // Controller receives DisplayTopology + 3 valid JPEG frames
    let first = ctrl_rx
        .recv_packet_timeout(Duration::from_secs(3))
        .await
        .unwrap();
    assert!(matches!(
        first,
        E2EPacket::Control(ControlPacket::DisplayTopology(_))
    ));
    for _ in 0..3 {
        match ctrl_rx
            .recv_packet_timeout(Duration::from_secs(3))
            .await
            .unwrap()
        {
            E2EPacket::Video(ndvj) => {
                let decoded = JpegVideoPacket::decode_header(&ndvj).unwrap();
                assert_eq!(decoded.src_width, 1280);
                assert_eq!(decoded.src_height, 720);
                assert_eq!(decoded.enc_width, 960);
                assert_eq!(decoded.enc_height, 540);
                assert_eq!(&decoded.jpeg_data[..2], &[0xFF, 0xD8]);
            }
            other => panic!("expected Video packet, got {other:?}"),
        }
    }

    // Host receives and injects all 3 real inputs
    for _ in 0..3 {
        match host_rx
            .recv_packet_timeout(Duration::from_secs(3))
            .await
            .unwrap()
        {
            E2EPacket::Input(pkt) => {
                host_ctrl.handle_input_packet(&pkt).expect("inject input");
            }
            other => panic!("expected Input packet, got {other:?}"),
        }
    }
    assert_eq!(injector.events.lock().unwrap().len(), 3);
    assert_eq!(host_ctrl.held_input_count(), 3);

    // 5. Host downgrades control -> releases all 3 held keys and notifies Controller
    let released = host_ctrl.switch_to_view_only();
    assert_eq!(released, 3);
    assert_eq!(injector.events.lock().unwrap().len(), 6);
    host_tx
        .send_packet(&E2EPacket::Control(ControlPacket::ScopeChanged {
            scope: SessionScope::ViewOnly,
        }))
        .await
        .unwrap();

    let scope_msg = ctrl_rx
        .recv_packet_timeout(Duration::from_secs(3))
        .await
        .unwrap();
    assert_eq!(
        scope_msg,
        E2EPacket::Control(ControlPacket::ScopeChanged {
            scope: SessionScope::ViewOnly
        })
    );

    // Any late input packet on Host is strictly blocked
    ctrl_tx
        .send_packet(&E2EPacket::Input(InputPacket {
            seq: 4,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: true,
            },
        }))
        .await
        .unwrap();
    if let E2EPacket::Input(late_pkt) = host_rx
        .recv_packet_timeout(Duration::from_secs(3))
        .await
        .unwrap()
    {
        assert!(host_ctrl.handle_input_packet(&late_pkt).is_err());
    }

    // 6. Clean end session over signaling & channel close
    ctrl_sig
        .send_session_end(session_id, EndReason::UserEnded, "live test complete")
        .await
        .unwrap();
    let end_env = host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    assert!(matches!(
        end_env.payload,
        Some(pb::envelope::Payload::SessionEnd(_))
    ));
    let _ = host_tx.close().await;
    let eof = ctrl_rx.recv_packet_timeout(Duration::from_secs(3)).await;
    assert!(matches!(eof, Err(TransportError::Closed)));
}
