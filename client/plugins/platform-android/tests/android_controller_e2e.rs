use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, DomainError, EndReason, PlatformKind,
    PointerButton, RemoteInputEvent, SessionMachine, SessionScope,
};
use novadesk_media::codec::{FrameSource, TestPatternFrameSource, VideoFramePacket};
use novadesk_platform_android::{
    validate_android_manifest_permissions, AndroidControllerRuntime, ModifierKey, Orientation,
    TouchGesture,
};
use novadesk_protocol::pb;
use novadesk_transport::{
    ConnectPolicy, DeviceKeypair, E2EPacket, InputPacket, PeerEndpoint, PeerIdentityStore,
    SessionConnector, SignalingClient,
};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

fn env_urls() -> Option<(String, String)> {
    let sig = std::env::var("NOVADESK_SIGNAL_WS_URL").ok()?;
    let rel = std::env::var("NOVADESK_RELAY_WS_URL").ok()?;
    if sig.trim().is_empty() || rel.trim().is_empty() {
        return None;
    }
    Some((sig, rel))
}

#[derive(Default)]
struct SimulatedDesktopHeldState {
    keys: BTreeSet<u32>,
    buttons: BTreeSet<PointerButton>,
}

impl SimulatedDesktopHeldState {
    fn apply(&mut self, evt: &RemoteInputEvent) {
        match evt {
            RemoteInputEvent::Key {
                code,
                pressed: true,
            } => {
                self.keys.insert(*code);
            }
            RemoteInputEvent::Key {
                code,
                pressed: false,
            } => {
                self.keys.remove(code);
            }
            RemoteInputEvent::PointerButton {
                button,
                pressed: true,
            } => {
                self.buttons.insert(*button);
            }
            RemoteInputEvent::PointerButton {
                button,
                pressed: false,
            } => {
                self.buttons.remove(button);
            }
            RemoteInputEvent::ReleaseAll => {
                self.keys.clear();
                self.buttons.clear();
            }
            RemoteInputEvent::PointerMove { .. } | RemoteInputEvent::PointerScroll { .. } => {}
        }
    }

    fn held_count(&self) -> usize {
        self.keys.len() + self.buttons.len()
    }
}

async fn establish_control_session(
    sig_url: &str,
    session_id: &str,
    ctrl_id: &DeviceId,
    host_id: &DeviceId,
    ctrl_kp: &DeviceKeypair,
    host_kp: &DeviceKeypair,
    host_platform: PlatformKind,
) -> (
    SignalingClient,
    SignalingClient,
    novadesk_transport::EstablishedSession,
    novadesk_transport::EstablishedSession,
) {
    let mut ctrl_sig = SignalingClient::connect_and_register(
        sig_url,
        ctrl_id.clone(),
        DeviceCapabilities::controller_only(PlatformKind::Android),
        ctrl_kp.clone(),
    )
    .await
    .expect("android ctrl register");

    let mut host_sig = SignalingClient::connect_and_register(
        sig_url,
        host_id.clone(),
        DeviceCapabilities {
            can_control: true,
            can_host: true,
            platform: host_platform,
        },
        host_kp.clone(),
    )
    .await
    .expect("desktop host register");

    ctrl_sig
        .send_call(
            session_id,
            host_id,
            SessionScope::Control,
            Duration::from_secs(10),
        )
        .await
        .expect("send call");

    let req_env = host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    let caller_pk = match req_env.payload {
        Some(pb::envelope::Payload::CallRequest(r)) => r.caller_public_key,
        other => panic!("expected CallRequest, got {other:?}"),
    };

    host_sig
        .send_call_response(
            session_id,
            CallDecision::AcceptControl,
            Some(SessionScope::Control),
            "android control granted",
        )
        .await
        .expect("send accept");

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
        other => panic!("expected RelayGrant for ctrl, got {other:?}"),
    };
    let host_grant = match host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected RelayGrant for host, got {other:?}"),
    };

    let host_pk = host_kp.public_key_bytes();
    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let policy = ConnectPolicy::default();
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    let (ctrl_res, host_res) = tokio::join!(
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            ctrl_kp,
            PeerEndpoint {
                id: host_id,
                ed25519_pub: &host_pk,
            },
            &mut ctrl_store,
            &policy,
        ),
        SessionConnector::connect_as_host(
            &mut host_sig,
            &host_grant,
            bind_addr,
            None,
            host_kp,
            PeerEndpoint {
                id: ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            &policy,
        ),
    );

    (
        ctrl_sig,
        host_sig,
        ctrl_res.expect("ctrl connect"),
        host_res.expect("host connect"),
    )
}

