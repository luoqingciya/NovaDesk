use novadesk_domain::{
    CallDecision, ConnectionPath, DeviceCapabilities, DeviceId, EndReason, PlatformKind,
    PointerButton, RemoteInputEvent, SessionScope,
};
use novadesk_protocol::pb;
use novadesk_transport::{
    ConnectPolicy, DeviceKeypair, E2EPacket, InputPacket, PeerEndpoint, PeerIdentityStore,
    SessionConnector, SignalingClient, TransportError,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpListener;

fn env_urls() -> Option<(String, String)> {
    let sig = std::env::var("NOVADESK_SIGNAL_WS_URL").ok()?;
    let rel = std::env::var("NOVADESK_RELAY_WS_URL").ok()?;
    if sig.trim().is_empty() || rel.trim().is_empty() {
        return None;
    }
    Some((sig, rel))
}

fn linux_caps() -> DeviceCapabilities {
    DeviceCapabilities {
        can_control: true,
        can_host: true,
        platform: PlatformKind::Linux,
    }
}

fn android_caps() -> DeviceCapabilities {
    DeviceCapabilities::controller_only(PlatformKind::Android)
}

async fn establish_grants(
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
    pb::RelayGrant,
    pb::RelayGrant,
    Vec<u8>,
    SessionScope,
) {
    let mut ctrl_sig = SignalingClient::connect_and_register(
        sig_url,
        ctrl_id.clone(),
        android_caps(),
        ctrl_kp.clone(),
    )
    .await
    .expect("ctrl register");

    let mut host_sig = SignalingClient::connect_and_register(
        sig_url,
        host_id.clone(),
        linux_caps(),
        host_kp.clone(),
    )
    .await
    .expect("host register");

    ctrl_sig
        .send_call(session_id, host_id, scope, Duration::from_secs(10))
        .await
        .expect("send call");

    let req_env = host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    let caller_pubkey = match req_env.payload {
        Some(pb::envelope::Payload::CallRequest(r)) => r.caller_public_key,
        other => panic!("expected CallRequest, got {other:?}"),
    };

    let decision = match scope {
        SessionScope::Control => CallDecision::AcceptControl,
        SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
    };
    host_sig
        .send_call_response(session_id, decision, Some(scope), "m4 direct/fallback test")
        .await
        .expect("send accept");

    let granted_scope = match ctrl_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::CallResponse(r)) => {
            novadesk_protocol::from_pb_scope(r.granted_scope).unwrap()
        }
        other => panic!("expected CallResponse, got {other:?}"),
    };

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

    (
        ctrl_sig,
        host_sig,
        ctrl_grant,
        host_grant,
        caller_pubkey,
        granted_scope,
    )
}

async fn closed_loopback_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

#[tokio::test]
async fn e2e_lan_direct_connection_succeeds_and_bypasses_relay() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("dir-t1-ctrl").unwrap();
    let host_id = DeviceId::new("dir-t1-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([111u8; 32]);
    let host_kp = DeviceKeypair::from_seed([112u8; 32]);
    let host_pk = host_kp.public_key_bytes();

    let (mut ctrl_sig, mut host_sig, ctrl_grant, host_grant, caller_pk, granted_scope) =
        establish_grants(
            &sig_url,
            "sess-dir-t1",
            &ctrl_id,
            &host_id,
            &ctrl_kp,
            &host_kp,
            SessionScope::Control,
        )
        .await;
    assert_eq!(granted_scope, SessionScope::Control);

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let policy = ConnectPolicy::default();
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    let (ctrl_res, host_res) = tokio::join!(
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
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
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            &policy,
        ),
    );

    let mut ctrl_sess = ctrl_res.expect("controller direct connect");
    let mut host_sess = host_res.expect("host direct connect");
    assert_eq!(ctrl_sess.status.path, ConnectionPath::Direct);
    assert_eq!(host_sess.status.path, ConnectionPath::Direct);
    assert!(ctrl_sess.status.fallback_reason.is_none());
    assert!(host_sess.status.fallback_reason.is_none());
    assert_eq!(
        ctrl_sess.channel.short_auth_code(),
        host_sess.channel.short_auth_code()
    );

    host_sess
        .channel
        .send_packet(&E2EPacket::Video(vec![0xaa, 0xbb, 0xcc]))
        .await
        .unwrap();
    let video = ctrl_sess
        .channel
        .recv_packet(Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(video, E2EPacket::Video(vec![0xaa, 0xbb, 0xcc]));

    ctrl_sess
        .channel
        .send_packet(&E2EPacket::Input(InputPacket {
            seq: 1,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: true,
            },
        }))
        .await
        .unwrap();
    let input = host_sess
        .channel
        .recv_packet(Duration::from_secs(2))
        .await
        .unwrap();
    assert!(matches!(
        input,
        E2EPacket::Input(InputPacket { seq: 1, .. })
    ));

    ctrl_sig
        .send_session_end("sess-dir-t1", EndReason::UserEnded, "direct done")
        .await
        .unwrap();
    let _ = ctrl_sess.channel.close().await;
    let _ = host_sess.channel.close().await;
    let _ = ctrl_sig.close().await;
    let _ = host_sig.close().await;
}

