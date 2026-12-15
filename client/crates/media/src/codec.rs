use crate::{generate_test_pattern_bgra, RawFrame};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::{Read, Write};
use thiserror::Error;

const PACKET_MAGIC: &[u8; 4] = b"NDVF";
const PACKET_VERSION: u8 = 1;
const HEADER_LEN: usize = 21; // 4 magic + 1 ver + 4 width + 4 height + 8 pts_ms
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("invalid video packet header")]
    InvalidHeader,
    #[error("unsupported video packet version: {0}")]
    UnsupportedVersion(u8),
    #[error("video frame dimensions exceed limit")]
    FrameTooLarge,
    #[error("compression error: {0}")]
    Compression(String),
    #[error("decompressed length mismatch: expected {expected}, got {actual}")]
    LengthMismatch { expected: usize, actual: usize },
}

pub trait FrameSource {
    fn capture_frame(&mut self) -> Result<RawFrame, String>;
    fn stop(&mut self);
}

#[derive(Debug)]
pub struct TestPatternFrameSource {
    width: u32,
    height: u32,
    frame_idx: u64,
    active: bool,
}

impl TestPatternFrameSource {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            frame_idx: 0,
            active: true,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

impl FrameSource for TestPatternFrameSource {
    fn capture_frame(&mut self) -> Result<RawFrame, String> {
        if !self.active {
            return Err("frame source stopped".to_string());
        }
        let frame = generate_test_pattern_bgra(self.width, self.height, self.frame_idx);
        self.frame_idx += 1;
        Ok(frame)
    }

    fn stop(&mut self) {
        self.active = false;
    }
}

pub struct VideoFramePacket;

impl VideoFramePacket {
    /// Encodes a BGRA RawFrame using pure-Rust fast zlib compression.
    pub fn encode(frame: &RawFrame) -> Result<Vec<u8>, CodecError> {
        let expected_len = (frame.width as usize)
            .checked_mul(frame.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(CodecError::FrameTooLarge)?;
        if expected_len > MAX_FRAME_BYTES || frame.data.len() != expected_len {
            return Err(CodecError::FrameTooLarge);
        }

        let mut encoder =
            ZlibEncoder::new(Vec::with_capacity(expected_len / 4), Compression::fast());
        encoder
            .write_all(&frame.data)
            .map_err(|e| CodecError::Compression(e.to_string()))?;
        let compressed = encoder
            .finish()
            .map_err(|e| CodecError::Compression(e.to_string()))?;

        let mut out = Vec::with_capacity(HEADER_LEN + compressed.len());
        out.extend_from_slice(PACKET_MAGIC);
        out.push(PACKET_VERSION);
        out.extend_from_slice(&frame.width.to_le_bytes());
        out.extend_from_slice(&frame.height.to_le_bytes());
        out.extend_from_slice(&frame.pts_ms.to_le_bytes());
        out.extend_from_slice(&compressed);
        Ok(out)
    }

    pub fn decode(packet: &[u8]) -> Result<RawFrame, CodecError> {
        if packet.len() < HEADER_LEN || &packet[..4] != PACKET_MAGIC {
            return Err(CodecError::InvalidHeader);
        }
        if packet[4] != PACKET_VERSION {
            return Err(CodecError::UnsupportedVersion(packet[4]));
        }
        let width = u32::from_le_bytes(packet[5..9].try_into().unwrap());
        let height = u32::from_le_bytes(packet[9..13].try_into().unwrap());
        let pts_ms = u64::from_le_bytes(packet[13..21].try_into().unwrap());

        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(CodecError::FrameTooLarge)?;
        if expected_len == 0 || expected_len > MAX_FRAME_BYTES {
            return Err(CodecError::FrameTooLarge);
        }

        let mut decoder = ZlibDecoder::new(&packet[HEADER_LEN..]);
        let mut data = Vec::with_capacity(expected_len);
        decoder
            .read_to_end(&mut data)
            .map_err(|e| CodecError::Compression(e.to_string()))?;
        if data.len() != expected_len {
            return Err(CodecError::LengthMismatch {
                expected: expected_len,
                actual: data.len(),
            });
        }
        Ok(RawFrame {
            width,
            height,
            pts_ms,
            data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossless_round_trip_and_compression() {
        let mut src = TestPatternFrameSource::new(1280, 720);
        let frame = src.capture_frame().unwrap();
        let raw_len = frame.byte_len();
        let pkt = VideoFramePacket::encode(&frame).unwrap();
        assert!(
            pkt.len() < raw_len,
            "expected compressed packet {} < raw {}",
            pkt.len(),
            raw_len
        );
        let decoded = VideoFramePacket::decode(&pkt).unwrap();
        assert_eq!(decoded, frame);

        src.stop();
        assert!(!src.is_active());
        assert!(src.capture_frame().is_err());
    }

    #[test]
    fn rejects_corrupt_or_bad_header_packets() {
        assert_eq!(
            VideoFramePacket::decode(b"BAD!"),
            Err(CodecError::InvalidHeader)
        );
        let mut bad_ver = vec![0u8; HEADER_LEN];
        bad_ver[..4].copy_from_slice(PACKET_MAGIC);
        bad_ver[4] = 99;
        assert_eq!(
            VideoFramePacket::decode(&bad_ver),
            Err(CodecError::UnsupportedVersion(99))
        );
    }
}