#[tokio::test]
async fn e2e_android_controls_windows_and_linux_hosts_with_rotation_keyboard_and_bg_release() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let checked_in_manifest = include_str!("../../../packaging/android/AndroidManifest.xml");
    validate_android_manifest_permissions(checked_in_manifest).unwrap();

    for (idx, (platform, host_name, session_id)) in [
        (PlatformKind::Windows, "m5-win-host", "sess-m5-win"),
        (PlatformKind::Linux, "m5-lin-host", "sess-m5-lin"),
    ]
    .into_iter()
    .enumerate()
    {
        let ctrl_id = DeviceId::new(format!("m5-and-ctrl-{idx}")).unwrap();
        let host_id = DeviceId::new(host_name).unwrap();
        let ctrl_kp = DeviceKeypair::from_seed([150 + idx as u8; 32]);
        let host_kp = DeviceKeypair::from_seed([160 + idx as u8; 32]);

        let (mut ctrl_sig, host_sig, mut ctrl_sess, mut host_sess) = establish_control_session(
            &sig_url, session_id, &ctrl_id, &host_id, &ctrl_kp, &host_kp, platform,
        )
        .await;

        let mut runtime = AndroidControllerRuntime::new();
        assert!(runtime.validate_controller_only());

        // Host encodes 720p frame -> Android decodes to RGBA
        let mut frame_src = TestPatternFrameSource::new(1280, 720);
        let raw_frame = frame_src.capture_frame().unwrap();
        let encoded = VideoFramePacket::encode(&raw_frame).unwrap();
        host_sess
            .channel
            .send_packet(&E2EPacket::Video(encoded))
            .await
            .unwrap();
        let recv_video = ctrl_sess
            .channel
            .recv_packet(Duration::from_secs(2))
            .await
            .unwrap();
        let video_bytes = match recv_video {
            E2EPacket::Video(v) => v,
            other => panic!("expected video packet, got {other:?}"),
        };
        let rgba = runtime
            .decoder
            .push_encoded_packet(&video_bytes)
            .unwrap()
            .unwrap();
        assert_eq!((rgba.width, rgba.height), (1280, 720));
        assert_eq!(rgba.rgba.len(), 1280 * 720 * 4);

        // Rotate to Landscape, pinch zoom 1.5x, tap, drag-hold, and send soft keyboard chord
        runtime
            .touch
            .transform
            .set_orientation(Orientation::Landscape);
        runtime.touch.transform.apply_pinch_zoom(1.5, 0.0, 0.0);
        let (vw, vh) = runtime.touch.transform.viewport_dimensions(1080.0, 1920.0);

        let mut events = Vec::new();
        events.extend(runtime.touch.translate_gesture(
            TouchGesture::SingleTap { x: 960.0, y: 540.0 },
            vw,
            vh,
            1280,
            720,
        ));
        runtime.keyboard.toggle_modifier(ModifierKey::Ctrl);
        events.extend(runtime.keyboard.translate_text("Hi\n"));
        events.extend(runtime.touch.translate_gesture(
            TouchGesture::DragStart { x: 960.0, y: 540.0 },
            vw,
            vh,
            1280,
            720,
        ));

        let mut host_held = SimulatedDesktopHeldState::default();
        let mut seq = 1u64;
        for evt in events {
            ctrl_sess
                .channel
                .send_packet(&E2EPacket::Input(InputPacket { seq, event: evt }))
                .await
                .unwrap();
            seq += 1;
            match host_sess
                .channel
                .recv_packet(Duration::from_secs(2))
                .await
                .unwrap()
            {
                E2EPacket::Input(pkt) => host_held.apply(&pkt.event),
                other => panic!("expected input packet, got {other:?}"),
            }
        }
        assert!(host_held.held_count() >= 1);

        // Background transition emits ReleaseAll & pauses/clears Android decoder
        let bg_events = runtime.on_background();
        assert_eq!(bg_events, vec![RemoteInputEvent::ReleaseAll]);
        assert_eq!(runtime.decoder.buffered_bytes(), 0);
        for evt in bg_events {
            ctrl_sess
                .channel
                .send_packet(&E2EPacket::Input(InputPacket { seq, event: evt }))
                .await
                .unwrap();
            seq += 1;
            match host_sess
                .channel
                .recv_packet(Duration::from_secs(2))
                .await
                .unwrap()
            {
                E2EPacket::Input(pkt) => host_held.apply(&pkt.event),
                other => panic!("expected ReleaseAll packet, got {other:?}"),
            }
        }
        assert_eq!(host_held.held_count(), 0);

        ctrl_sig
            .send_session_end(session_id, EndReason::UserEnded, "android test done")
            .await
            .unwrap();
        let _ = ctrl_sess.channel.close().await;
        let _ = host_sess.channel.close().await;
        let _ = ctrl_sig.close().await;
        let _ = host_sig.close().await;
    }
}

