pub mod connector;
pub mod direct;
pub mod e2e_channel;
pub mod identity;
pub mod password_auth;
pub mod relay_client;
pub mod signaling;
pub mod stun;
pub mod udp_punch;

use novadesk_protocol::ProtocolError;
use std::sync::Once;
use thiserror::Error;

pub use connector::{ConnectPolicy, EstablishedSession, SessionConnector};
pub use direct::{
    connect_direct_candidates, discover_local_ipv6_ips, discover_local_lan_ip,
    is_global_unicast_v6, DirectListener,
};
pub use e2e_channel::{
    ControlPacket, E2EPacket, EncryptedRelayChannel, EncryptedSessionChannel,
    EncryptedSessionReceiver, EncryptedSessionSender, InputPacket, PeerEndpoint, PeerIdentityStore,
    SessionCipherState, SessionRxCipher, SessionTxCipher,
};
pub use identity::DeviceKeypair;
pub use password_auth::{
    compute_session_password_proof, derive_password_key, generate_one_time_password,
    verify_session_password_proof,
};
pub use relay_client::RelayClient;
pub use signaling::SignalingClient;
pub use stun::{discover_reflexive_addr, discover_reflexive_from_any};
pub use udp_punch::{punch_udp_socket, UdpFrameChannel, UdpFrameReader, UdpFrameWriter};

static TLS_INIT: Once = Once::new();

