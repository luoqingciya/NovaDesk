use super::controller_plane::is_independent_video_frame;
use super::types::Admission;
use super::*;
use crate::config::{encode_hex, Unattended, VideoQuality};
use crate::desktop::Desktop;
use crate::stream;
use novadesk_domain::{DeviceId, EndReason, SessionScope, SessionState};
use novadesk_protocol::pb;
use novadesk_transport::{compute_session_password_proof, derive_password_key};

#[test]
fn normalizes_domain_https_ipv4_and_ipv6_signal_urls() {
    assert_eq!(
        normalize_signal_url("desk.example.com").unwrap(),
        "wss://desk.example.com/ws/v1"
    );
    assert_eq!(
        normalize_signal_url("https://desk.example.com").unwrap(),
        "wss://desk.example.com/ws/v1"
    );
    assert_eq!(
        normalize_signal_url("http://192.168.1.50:18081").unwrap(),
        "ws://192.168.1.50:18081/ws/v1"
    );
    assert_eq!(
        normalize_signal_url("192.168.1.50").unwrap(),
        "ws://192.168.1.50:18081/ws/v1"
    );
    assert_eq!(
        normalize_signal_url("2001:db8::1").unwrap(),
        "ws://[2001:db8::1]:18081/ws/v1"
    );
    assert_eq!(
        normalize_signal_url("wss://desk.example.com:8443/custom/ws").unwrap(),
        "wss://desk.example.com:8443/custom/ws"
    );
    assert!(normalize_signal_url("   ").is_err());
    assert!(normalize_signal_url("wss://bad host/ws/v1").is_err());
}

#[test]
fn rewrites_loopback_relay_host_to_remote_signal_host() {
    assert_eq!(
        rewrite_relay_url_host_if_loopback(
            "ws://127.0.0.1:18082/ws/relay/v1",
            "ws://192.168.1.50:18081/ws/v1"
        ),
        "ws://192.168.1.50:18082/ws/relay/v1"
    );
    assert_eq!(
        rewrite_relay_url_host_if_loopback(
            "ws://127.0.0.1:18082/ws/relay/v1",
            "wss://desk.example.com/ws/v1"
        ),
        "wss://desk.example.com/ws/relay/v1"
    );
    assert_eq!(
        rewrite_relay_url_host_if_loopback(
            "ws://127.0.0.1:18082/ws/relay/v1",
            "wss://desk.example.com:18081/ws/v1"
        ),
        "wss://desk.example.com:18082/ws/relay/v1"
    );
    assert_eq!(
        rewrite_relay_url_host_if_loopback(
            "ws://127.0.0.1:18082/ws/relay/v1",
            "ws://[2001:db8::1]:18081/ws/v1"
        ),
        "ws://[2001:db8::1]:18082/ws/relay/v1"
    );
    assert_eq!(
        rewrite_relay_url_host_if_loopback(
            "wss://relay.example.com/ws/relay/v1",
            "wss://signal.example.com/ws/v1"
        ),
        "wss://relay.example.com/ws/relay/v1"
    );
}

#[test]
fn derives_stun_servers_from_signal_url() {
    assert_eq!(
        derive_stun_servers("ws://127.0.0.1:18081/ws/v1"),
        vec!["127.0.0.1:3478".to_string()]
    );
    let domain_stuns = derive_stun_servers("wss://desk.example.com/ws/v1");
    assert_eq!(domain_stuns[0], "desk.example.com:3478");
    assert!(domain_stuns.iter().any(|s| s == "stun.cloudflare.com:3478"));
    assert_eq!(
        derive_stun_servers("ws://[2001:db8::1]:18081/ws/v1")[0],
        "[2001:db8::1]:3478"
    );
}

