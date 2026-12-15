use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, EndReason, PlatformKind, SessionRole, SessionScope,
};
use novadesk_protocol::pb;
use novadesk_transport::{
    DeviceKeypair, EncryptedRelayChannel, PeerEndpoint, PeerIdentityStore, RelayClient,
    SignalingClient,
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

#[tokio::test]
async fn e2e_clients_reregister_and_complete_session_with_stable_identity() {
    let Some((sig_url, _rel_url)) = env_urls() else {
        return;
    };

    let ctrl_id = DeviceId::new("rst-ctrl-01").unwrap();
    let host_id = DeviceId::new("rst-host-01").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([191u8; 32]);
    let host_kp = DeviceKeypair::from_seed([192u8; 32]);
    let host_pk = host_kp.public_key_bytes();

    let mut ctrl_sig = SignalingClient::connect_and_register(
        &sig_url,
        ctrl_id.clone(),
        DeviceCapabilities::controller_only(PlatformKind::Android),
        ctrl_kp.clone(),
    )
    .await
    .expect("ctrl register");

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

    let session_id = "sess-restart-01";
    ctrl_sig
        .send_call(
            session_id,
            &host_id,
            SessionScope::ViewOnly,
            Duration::from_secs(10),
        )
        .await
        .expect("send call");

    let caller_pk = match host_sig
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap()
        .payload
    {
        Some(pb::envelope::Payload::CallRequest(r)) => r.caller_public_key,
        other => panic!("expected CallRequest, got {other:?}"),
    };

    host_sig
        .send_call_response(
            session_id,
            CallDecision::AcceptViewOnly,
            Some(SessionScope::ViewOnly),
            "restart verify",
        )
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
    let ctrl_ws = ctrl_ws.expect("ctrl relay pair");
    let host_ws = host_ws.expect("host relay pair");

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let (ctrl_chan, host_chan) = tokio::join!(
        EncryptedRelayChannel::establish(
            ctrl_ws,
            session_id,
            SessionRole::Controller,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &host_pk,
            },
            &mut ctrl_store,
            Duration::from_secs(3),
        ),
        EncryptedRelayChannel::establish(
            host_ws,
            session_id,
            SessionRole::Host,
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pk,
            },
            &mut host_store,
            Duration::from_secs(3),
        ),
    );
    let mut ctrl_chan = ctrl_chan.expect("ctrl E2E");
    let mut host_chan = host_chan.expect("host E2E");
    assert_eq!(ctrl_chan.short_auth_code(), host_chan.short_auth_code());

    host_chan.send_encrypted(b"ping-restart").await.unwrap();
    let msg = ctrl_chan
        .recv_decrypted(Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(msg, b"ping-restart");

    ctrl_sig
        .send_session_end(session_id, EndReason::UserEnded, "restart verify complete")
        .await
        .unwrap();
    let _ = ctrl_chan.close().await;
    let _ = host_chan.close().await;
    let _ = ctrl_sig.close().await;
    let _ = host_sig.close().await;
}
