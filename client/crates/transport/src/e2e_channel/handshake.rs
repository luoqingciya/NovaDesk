use super::cipher::{PeerIdentityStore, SessionCipherState, SessionRxCipher, SessionTxCipher};
use super::packet::E2EPacket;
use super::stream::{recv_ws_binary, ChannelReader, ChannelStream, ChannelWriter};
use crate::direct::read_framed;
use crate::identity::DeviceKeypair;
use crate::signaling::WsStream;
use crate::udp_punch::{UdpDataPermit, UdpDataSlot, UdpFrameChannel};
use crate::TransportError;
use novadesk_domain::{ConnectionPath, DeviceId, SessionRole};
use rand_core::OsRng;
use std::time::Duration;
use tokio::net::TcpStream;
use x25519_dalek::{EphemeralSecret, PublicKey};

const HANDSHAKE_FRAME_LEN: usize = 4 + 32 + 64; // magic "NDK1" + 32B eph_pub + 64B ed25519 sig
const HANDSHAKE_MAGIC: &[u8; 4] = b"NDK1";

#[derive(Clone, Copy)]
pub struct PeerEndpoint<'a> {
    pub id: &'a DeviceId,
    pub ed25519_pub: &'a [u8],
}

/// Cancel-safe handle to reserve a normal-lane transmit slot without blocking
/// priority/express sends inside a single `tokio::select!` writer loop.
#[derive(Clone)]
pub struct DataLaneSlot {
    udp: Option<UdpDataSlot>,
}

pub struct DataLanePermit {
    udp: Option<UdpDataPermit>,
}

impl DataLaneSlot {
    /// Resolves once the underlying transport can accept a bulk data frame without
    /// starving the express lane. For TCP/WebSocket this resolves immediately.
    pub async fn reserve(&self) -> Result<DataLanePermit, TransportError> {
        match &self.udp {
            Some(slot) => Ok(DataLanePermit {
                udp: Some(slot.reserve().await?),
            }),
            None => Ok(DataLanePermit { udp: None }),
        }
    }
}

pub struct EncryptedSessionChannel {
    stream: ChannelStream,
    cipher: SessionCipherState,
    path: ConnectionPath,
    remote_endpoint: String,
}

