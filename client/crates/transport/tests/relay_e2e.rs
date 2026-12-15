use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, EndReason, PlatformKind, SessionRole, SessionScope,
};
use novadesk_media::codec::{FrameSource, TestPatternFrameSource, VideoFramePacket};
use novadesk_protocol::pb;
use novadesk_transport::{
    DeviceKeypair, EncryptedRelayChannel, PeerEndpoint, PeerIdentityStore, RelayClient,
    SignalingClient, TransportError,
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
) -> (
    SignalingClient,
    SignalingClient,
    pb::RelayGrant,
    pb::RelayGrant,
    Vec<u8>,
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
        .send_call(
            session_id,
            host_id,
            SessionScope::ViewOnly,
            Duration::from_secs(10),
        )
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

    host_sig
        .send_call_response(
            session_id,
            CallDecision::AcceptViewOnly,
            Some(SessionScope::ViewOnly),
            "read-only relay",
        )
        .await
        .expect("send accept");

    let _resp = ctrl_sig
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

    (ctrl_sig, host_sig, ctrl_grant, host_grant, caller_pubkey)
}

#[tokio::test]
async fn e2e_forced_relay_readonly_e2e_encrypted_frames_and_revoke() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("rly-t1-ctrl").unwrap();
    let host_id = DeviceId::new("rly-t1-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([101u8; 32]);
    let host_kp = DeviceKeypair::from_seed([102u8; 32]);

    let (mut ctrl_sig, _host_sig, ctrl_grant, host_grant, caller_pk) = establish_grants(
        &sig_url,
        "sess-rly-t1",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
    )
    .await;

    let (ctrl_ws_res, host_ws_res) = tokio::join!(
        RelayClient::connect_and_pair(
            &ctrl_grant.relay_url,
            "sess-rly-t1",
            ctrl_id.as_str(),
            &ctrl_grant.role,
            &ctrl_grant.voucher,
            Duration::from_secs(5),
        ),
        RelayClient::connect_and_pair(
            &host_grant.relay_url,
            "sess-rly-t1",
            host_id.as_str(),
            &host_grant.role,
            &host_grant.voucher,
            Duration::from_secs(5),
        ),
    );
    let ctrl_ws = ctrl_ws_res.expect("ctrl relay pair");
    let host_ws = host_ws_res.expect("host relay pair");

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let host_pk = host_kp.public_key_bytes();

    let (ctrl_chan_res, host_chan_res) = tokio::join!(
        EncryptedRelayChannel::establish(
            ctrl_ws,
            "sess-rly-t1",
            SessionRole::Controller,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &host_pk,
            },
            &mut ctrl_store,
            Duration::from_secs(5),
        ),
        EncryptedRelayChannel::establish(
            host_ws,
            "sess-rly-t1",
            SessionRole::Host,
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            Duration::from_secs(5),
        ),
    );
    let mut ctrl_chan = ctrl_chan_res.expect("ctrl E2E channel");
    let mut host_chan = host_chan_res.expect("host E2E channel");
    assert_eq!(ctrl_chan.short_auth_code(), host_chan.short_auth_code());

    // Stream 5 encrypted compressed 720p frames over relay
    let mut source = TestPatternFrameSource::new(1280, 720);
    for _ in 0..5 {
        let frame = source.capture_frame().unwrap();
        let pkt = VideoFramePacket::encode(&frame).unwrap();
        host_chan.send_encrypted(&pkt).await.unwrap();

        let decrypted = ctrl_chan
            .recv_decrypted(Duration::from_secs(5))
            .await
            .unwrap();
        let decoded = VideoFramePacket::decode(&decrypted).unwrap();
        assert_eq!(decoded, frame);
    }

    // Revoke sharing -> stop capture, close relay channel, notify signaling
    source.stop();
    let _ = host_chan.close().await;
    let _ = ctrl_sig
        .send_session_end("sess-rly-t1", EndReason::Revoked, "host revoked sharing")
        .await;

    let after_close = ctrl_chan.recv_decrypted(Duration::from_secs(3)).await;
    assert!(matches!(after_close, Err(TransportError::Closed)));
}

