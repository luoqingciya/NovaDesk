use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, EndReason, PlatformKind, SessionScope,
};
use novadesk_protocol::{pb, PROTOCOL_VERSION_V1};
use novadesk_transport::{DeviceKeypair, SignalingClient, TransportError};
use std::time::Duration;

fn ws_url() -> Option<String> {
    std::env::var("NOVADESK_SIGNAL_WS_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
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

#[tokio::test]
async fn e2e_happy_path_call_accept_and_end() {
    let Some(url) = ws_url() else {
        return;
    };

    let ctrl_id = DeviceId::new("e2e-t1-ctrl").unwrap();
    let host_id = DeviceId::new("e2e-t1-host").unwrap();
    let ctrl_kp = DeviceKeypair::from_seed([11u8; 32]);
    let host_kp = DeviceKeypair::from_seed([12u8; 32]);

    let mut ctrl = SignalingClient::connect_and_register(
        &url,
        ctrl_id.clone(),
        android_caps(),
        ctrl_kp.clone(),
    )
    .await
    .expect("ctrl register");
    let mut host =
        SignalingClient::connect_and_register(&url, host_id.clone(), linux_caps(), host_kp)
            .await
            .expect("host register");

    let hb = ctrl.heartbeat().await.expect("heartbeat");
    assert!(hb.lease_ttl_seconds > 0);

    ctrl.send_call(
        "sess-e2e-t1",
        &host_id,
        SessionScope::Control,
        Duration::from_secs(10),
    )
    .await
    .expect("send call");

    let req_env = host
        .recv_envelope(Duration::from_secs(3))
        .await
        .expect("recv call");
    let call_req = match req_env.payload {
        Some(pb::envelope::Payload::CallRequest(r)) => r,
        other => panic!("expected CallRequest, got {other:?}"),
    };
    assert_eq!(call_req.session_id, "sess-e2e-t1");
    assert_eq!(call_req.caller_device_id, ctrl_id.as_str());
    assert_eq!(call_req.caller_public_key, ctrl_kp.public_key_bytes());

    host.send_call_response(
        "sess-e2e-t1",
        CallDecision::AcceptControl,
        Some(SessionScope::Control),
        "accepted",
    )
    .await
    .expect("send accept");

    let resp_env = ctrl
        .recv_envelope(Duration::from_secs(3))
        .await
        .expect("recv resp");
    match resp_env.payload {
        Some(pb::envelope::Payload::CallResponse(r)) => {
            assert_eq!(r.decision, pb::CallDecision::AcceptControl as i32);
            assert_eq!(r.granted_scope, pb::SessionScope::Control as i32);
        }
        other => panic!("expected CallResponse, got {other:?}"),
    }

    ctrl.send_session_end("sess-e2e-t1", EndReason::UserEnded, "done")
        .await
        .expect("send end");

    let end_env = host
        .recv_envelope(Duration::from_secs(3))
        .await
        .expect("recv end");
    match end_env.payload {
        Some(pb::envelope::Payload::SessionEnd(e)) => {
            assert_eq!(e.session_id, "sess-e2e-t1");
            assert_eq!(e.reason, pb::EndReason::UserEnded as i32);
        }
        other => panic!("expected SessionEnd, got {other:?}"),
    }

    let _ = ctrl.close().await;
    let _ = host.close().await;
}

#[tokio::test]
async fn e2e_reject_and_downgrade_to_view_only() {
    let Some(url) = ws_url() else {
        return;
    };

    let ctrl_id = DeviceId::new("e2e-t2-ctrl").unwrap();
    let host_id = DeviceId::new("e2e-t2-host").unwrap();

    let mut ctrl = SignalingClient::connect_and_register(
        &url,
        ctrl_id,
        linux_caps(),
        DeviceKeypair::from_seed([21u8; 32]),
    )
    .await
    .unwrap();
    let mut host = SignalingClient::connect_and_register(
        &url,
        host_id.clone(),
        linux_caps(),
        DeviceKeypair::from_seed([22u8; 32]),
    )
    .await
    .unwrap();

    // 1. Reject
    ctrl.send_call(
        "sess-e2e-t2a",
        &host_id,
        SessionScope::Control,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    let _ = host.recv_envelope(Duration::from_secs(3)).await.unwrap();
    host.send_call_response("sess-e2e-t2a", CallDecision::Reject, None, "busy")
        .await
        .unwrap();
    let rej_env = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();
    assert!(matches!(
        rej_env.payload,
        Some(pb::envelope::Payload::CallResponse(r)) if r.decision == pb::CallDecision::Reject as i32
    ));

    // 2. Downgrade Control -> ViewOnly
    ctrl.send_call(
        "sess-e2e-t2b",
        &host_id,
        SessionScope::Control,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    let _ = host.recv_envelope(Duration::from_secs(3)).await.unwrap();
    host.send_call_response(
        "sess-e2e-t2b",
        CallDecision::AcceptViewOnly,
        Some(SessionScope::ViewOnly),
        "view only",
    )
    .await
    .unwrap();
    let view_env = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();
    assert!(matches!(
        view_env.payload,
        Some(pb::envelope::Payload::CallResponse(r))
            if r.decision == pb::CallDecision::AcceptViewOnly as i32
            && r.granted_scope == pb::SessionScope::ViewOnly as i32
    ));
}

#[tokio::test]
async fn e2e_call_offline_peer_returns_error_notice() {
    let Some(url) = ws_url() else {
        return;
    };

    let ctrl_id = DeviceId::new("e2e-t3-ctrl").unwrap();
    let offline_id = DeviceId::new("e2e-t3-missing").unwrap();

    let mut ctrl = SignalingClient::connect_and_register(
        &url,
        ctrl_id,
        android_caps(),
        DeviceKeypair::from_seed([31u8; 32]),
    )
    .await
    .unwrap();

    ctrl.send_call(
        "sess-e2e-t3",
        &offline_id,
        SessionScope::ViewOnly,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    let err_env = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();
    match err_env.payload {
        Some(pb::envelope::Payload::ErrorNotice(err)) => {
            assert_eq!(err.code, "device_offline");
        }
        other => panic!("expected ErrorNotice(device_offline), got {other:?}"),
    }
}

#[tokio::test]
async fn e2e_call_android_target_refused_as_hosting_not_supported() {
    let Some(url) = ws_url() else {
        return;
    };

    let desk_id = DeviceId::new("e2e-t4-desk").unwrap();
    let android_id = DeviceId::new("e2e-t4-and").unwrap();

    let mut desk = SignalingClient::connect_and_register(
        &url,
        desk_id,
        linux_caps(),
        DeviceKeypair::from_seed([41u8; 32]),
    )
    .await
    .unwrap();
    let _android = SignalingClient::connect_and_register(
        &url,
        android_id.clone(),
        android_caps(),
        DeviceKeypair::from_seed([42u8; 32]),
    )
    .await
    .unwrap();

    desk.send_call(
        "sess-e2e-t4",
        &android_id,
        SessionScope::ViewOnly,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    let err_env = desk.recv_envelope(Duration::from_secs(3)).await.unwrap();
    match err_env.payload {
        Some(pb::envelope::Payload::ErrorNotice(err)) => {
            assert_eq!(err.code, "hosting_not_supported");
        }
        other => panic!("expected ErrorNotice(hosting_not_supported), got {other:?}"),
    }
}

#[tokio::test]
async fn e2e_call_timeout_notifies_both_and_rejects_late_response() {
    let Some(url) = ws_url() else {
        return;
    };

    let ctrl_id = DeviceId::new("e2e-t5-ctrl").unwrap();
    let host_id = DeviceId::new("e2e-t5-host").unwrap();

    let mut ctrl = SignalingClient::connect_and_register(
        &url,
        ctrl_id,
        android_caps(),
        DeviceKeypair::from_seed([51u8; 32]),
    )
    .await
    .unwrap();
    let mut host = SignalingClient::connect_and_register(
        &url,
        host_id.clone(),
        linux_caps(),
        DeviceKeypair::from_seed([52u8; 32]),
    )
    .await
    .unwrap();

    ctrl.send_call(
        "sess-e2e-t5",
        &host_id,
        SessionScope::Control,
        Duration::from_millis(120),
    )
    .await
    .unwrap();
    let _ = host.recv_envelope(Duration::from_secs(3)).await.unwrap();

    let end_ctrl = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();
    let end_host = host.recv_envelope(Duration::from_secs(3)).await.unwrap();
    for env in [&end_ctrl, &end_host] {
        assert!(matches!(
            &env.payload,
            Some(pb::envelope::Payload::SessionEnd(e))
                if e.session_id == "sess-e2e-t5" && e.reason == pb::EndReason::Timeout as i32
        ));
    }

    // Late response after timeout must be rejected
    host.send_call_response(
        "sess-e2e-t5",
        CallDecision::AcceptControl,
        Some(SessionScope::Control),
        "too late",
    )
    .await
    .unwrap();
    let late_err = host.recv_envelope(Duration::from_secs(3)).await.unwrap();
    assert!(matches!(
        late_err.payload,
        Some(pb::envelope::Payload::ErrorNotice(e)) if e.code == "session_expired"
    ));
}

#[tokio::test]
async fn e2e_duplicate_message_id_is_rejected() {
    let Some(url) = ws_url() else {
        return;
    };

    let ctrl_id = DeviceId::new("e2e-t6-ctrl").unwrap();
    let host_id = DeviceId::new("e2e-t6-host").unwrap();

    let mut ctrl = SignalingClient::connect_and_register(
        &url,
        ctrl_id,
        android_caps(),
        DeviceKeypair::from_seed([61u8; 32]),
    )
    .await
    .unwrap();
    let mut host = SignalingClient::connect_and_register(
        &url,
        host_id.clone(),
        linux_caps(),
        DeviceKeypair::from_seed([62u8; 32]),
    )
    .await
    .unwrap();

    ctrl.send_call_with_id(
        "dup-call-msg-1".to_string(),
        "sess-e2e-t6",
        &host_id,
        SessionScope::ViewOnly,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    let _ = host.recv_envelope(Duration::from_secs(3)).await.unwrap();

    // Send same message_id again
    ctrl.send_call_with_id(
        "dup-call-msg-1".to_string(),
        "sess-e2e-t6b",
        &host_id,
        SessionScope::ViewOnly,
        Duration::from_secs(10),
    )
    .await
    .unwrap();

    let dup_err = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();
    match dup_err.payload {
        Some(pb::envelope::Payload::ErrorNotice(err)) => {
            assert_eq!(err.code, "duplicate_message");
        }
        other => panic!("expected duplicate_message ErrorNotice, got {other:?}"),
    }
    // Host must NOT receive the duplicate call
    assert!(matches!(
        host.recv_envelope(Duration::from_millis(150)).await,
        Err(TransportError::Timeout)
    ));
}

#[tokio::test]
async fn e2e_invalid_signature_and_key_mismatch_rejected() {
    let Some(url) = ws_url() else {
        return;
    };

    // 1. Tampered signature rejected
    let bad_kp = DeviceKeypair::from_seed([71u8; 32]);
    let mut raw_client = SignalingClient::connect_raw(&url, bad_kp.clone())
        .await
        .unwrap();
    let hello = pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "e2e-t7-hello".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::Hello(pb::Hello {
            min_protocol_version: 1,
            max_protocol_version: 1,
            client_version: "0.1.0-m1".to_string(),
        })),
    };
    raw_client.send_raw_envelope(&hello).await.unwrap();
    let ack = raw_client
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    let nonce = match ack.payload {
        Some(pb::envelope::Payload::HelloAck(a)) => a.challenge_nonce,
        other => panic!("expected HelloAck, got {other:?}"),
    };
    let bad_reg = pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "e2e-t7-bad-reg".to_string(),
        timestamp_ms: 1_765_800_000_010,
        payload: Some(pb::envelope::Payload::RegisterRequest(
            pb::RegisterRequest {
                device_id: "e2e-t7-victim".to_string(),
                public_key: bad_kp.public_key_bytes(),
                capabilities: Some(pb::DeviceCapabilities {
                    can_control: true,
                    can_host: true,
                    platform: "linux".to_string(),
                }),
                nonce,
                proof_signature: vec![0u8; 64],
            },
        )),
    };
    raw_client.send_raw_envelope(&bad_reg).await.unwrap();
    let resp = raw_client
        .recv_envelope(Duration::from_secs(3))
        .await
        .unwrap();
    assert!(matches!(
        resp.payload,
        Some(pb::envelope::Payload::RegisterResponse(r))
            if !r.accepted && r.error_code == "invalid_signature"
    ));

    // 2. Register legitimate device, then hijack same device_id with different key
    let dev_id = DeviceId::new("e2e-t7-bound").unwrap();
    let _legit = SignalingClient::connect_and_register(
        &url,
        dev_id.clone(),
        linux_caps(),
        DeviceKeypair::from_seed([72u8; 32]),
    )
    .await
    .unwrap();

    let hijack = SignalingClient::connect_and_register(
        &url,
        dev_id,
        linux_caps(),
        DeviceKeypair::from_seed([73u8; 32]),
    )
    .await;
    assert!(matches!(
        hijack,
        Err(TransportError::RegistrationRejected(code)) if code == "device_id_key_mismatch"
    ));
}

#[tokio::test]
async fn e2e_abrupt_disconnect_notifies_peer_offline() {
    let Some(url) = ws_url() else {
        return;
    };

    let ctrl_id = DeviceId::new("e2e-t8-ctrl").unwrap();
    let host_id = DeviceId::new("e2e-t8-host").unwrap();

    let mut ctrl = SignalingClient::connect_and_register(
        &url,
        ctrl_id,
        android_caps(),
        DeviceKeypair::from_seed([81u8; 32]),
    )
    .await
    .unwrap();
    let mut host = SignalingClient::connect_and_register(
        &url,
        host_id.clone(),
        linux_caps(),
        DeviceKeypair::from_seed([82u8; 32]),
    )
    .await
    .unwrap();

    ctrl.send_call(
        "sess-e2e-t8",
        &host_id,
        SessionScope::Control,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    let _ = host.recv_envelope(Duration::from_secs(3)).await.unwrap();
    host.send_call_response(
        "sess-e2e-t8",
        CallDecision::AcceptControl,
        Some(SessionScope::Control),
        "ok",
    )
    .await
    .unwrap();
    let _ = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();

    // Host drops connection abruptly
    drop(host);

    let offline_env = ctrl.recv_envelope(Duration::from_secs(3)).await.unwrap();
    match offline_env.payload {
        Some(pb::envelope::Payload::SessionEnd(end)) => {
            assert_eq!(end.session_id, "sess-e2e-t8");
            assert_eq!(end.reason, pb::EndReason::PeerOffline as i32);
        }
        other => panic!("expected SessionEnd(PeerOffline), got {other:?}"),
    }
}
