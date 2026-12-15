pub mod identity;
pub mod signaling;

use novadesk_protocol::ProtocolError;
use thiserror::Error;

pub use identity::DeviceKeypair;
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
}