#[tokio::test]
async fn e2e_restricted_network_falls_back_to_relay_preserving_scope() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    // Part A: Immediate closed port triggers relay fallback and preserves ViewOnly scope
    {
        let ctrl_id = DeviceId::new("dir-t2a-ctrl").unwrap();
        let host_id = DeviceId::new("dir-t2a-host").unwrap();
        let ctrl_kp = DeviceKeypair::from_seed([121u8; 32]);
        let host_kp = DeviceKeypair::from_seed([122u8; 32]);
        let host_pk = host_kp.public_key_bytes();

        let (mut ctrl_sig, mut host_sig, ctrl_grant, host_grant, caller_pk, granted_scope) =
            establish_grants(
                &sig_url,
                "sess-dir-t2a",
                &ctrl_id,
                &host_id,
                &ctrl_kp,
                &host_kp,
                SessionScope::ViewOnly,
            )
            .await;
        assert_eq!(granted_scope, SessionScope::ViewOnly);

        let closed_port = closed_loopback_port().await;
        let unreachable_candidate = vec![pb::DirectCandidate {
            ip: "127.0.0.1".to_string(),
            port: u32::from(closed_port),
            transport: "tcp".to_string(),
            kind: pb::CandidateKind::Host as i32,
            priority: 100,
        }];

        let mut ctrl_store = PeerIdentityStore::new();
        let mut host_store = PeerIdentityStore::new();
        let policy = ConnectPolicy {
            direct_enabled: true,
            direct_timeout: Duration::from_millis(400),
            relay_timeout: Duration::from_secs(5),
            handshake_timeout: Duration::from_secs(5),
            ..ConnectPolicy::default()
        };
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

        let (ctrl_res, host_res) = tokio::join!(
            SessionConnector::connect_as_controller(
                &mut ctrl_sig,
                &ctrl_grant,
                &ctrl_kp,
                PeerEndpoint {
                    id: &host_id,
                    ed25519_pub: &host_pk,
                },
                &mut ctrl_store,
                &policy,
            ),
            SessionConnector::connect_as_host(
                &mut host_sig,
                &host_grant,
                bind_addr,
                Some(unreachable_candidate),
                &host_kp,
                PeerEndpoint {
                    id: &ctrl_id,
                    ed25519_pub: &caller_pk,
                },
                &mut host_store,
                &policy,
            ),
        );

        let mut ctrl_sess = ctrl_res.expect("controller relay fallback A");
        let mut host_sess = host_res.expect("host relay fallback A");
        assert_eq!(ctrl_sess.status.path, ConnectionPath::Relay);
        assert_eq!(host_sess.status.path, ConnectionPath::Relay);
        assert!(ctrl_sess.status.fallback_reason.is_some());
        assert!(host_sess.status.fallback_reason.is_some());
        assert_eq!(
            ctrl_sess.channel.short_auth_code(),
            host_sess.channel.short_auth_code()
        );

        host_sess
            .channel
            .send_packet(&E2EPacket::Video(vec![1, 2, 3, 4]))
            .await
            .unwrap();
        assert_eq!(
            ctrl_sess
                .channel
                .recv_packet(Duration::from_secs(2))
                .await
                .unwrap(),
            E2EPacket::Video(vec![1, 2, 3, 4])
        );

        ctrl_sig
            .send_session_end("sess-dir-t2a", EndReason::UserEnded, "fallback A done")
            .await
            .unwrap();
        let _ = ctrl_sess.channel.close().await;
        let _ = host_sess.channel.close().await;
        let _ = ctrl_sig.close().await;
        let _ = host_sig.close().await;
    }

    // Part B: Hanging TCP blackhole deterministically times out direct handshake and falls back
    {
        let ctrl_id = DeviceId::new("dir-t2b-ctrl").unwrap();
        let host_id = DeviceId::new("dir-t2b-host").unwrap();
        let ctrl_kp = DeviceKeypair::from_seed([123u8; 32]);
        let host_kp = DeviceKeypair::from_seed([124u8; 32]);
        let host_pk = host_kp.public_key_bytes();

        let (mut ctrl_sig, mut host_sig, ctrl_grant, host_grant, caller_pk, granted_scope) =
            establish_grants(
                &sig_url,
                "sess-dir-t2b",
                &ctrl_id,
                &host_id,
                &ctrl_kp,
                &host_kp,
                SessionScope::Control,
            )
            .await;
        assert_eq!(granted_scope, SessionScope::Control);

        let blackhole = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let blackhole_port = blackhole.local_addr().unwrap().port();
        let blackhole_task = tokio::spawn(async move {
            if let Ok((_sock, _)) = blackhole.accept().await {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        let timeout_candidate = vec![pb::DirectCandidate {
            ip: "127.0.0.1".to_string(),
            port: u32::from(blackhole_port),
            transport: "tcp".to_string(),
            kind: pb::CandidateKind::Host as i32,
            priority: 100,
        }];

        let mut ctrl_store = PeerIdentityStore::new();
        let mut host_store = PeerIdentityStore::new();
        let policy = ConnectPolicy {
            direct_enabled: true,
            direct_timeout: Duration::from_millis(250),
            relay_timeout: Duration::from_secs(5),
            handshake_timeout: Duration::from_secs(5),
            ..ConnectPolicy::default()
        };
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

        let (ctrl_res, host_res) = tokio::join!(
            SessionConnector::connect_as_controller(
                &mut ctrl_sig,
                &ctrl_grant,
                &ctrl_kp,
                PeerEndpoint {
                    id: &host_id,
                    ed25519_pub: &host_pk,
                },
                &mut ctrl_store,
                &policy,
            ),
            SessionConnector::connect_as_host(
                &mut host_sig,
                &host_grant,
                bind_addr,
                Some(timeout_candidate),
                &host_kp,
                PeerEndpoint {
                    id: &ctrl_id,
                    ed25519_pub: &caller_pk,
                },
                &mut host_store,
                &policy,
            ),
        );

        blackhole_task.abort();
        let mut ctrl_sess = ctrl_res.expect("controller relay fallback B");
        let mut host_sess = host_res.expect("host relay fallback B");
        assert_eq!(ctrl_sess.status.path, ConnectionPath::Relay);
        assert_eq!(host_sess.status.path, ConnectionPath::Relay);
        assert!(ctrl_sess.status.fallback_reason.is_some());
        assert!(host_sess.status.fallback_reason.is_some());

        host_sess
            .channel
            .send_packet(&E2EPacket::Video(vec![5, 6, 7, 8]))
            .await
            .unwrap();
        assert_eq!(
            ctrl_sess
                .channel
                .recv_packet(Duration::from_secs(2))
                .await
                .unwrap(),
            E2EPacket::Video(vec![5, 6, 7, 8])
        );

        ctrl_sig
            .send_session_end("sess-dir-t2b", EndReason::UserEnded, "fallback B done")
            .await
            .unwrap();
        let _ = ctrl_sess.channel.close().await;
        let _ = host_sess.channel.close().await;
        let _ = ctrl_sig.close().await;
        let _ = host_sig.close().await;
    }
}

#[tokio::test]
async fn e2e_direct_identity_mismatch_aborts_without_relay_fallback() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("dir-t3-ctrl").unwrap();
    let host_id = DeviceId::new("dir-t3-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([131u8; 32]);
    let host_kp = DeviceKeypair::from_seed([132u8; 32]);
    let host_pk = host_kp.public_key_bytes();
    let bogus_pk = DeviceKeypair::from_seed([139u8; 32]).public_key_bytes();

    let (mut ctrl_sig, mut host_sig, ctrl_grant, host_grant, caller_pk, _) = establish_grants(
        &sig_url,
        "sess-dir-t3",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
        SessionScope::Control,
    )
    .await;

    let mut ctrl_store = PeerIdentityStore::new();
    ctrl_store.verify_or_pin(&host_id, &bogus_pk).unwrap();
    let mut host_store = PeerIdentityStore::new();
    let policy = ConnectPolicy::default();
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    let (ctrl_res, host_res) = tokio::join!(
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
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
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            &policy,
        ),
    );

    assert!(matches!(
        ctrl_res.err(),
        Some(TransportError::PeerIdentityMismatch { .. })
    ));
    assert!(host_res.is_err());

    let _ = ctrl_sig.close().await;
    let _ = host_sig.close().await;
}

#[tokio::test]
async fn e2e_both_direct_and_relay_fail_leaves_no_active_session() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("dir-t4-ctrl").unwrap();
    let host_id = DeviceId::new("dir-t4-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([141u8; 32]);
    let host_kp = DeviceKeypair::from_seed([142u8; 32]);
    let host_pk = host_kp.public_key_bytes();

    let (mut ctrl_sig, mut host_sig, mut ctrl_grant, mut host_grant, caller_pk, _) =
        establish_grants(
            &sig_url,
            "sess-dir-t4",
            &ctrl_id,
            &host_id,
            &ctrl_kp,
            &host_kp,
            SessionScope::Control,
        )
        .await;

    let dead_direct_port = closed_loopback_port().await;
    let dead_relay_port = closed_loopback_port().await;
    let dead_relay_url = format!("ws://127.0.0.1:{dead_relay_port}/ws/relay/v1");
    ctrl_grant.relay_url = dead_relay_url.clone();
    host_grant.relay_url = dead_relay_url;

    let unreachable = vec![pb::DirectCandidate {
        ip: "127.0.0.1".to_string(),
        port: u32::from(dead_direct_port),
        transport: "tcp".to_string(),
        kind: pb::CandidateKind::Host as i32,
        priority: 100,
    }];

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let policy = ConnectPolicy {
        direct_enabled: true,
        direct_timeout: Duration::from_millis(300),
        relay_timeout: Duration::from_millis(300),
        handshake_timeout: Duration::from_millis(300),
        ..ConnectPolicy::default()
    };
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    let (ctrl_res, host_res) = tokio::join!(
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &host_pk,
            },
            &mut ctrl_store,
            &policy,
        ),
        SessionConnector::connect_as_host(
            &mut host_sig,
            &host_grant,
            bind_addr,
            Some(unreachable),
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            &policy,
        ),
    );

    assert!(matches!(
        ctrl_res.err(),
        Some(TransportError::ConnectionFailed { .. })
    ));
    assert!(matches!(
        host_res.err(),
        Some(TransportError::ConnectionFailed { .. } | TransportError::Closed)
    ));

    let _ = ctrl_sig.close().await;
    let _ = host_sig.close().await;
}

