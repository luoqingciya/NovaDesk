use ed25519_dalek::{Signer, SigningKey};
use novadesk_domain::{CallDecision, DeviceCapabilities, EndReason, PlatformKind, SessionScope};
use prost::Message;
use thiserror::Error;

pub const PROTOCOL_VERSION_V1: u32 = 1;
pub const REGISTER_TRANSCRIPT_PREFIX: &str = "novadesk-register-v1:";

pub fn register_transcript(device_id: &str, nonce: &str) -> Vec<u8> {
    format!("{REGISTER_TRANSCRIPT_PREFIX}{device_id}:{nonce}").into_bytes()
}

pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/novadesk.v1.rs"));
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("protobuf decode error: {0}")]
    Decode(String),
    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u32),
    #[error("missing envelope payload")]
    MissingPayload,
    #[error("invalid field `{field}`: {reason}")]
    InvalidField {
        field: &'static str,
        reason: &'static str,
    },
}

pub fn encode_envelope(env: &pb::Envelope) -> Vec<u8> {
    env.encode_to_vec()
}

pub fn decode_and_validate_envelope(bytes: &[u8]) -> Result<pb::Envelope, ProtocolError> {
    let env = pb::Envelope::decode(bytes).map_err(|e| ProtocolError::Decode(e.to_string()))?;
    validate_envelope(&env)?;
    Ok(env)
}

fn validate_probe(session_id: &str, probe_id: &str, key: &[u8]) -> Result<(), ProtocolError> {
    if session_id.is_empty()
        || session_id.len() > 64
        || probe_id.is_empty()
        || probe_id.len() > 64
        || !matches!(key.len(), 0 | 32)
    {
        return Err(ProtocolError::InvalidField {
            field: "desktop_probe",
            reason: "invalid session, probe or key",
        });
    }
    Ok(())
}