#[tokio::test]
async fn e2e_peer_identity_mismatch_blocks_session_before_frames() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("rly-t2-ctrl").unwrap();
    let host_id = DeviceId::new("rly-t2-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([111u8; 32]);
    let host_kp = DeviceKeypair::from_seed([112u8; 32]);
    let wrong_host_kp = DeviceKeypair::from_seed([113u8; 32]);

    let (_ctrl_sig, _host_sig, ctrl_grant, host_grant, caller_pk) = establish_grants(
        &sig_url,
        "sess-rly-t2",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
    )
    .await;

    let (ctrl_ws_res, host_ws_res) = tokio::join!(
        RelayClient::connect_and_pair(
            &ctrl_grant.relay_url,
            "sess-rly-t2",
            ctrl_id.as_str(),
            &ctrl_grant.role,
            &ctrl_grant.voucher,
            Duration::from_secs(5),
        ),
        RelayClient::connect_and_pair(
            &host_grant.relay_url,
            "sess-rly-t2",
            host_id.as_str(),
            &host_grant.role,
            &host_grant.voucher,
            Duration::from_secs(5),
        ),
    );
    let ctrl_ws = ctrl_ws_res.unwrap();
    let host_ws = host_ws_res.unwrap();

    // Controller previously pinned a different public key for host_id
    let mut ctrl_store = PeerIdentityStore::new();
    ctrl_store
        .verify_or_pin(&host_id, &wrong_host_kp.public_key_bytes())
        .unwrap();
    let mut host_store = PeerIdentityStore::new();

    let host_pk_bytes = host_kp.public_key_bytes();
    let ctrl_res = EncryptedRelayChannel::establish(
        ctrl_ws,
        "sess-rly-t2",
        SessionRole::Controller,
        &ctrl_kp,
        PeerEndpoint {
            id: &host_id,
            ed25519_pub: &host_pk_bytes,
        },
        &mut ctrl_store,
        Duration::from_secs(3),
    )
    .await;
    assert!(matches!(
        ctrl_res,
        Err(TransportError::PeerIdentityMismatch { .. })
    ));

    // Because controller refused handshake and dropped socket, host handshake fails cleanly
    let host_res = EncryptedRelayChannel::establish(
        host_ws,
        "sess-rly-t2",
        SessionRole::Host,
        &host_kp,
        PeerEndpoint {
            id: &ctrl_id,
            ed25519_pub: &caller_pk,
        },
        &mut host_store,
        Duration::from_secs(3),
    )
    .await;
    assert!(host_res.is_err());
}

#[tokio::test]
async fn e2e_voucher_replay_and_tampered_voucher_rejected() {
    let Some((sig_url, rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("rly-t3-ctrl").unwrap();
    let host_id = DeviceId::new("rly-t3-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([121u8; 32]);
    let host_kp = DeviceKeypair::from_seed([122u8; 32]);

    let (_ctrl_sig, _host_sig, ctrl_grant, host_grant, _caller_pk) = establish_grants(
        &sig_url,
        "sess-rly-t3",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
    )
    .await;

    // 1. Tampered voucher rejected
    let tampered = RelayClient::connect_and_pair(
        &rel_url,
        "sess-rly-t3",
        ctrl_id.as_str(),
        "controller",
        &format!("{}x", ctrl_grant.voucher),
        Duration::from_secs(3),
    )
    .await;
    assert!(matches!(
        tampered,
        Err(TransportError::RelayAuthRejected { code, .. }) if code == "invalid_voucher"
    ));

    // 2. Legitimate pairing consumes vouchers
    let (ctrl_ws_res, host_ws_res) = tokio::join!(
        RelayClient::connect_and_pair(
            &ctrl_grant.relay_url,
            "sess-rly-t3",
            ctrl_id.as_str(),
            &ctrl_grant.role,
            &ctrl_grant.voucher,
            Duration::from_secs(5),
        ),
        RelayClient::connect_and_pair(
            &host_grant.relay_url,
            "sess-rly-t3",
            host_id.as_str(),
            &host_grant.role,
            &host_grant.voucher,
            Duration::from_secs(5),
        ),
    );
    drop(ctrl_ws_res.unwrap());
    drop(host_ws_res.unwrap());

    // 3. Replaying consumed controller voucher must fail with voucher_replayed
    let replay = RelayClient::connect_and_pair(
        &ctrl_grant.relay_url,
        "sess-rly-t3",
        ctrl_id.as_str(),
        &ctrl_grant.role,
        &ctrl_grant.voucher,
        Duration::from_secs(3),
    )
    .await;
    assert!(matches!(
        replay,
        Err(TransportError::RelayAuthRejected { code, .. }) if code == "voucher_replayed"
    ));
}

#[tokio::test]
async fn e2e_relay_pair_timeout_when_peer_absent() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("rly-t4-ctrl").unwrap();
    let host_id = DeviceId::new("rly-t4-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([131u8; 32]);
    let host_kp = DeviceKeypair::from_seed([132u8; 32]);

    let (_ctrl_sig, _host_sig, ctrl_grant, _host_grant, _caller_pk) = establish_grants(
        &sig_url,
        "sess-rly-t4",
        &ctrl_id,
        &host_id,
        &ctrl_kp,
        &host_kp,
    )
    .await;

    // Only controller connects to relay; server PairWaitTimeout (set to 1s in relay-e2e.sh) fires
    let res = RelayClient::connect_and_pair(
        &ctrl_grant.relay_url,
        "sess-rly-t4",
        ctrl_id.as_str(),
        &ctrl_grant.role,
        &ctrl_grant.voucher,
        Duration::from_secs(5),
    )
    .await;
    assert!(matches!(
        res,
        Err(TransportError::RelayAuthRejected { code, .. }) if code == "pair_timeout"
    ));
}
