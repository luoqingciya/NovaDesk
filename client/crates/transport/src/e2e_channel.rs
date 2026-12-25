use crate::direct::{read_framed, write_framed};
use crate::identity::DeviceKeypair;
use crate::signaling::WsStream;
use crate::udp_punch::{UdpFrameChannel, UdpFrameReader, UdpFrameWriter};
use crate::TransportError;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hkdf::Hkdf;
use novadesk_domain::{
    ConnectionPath, DeviceId, DisplayTopology, RemoteInputEvent, SessionRole, SessionScope,
};
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{
    error::ProtocolError as WsProtocolError, Error as WsError, Message,
};
use x25519_dalek::{EphemeralSecret, PublicKey};

const HANDSHAKE_FRAME_LEN: usize = 4 + 32 + 64; // magic "NDK1" + 32B eph_pub + 64B ed25519 sig
const HANDSHAKE_MAGIC: &[u8; 4] = b"NDK1";
const DATA_MAGIC: &[u8; 4] = b"NDDF";
const DATA_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const CHANNEL_VIDEO: u8 = 0x01;
const CHANNEL_INPUT: u8 = 0x02;
const CHANNEL_CONTROL: u8 = 0x03;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControlPacket {
    ScopeChanged { scope: SessionScope },
    DisplayTopology(DisplayTopology),
    RevokeControl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputPacket {
    pub seq: u64,
    pub event: RemoteInputEvent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum E2EPacket {
    Video(Vec<u8>),
    Input(InputPacket),
    Control(ControlPacket),
}

impl E2EPacket {
    pub fn encode_payload(&self) -> Result<Vec<u8>, TransportError> {
        match self {
            E2EPacket::Video(data) => {
                let mut out = Vec::with_capacity(1 + data.len());
                out.push(CHANNEL_VIDEO);
                out.extend_from_slice(data);
                Ok(out)
            }
            E2EPacket::Input(pkt) => {
                let json = serde_json::to_vec(pkt)
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                let mut out = Vec::with_capacity(1 + json.len());
                out.push(CHANNEL_INPUT);
                out.extend_from_slice(&json);
                Ok(out)
            }
            E2EPacket::Control(ctrl) => {
                let json = serde_json::to_vec(ctrl)
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                let mut out = Vec::with_capacity(1 + json.len());
                out.push(CHANNEL_CONTROL);
                out.extend_from_slice(&json);
                Ok(out)
            }
        }
    }

    pub fn decode_payload(raw: &[u8]) -> Result<Self, TransportError> {
        let (&tag, body) = raw
            .split_first()
            .ok_or_else(|| TransportError::AeadError("empty E2E packet".to_string()))?;
        match tag {
            CHANNEL_VIDEO => Ok(E2EPacket::Video(body.to_vec())),
            CHANNEL_INPUT => {
                let pkt: InputPacket = serde_json::from_slice(body)
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                Ok(E2EPacket::Input(pkt))
            }
            CHANNEL_CONTROL => {
                let ctrl: ControlPacket = serde_json::from_slice(body)
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                Ok(E2EPacket::Control(ctrl))
            }
            other => Err(TransportError::AeadError(format!(
                "unknown E2E channel tag: {other}"
            ))),
        }
    }
}

/// In-memory TOFU (Trust On First Use) peer public-key pinning store.
#[derive(Debug, Default, Clone)]
pub struct PeerIdentityStore {
    pinned: HashMap<String, Vec<u8>>,
}

impl PeerIdentityStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &HashMap<String, Vec<u8>> {
        &self.pinned
    }

    pub fn from_entries(pinned: HashMap<String, Vec<u8>>) -> Self {
        Self { pinned }
    }

    /// Verifies the peer's key against an existing pin without pinning new keys yet.
    pub fn verify_if_pinned(
        &self,
        peer_id: &DeviceId,
        peer_pubkey: &[u8],
    ) -> Result<(), TransportError> {
        if peer_pubkey.len() != 32 {
            return Err(TransportError::E2EHandshakeFailed(
                "peer Ed25519 public key must be 32 bytes".to_string(),
            ));
        }
        if let Some(existing) = self.pinned.get(peer_id.as_str()) {
            if existing.as_slice() != peer_pubkey {
                return Err(TransportError::PeerIdentityMismatch {
                    peer_id: peer_id.to_string(),
                });
            }
        }
        Ok(())
    }

    /// Pins a peer's Ed25519 public key after cryptographic verification succeeds.
    pub fn pin(&mut self, peer_id: &DeviceId, peer_pubkey: &[u8]) -> Result<(), TransportError> {
        self.verify_if_pinned(peer_id, peer_pubkey)?;
        self.pinned
            .entry(peer_id.as_str().to_string())
            .or_insert_with(|| peer_pubkey.to_vec());
        Ok(())
    }

    /// Pins a peer's Ed25519 public key on first sight, or returns `PeerIdentityMismatch`
    /// if the peer's key changed since the previous connection.
    pub fn verify_or_pin(
        &mut self,
        peer_id: &DeviceId,
        peer_pubkey: &[u8],
    ) -> Result<(), TransportError> {
        self.pin(peer_id, peer_pubkey)
    }
}

const REPLAY_WINDOW_WORDS: usize = 32;
const REPLAY_WINDOW_SIZE: u64 = (REPLAY_WINDOW_WORDS * 64) as u64; // 2048 packets

#[derive(Clone, Default)]
struct ReplayWindow {
    max_seq: u64,
    bits: [u64; REPLAY_WINDOW_WORDS],
}

impl ReplayWindow {
    fn check(&self, seq: u64) -> Result<(), TransportError> {
        if seq == 0 {
            return Err(TransportError::AeadError(
                "invalid sequence number 0".to_string(),
            ));
        }
        if seq <= self.max_seq {
            let diff = self.max_seq - seq;
            if diff >= REPLAY_WINDOW_SIZE {
                return Err(TransportError::AeadError(format!(
                    "stale sequence {seq} outside {REPLAY_WINDOW_SIZE}-packet replay window (max {})",
                    self.max_seq
                )));
            }
            let word = (diff / 64) as usize;
            let bit = diff % 64;
            if (self.bits[word] & (1u64 << bit)) != 0 {
                return Err(TransportError::AeadError(format!(
                    "replayed sequence {seq}"
                )));
            }
        }
        Ok(())
    }

    fn record(&mut self, seq: u64) {
        if seq > self.max_seq {
            let shift = seq - self.max_seq;
            if shift >= REPLAY_WINDOW_SIZE {
                self.bits = [0u64; REPLAY_WINDOW_WORDS];
                self.bits[0] = 1;
            } else {
                let word_shift = (shift / 64) as usize;
                let bit_shift = (shift % 64) as u32;
                for i in (0..REPLAY_WINDOW_WORDS).rev() {
                    if i >= word_shift {
                        let mut val = self.bits[i - word_shift] << bit_shift;
                        if bit_shift > 0 && i > word_shift {
                            val |= self.bits[i - word_shift - 1] >> (64 - bit_shift);
                        }
                        self.bits[i] = val;
                    } else {
                        self.bits[i] = 0;
                    }
                }
                self.bits[0] |= 1;
            }
            self.max_seq = seq;
        } else {
            let diff = self.max_seq - seq;
            if diff < REPLAY_WINDOW_SIZE {
                let word = (diff / 64) as usize;
                let bit = diff % 64;
                self.bits[word] |= 1u64 << bit;
            }
        }
    }
}

#[derive(Clone)]
pub struct SessionCipherState {
    session_id: String,
    role: SessionRole,
    tx_cipher: ChaCha20Poly1305,
    rx_cipher: ChaCha20Poly1305,
    tx_seq: u64,
    rx_window: ReplayWindow,
    short_auth_code: String,
}

impl SessionCipherState {
    pub fn derive(
        session_id: &str,
        role: SessionRole,
        shared_secret: &[u8; 32],
        controller_eph: &[u8; 32],
        host_eph: &[u8; 32],
    ) -> Self {
        let mut salt_hasher = Sha256::new();
        salt_hasher.update(b"novadesk-e2e-salt-v1:");
        salt_hasher.update(session_id.as_bytes());
        salt_hasher.update(controller_eph);
        salt_hasher.update(host_eph);
        let salt = salt_hasher.finalize();

        let hk = Hkdf::<Sha256>::new(Some(&salt), shared_secret);
        let mut c2h_key = [0u8; 32];
        let mut h2c_key = [0u8; 32];
        let mut sas_bytes = [0u8; 4];
        hk.expand(b"c2h-aead-key", &mut c2h_key)
            .expect("valid HKDF length");
        hk.expand(b"h2c-aead-key", &mut h2c_key)
            .expect("valid HKDF length");
        hk.expand(b"short-auth-code", &mut sas_bytes)
            .expect("valid HKDF length");

        let short_auth_code = format!(
            "{:02X}{:02X}-{:02X}{:02X}",
            sas_bytes[0], sas_bytes[1], sas_bytes[2], sas_bytes[3]
        );
        let (tx_key, rx_key) = match role {
            SessionRole::Controller => (c2h_key, h2c_key),
            SessionRole::Host => (h2c_key, c2h_key),
        };
        let tx_cipher = ChaCha20Poly1305::new_from_slice(&tx_key).expect("32-byte key");
        let rx_cipher = ChaCha20Poly1305::new_from_slice(&rx_key).expect("32-byte key");
        Self {
            session_id: session_id.to_string(),
            role,
            tx_cipher,
            rx_cipher,
            tx_seq: 1,
            rx_window: ReplayWindow::default(),
            short_auth_code,
        }
    }

    pub fn short_auth_code(&self) -> &str {
        &self.short_auth_code
    }

    pub fn encrypt_frame(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, TransportError> {
        let seq = self.tx_seq;
        self.tx_seq = self
            .tx_seq
            .checked_add(1)
            .ok_or_else(|| TransportError::AeadError("sequence overflow".to_string()))?;

        let dir_byte: u8 = match self.role {
            SessionRole::Controller => 1,
            SessionRole::Host => 2,
        };
        let nonce_bytes = seq_nonce(seq);
        let aad = build_aad(&self.session_id, dir_byte, seq);
        let ciphertext = self
            .tx_cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|e| TransportError::AeadError(e.to_string()))?;

        let mut frame = Vec::with_capacity(4 + 8 + ciphertext.len());
        frame.extend_from_slice(DATA_MAGIC);
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(&ciphertext);
        Ok(frame)
    }

    pub fn decrypt_frame(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        let mut rx = SessionRxCipher {
            session_id: self.session_id.clone(),
            role: self.role,
            rx_cipher: self.rx_cipher.clone(),
            rx_window: self.rx_window.clone(),
        };
        let out = rx.decrypt_frame(frame)?;
        self.rx_window = rx.rx_window;
        Ok(out)
    }

    pub fn into_split(self) -> (SessionTxCipher, SessionRxCipher) {
        (
            SessionTxCipher {
                session_id: self.session_id.clone(),
                role: self.role,
                tx_cipher: self.tx_cipher,
                tx_seq: self.tx_seq,
                short_auth_code: self.short_auth_code,
            },
            SessionRxCipher {
                session_id: self.session_id,
                role: self.role,
                rx_cipher: self.rx_cipher,
                rx_window: self.rx_window,
            },
        )
    }
}

#[derive(Clone)]
pub struct SessionTxCipher {
    session_id: String,
    role: SessionRole,
    tx_cipher: ChaCha20Poly1305,
    tx_seq: u64,
    short_auth_code: String,
}

impl SessionTxCipher {
    pub fn short_auth_code(&self) -> &str {
        &self.short_auth_code
    }

    pub fn encrypt_frame(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, TransportError> {
        let seq = self.tx_seq;
        self.tx_seq = self
            .tx_seq
            .checked_add(1)
            .ok_or_else(|| TransportError::AeadError("sequence overflow".to_string()))?;

        let dir_byte: u8 = match self.role {
            SessionRole::Controller => 1,
            SessionRole::Host => 2,
        };
        let nonce_bytes = seq_nonce(seq);
        let aad = build_aad(&self.session_id, dir_byte, seq);
        let ciphertext = self
            .tx_cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|e| TransportError::AeadError(e.to_string()))?;

        let mut frame = Vec::with_capacity(4 + 8 + ciphertext.len());
        frame.extend_from_slice(DATA_MAGIC);
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(&ciphertext);
        Ok(frame)
    }
}

#[derive(Clone)]
pub struct SessionRxCipher {
    session_id: String,
    role: SessionRole,
    rx_cipher: ChaCha20Poly1305,
    rx_window: ReplayWindow,
}

impl SessionRxCipher {
    pub fn decrypt_frame(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        if frame.len() < 12 || &frame[..4] != DATA_MAGIC {
            return Err(TransportError::AeadError(
                "invalid frame header".to_string(),
            ));
        }
        let seq = u64::from_be_bytes(frame[4..12].try_into().unwrap());
        self.rx_window.check(seq)?;
        let peer_dir: u8 = match self.role {
            SessionRole::Controller => 2,
            SessionRole::Host => 1,
        };
        let nonce_bytes = seq_nonce(seq);
        let aad = build_aad(&self.session_id, peer_dir, seq);
        // Authenticate BEFORE mutating the replay window so forged high-seq packets cannot DoS.
        let plaintext = self
            .rx_cipher
            .decrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &frame[12..],
                    aad: &aad,
                },
            )
            .map_err(|e| TransportError::AeadError(e.to_string()))?;

        self.rx_window.record(seq);
        Ok(plaintext)
    }
}