pub fn validate_envelope(env: &pb::Envelope) -> Result<(), ProtocolError> {
    if env.protocol_version != PROTOCOL_VERSION_V1 {
        return Err(ProtocolError::UnsupportedVersion(env.protocol_version));
    }
    if env.message_id.trim().is_empty() {
        return Err(ProtocolError::InvalidField {
            field: "message_id",
            reason: "must not be empty",
        });
    }
    let payload = env.payload.as_ref().ok_or(ProtocolError::MissingPayload)?;
    match payload {
        pb::envelope::Payload::Hello(h) => {
            if h.min_protocol_version == 0 || h.max_protocol_version < h.min_protocol_version {
                return Err(ProtocolError::InvalidField {
                    field: "hello.protocol_version_range",
                    reason: "invalid min/max version range",
                });
            }
        }
        pb::envelope::Payload::HelloAck(ack) => {
            if ack.accepted && ack.selected_protocol_version != PROTOCOL_VERSION_V1 {
                return Err(ProtocolError::UnsupportedVersion(
                    ack.selected_protocol_version,
                ));
            }
        }
        pb::envelope::Payload::RegisterRequest(req) => {
            if req.device_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "register_request.device_id",
                    reason: "must not be empty",
                });
            }
            if req.public_key.len() != 32 {
                return Err(ProtocolError::InvalidField {
                    field: "register_request.public_key",
                    reason: "must be a 32-byte Ed25519 public key",
                });
            }
            if !req.proof_signature.is_empty() && req.proof_signature.len() != 64 {
                return Err(ProtocolError::InvalidField {
                    field: "register_request.proof_signature",
                    reason: "must be a 64-byte Ed25519 signature",
                });
            }
            if req.capabilities.is_none() {
                return Err(ProtocolError::InvalidField {
                    field: "register_request.capabilities",
                    reason: "must be present",
                });
            }
        }
        pb::envelope::Payload::RegisterResponse(_) => {}
        pb::envelope::Payload::HeartbeatRequest(hb) => {
            if hb.device_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "heartbeat_request.device_id",
                    reason: "must not be empty",
                });
            }
        }
        pb::envelope::Payload::HeartbeatResponse(_) => {}
        pb::envelope::Payload::DesktopQuery(query) => {
            validate_probe(&query.session_id, &query.probe_id, &query.peer_public_key)?;
        }
        pb::envelope::Payload::DesktopReply(reply) => {
            validate_probe(&reply.session_id, &reply.probe_id, &reply.peer_public_key)?;
            if !matches!(
                reply.state.as_str(),
                "offline" | "waiting" | "locked" | "busy" | "ready" | "manual" | "expired"
            ) {
                return Err(ProtocolError::InvalidField {
                    field: "desktop_reply.state",
                    reason: "unknown status",
                });
            }
        }
        pb::envelope::Payload::CallRequest(call) => {
            if call.session_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "call_request.session_id",
                    reason: "must not be empty",
                });
            }
            if call.caller_device_id.trim().is_empty() || call.callee_device_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "call_request.device_id",
                    reason: "caller and callee must not be empty",
                });
            }
            if call.requested_scope == pb::SessionScope::Unspecified as i32 {
                return Err(ProtocolError::InvalidField {
                    field: "call_request.requested_scope",
                    reason: "must be specified",
                });
            }
        }
        pb::envelope::Payload::CallResponse(resp) => {
            if resp.session_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "call_response.session_id",
                    reason: "must not be empty",
                });
            }
            let decision = pb::CallDecision::try_from(resp.decision).unwrap_or_default();
            let granted = pb::SessionScope::try_from(resp.granted_scope).unwrap_or_default();
            match decision {
                pb::CallDecision::Unspecified => {
                    return Err(ProtocolError::InvalidField {
                        field: "call_response.decision",
                        reason: "must be specified",
                    });
                }
                pb::CallDecision::Reject => {
                    if granted != pb::SessionScope::Unspecified {
                        return Err(ProtocolError::InvalidField {
                            field: "call_response.granted_scope",
                            reason: "rejected call must not grant a scope",
                        });
                    }
                }
                pb::CallDecision::AcceptViewOnly => {
                    if granted == pb::SessionScope::Control {
                        return Err(ProtocolError::InvalidField {
                            field: "call_response.granted_scope",
                            reason: "cannot grant control when accepting view_only",
                        });
                    }
                    if granted == pb::SessionScope::Unspecified {
                        return Err(ProtocolError::InvalidField {
                            field: "call_response.granted_scope",
                            reason: "accepted call must specify granted_scope",
                        });
                    }
                }
                pb::CallDecision::AcceptControl => {
                    if granted == pb::SessionScope::Unspecified {
                        return Err(ProtocolError::InvalidField {
                            field: "call_response.granted_scope",
                            reason: "accepted call must specify granted_scope",
                        });
                    }
                }
            }
        }
        pb::envelope::Payload::SessionEnd(end) => {
            if end.session_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "session_end.session_id",
                    reason: "must not be empty",
                });
            }
            if end.reason == pb::EndReason::Unspecified as i32 {
                return Err(ProtocolError::InvalidField {
                    field: "session_end.reason",
                    reason: "must be specified",
                });
            }
        }
        pb::envelope::Payload::ErrorNotice(err) => {
            if err.code.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "error_notice.code",
                    reason: "must not be empty",
                });
            }
        }
        pb::envelope::Payload::RelayGrant(grant) => {
            if grant.session_id.trim().is_empty()
                || grant.relay_url.trim().is_empty()
                || grant.voucher.trim().is_empty()
            {
                return Err(ProtocolError::InvalidField {
                    field: "relay_grant",
                    reason: "session_id, relay_url, and voucher must not be empty",
                });
            }
            if !matches!(grant.role.as_str(), "controller" | "host") {
                return Err(ProtocolError::InvalidField {
                    field: "relay_grant.role",
                    reason: "must be controller or host",
                });
            }
        }
        pb::envelope::Payload::RelayAuthRequest(req) => {
            if req.session_id.trim().is_empty()
                || req.device_id.trim().is_empty()
                || req.voucher.trim().is_empty()
            {
                return Err(ProtocolError::InvalidField {
                    field: "relay_auth_request",
                    reason: "session_id, device_id, and voucher must not be empty",
                });
            }
            if !matches!(req.role.as_str(), "controller" | "host") {
                return Err(ProtocolError::InvalidField {
                    field: "relay_auth_request.role",
                    reason: "must be controller or host",
                });
            }
        }
        pb::envelope::Payload::RelayAuthResponse(_) => {}
        pb::envelope::Payload::CandidateOffer(offer) => {
            if offer.session_id.trim().is_empty() || offer.sender_device_id.trim().is_empty() {
                return Err(ProtocolError::InvalidField {
                    field: "candidate_offer",
                    reason: "session_id and sender_device_id must not be empty",
                });
            }
            if offer.candidates.len() > 16 {
                return Err(ProtocolError::InvalidField {
                    field: "candidate_offer.candidates",
                    reason: "too many candidates (max 16)",
                });
            }
            for c in &offer.candidates {
                if c.ip.parse::<std::net::IpAddr>().is_err() {
                    return Err(ProtocolError::InvalidField {
                        field: "candidate_offer.candidates.ip",
                        reason: "must be a valid IP address",
                    });
                }
                if !(1..=65535).contains(&c.port) {
                    return Err(ProtocolError::InvalidField {
                        field: "candidate_offer.candidates.port",
                        reason: "must be in 1..=65535",
                    });
                }
                if !matches!(c.transport.as_str(), "tcp" | "udp") {
                    return Err(ProtocolError::InvalidField {
                        field: "candidate_offer.candidates.transport",
                        reason: "must be tcp or udp",
                    });
                }
                if !matches!(
                    pb::CandidateKind::try_from(c.kind),
                    Ok(pb::CandidateKind::Host | pb::CandidateKind::Reflexive)
                ) {
                    return Err(ProtocolError::InvalidField {
                        field: "candidate_offer.candidates.kind",
                        reason: "must be host or reflexive",
                    });
                }
            }
        }
    }
    Ok(())
}