/// Ensures the pure-Rust `ring` CryptoProvider is installed for `rustls` / `wss://` connections.
#[allow(deprecated)]
pub fn ensure_tls_provider() {
    TLS_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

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
    #[error("direct connection failed: {0}")]
    DirectFailed(String),
    #[error("both direct ({direct_reason}) and relay ({relay_reason}) failed")]
    ConnectionFailed {
        direct_reason: String,
        relay_reason: String,
    },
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

    #[tokio::test]
    async fn direct_listener_races_candidates_and_establishes_e2e_channel() {
        use novadesk_domain::ConnectionPath;
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        use std::time::Duration;
        use tokio::net::TcpListener;

        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let listener = DirectListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let live_port = listener.local_addr().port();

        let candidates = vec![
            pb::DirectCandidate {
                ip: "127.0.0.1".to_string(),
                port: u32::from(closed_port),
                transport: "tcp".to_string(),
                kind: pb::CandidateKind::Host as i32,
                priority: 200,
            },
            pb::DirectCandidate {
                ip: "127.0.0.1".to_string(),
                port: u32::from(live_port),
                transport: "tcp".to_string(),
                kind: pb::CandidateKind::Host as i32,
                priority: 100,
            },
        ];

        let host_kp = DeviceKeypair::from_seed([11u8; 32]);
        let ctrl_kp = DeviceKeypair::from_seed([22u8; 32]);
        let host_id = DeviceId::new("linux-host-01").unwrap();
        let ctrl_id = DeviceId::new("win-ctrl-01").unwrap();

        let host_pk = host_kp.public_key_bytes();
        let ctrl_pk = ctrl_kp.public_key_bytes();

        let host_task = tokio::spawn({
            let host_kp = host_kp.clone();
            let ctrl_id = ctrl_id.clone();
            async move {
                let (tcp, addr) = listener
                    .accept_with_timeout(Duration::from_secs(2))
                    .await
                    .unwrap();
                let mut store = PeerIdentityStore::new();
                let mut ch = EncryptedSessionChannel::establish_over_tcp(
                    tcp,
                    addr.to_string(),
                    "sess-direct-unit",
                    SessionRole::Host,
                    &host_kp,
                    PeerEndpoint {
                        id: &ctrl_id,
                        ed25519_pub: &ctrl_pk,
                    },
                    &mut store,
                    Duration::from_secs(2),
                )
                .await
                .unwrap();
                assert_eq!(ch.path(), ConnectionPath::Direct);
                let pkt = ch.recv_packet(Duration::from_secs(2)).await.unwrap();
                ch.send_packet(&E2EPacket::Video(vec![9, 8, 7]))
                    .await
                    .unwrap();
                (ch.short_auth_code().to_string(), pkt)
            }
        });

        let (tcp, addr) = connect_direct_candidates(&candidates, Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(addr.port(), live_port);
        let mut ctrl_store = PeerIdentityStore::new();
        let mut ctrl_ch = EncryptedSessionChannel::establish_over_tcp(
            tcp,
            addr.to_string(),
            "sess-direct-unit",
            SessionRole::Controller,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &host_pk,
            },
            &mut ctrl_store,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert_eq!(ctrl_ch.path(), ConnectionPath::Direct);
        ctrl_ch
            .send_packet(&E2EPacket::Input(InputPacket {
                seq: 1,
                event: novadesk_domain::RemoteInputEvent::ReleaseAll,
            }))
            .await
            .unwrap();
        let reply = ctrl_ch.recv_packet(Duration::from_secs(2)).await.unwrap();
        assert_eq!(reply, E2EPacket::Video(vec![9, 8, 7]));
        let (host_sas, recv_input) = host_task.await.unwrap();
        assert_eq!(ctrl_ch.short_auth_code(), host_sas);
        assert!(matches!(
            recv_input,
            E2EPacket::Input(InputPacket { seq: 1, .. })
        ));

        // Pre-pinned mismatched host key must reject TCP channel handshake before any traffic
        let listener2 = DirectListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let live_port2 = listener2.local_addr().port();
        let wrong_host_kp = DeviceKeypair::from_seed([33u8; 32]);
        let (tcp2, addr2) = connect_direct_candidates(
            &[pb::DirectCandidate {
                ip: "127.0.0.1".to_string(),
                port: u32::from(live_port2),
                transport: "tcp".to_string(),
                kind: pb::CandidateKind::Host as i32,
                priority: 100,
            }],
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let err = EncryptedSessionChannel::establish_over_tcp(
            tcp2,
            addr2.to_string(),
            "sess-direct-mismatch",
            SessionRole::Controller,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &wrong_host_kp.public_key_bytes(),
            },
            &mut ctrl_store,
            Duration::from_secs(2),
        )
        .await
        .err()
        .unwrap();
        assert!(matches!(err, TransportError::PeerIdentityMismatch { .. }));
    }

    #[tokio::test]
    async fn split_channel_supports_concurrent_full_duplex_io() {
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        use std::time::Duration;

        let listener = DirectListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let port = listener.local_addr().port();

        let host_kp = DeviceKeypair::from_seed([41u8; 32]);
        let ctrl_kp = DeviceKeypair::from_seed([42u8; 32]);
        let host_id = DeviceId::new("split-host-01").unwrap();
        let ctrl_id = DeviceId::new("split-ctrl-01").unwrap();
        let host_pk = host_kp.public_key_bytes();
        let ctrl_pk = ctrl_kp.public_key_bytes();

        let host_task = tokio::spawn({
            let host_kp = host_kp.clone();
            let ctrl_id = ctrl_id.clone();
            async move {
                let (tcp, addr) = listener
                    .accept_with_timeout(Duration::from_secs(2))
                    .await
                    .unwrap();
                let mut store = PeerIdentityStore::new();
                let ch = EncryptedSessionChannel::establish_over_tcp(
                    tcp,
                    addr.to_string(),
                    "sess-split-1",
                    SessionRole::Host,
                    &host_kp,
                    PeerEndpoint {
                        id: &ctrl_id,
                        ed25519_pub: &ctrl_pk,
                    },
                    &mut store,
                    Duration::from_secs(2),
                )
                .await
                .unwrap();
                let (mut tx, mut rx) = ch.split();
                let send_fut = tokio::spawn(async move {
                    tx.send_packet(&E2EPacket::Video(vec![10, 20, 30]))
                        .await
                        .unwrap();
                });
                let pkt = rx
                    .recv_packet_timeout(Duration::from_secs(2))
                    .await
                    .unwrap();
                send_fut.await.unwrap();
                pkt
            }
        });

        let (tcp, addr) = connect_direct_candidates(
            &[pb::DirectCandidate {
                ip: "127.0.0.1".to_string(),
                port: u32::from(port),
                transport: "tcp".to_string(),
                kind: pb::CandidateKind::Host as i32,
                priority: 100,
            }],
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let mut store = PeerIdentityStore::new();
        let ch = EncryptedSessionChannel::establish_over_tcp(
            tcp,
            addr.to_string(),
            "sess-split-1",
            SessionRole::Controller,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &host_pk,
            },
            &mut store,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let (mut tx, mut rx) = ch.split();
        tx.send_packet(&E2EPacket::Input(InputPacket {
            seq: 1,
            event: novadesk_domain::RemoteInputEvent::ReleaseAll,
        }))
        .await
        .unwrap();
        let vid = rx
            .recv_packet_timeout(Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(vid, E2EPacket::Video(vec![10, 20, 30]));
        let got_in = host_task.await.unwrap();
        assert!(matches!(
            got_in,
            E2EPacket::Input(InputPacket { seq: 1, .. })
        ));
    }
}