#[tokio::test]
async fn e2e_ipv6_direct_p2p_connection_succeeds() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };
    if TcpListener::bind("[::1]:0").await.is_err() {
        eprintln!("Skipping IPv6 P2P E2E test: [::1] unavailable in environment");
        return;
    }

    let ctrl_id = DeviceId::new("dir-t5v6-ctrl").unwrap();
    let host_id = DeviceId::new("dir-t5v6-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([151u8; 32]);
    let host_kp = DeviceKeypair::from_seed([152u8; 32]);
    let host_pk = host_kp.public_key_bytes();

    let (mut ctrl_sig, mut host_sig, ctrl_grant, host_grant, caller_pk, granted_scope) =
        establish_grants(
            &sig_url,
            "sess-dir-t5v6",
            &ctrl_id,
            &host_id,
            &ctrl_kp,
            &host_kp,
            SessionScope::Control,
        )
        .await;
    assert_eq!(granted_scope, SessionScope::Control);

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let policy = ConnectPolicy::default();
    let bind_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0);

    let (ctrl_res, host_res) = tokio::join!(
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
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
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            &policy,
        ),
    );

    let mut ctrl_sess = ctrl_res.expect("controller IPv6 P2P connect");
    let mut host_sess = host_res.expect("host IPv6 P2P connect");
    assert_eq!(ctrl_sess.status.path, ConnectionPath::Direct);
    assert_eq!(host_sess.status.path, ConnectionPath::Direct);
    assert!(
        ctrl_sess
            .status
            .endpoint
            .as_deref()
            .is_some_and(|ep| ep.contains("[::1]")),
        "expected IPv6 endpoint, got {:?}",
        ctrl_sess.status.endpoint
    );

    host_sess
        .channel
        .send_packet(&E2EPacket::Video(vec![0x11, 0x22, 0x33]))
        .await
        .unwrap();
    assert_eq!(
        ctrl_sess
            .channel
            .recv_packet(Duration::from_secs(2))
            .await
            .unwrap(),
        E2EPacket::Video(vec![0x11, 0x22, 0x33])
    );

    ctrl_sig
        .send_session_end("sess-dir-t5v6", EndReason::UserEnded, "ipv6 direct done")
        .await
        .unwrap();
    let _ = ctrl_sess.channel.close().await;
    let _ = host_sess.channel.close().await;
    let _ = ctrl_sig.close().await;
    let _ = host_sig.close().await;
}