pub fn to_pb_scope(scope: SessionScope) -> i32 {
    match scope {
        SessionScope::ViewOnly => pb::SessionScope::ViewOnly as i32,
        SessionScope::Control => pb::SessionScope::Control as i32,
    }
}

pub fn from_pb_scope(value: i32) -> Result<SessionScope, ProtocolError> {
    match pb::SessionScope::try_from(value) {
        Ok(pb::SessionScope::ViewOnly) => Ok(SessionScope::ViewOnly),
        Ok(pb::SessionScope::Control) => Ok(SessionScope::Control),
        _ => Err(ProtocolError::InvalidField {
            field: "session_scope",
            reason: "unspecified or unknown scope",
        }),
    }
}

pub fn to_pb_decision(decision: CallDecision) -> i32 {
    match decision {
        CallDecision::AcceptViewOnly => pb::CallDecision::AcceptViewOnly as i32,
        CallDecision::AcceptControl => pb::CallDecision::AcceptControl as i32,
        CallDecision::Reject => pb::CallDecision::Reject as i32,
    }
}

pub fn to_pb_end_reason(reason: EndReason) -> i32 {
    match reason {
        EndReason::UserEnded => pb::EndReason::UserEnded as i32,
        EndReason::Revoked => pb::EndReason::Revoked as i32,
        EndReason::Timeout => pb::EndReason::Timeout as i32,
        EndReason::PeerOffline => pb::EndReason::PeerOffline as i32,
        EndReason::ProtocolError => pb::EndReason::ProtocolError as i32,
    }
}

pub fn to_pb_capabilities(caps: &DeviceCapabilities) -> pb::DeviceCapabilities {
    pb::DeviceCapabilities {
        can_control: caps.can_control,
        can_host: caps.can_host,
        platform: caps.platform.as_str().to_string(),
    }
}

pub fn from_pb_capabilities(
    caps: &pb::DeviceCapabilities,
) -> Result<DeviceCapabilities, ProtocolError> {
    let platform = match caps.platform.as_str() {
        "linux" => PlatformKind::Linux,
        "windows" => PlatformKind::Windows,
        "android" => PlatformKind::Android,
        _ => {
            return Err(ProtocolError::InvalidField {
                field: "capabilities.platform",
                reason: "unknown platform",
            })
        }
    };
    if platform == PlatformKind::Android && caps.can_host {
        return Err(ProtocolError::InvalidField {
            field: "capabilities.can_host",
            reason: "android devices cannot host",
        });
    }
    Ok(DeviceCapabilities {
        can_control: caps.can_control,
        can_host: caps.can_host,
        platform,
    })
}