impl EncryptedSessionChannel {
    #[allow(clippy::too_many_arguments)]
    pub async fn establish_over_ws(
        ws: WsStream,
        endpoint: impl Into<String>,
        session_id: &str,
        role: SessionRole,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        Self::establish_stream(
            ChannelStream::WebSocket(Box::new(ws)),
            ConnectionPath::Relay,
            endpoint.into(),
            session_id,
            role,
            local_keypair,
            peer,
            identity_store,
            timeout,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn establish_over_tcp(
        tcp: TcpStream,
        endpoint: impl Into<String>,
        session_id: &str,
        role: SessionRole,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        Self::establish_stream(
            ChannelStream::DirectTcp(tcp),
            ConnectionPath::Direct,
            endpoint.into(),
            session_id,
            role,
            local_keypair,
            peer,
            identity_store,
            timeout,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn establish_over_udp(
        udp: UdpFrameChannel,
        endpoint: impl Into<String>,
        session_id: &str,
        role: SessionRole,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        Self::establish_stream(
            ChannelStream::DirectUdp(udp),
            ConnectionPath::Direct,
            endpoint.into(),
            session_id,
            role,
            local_keypair,
            peer,
            identity_store,
            timeout,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn establish_stream(
        mut stream: ChannelStream,
        path: ConnectionPath,
        remote_endpoint: String,
        session_id: &str,
        role: SessionRole,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        // Reject known identity mismatch immediately, but defer TOFU pinning
        // until the peer proves possession of its Ed25519 private key.
        identity_store.verify_if_pinned(peer.id, peer.ed25519_pub)?;

        let deadline = std::time::Instant::now() + timeout;
        let my_secret = EphemeralSecret::random_from_rng(OsRng);
        let my_eph_pub = *PublicKey::from(&my_secret).as_bytes();
        let my_role_str = role_str(role);
        let sig = local_keypair.sign_e2e_ephemeral(session_id, my_role_str, &my_eph_pub);

        let mut hello = Vec::with_capacity(HANDSHAKE_FRAME_LEN);
        hello.extend_from_slice(HANDSHAKE_MAGIC);
        hello.extend_from_slice(&my_eph_pub);
        hello.extend_from_slice(&sig);

        let send_rem = deadline.saturating_duration_since(std::time::Instant::now());
        if send_rem.is_zero() {
            return Err(TransportError::Timeout);
        }
        tokio::time::timeout(send_rem, stream.send_binary(hello))
            .await
            .map_err(|_| TransportError::Timeout)??;

        let recv_rem = deadline.saturating_duration_since(std::time::Instant::now());
        if recv_rem.is_zero() {
            return Err(TransportError::Timeout);
        }
        let peer_msg = tokio::time::timeout(recv_rem, stream.recv_binary())
            .await
            .map_err(|_| TransportError::Timeout)??;

        if peer_msg.len() != HANDSHAKE_FRAME_LEN || &peer_msg[..4] != HANDSHAKE_MAGIC {
            return Err(TransportError::E2EHandshakeFailed(
                "invalid peer handshake frame".to_string(),
            ));
        }
        let peer_eph_bytes: [u8; 32] = peer_msg[4..36].try_into().unwrap();
        let peer_sig = &peer_msg[36..100];
        let peer_role_str = match role {
            SessionRole::Controller => "host",
            SessionRole::Host => "controller",
        };
        DeviceKeypair::verify_e2e_ephemeral(
            peer.ed25519_pub,
            peer_sig,
            session_id,
            peer_role_str,
            &peer_eph_bytes,
        )
        .map_err(TransportError::E2EHandshakeFailed)?;

        let shared = my_secret.diffie_hellman(&PublicKey::from(peer_eph_bytes));
        if !shared.was_contributory() {
            return Err(TransportError::E2EHandshakeFailed(
                "non-contributory X25519 peer ephemeral key".to_string(),
            ));
        }
        identity_store.pin(peer.id, peer.ed25519_pub)?;
        let (ctrl_eph, host_eph) = match role {
            SessionRole::Controller => (&my_eph_pub, &peer_eph_bytes),
            SessionRole::Host => (&peer_eph_bytes, &my_eph_pub),
        };
        let cipher =
            SessionCipherState::derive(session_id, role, shared.as_bytes(), ctrl_eph, host_eph);
        Ok(Self {
            stream,
            cipher,
            path,
            remote_endpoint,
        })
    }

    pub fn path(&self) -> ConnectionPath {
        self.path
    }

    pub fn remote_endpoint(&self) -> &str {
        &self.remote_endpoint
    }

    pub fn short_auth_code(&self) -> &str {
        self.cipher.short_auth_code()
    }

    pub async fn send_encrypted(&mut self, plaintext: &[u8]) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        self.stream.send_binary(frame).await
    }

    pub async fn recv_decrypted(&mut self, timeout: Duration) -> Result<Vec<u8>, TransportError> {
        let raw = tokio::time::timeout(timeout, self.stream.recv_binary())
            .await
            .map_err(|_| TransportError::Timeout)??;
        self.cipher.decrypt_frame(&raw)
    }

    pub async fn send_packet(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_packet(packet)?;
        self.stream.send_binary(frame).await
    }

    pub async fn send_encrypted_priority(
        &mut self,
        plaintext: &[u8],
    ) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        self.stream.send_priority_binary(frame).await
    }

    pub async fn send_packet_priority(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_packet(packet)?;
        self.stream.send_priority_binary(frame).await
    }

    pub async fn recv_packet(&mut self, timeout: Duration) -> Result<E2EPacket, TransportError> {
        let raw = tokio::time::timeout(timeout, self.stream.recv_binary())
            .await
            .map_err(|_| TransportError::Timeout)??;
        self.cipher.decrypt_packet_owned(raw)
    }

    pub async fn close(self) -> Result<(), TransportError> {
        self.stream.close().await
    }

    pub fn split(self) -> (EncryptedSessionSender, EncryptedSessionReceiver) {
        let (tx_cipher, rx_cipher) = self.cipher.into_split();
        let (writer, reader) = self.stream.split();
        (
            EncryptedSessionSender {
                writer,
                cipher: tx_cipher,
                path: self.path,
                remote_endpoint: self.remote_endpoint,
            },
            EncryptedSessionReceiver {
                reader,
                cipher: rx_cipher,
            },
        )
    }
}

pub struct EncryptedSessionSender {
    writer: ChannelWriter,
    cipher: SessionTxCipher,
    path: ConnectionPath,
    remote_endpoint: String,
}

impl EncryptedSessionSender {
    pub fn path(&self) -> ConnectionPath {
        self.path
    }

    pub fn remote_endpoint(&self) -> &str {
        &self.remote_endpoint
    }

    pub fn short_auth_code(&self) -> &str {
        self.cipher.short_auth_code()
    }

    /// Returns a cancel-safe slot handle for reserving normal-lane UDP capacity inside
    /// `tokio::select!` without blocking express-lane sends (`send_packet_priority`).
    pub fn data_lane_slot(&self) -> DataLaneSlot {
        let udp = match &self.writer {
            ChannelWriter::DirectUdp(udp) => Some(udp.data_slot()),
            _ => None,
        };
        DataLaneSlot { udp }
    }

    pub async fn send_encrypted(&mut self, plaintext: &[u8]) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        self.writer.send_frame(frame, false).await
    }

    pub async fn send_packet(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_packet(packet)?;
        self.writer.send_frame(frame, false).await
    }

    /// Sends a bulk packet using a previously reserved `DataLanePermit`.
    /// On UDP Direct this submits synchronously into the ARQ pump with zero await.
    pub async fn send_packet_with_permit(
        &mut self,
        packet: &E2EPacket,
        permit: DataLanePermit,
    ) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_packet(packet)?;
        match permit.udp {
            Some(udp_permit) => udp_permit.send(frame),
            None => self.writer.send_frame(frame, false).await,
        }
    }

    /// Sends a latency-sensitive frame over the UDP non-HOL express lane when supported,
    /// falling back transparently to the regular ordered transport on TCP/WebSocket or legacy peers.
    pub async fn send_encrypted_priority(
        &mut self,
        plaintext: &[u8],
    ) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        self.writer.send_frame(frame, true).await
    }

    pub async fn send_packet_priority(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_packet(packet)?;
        self.writer.send_frame(frame, true).await
    }

    pub async fn close(self) -> Result<(), TransportError> {
        self.writer.close().await
    }
}

pub struct EncryptedSessionReceiver {
    reader: ChannelReader,
    cipher: SessionRxCipher,
}

impl EncryptedSessionReceiver {
    pub async fn recv_decrypted(&mut self) -> Result<Vec<u8>, TransportError> {
        match &mut self.reader {
            ChannelReader::WebSocket(stream) => {
                let data = recv_ws_binary(stream.as_mut()).await?;
                self.cipher.decrypt_frame(&data)
            }
            ChannelReader::DirectTcp(tcp) => {
                let raw = read_framed(tcp).await?;
                self.cipher.decrypt_frame(&raw)
            }
            ChannelReader::DirectUdp(udp) => {
                let raw = udp.recv_binary().await?;
                self.cipher.decrypt_frame(&raw)
            }
        }
    }