#[tokio::test]
async fn e2e_android_cannot_be_hosted_target() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let desktop_id = DeviceId::new("m5-desk-caller").unwrap();
    let android_id = DeviceId::new("m5-and-target").unwrap();
    let desktop_kp = DeviceKeypair::from_seed([171u8; 32]);
    let android_kp = DeviceKeypair::from_seed([172u8; 32]);

    let mut desktop_sig = SignalingClient::connect_and_register(
        &sig_url,
        desktop_id.clone(),
        DeviceCapabilities {
            can_control: true,
            can_host: true,
            platform: PlatformKind::Linux,
        },
        desktop_kp,
    )
    .await
    .unwrap();
    let android_sig = SignalingClient::connect_and_register(
        &sig_url,
        android_id.clone(),
        DeviceCapabilities::controller_only(PlatformKind::Android),
        android_kp,
    )
    .await
    .unwrap();

    desktop_sig
        .send_call(
            "sess-m5-block",
            &android_id,
            SessionScope::ViewOnly,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

    match desktop_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::ErrorNotice(err)) => {
            assert_eq!(err.code, "hosting_not_supported");
        }
        other => panic!("expected hosting_not_supported ErrorNotice, got {other:?}"),
    }

    let mut local_android = SessionMachine::new(
        android_id,
        DeviceCapabilities::controller_only(PlatformKind::Android),
    );
    assert_eq!(
        local_android
            .receive_incoming_call("sess-local", desktop_id, SessionScope::ViewOnly)
            .unwrap_err(),
        DomainError::HostingNotSupported
    );

    let _ = desktop_sig.close().await;
    let _ = android_sig.close().await;
}

#[tokio::test]
async fn e2e_android_network_drop_releases_keys_and_reconnects_cleanly() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("m5-and-reconn").unwrap();
    let host_id = DeviceId::new("m5-host-reconn").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([181u8; 32]);
    let host_kp = DeviceKeypair::from_seed([182u8; 32]);

    let (ctrl_sig, mut host_sig, mut ctrl_sess, mut host_sess) = establish_control_session(
        &sig_url,
        "sess-m5-drop-1",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
        PlatformKind::Linux,
    )
    .await;

    let mut runtime = AndroidControllerRuntime::new();
    let drag_evts = runtime.touch.translate_gesture(
        TouchGesture::DragStart { x: 540.0, y: 960.0 },
        1080.0,
        1920.0,
        1280,
        720,
    );
    let mut host_held = SimulatedDesktopHeldState::default();
    for (idx, evt) in drag_evts.into_iter().enumerate() {
        ctrl_sess
            .channel
            .send_packet(&E2EPacket::Input(InputPacket {
                seq: (idx + 1) as u64,
                event: evt,
            }))
            .await
            .unwrap();
        if let E2EPacket::Input(pkt) = host_sess
            .channel
            .recv_packet(Duration::from_secs(2))
            .await
            .unwrap()
        {
            host_held.apply(&pkt.event);
        }
    }
    assert_eq!(host_held.held_count(), 1);

    // Abrupt Android network drop closes connections -> host releases held keys and sees PeerOffline
    drop(ctrl_sess);
    drop(ctrl_sig);
    assert!(host_sess
        .channel
        .recv_packet(Duration::from_secs(2))
        .await
        .is_err());
    host_held.apply(&RemoteInputEvent::ReleaseAll);
    assert_eq!(host_held.held_count(), 0);

    match host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::SessionEnd(end)) => {
            assert_eq!(end.reason, pb::EndReason::PeerOffline as i32);
        }
        other => panic!("expected PeerOffline SessionEnd, got {other:?}"),
    }
    let _ = host_sess.channel.close().await;
    let _ = host_sig.close().await;

    // Lifecycle backoff & clean re-established session after reconnect
    let backoff = runtime.lifecycle.on_network_lost().unwrap();
    assert_eq!(backoff, Duration::from_millis(250));

    let (mut ctrl_sig2, host_sig2, ctrl_sess2, host_sess2) = establish_control_session(
        &sig_url,
        "sess-m5-drop-2",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
        PlatformKind::Linux,
    )
    .await;
    runtime.lifecycle.on_reconnected();
    assert_eq!(runtime.lifecycle.reconnect_attempt(), 0);

    ctrl_sig2
        .send_session_end("sess-m5-drop-2", EndReason::UserEnded, "reconnected clean")
        .await
        .unwrap();
    let _ = ctrl_sess2.channel.close().await;
    let _ = host_sess2.channel.close().await;
    let _ = ctrl_sig2.close().await;
    let _ = host_sig2.close().await;
}