pub fn canonical_valid_samples() -> Vec<(&'static str, pb::Envelope)> {
    let sample_seed: [u8; 32] = std::array::from_fn(|i| (i + 1) as u8);
    let signing_key = SigningKey::from_bytes(&sample_seed);
    let sample_pubkey = signing_key.verifying_key().to_bytes().to_vec();
    let sample_sig = signing_key
        .sign(&register_transcript("linux-host-01", "nonce-abc"))
        .to_bytes()
        .to_vec();

    vec![
        (
            "hello_v1",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-hello-1".to_string(),
                timestamp_ms: 1_765_800_000_000,
                payload: Some(pb::envelope::Payload::Hello(pb::Hello {
                    min_protocol_version: 1,
                    max_protocol_version: 1,
                    client_version: "0.1.0-m0".to_string(),
                })),
            },
        ),
        (
            "hello_ack_v1",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-hello-ack-1".to_string(),
                timestamp_ms: 1_765_800_000_010,
                payload: Some(pb::envelope::Payload::HelloAck(pb::HelloAck {
                    selected_protocol_version: 1,
                    accepted: true,
                    server_version: "0.1.0-m0".to_string(),
                    challenge_nonce: "nonce-abc".to_string(),
                })),
            },
        ),
        (
            "register_request_linux",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-reg-1".to_string(),
                timestamp_ms: 1_765_800_000_100,
                payload: Some(pb::envelope::Payload::RegisterRequest(
                    pb::RegisterRequest {
                        device_id: "linux-host-01".to_string(),
                        public_key: sample_pubkey.clone(),
                        capabilities: Some(pb::DeviceCapabilities {
                            can_control: true,
                            can_host: true,
                            platform: "linux".to_string(),
                        }),
                        nonce: "nonce-abc".to_string(),
                        proof_signature: sample_sig,
                    },
                )),
            },
        ),
        (
            "register_response_ok",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-reg-resp-1".to_string(),
                timestamp_ms: 1_765_800_000_120,
                payload: Some(pb::envelope::Payload::RegisterResponse(
                    pb::RegisterResponse {
                        accepted: true,
                        lease_ttl_seconds: 60,
                        error_code: String::new(),
                    },
                )),
            },
        ),
        (
            "heartbeat_request",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-hb-1".to_string(),
                timestamp_ms: 1_765_800_005_000,
                payload: Some(pb::envelope::Payload::HeartbeatRequest(
                    pb::HeartbeatRequest {
                        device_id: "linux-host-01".to_string(),
                    },
                )),
            },
        ),
        (
            "heartbeat_response",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-hb-resp-1".to_string(),
                timestamp_ms: 1_765_800_005_010,
                payload: Some(pb::envelope::Payload::HeartbeatResponse(
                    pb::HeartbeatResponse {
                        lease_ttl_seconds: 60,
                        server_time_ms: 1_765_800_005_010,
                    },
                )),
            },
        ),
        (
            "call_request_control",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-call-1".to_string(),
                timestamp_ms: 1_765_800_010_000,
                payload: Some(pb::envelope::Payload::CallRequest(pb::CallRequest {
                    session_id: "sess-m0-001".to_string(),
                    caller_device_id: "android-ctrl-01".to_string(),
                    callee_device_id: "linux-host-01".to_string(),
                    requested_scope: pb::SessionScope::Control as i32,
                    expires_at_ms: 1_765_800_040_000,
                    caller_public_key: sample_pubkey,
                    access_password_proof: Vec::new(),
                })),
            },
        ),
        (
            "call_response_accept_view",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-call-resp-1".to_string(),
                timestamp_ms: 1_765_800_012_000,
                payload: Some(pb::envelope::Payload::CallResponse(pb::CallResponse {
                    session_id: "sess-m0-001".to_string(),
                    decision: pb::CallDecision::AcceptViewOnly as i32,
                    granted_scope: pb::SessionScope::ViewOnly as i32,
                    reason: "host downgraded to view-only".to_string(),
                    callee_public_key: Vec::new(),
                })),
            },
        ),
        (
            "session_end_revoked",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-end-1".to_string(),
                timestamp_ms: 1_765_800_050_000,
                payload: Some(pb::envelope::Payload::SessionEnd(pb::SessionEnd {
                    session_id: "sess-m0-001".to_string(),
                    reason: pb::EndReason::Revoked as i32,
                    detail: "user revoked session".to_string(),
                })),
            },
        ),
        (
            "error_notice_offline",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-err-1".to_string(),
                timestamp_ms: 1_765_800_060_000,
                payload: Some(pb::envelope::Payload::ErrorNotice(pb::ErrorNotice {
                    ref_message_id: "msg-call-2".to_string(),
                    session_id: "sess-m1-002".to_string(),
                    code: "device_offline".to_string(),
                    detail: "target device is offline".to_string(),
                })),
            },
        ),
        (
            "relay_grant_host",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-grant-1".to_string(),
                timestamp_ms: 1_765_800_070_000,
                payload: Some(pb::envelope::Payload::RelayGrant(pb::RelayGrant {
                    session_id: "sess-m2-001".to_string(),
                    relay_url: "ws://127.0.0.1:18082/ws/relay/v1".to_string(),
                    voucher: "sample-signed-voucher".to_string(),
                    expires_at_ms: 1_765_800_100_000,
                    role: "host".to_string(),
                })),
            },
        ),
        (
            "relay_auth_request_host",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-rauth-1".to_string(),
                timestamp_ms: 1_765_800_071_000,
                payload: Some(pb::envelope::Payload::RelayAuthRequest(
                    pb::RelayAuthRequest {
                        session_id: "sess-m2-001".to_string(),
                        device_id: "linux-host-01".to_string(),
                        role: "host".to_string(),
                        voucher: "sample-signed-voucher".to_string(),
                    },
                )),
            },
        ),
        (
            "relay_auth_response_paired",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-rauth-resp-1".to_string(),
                timestamp_ms: 1_765_800_072_000,
                payload: Some(pb::envelope::Payload::RelayAuthResponse(
                    pb::RelayAuthResponse {
                        accepted: true,
                        paired: true,
                        error_code: String::new(),
                        detail: "paired".to_string(),
                    },
                )),
            },
        ),
        (
            "candidate_offer_host",
            pb::Envelope {
                protocol_version: PROTOCOL_VERSION_V1,
                message_id: "msg-cand-1".to_string(),
                timestamp_ms: 1_765_800_073_000,
                payload: Some(pb::envelope::Payload::CandidateOffer(pb::CandidateOffer {
                    session_id: "sess-m4-001".to_string(),
                    sender_device_id: "linux-host-01".to_string(),
                    candidates: vec![pb::DirectCandidate {
                        ip: "192.168.1.42".to_string(),
                        port: 45123,
                        transport: "tcp".to_string(),
                        kind: pb::CandidateKind::Host as i32,
                        priority: 100,
                    }],
                    direct_timeout_ms: 2000,
                })),
            },
        ),
    ]
}

