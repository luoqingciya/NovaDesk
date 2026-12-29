use super::packet::E2EPacket;
use crate::TransportError;
use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, Tag};
use hkdf::Hkdf;
use novadesk_domain::{DeviceId, SessionRole};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(crate) const DATA_MAGIC: &[u8; 4] = b"NDDF";
pub(crate) const DATA_HEADER_LEN: usize = 12; // 4B magic + 8B seq
const AEAD_TAG_LEN: usize = 16;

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

enum AadBuf {
    Stack([u8; 128], usize),
    Heap(Vec<u8>),
}

impl AadBuf {
    fn build(session_id: &str, direction: u8, seq: u64) -> Self {
        let sid = session_id.as_bytes();
        let total = sid.len() + 9;
        if total <= 128 {
            let mut buf = [0u8; 128];
            buf[..sid.len()].copy_from_slice(sid);
            buf[sid.len()] = direction;
            buf[sid.len() + 1..total].copy_from_slice(&seq.to_be_bytes());
            Self::Stack(buf, total)
        } else {
            let mut buf = Vec::with_capacity(total);
            buf.extend_from_slice(sid);
            buf.push(direction);
            buf.extend_from_slice(&seq.to_be_bytes());
            Self::Heap(buf)
        }
    }

    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Stack(buf, len) => &buf[..*len],
            Self::Heap(buf) => buf.as_slice(),
        }
    }
}

fn seq_nonce(seq: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..12].copy_from_slice(&seq.to_be_bytes());
    nonce
}