#[test]
fn last_video_payload_initializes_empty_and_updates() {
    let state = AppState::new();
    assert!(state.last_video_payload.lock().unwrap().is_none());
    *state.last_video_payload.lock().unwrap() = Some(vec![1, 2, 3, 4]);
    assert_eq!(
        state.last_video_payload.lock().unwrap().as_deref(),
        Some(&[1, 2, 3, 4][..])
    );
    *state.last_video_payload.lock().unwrap() = None;
    assert!(state.last_video_payload.lock().unwrap().is_none());

    // Only independent keyframes may populate last_video_payload for late-mounting viewers.
    let mut nds = vec![0u8; 48];
    nds[..4].copy_from_slice(b"NDS1");
    nds[4] = stream::CODEC_JPEG;
    assert!(is_independent_video_frame(&nds));
    nds[4] = stream::CODEC_H264_KEY;
    assert!(is_independent_video_frame(&nds));
    nds[4] = stream::CODEC_H264_DELTA;
    assert!(!is_independent_video_frame(&nds));
    nds[4] = stream::CODEC_JPEG_TILES;
    assert!(!is_independent_video_frame(&nds));
    assert!(is_independent_video_frame(&[0u8; 24]));

    // Verify share::MAGIC never collides with extended NDS1 video packets.
    #[cfg(desktop)]
    {
        let prof = stream::Profile::new_v2(VideoQuality::Balanced, true, true, true, 0, 1);
        let jpeg_pkt = stream::packet_ext(
            prof,
            stream::CODEC_JPEG,
            false,
            (1920, 1080),
            1000,
            100,
            200,
            &[0xFF, 0xD8, 0xFF, 0xD9],
        );
        assert!(stream::is_video_packet(&jpeg_pkt));
        assert!(!jpeg_pkt.starts_with(share::MAGIC));
        let h264_pkt = stream::packet_ext(
            prof,
            stream::CODEC_H264_KEY,
            false,
            (1920, 1080),
            1000,
            100,
            200,
            &[0, 0, 0, 1, 0x67, 0x42, 0x40, 0x2a],
        );
        assert!(stream::is_video_packet(&h264_pkt));
        assert!(!h264_pkt.starts_with(share::MAGIC));
        let tile_pkt = stream::packet_ext(
            prof,
            stream::CODEC_JPEG_TILES,
            false,
            (1920, 1080),
            1000,
            100,
            200,
            b"NDVT\x00\x05\xd0\x02\x01\x00",
        );
        assert!(stream::is_video_packet(&tile_pkt));
        assert!(!tile_pkt.starts_with(share::MAGIC));
    }
}

#[test]
fn late_lock_notice_must_match_the_session() {
    let app = AppState::new();
    let mut state = app.inner.lock().unwrap();
    state.session = SessionState::Ended {
        peer_id: DeviceId::new("123456789").unwrap(),
        session_id: "current".into(),
        reason: EndReason::PeerOffline,
    };
    assert!(!state.note_remote_lock("stale"));
    assert!(state.last_reject_reason.is_none());
    assert!(state.note_remote_lock("current"));
    assert_eq!(
        state.last_reject_reason.as_deref(),
        Some("desktop_unavailable")
    );
}

#[test]
fn locked_desktop_does_not_consume_otp_or_allow_trusted_peers() {
    let app = AppState::new();
    let mut state = app.inner.lock().unwrap();
    state.config.unattended.enabled = true;
    state.config.one_time_password_enabled = true;
    state.one_time_password = "ABCDEF".to_string();
    let mut req = pb::CallRequest {
        session_id: "lock-test".into(),
        caller_device_id: "123456789".into(),
        caller_public_key: vec![7; 32],
        access_password_proof: compute_session_password_proof(
            &derive_password_key("ABCDEF"),
            "lock-test",
            &state.config.device_id,
        )
        .to_vec(),
        ..Default::default()
    };
    let mut failures = Vec::new();
    assert_eq!(
        state.admit_on_desktop(
            Desktop::Unavailable,
            &req,
            SessionScope::Control,
            &mut failures
        ),
        Err("desktop_unavailable")
    );
    assert_eq!(state.one_time_password, "ABCDEF");
    req.access_password_proof.clear();
    let pin = encode_hex(&req.caller_public_key);
    state
        .config
        .pinned_peers
        .insert(req.caller_device_id.clone(), pin.clone());
    state
        .config
        .unattended
        .trusted
        .insert(req.caller_device_id.clone(), pin);
    assert_eq!(
        state.admit_on_desktop(
            Desktop::Unavailable,
            &req,
            SessionScope::Control,
            &mut failures
        ),
        Err("desktop_unavailable")
    );
    assert_eq!(
        state.admit_on_desktop(Desktop::Unknown, &req, SessionScope::Control, &mut failures),
        Ok(Admission::Prompt)
    );
    assert_eq!(
        state.admit_on_desktop(Desktop::Ready, &req, SessionScope::Control, &mut failures),
        Ok(Admission::Automatic(
            SessionScope::ViewOnly,
            "trusted device"
        ))
    );
    assert!(failures.is_empty());
}