#[derive(Clone, Copy)]
pub struct PeerEndpoint<'a> {
    pub id: &'a DeviceId,
    pub ed25519_pub: &'a [u8],
}

enum ChannelStream {
    WebSocket(Box<WsStream>),
    DirectTcp(TcpStream),
    DirectUdp(UdpFrameChannel),
}

impl ChannelStream {
    async fn send_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        match self {
            Self::WebSocket(ws) => ws
                .send(Message::Binary(data.into()))
                .await
                .map_err(|e| TransportError::WebSocket(e.to_string())),
            Self::DirectTcp(tcp) => write_framed(tcp, &data).await,
            Self::DirectUdp(udp) => udp.send_binary(data).await,
        }
    }

    async fn recv_binary(&mut self) -> Result<Vec<u8>, TransportError> {
        match self {
            Self::WebSocket(ws) => {
                while let Some(item) = ws.next().await {
                    let msg = item.map_err(map_ws_error)?;
                    match msg {
                        Message::Binary(data) => return Ok(data.to_vec()),
                        Message::Close(_) => return Err(TransportError::Closed),
                        Message::Ping(_) | Message::Pong(_) => continue,
                        _ => continue,
                    }
                }
                Err(TransportError::Closed)
            }
            Self::DirectTcp(tcp) => read_framed(tcp).await,
            Self::DirectUdp(udp) => udp.recv_binary().await,
        }
    }

    async fn close(self) -> Result<(), TransportError> {
        match self {
            Self::WebSocket(mut ws) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio_tungstenite::WebSocketStream::close(ws.as_mut(), None),
                )
                .await;
                Ok(())
            }
            Self::DirectTcp(mut tcp) => {
                let _ = tcp.shutdown().await;
                Ok(())
            }
            Self::DirectUdp(udp) => udp.close().await,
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
        let payload = packet.encode_payload()?;
        self.send_encrypted(&payload).await
    }

    pub async fn send_encrypted_priority(
        &mut self,
        plaintext: &[u8],
    ) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        match &mut self.stream {
            ChannelStream::DirectUdp(udp) => udp.send_priority_binary(frame).await,
            other => other.send_binary(frame).await,
        }
    }

    pub async fn send_packet_priority(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let payload = packet.encode_payload()?;
        self.send_encrypted_priority(&payload).await
    }

    pub async fn recv_packet(&mut self, timeout: Duration) -> Result<E2EPacket, TransportError> {
        let raw = self.recv_decrypted(timeout).await?;
        E2EPacket::decode_payload(&raw)
    }

    pub async fn close(self) -> Result<(), TransportError> {
        self.stream.close().await
    }

    pub fn split(self) -> (EncryptedSessionSender, EncryptedSessionReceiver) {
        let (tx_cipher, rx_cipher) = self.cipher.into_split();
        let (writer, reader) = match self.stream {
            ChannelStream::WebSocket(ws) => {
                let (sink, stream) = (*ws).split();
                (
                    ChannelWriter::WebSocket(Box::new(sink)),
                    ChannelReader::WebSocket(Box::new(stream)),
                )
            }
            ChannelStream::DirectTcp(tcp) => {
                let (read_half, write_half) = tcp.into_split();
                (
                    ChannelWriter::DirectTcp(write_half),
                    ChannelReader::DirectTcp(read_half),
                )
            }
            ChannelStream::DirectUdp(udp) => {
                let (writer, reader) = udp.split();
                (
                    ChannelWriter::DirectUdp(writer),
                    ChannelReader::DirectUdp(reader),
                )
            }
        };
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

enum ChannelWriter {
    WebSocket(Box<SplitSink<WsStream, Message>>),
    DirectTcp(OwnedWriteHalf),
    DirectUdp(UdpFrameWriter),
}

enum ChannelReader {
    WebSocket(Box<SplitStream<WsStream>>),
    DirectTcp(OwnedReadHalf),
    DirectUdp(UdpFrameReader),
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

    pub async fn send_encrypted(&mut self, plaintext: &[u8]) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        match &mut self.writer {
            ChannelWriter::WebSocket(sink) => {
                tokio::time::timeout(DATA_WRITE_TIMEOUT, sink.send(Message::Binary(frame.into())))
                    .await
                    .map_err(|_| TransportError::Timeout)?
                    .map_err(|e| TransportError::WebSocket(e.to_string()))
            }
            ChannelWriter::DirectTcp(tcp) => {
                tokio::time::timeout(DATA_WRITE_TIMEOUT, write_framed(tcp, &frame))
                    .await
                    .map_err(|_| TransportError::Timeout)?
            }
            ChannelWriter::DirectUdp(udp) => udp.send_binary(frame).await,
        }
    }

    pub async fn send_packet(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let payload = packet.encode_payload()?;
        self.send_encrypted(&payload).await
    }

    /// Sends a latency-sensitive frame over the UDP non-HOL express lane when supported,
    /// falling back transparently to the regular ordered transport on TCP/WebSocket or legacy peers.
    pub async fn send_encrypted_priority(
        &mut self,
        plaintext: &[u8],
    ) -> Result<(), TransportError> {
        let frame = self.cipher.encrypt_frame(plaintext)?;
        match &mut self.writer {
            ChannelWriter::WebSocket(sink) => {
                tokio::time::timeout(DATA_WRITE_TIMEOUT, sink.send(Message::Binary(frame.into())))
                    .await
                    .map_err(|_| TransportError::Timeout)?
                    .map_err(|e| TransportError::WebSocket(e.to_string()))
            }
            ChannelWriter::DirectTcp(tcp) => {
                tokio::time::timeout(DATA_WRITE_TIMEOUT, write_framed(tcp, &frame))
                    .await
                    .map_err(|_| TransportError::Timeout)?
            }
            ChannelWriter::DirectUdp(udp) => udp.send_priority_binary(frame).await,
        }
    }

    pub async fn send_packet_priority(&mut self, packet: &E2EPacket) -> Result<(), TransportError> {
        let payload = packet.encode_payload()?;
        self.send_encrypted_priority(&payload).await
    }

    pub async fn close(self) -> Result<(), TransportError> {
        match self.writer {
            ChannelWriter::WebSocket(mut sink) => {
                let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
                Ok(())
            }
            ChannelWriter::DirectTcp(mut tcp) => {
                let _ = tcp.shutdown().await;
                Ok(())
            }
            ChannelWriter::DirectUdp(udp) => udp.close().await,
        }
    }
}