pub fn canonical_invalid_samples() -> Vec<(&'static str, Vec<u8>)> {
    let unknown_version = encode_envelope(&pb::Envelope {
        protocol_version: 99,
        message_id: "msg-bad-ver".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::Hello(pb::Hello {
            min_protocol_version: 99,
            max_protocol_version: 99,
            client_version: "9.9.0".to_string(),
        })),
    });

    let missing_payload = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-empty-payload".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: None,
    });

    let empty_device_id = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-empty-dev".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::RegisterRequest(
            pb::RegisterRequest {
                device_id: String::new(),
                public_key: vec![1u8; 32],
                capabilities: Some(pb::DeviceCapabilities {
                    can_control: true,
                    can_host: true,
                    platform: "linux".to_string(),
                }),
                nonce: "n1".to_string(),
                proof_signature: Vec::new(),
            },
        )),
    });

    let register_bad_pubkey_len = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-bad-pk".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::RegisterRequest(
            pb::RegisterRequest {
                device_id: "linux-host-01".to_string(),
                public_key: vec![1, 2, 3],
                capabilities: Some(pb::DeviceCapabilities {
                    can_control: true,
                    can_host: true,
                    platform: "linux".to_string(),
                }),
                nonce: "n1".to_string(),
                proof_signature: Vec::new(),
            },
        )),
    });

    let error_notice_empty_code = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-bad-err".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::ErrorNotice(pb::ErrorNotice {
            ref_message_id: "msg-1".to_string(),
            session_id: "sess-1".to_string(),
            code: String::new(),
            detail: "missing error code".to_string(),
        })),
    });

    let invalid_grant_escalation = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-bad-grant".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::CallResponse(pb::CallResponse {
            session_id: "sess-bad-1".to_string(),
            decision: pb::CallDecision::AcceptViewOnly as i32,
            granted_scope: pb::SessionScope::Control as i32,
            reason: "invalid escalation".to_string(),
            callee_public_key: Vec::new(),
        })),
    });

    let relay_auth_invalid_role = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-bad-rauth".to_string(),
        timestamp_ms: 1_765_800_000_000,
        payload: Some(pb::envelope::Payload::RelayAuthRequest(
            pb::RelayAuthRequest {
                session_id: "sess-m2-001".to_string(),
                device_id: "linux-host-01".to_string(),
                role: "observer".to_string(),
                voucher: "v1".to_string(),
            },
        )),
    });

    let candidate_offer_invalid_port = encode_envelope(&pb::Envelope {
        protocol_version: PROTOCOL_VERSION_V1,
        message_id: "msg-bad-cand".to_string(),
        timestamp_ms: 1_765_800_073_000,
        payload: Some(pb::envelope::Payload::CandidateOffer(pb::CandidateOffer {
            session_id: "sess-m4-001".to_string(),
            sender_device_id: "linux-host-01".to_string(),
            candidates: vec![pb::DirectCandidate {
                ip: "192.168.1.42".to_string(),
                port: 0,
                transport: "tcp".to_string(),
                kind: pb::CandidateKind::Host as i32,
                priority: 100,
            }],
            direct_timeout_ms: 2000,
        })),
    });

    let truncated_wire = vec![0x08, 0x01, 0x12, 0x10, 0x6d, 0x73, 0x67];

    vec![
        ("unknown_version_v99", unknown_version),
        ("missing_payload", missing_payload),
        ("empty_device_id", empty_device_id),
        ("register_bad_pubkey_len", register_bad_pubkey_len),
        ("error_notice_empty_code", error_notice_empty_code),
        ("relay_auth_invalid_role", relay_auth_invalid_role),
        ("invalid_grant_escalation", invalid_grant_escalation),
        ("candidate_offer_invalid_port", candidate_offer_invalid_port),
        ("truncated_wire", truncated_wire),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn canonical_samples_round_trip() {
        for (name, env) in canonical_valid_samples() {
            let bytes = encode_envelope(&env);
            let decoded = decode_and_validate_envelope(&bytes)
                .unwrap_or_else(|e| panic!("valid sample {name} failed: {e}"));
            assert_eq!(decoded, env, "round-trip mismatch for {name}");
        }
    }

    #[test]
    fn canonical_invalid_samples_are_rejected() {
        for (name, bytes) in canonical_invalid_samples() {
            assert!(
                decode_and_validate_envelope(&bytes).is_err(),
                "invalid sample {name} unexpectedly succeeded"
            );
        }
    }

    #[test]
    fn checked_in_fixtures_match_validation_rules() {
        let fixtures_dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../protocol/fixtures");
        if !fixtures_dir.exists() {
            return;
        }
        for entry in std::fs::read_dir(fixtures_dir.join("valid")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|s| s.to_str()) == Some("pb") {
                let bytes = std::fs::read(&path).unwrap();
                decode_and_validate_envelope(&bytes)
                    .unwrap_or_else(|e| panic!("valid fixture {:?} failed: {e}", path));
            }
        }
        for entry in std::fs::read_dir(fixtures_dir.join("invalid")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|s| s.to_str()) == Some("pb") {
                let bytes = std::fs::read(&path).unwrap();
                assert!(
                    decode_and_validate_envelope(&bytes).is_err(),
                    "invalid fixture {:?} unexpectedly passed",
                    path
                );
            }
        }
    }

    #[test]
    fn candidate_offer_accepts_ipv6_udp_and_reflexive() {
        let valid = pb::Envelope {
            protocol_version: PROTOCOL_VERSION_V1,
            message_id: "msg-cand-v6-udp".to_string(),
            timestamp_ms: 1_765_800_073_000,
            payload: Some(pb::envelope::Payload::CandidateOffer(pb::CandidateOffer {
                session_id: "sess-v6-udp".to_string(),
                sender_device_id: "ctrl-01".to_string(),
                candidates: vec![
                    pb::DirectCandidate {
                        ip: "2001:db8::42".to_string(),
                        port: 45123,
                        transport: "udp".to_string(),
                        kind: pb::CandidateKind::Reflexive as i32,
                        priority: 130,
                    },
                    pb::DirectCandidate {
                        ip: "2001:db8::42".to_string(),
                        port: 45124,
                        transport: "tcp".to_string(),
                        kind: pb::CandidateKind::Host as i32,
                        priority: 140,
                    },
                ],
                direct_timeout_ms: 2500,
            })),
        };
        let wire = encode_envelope(&valid);
        let decoded = decode_and_validate_envelope(&wire).unwrap();
        assert_eq!(decoded, valid);

        let mut bad = valid;
        if let Some(pb::envelope::Payload::CandidateOffer(ref mut offer)) = bad.payload {
            offer.candidates[0].transport = "sctp".to_string();
        }
        assert!(decode_and_validate_envelope(&encode_envelope(&bad)).is_err());
    }
}