#[test]
fn valid_passwords_auto_accept_directly_while_trusted_peers_respect_unattended_policy() {
    use SessionScope::{Control, ViewOnly};
    let app = AppState::new();
    let mut state = app.inner.lock().unwrap();
    let mut failures = Vec::new();
    let mut req = pb::CallRequest {
        session_id: "test".into(),
        caller_device_id: "123456789".into(),
        caller_public_key: vec![7; 32],
        ..Default::default()
    };
    let key = derive_password_key("example-password");
    state.config.permanent_password_key_hex = Some(encode_hex(&key));
    state.config.require_password = true;
    state.config.one_time_password_enabled = false;
    req.access_password_proof =
        compute_session_password_proof(&key, "test", &state.config.device_id).to_vec();

    assert_eq!(
        state.admit_on_desktop(Desktop::Unknown, &req, Control, &mut failures),
        Ok(Admission::Automatic(Control, "permanent password"))
    );
    assert_eq!(
        state.admit_on_desktop(Desktop::Ready, &req, ViewOnly, &mut failures),
        Ok(Admission::Automatic(ViewOnly, "permanent password"))
    );
    assert_eq!(
        state.admit_on_desktop(Desktop::Unavailable, &req, Control, &mut failures),
        Err("desktop_unavailable")
    );

    req.session_id = "different".into();
    for _ in 0..5 {
        assert_eq!(
            state.admit(&req, Control, &mut failures),
            Err("invalid_password")
        );
    }
    assert_eq!(
        state.admit(&req, Control, &mut failures),
        Err("too_many_password_attempts")
    );
    failures.clear();

    state.config.one_time_password_enabled = true;
    state.one_time_password = "ABCDEF".into();
    req.access_password_proof = compute_session_password_proof(
        &derive_password_key("ABCDEF"),
        "different",
        &state.config.device_id,
    )
    .to_vec();
    assert!(matches!(
        state.admit_on_desktop(Desktop::Unknown, &req, Control, &mut failures),
        Ok(Admission::Automatic(Control, _))
    ));
    assert_eq!(
        state.admit(&req, Control, &mut failures),
        Err("invalid_password")
    );

    req.access_password_proof.clear();
    state.config.require_password = false;
    let pin = encode_hex(&req.caller_public_key);
    state
        .config
        .pinned_peers
        .insert(req.caller_device_id.clone(), pin.clone());
    state
        .config
        .unattended
        .trusted
        .insert(req.caller_device_id.clone(), pin);
    assert_eq!(
        state.admit_on_desktop(Desktop::Ready, &req, Control, &mut failures),
        Ok(Admission::Prompt)
    );
    state.config.unattended.enabled = true;
    assert_eq!(
        state.admit_on_desktop(Desktop::Ready, &req, Control, &mut failures),
        Ok(Admission::Automatic(ViewOnly, "trusted device"))
    );
    state.config.unattended.allow_control = true;
    assert_eq!(
        state.admit_on_desktop(Desktop::Ready, &req, Control, &mut failures),
        Ok(Admission::Automatic(Control, "trusted device"))
    );
}