pub struct EncryptedSessionReceiver {
    reader: ChannelReader,
    cipher: SessionRxCipher,
}

impl EncryptedSessionReceiver {
    pub async fn recv_decrypted(&mut self) -> Result<Vec<u8>, TransportError> {
        let raw = match &mut self.reader {
            ChannelReader::WebSocket(stream) => {
                let mut got = None;
                while let Some(item) = stream.next().await {
                    let msg = item.map_err(map_ws_error)?;
                    match msg {
                        Message::Binary(data) => {
                            got = Some(data.to_vec());
                            break;
                        }
                        Message::Close(_) => return Err(TransportError::Closed),
                        Message::Ping(_) | Message::Pong(_) => continue,
                        _ => continue,
                    }
                }
                got.ok_or(TransportError::Closed)?
            }
            ChannelReader::DirectTcp(tcp) => read_framed(tcp).await?,
            ChannelReader::DirectUdp(udp) => udp.recv_binary().await?,
        };
        self.cipher.decrypt_frame(&raw)
    }

    pub async fn recv_packet(&mut self) -> Result<E2EPacket, TransportError> {
        let raw = self.recv_decrypted().await?;
        E2EPacket::decode_payload(&raw)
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

pub(crate) fn map_ws_error(err: WsError) -> TransportError {
    match err {
        WsError::ConnectionClosed
        | WsError::AlreadyClosed
        | WsError::Protocol(WsProtocolError::ResetWithoutClosingHandshake) => {
            TransportError::Closed
        }
        WsError::Io(ref io_err)
            if matches!(
                io_err.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionAborted
            ) =>
        {
            TransportError::Closed
        }
        other => TransportError::WebSocket(other.to_string()),
    }
}

fn role_str(role: SessionRole) -> &'static str {
    match role {
        SessionRole::Controller => "controller",
        SessionRole::Host => "host",
    }
}

fn seq_nonce(seq: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..12].copy_from_slice(&seq.to_be_bytes());
    nonce
}