#[tokio::test]
async fn e2e_udp_hole_punching_succeeds_when_tcp_blocked() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("dir-t6udp-ctrl").unwrap();
    let host_id = DeviceId::new("dir-t6udp-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([161u8; 32]);
    let host_kp = DeviceKeypair::from_seed([162u8; 32]);
    let host_pk = host_kp.public_key_bytes();

    let (mut ctrl_sig, mut host_sig, ctrl_grant, host_grant, caller_pk, granted_scope) =
        establish_grants(
            &sig_url,
            "sess-dir-t6udp",
            &ctrl_id,
            &host_id,
            &ctrl_kp,
            &host_kp,
            SessionScope::Control,
        )
        .await;
    assert_eq!(granted_scope, SessionScope::Control);

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let policy = ConnectPolicy {
        direct_enabled: true,
        tcp_direct_enabled: false,
        hole_punch_enabled: true,
        direct_timeout: Duration::from_secs(2),
        ..ConnectPolicy::default()
    };
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

    let (ctrl_res, host_res) = tokio::join!(
        SessionConnector::connect_as_controller(
            &mut ctrl_sig,
            &ctrl_grant,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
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
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            &policy,
        ),
    );

    let mut ctrl_sess = ctrl_res.expect("controller UDP hole punch connect");
    let mut host_sess = host_res.expect("host UDP hole punch connect");
    assert_eq!(ctrl_sess.status.path, ConnectionPath::Direct);
    assert_eq!(host_sess.status.path, ConnectionPath::Direct);
    assert!(
        ctrl_sess
            .status
            .endpoint
            .as_deref()
            .is_some_and(|ep| ep.starts_with("p2p-udp://")),
        "expected p2p-udp:// endpoint, got {:?}",
        ctrl_sess.status.endpoint
    );

    let large_frame: Vec<u8> = (0..32_768).map(|i| (i % 251) as u8).collect();
    host_sess
        .channel
        .send_packet(&E2EPacket::Video(large_frame.clone()))
        .await
        .unwrap();
    assert_eq!(
        ctrl_sess
            .channel
            .recv_packet(Duration::from_secs(3))
            .await
            .unwrap(),
        E2EPacket::Video(large_frame)
    );

    ctrl_sess
        .channel
        .send_packet(&E2EPacket::Input(InputPacket {
            seq: 1,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: true,
            },
        }))
        .await
        .unwrap();
    assert!(matches!(
        host_sess
            .channel
            .recv_packet(Duration::from_secs(2))
            .await
            .unwrap(),
        E2EPacket::Input(InputPacket { seq: 1, .. })
    ));

    ctrl_sig
        .send_session_end("sess-dir-t6udp", EndReason::UserEnded, "udp punch done")
        .await
        .unwrap();
    let _ = ctrl_sess.channel.close().await;
    let _ = host_sess.channel.close().await;
    let _ = ctrl_sig.close().await;
    let _ = host_sig.close().await;
}