#[test]
fn trust_requires_existing_pin_and_can_be_revoked() {
    use SessionScope::ViewOnly;
    let dir = std::env::temp_dir().join(format!(
        "nova-trust-{}",
        crate::config::generate_numeric_device_id()
    ));
    let app = AppState::new_with_path(Some(dir.clone()));
    if !app.get_snapshot_sync().unwrap().capabilities.can_host {
        return;
    }
    let mut req = pb::CallRequest {
        caller_device_id: "123456789".into(),
        caller_public_key: vec![8; 32],
        ..Default::default()
    };
    let mut policy = Unattended {
        enabled: true,
        ..Default::default()
    };
    policy.trusted.insert(
        req.caller_device_id.clone(),
        encode_hex(&req.caller_public_key),
    );
    let save = || app.update_host_auth_config_sync(false, false, None, false, Some(policy.clone()));
    assert!(save().is_err());
    app.inner
        .lock()
        .unwrap()
        .config
        .pinned_peers
        .extend(policy.trusted.clone());
    save().unwrap();
    let restored = AppState::new_with_path(Some(dir.clone()));
    let mut state = restored.inner.lock().unwrap();
    let mut failures = Vec::new();
    assert_eq!(
        state.admit(&req, ViewOnly, &mut failures),
        Ok(Admission::Automatic(ViewOnly, "trusted device"))
    );
    req.access_password_proof = vec![1; 32];
    assert_eq!(
        state.admit(&req, ViewOnly, &mut failures),
        Err("invalid_password")
    );
    req.access_password_proof.clear();
    state.config.require_password = true;
    assert_eq!(
        state.admit(&req, ViewOnly, &mut failures),
        Err("password_required")
    );
    state.config.require_password = false;
    req.caller_public_key[0] = 0;
    assert_eq!(
        state.admit(&req, ViewOnly, &mut failures),
        Ok(Admission::Prompt)
    );
    req.caller_public_key[0] = 8;
    state.config.unattended.trusted.clear();
    assert_eq!(
        state.admit(&req, ViewOnly, &mut failures),
        Ok(Admission::Prompt)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn host_password_config_and_otp_refresh_work_on_desktop() {
    let dir = std::env::temp_dir().join(format!(
        "novadesk-eng-{}",
        crate::config::generate_numeric_device_id()
    ));
    let state = AppState::new_with_path(Some(dir.clone()));
    let initial = state.get_snapshot_sync().unwrap();
    if initial.capabilities.can_host {
        assert!(initial.host_auth.one_time_password_enabled);
        assert_eq!(initial.host_auth.one_time_password.len(), 6);
        assert!(!initial.host_auth.has_permanent_password);
        assert!(!initial.host_auth.require_password);

        let refreshed = state.refresh_one_time_password_sync().unwrap();
        assert_eq!(refreshed.host_auth.one_time_password.len(), 6);

        assert!(state
            .update_host_auth_config_sync(true, false, Some("12345"), false, None)
            .is_err());

        let updated = state
            .update_host_auth_config_sync(true, true, Some("AlphaDesk#99"), false, None)
            .unwrap();
        assert!(updated.host_auth.has_permanent_password);
        assert!(updated.host_auth.require_password);

        let cleared = state
            .update_host_auth_config_sync(false, false, None, true, None)
            .unwrap();
        assert!(!cleared.host_auth.one_time_password_enabled);
        assert!(cleared.host_auth.one_time_password.is_empty());
        assert!(!cleared.host_auth.has_permanent_password);
        assert!(!cleared.host_auth.require_password);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trust_peer_toggles_pinned_device_and_rejects_unknown_peer() {
    let app = AppState::new();
    assert!(app.trust_peer_sync("123456789", true).is_err());
    let key = encode_hex(&[0xab; 32]);
    {
        let mut guard = app.inner.lock().unwrap();
        guard
            .config
            .pinned_peers
            .insert("123456789".into(), key.clone());
    }
    let snap = app.trust_peer_sync("123456789", true).unwrap();
    assert_eq!(
        snap.host_auth.unattended.trusted.get("123456789"),
        Some(&key)
    );
    let snap = app.trust_peer_sync("123456789", false).unwrap();
    assert!(snap.host_auth.unattended.trusted.is_empty());
}