fn build_aad(session_id: &str, direction: u8, seq: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(session_id.len() + 9);
    aad.extend_from_slice(session_id.as_bytes());
    aad.push(direction);
    aad.extend_from_slice(&seq.to_be_bytes());
    aad
}

#[cfg(test)]
mod replay_window_tests {
    use super::*;

    #[test]
    fn sliding_replay_window_allows_reordering_and_blocks_replays_and_forgeries() {
        let shared = [7u8; 32];
        let ctrl_eph = [1u8; 32];
        let host_eph = [2u8; 32];
        let mut tx = SessionCipherState::derive(
            "sess-win",
            SessionRole::Controller,
            &shared,
            &ctrl_eph,
            &host_eph,
        );
        let mut rx = SessionCipherState::derive(
            "sess-win",
            SessionRole::Host,
            &shared,
            &ctrl_eph,
            &host_eph,
        );

        let f1 = tx.encrypt_frame(b"one").unwrap();
        let f2 = tx.encrypt_frame(b"two").unwrap();
        let f3 = tx.encrypt_frame(b"three").unwrap();

        // Out-of-order delivery within 128-packet window must succeed
        assert_eq!(rx.decrypt_frame(&f3).unwrap(), b"three");
        assert_eq!(rx.decrypt_frame(&f1).unwrap(), b"one");
        assert_eq!(rx.decrypt_frame(&f2).unwrap(), b"two");

        // Replay must always be rejected
        assert!(rx.decrypt_frame(&f2).is_err());

        // Forged high-sequence frame must fail and NOT advance the replay window
        let mut forged = f3.clone();
        forged[4..12].copy_from_slice(&500u64.to_be_bytes());
        assert!(rx.decrypt_frame(&forged).is_err());

        let f4 = tx.encrypt_frame(b"four").unwrap();
        assert_eq!(rx.decrypt_frame(&f4).unwrap(), b"four");

        // Advance past 200 packets: delayed frame within 2048-packet window must STILL succeed
        // (protects cross-lane UDP Express vs Data bursts from false eviction).
        let delayed = tx.encrypt_frame(b"delayed-in-window").unwrap();
        for _ in 0..200 {
            let f = tx.encrypt_frame(b"step").unwrap();
            assert_eq!(rx.decrypt_frame(&f).unwrap(), b"step");
        }
        assert_eq!(rx.decrypt_frame(&delayed).unwrap(), b"delayed-in-window");
        assert!(rx.decrypt_frame(&delayed).is_err());

        // Advance past 2048 packets and ensure old sequences outside the window are rejected
        for _ in 0..2060 {
            let f = tx.encrypt_frame(b"far").unwrap();
            assert_eq!(rx.decrypt_frame(&f).unwrap(), b"far");
        }
        assert!(rx.decrypt_frame(&f1).is_err());
    }
}
