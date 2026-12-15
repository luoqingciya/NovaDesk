pub mod e2e_channel;
pub mod identity;
pub mod relay_client;
pub mod signaling;

use novadesk_protocol::ProtocolError;
use thiserror::Error;

pub use e2e_channel::{
    ControlPacket, E2EPacket, EncryptedRelayChannel, InputPacket, PeerEndpoint, PeerIdentityStore,
    SessionCipherState,
};
pub use identity::DeviceKeypair;
pub use relay_client::RelayClient;
pub use signaling::SignalingClient;

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("websocket error: {0}")]
    WebSocket(String),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("device must register before sending session messages")]
    NotRegistered,
    #[error("registration rejected: {0}")]
    RegistrationRejected(String),
    #[error("relay authentication rejected ({code}): {detail}")]
    RelayAuthRejected { code: String, detail: String },
    #[error("peer identity mismatch for {peer_id}: key changed since previous trust")]
    PeerIdentityMismatch { peer_id: String },
    #[error("E2E handshake failed: {0}")]
    E2EHandshakeFailed(String),
    #[error("AEAD encryption/decryption failed: {0}")]
    AeadError(String),
    #[error("server error ({code}): {detail}")]
    ServerError { code: String, detail: String },
    #[error("unexpected server response: {0}")]
    UnexpectedResponse(String),
    #[error("timed out waiting for signaling message")]
    Timeout,
    #[error("signaling connection closed")]
    Closed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use novadesk_domain::{DeviceId, SessionRole};
    use novadesk_protocol::{
        decode_and_validate_envelope, encode_envelope, pb, PROTOCOL_VERSION_V1,
    };

    #[test]
    fn keypair_signs_and_verifies_register_transcript() {
        let kp = DeviceKeypair::from_seed([7u8; 32]);
        let pk = kp.public_key_bytes();
        assert_eq!(pk.len(), 32);

        let sig = kp.sign_register("linux-host-01", "nonce-123");
        assert_eq!(sig.len(), 64);
        DeviceKeypair::verify_register(&pk, &sig, "linux-host-01", "nonce-123").unwrap();
        assert!(DeviceKeypair::verify_register(&pk, &sig, "linux-host-01", "wrong-nonce").is_err());

        let fp = kp.fingerprint();
        assert_eq!(fp.len(), 19); // XXYY-XXYY-XXYY-XXYY
    }

    #[test]
    fn register_envelope_with_keypair_passes_protocol_validation() {
        let kp = DeviceKeypair::generate();
        let sig = kp.sign_register("android-ctrl-01", "n-xyz");
        let env = pb::Envelope {
            protocol_version: PROTOCOL_VERSION_V1,
            message_id: "msg-1".to_string(),
            timestamp_ms: 1_765_800_000_000,
            payload: Some(pb::envelope::Payload::RegisterRequest(
                pb::RegisterRequest {
                    device_id: "android-ctrl-01".to_string(),
                    public_key: kp.public_key_bytes(),
                    capabilities: Some(pb::DeviceCapabilities {
                        can_control: true,
                        can_host: false,
                        platform: "android".to_string(),
                    }),
                    nonce: "n-xyz".to_string(),
                    proof_signature: sig,
                },
            )),
        };
        let wire = encode_envelope(&env);
        let decoded = decode_and_validate_envelope(&wire).unwrap();
        assert_eq!(decoded, env);
    }

    #[test]
    fn e2e_cipher_symmetry_tamper_and_replay_rejection() {
        let secret = [42u8; 32];
        let ctrl_eph = [1u8; 32];
        let host_eph = [2u8; 32];
        let mut ctrl = SessionCipherState::derive(
            "sess-1",
            SessionRole::Controller,
            &secret,
            &ctrl_eph,
            &host_eph,
        );
        let mut host =
            SessionCipherState::derive("sess-1", SessionRole::Host, &secret, &ctrl_eph, &host_eph);
        assert_eq!(ctrl.short_auth_code(), host.short_auth_code());

        let ct = host.encrypt_frame(b"hello-frame").unwrap();
        let pt = ctrl.decrypt_frame(&ct).unwrap();
        assert_eq!(pt, b"hello-frame");

        // Replay of the same frame must be rejected (sequence moved forward)
        assert!(ctrl.decrypt_frame(&ct).is_err());

        // Tampered ciphertext rejected
        let mut ct2 = host.encrypt_frame(b"frame-2").unwrap();
        let last = ct2.len() - 1;
        ct2[last] ^= 0xff;
        assert!(ctrl.decrypt_frame(&ct2).is_err());
    }

    #[test]
    fn tofu_store_blocks_peer_identity_mismatch() {
        let mut store = PeerIdentityStore::new();
        let peer = DeviceId::new("linux-host-01").unwrap();
        let kp1 = DeviceKeypair::from_seed([1u8; 32]);
        let kp2 = DeviceKeypair::from_seed([2u8; 32]);

        store.verify_or_pin(&peer, &kp1.public_key_bytes()).unwrap();
        store.verify_or_pin(&peer, &kp1.public_key_bytes()).unwrap();
        let err = store
            .verify_or_pin(&peer, &kp2.public_key_bytes())
            .unwrap_err();
        assert!(matches!(err, TransportError::PeerIdentityMismatch { .. }));
    }

    #[test]
    fn e2e_multiplexed_packets_round_trip() {
        use novadesk_domain::{
            DisplayTopology, MonitorGeometry, PointerButton, RemoteInputEvent, SessionScope,
        };

        let video = E2EPacket::Video(vec![1, 2, 3, 4]);
        let input = E2EPacket::Input(InputPacket {
            seq: 7,
            event: RemoteInputEvent::PointerButton {
                button: PointerButton::Left,
                pressed: true,
            },
        });
        let control = E2EPacket::Control(ControlPacket::DisplayTopology(DisplayTopology {
            monitors: vec![MonitorGeometry {
                id: 1,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale_factor: 1.0,
                primary: true,
            }],
        }));
        let scope_ctrl = E2EPacket::Control(ControlPacket::ScopeChanged {
            scope: SessionScope::ViewOnly,
        });

        for pkt in [video, input, control, scope_ctrl] {
            let encoded = pkt.encode_payload().unwrap();
            let decoded = E2EPacket::decode_payload(&encoded).unwrap();
            assert_eq!(decoded, pkt);
        }
    }
}