    pub async fn recv_packet(&mut self) -> Result<E2EPacket, TransportError> {
        match &mut self.reader {
            ChannelReader::WebSocket(stream) => {
                let data = recv_ws_binary(stream.as_mut()).await?;
                self.cipher.decrypt_packet_slice(&data)
            }
            ChannelReader::DirectTcp(tcp) => {
                let raw = read_framed(tcp).await?;
                self.cipher.decrypt_packet_owned(raw)
            }
            ChannelReader::DirectUdp(udp) => {
                let raw = udp.recv_binary().await?;
                self.cipher.decrypt_packet_owned(raw)
            }
        }
    }

    pub async fn recv_packet_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<E2EPacket, TransportError> {
        tokio::time::timeout(timeout, self.recv_packet())
            .await
            .map_err(|_| TransportError::Timeout)?
    }
}

pub struct EncryptedRelayChannel(EncryptedSessionChannel);

impl EncryptedRelayChannel {
    /// Performs an authenticated ephemeral X25519 handshake over a paired relay stream
    /// and verifies the peer's pinned Ed25519 identity before allowing any frame traffic.
    pub async fn establish(
        ws: WsStream,
        session_id: &str,
        role: SessionRole,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        timeout: Duration,
    ) -> Result<Self, TransportError> {
        let inner = EncryptedSessionChannel::establish_over_ws(
            ws,
            "relay",
            session_id,
            role,
            local_keypair,
            peer,
            identity_store,
            timeout,
        )
        .await?;
        Ok(Self(inner))
    }

    pub fn short_auth_code(&self) -> &str {
        self.0.short_auth_code()
    }

    pub async fn send_encrypted(&mut self, plaintext: &[u8]) -> Result<(), TransportError> {
        self.0.send_encrypted(plaintext).await
    }

    pub async fn recv_decrypted(&mut self, timeout: Duration) -> Result<Vec<u8>, TransportError> {
        self.0.recv_decrypted(timeout).await
    }

    pub async fn send_packet(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        self.0.send_packet(packet).await
    }

    pub async fn recv_packet(&mut self, timeout: Duration) -> Result<E2EPacket, TransportError> {
        self.0.recv_packet(timeout).await
    }

    pub async fn close(self) -> Result<(), TransportError> {
        self.0.close().await
    }
}

fn role_str(role: SessionRole) -> &'static str {
    match role {
        SessionRole::Controller => "controller",
        SessionRole::Host => "host",
    }
}