#[derive(Clone)]
pub struct SessionCipherState {
    tx: SessionTxCipher,
    rx: SessionRxCipher,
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
            tx: SessionTxCipher {
                session_id: session_id.to_string(),
                role,
                tx_cipher,
                tx_seq: 1,
                short_auth_code,
            },
            rx: SessionRxCipher {
                session_id: session_id.to_string(),
                role,
                rx_cipher,
                rx_window: ReplayWindow::default(),
            },
        }
    }

    pub fn short_auth_code(&self) -> &str {
        self.tx.short_auth_code()
    }

    pub fn encrypt_frame(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, TransportError> {
        self.tx.encrypt_frame(plaintext)
    }

    pub(crate) fn encrypt_packet(&mut self, packet: &E2EPacket) -> Result<Vec<u8>, TransportError> {
        self.tx.encrypt_packet(packet)
    }

    pub fn decrypt_frame(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        self.rx.decrypt_frame(frame)
    }

    pub(crate) fn decrypt_packet_owned(
        &mut self,
        frame: Vec<u8>,
    ) -> Result<E2EPacket, TransportError> {
        self.rx.decrypt_packet_owned(frame)
    }

    pub fn into_split(self) -> (SessionTxCipher, SessionRxCipher) {
        (self.tx, self.rx)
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

    fn next_seq(&mut self) -> Result<u64, TransportError> {
        let seq = self.tx_seq;
        self.tx_seq = self
            .tx_seq
            .checked_add(1)
            .ok_or_else(|| TransportError::AeadError("sequence overflow".to_string()))?;
        Ok(seq)
    }

    fn seal_prepared_frame(&self, seq: u64, frame: &mut Vec<u8>) -> Result<(), TransportError> {
        let dir_byte: u8 = match self.role {
            SessionRole::Controller => 1,
            SessionRole::Host => 2,
        };
        let nonce_bytes = seq_nonce(seq);
        let aad = AadBuf::build(&self.session_id, dir_byte, seq);
        let tag = self
            .tx_cipher
            .encrypt_in_place_detached(
                Nonce::from_slice(&nonce_bytes),
                aad.as_slice(),
                &mut frame[DATA_HEADER_LEN..],
            )
            .map_err(|e| TransportError::AeadError(e.to_string()))?;
        frame.extend_from_slice(&tag);
        Ok(())
    }

    pub fn encrypt_frame(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, TransportError> {
        let seq = self.next_seq()?;
        let mut frame = Vec::with_capacity(DATA_HEADER_LEN + plaintext.len() + AEAD_TAG_LEN);
        frame.extend_from_slice(DATA_MAGIC);
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(plaintext);
        self.seal_prepared_frame(seq, &mut frame)?;
        Ok(frame)
    }

    /// Encodes and encrypts an `E2EPacket` in a single allocation without an intermediate payload buffer.
    pub(crate) fn encrypt_packet(&mut self, packet: &E2EPacket) -> Result<Vec<u8>, TransportError> {
        let mut frame =
            Vec::with_capacity(DATA_HEADER_LEN + packet.estimated_encoded_len() + AEAD_TAG_LEN);
        frame.extend_from_slice(DATA_MAGIC);
        frame.extend_from_slice(&0u64.to_be_bytes());
        packet.encode_payload_into(&mut frame)?;
        // Advance sequence number only after encoding succeeds so serialization errors cannot skip seqs.
        let seq = self.next_seq()?;
        frame[4..DATA_HEADER_LEN].copy_from_slice(&seq.to_be_bytes());
        self.seal_prepared_frame(seq, &mut frame)?;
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
    fn parse_and_check_header(&self, frame: &[u8]) -> Result<u64, TransportError> {
        if frame.len() < DATA_HEADER_LEN + AEAD_TAG_LEN || &frame[..4] != DATA_MAGIC {
            return Err(TransportError::AeadError(
                "invalid frame header".to_string(),
            ));
        }
        let seq = u64::from_be_bytes(frame[4..DATA_HEADER_LEN].try_into().unwrap());
        self.rx_window.check(seq)?;
        Ok(seq)
    }

    pub fn decrypt_frame(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        let seq = self.parse_and_check_header(frame)?;
        let peer_dir: u8 = match self.role {
            SessionRole::Controller => 2,
            SessionRole::Host => 1,
        };
        let nonce_bytes = seq_nonce(seq);
        let aad = AadBuf::build(&self.session_id, peer_dir, seq);
        let ct_end = frame.len() - AEAD_TAG_LEN;
        let tag = Tag::from_slice(&frame[ct_end..]);
        let mut out = frame[DATA_HEADER_LEN..ct_end].to_vec();
        // Authenticate BEFORE mutating the replay window so forged high-seq packets cannot DoS.
        self.rx_cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce_bytes),
                aad.as_slice(),
                &mut out,
                tag,
            )
            .map_err(|e| TransportError::AeadError(e.to_string()))?;
        self.rx_window.record(seq);
        Ok(out)
    }

    /// Decrypts an owned frame buffer in-place, returning the plaintext length starting at `DATA_HEADER_LEN`.
    pub(crate) fn decrypt_frame_in_place(
        &mut self,
        frame: &mut [u8],
    ) -> Result<usize, TransportError> {
        let seq = self.parse_and_check_header(frame)?;
        let peer_dir: u8 = match self.role {
            SessionRole::Controller => 2,
            SessionRole::Host => 1,
        };
        let nonce_bytes = seq_nonce(seq);
        let aad = AadBuf::build(&self.session_id, peer_dir, seq);
        let ct_end = frame.len() - AEAD_TAG_LEN;
        let (head_and_ct, tag_slice) = frame.split_at_mut(ct_end);
        let tag = Tag::from_slice(tag_slice);
        self.rx_cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce_bytes),
                aad.as_slice(),
                &mut head_and_ct[DATA_HEADER_LEN..],
                tag,
            )
            .map_err(|e| TransportError::AeadError(e.to_string()))?;
        self.rx_window.record(seq);
        Ok(ct_end - DATA_HEADER_LEN)
    }

    pub(crate) fn decrypt_packet_owned(
        &mut self,
        mut frame: Vec<u8>,
    ) -> Result<E2EPacket, TransportError> {
        let pt_len = self.decrypt_frame_in_place(&mut frame)?;
        E2EPacket::decode_payload_in_place(frame, DATA_HEADER_LEN, pt_len)
    }

    pub(crate) fn decrypt_packet_slice(
        &mut self,
        frame: &[u8],
    ) -> Result<E2EPacket, TransportError> {
        let pt = self.decrypt_frame(frame)?;
        E2EPacket::decode_payload_in_place(pt, 0, frame.len() - DATA_HEADER_LEN - AEAD_TAG_LEN)
    }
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

    #[test]
    fn in_place_packet_round_trip_matches_slice_encode_decode() {
        let shared = [9u8; 32];
        let ctrl_eph = [3u8; 32];
        let host_eph = [4u8; 32];
        let mut tx = SessionCipherState::derive(
            "sess-inplace",
            SessionRole::Controller,
            &shared,
            &ctrl_eph,
            &host_eph,
        );
        let mut rx = SessionCipherState::derive(
            "sess-inplace",
            SessionRole::Host,
            &shared,
            &ctrl_eph,
            &host_eph,
        );
        let pkt = E2EPacket::Video(vec![0xab, 0xcd, 0xef, 1, 2, 3]);
        let enc = tx.encrypt_packet(&pkt).unwrap();
        let dec = rx.decrypt_packet_owned(enc).unwrap();
        assert_eq!(dec, pkt);
    }
}
