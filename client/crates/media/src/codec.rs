use crate::{generate_test_pattern_bgra, RawFrame};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::{Read, Write};
use thiserror::Error;

const PACKET_MAGIC: &[u8; 4] = b"NDVF";
const PACKET_VERSION: u8 = 1;
const HEADER_LEN: usize = 21; // 4 magic + 1 ver + 4 width + 4 height + 8 pts_ms
const JPEG_PACKET_MAGIC: &[u8; 4] = b"NDVJ";
const JPEG_PACKET_VERSION: u8 = 2;
const JPEG_HEADER_LEN: usize = 29; // 4 magic + 1 ver + 4 src_w + 4 src_h + 4 enc_w + 4 enc_h + 8 pts_ms
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
const MAX_JPEG_PACKET_BYTES: usize = 8 * 1024 * 1024;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedJpegFrame<'a> {
    pub src_width: u32,
    pub src_height: u32,
    pub enc_width: u32,
    pub enc_height: u32,
    pub pts_ms: u64,
    pub jpeg_data: &'a [u8],
}

pub struct JpegVideoPacket;

impl JpegVideoPacket {
    /// Encodes a BGRA RawFrame as an `NDVJ` v2 packet using fast pure-Rust JPEG compression,
    /// optionally downscaling while preserving aspect ratio when `frame.width > max_width`.
    pub fn encode_bgra(
        frame: &RawFrame,
        max_width: u32,
        quality: u8,
    ) -> Result<Vec<u8>, CodecError> {
        let expected_len = (frame.width as usize)
            .checked_mul(frame.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(CodecError::FrameTooLarge)?;
        if frame.width == 0
            || frame.height == 0
            || expected_len > MAX_FRAME_BYTES
            || frame.data.len() != expected_len
        {
            return Err(CodecError::FrameTooLarge);
        }

        let (enc_w, enc_h) = if max_width > 0 && frame.width > max_width {
            let scaled_h = ((u64::from(frame.height) * u64::from(max_width))
                / u64::from(frame.width))
            .max(1) as u32;
            (max_width, scaled_h)
        } else {
            (frame.width, frame.height)
        };

        // Feed native BGRA directly to the encoder. For scaled frames, compute
        // the nearest-neighbour column mapping once, not once per row.
        let scaled;
        let pixels = if enc_w == frame.width {
            frame.data.as_slice()
        } else {
            let src_w = frame.width as usize;
            let src_h = frame.height as usize;
            let ew = enc_w as usize;
            let eh = enc_h as usize;
            let columns: Vec<_> = (0..ew).map(|x| x * src_w / ew).collect();
            let (source, _) = frame.data.as_chunks::<4>();
            let mut data = vec![0u8; ew * eh * 4];
            let (dst_pixels, _) = data.as_chunks_mut::<4>();
            for (y, dst_row) in dst_pixels.chunks_exact_mut(ew).enumerate() {
                let offset = (y * src_h / eh) * src_w;
                let row = &source[offset..offset + src_w];
                for (dst, &x) in dst_row.iter_mut().zip(columns.iter()) {
                    *dst = row[x];
                }
            }
            scaled = data;
            scaled.as_slice()
        };

        let enc_u16_w = u16::try_from(enc_w).map_err(|_| CodecError::FrameTooLarge)?;
        let enc_u16_h = u16::try_from(enc_h).map_err(|_| CodecError::FrameTooLarge)?;
        let mut jpeg_buf = Vec::with_capacity((pixels.len() / 8).max(4096));
        let encoder = jpeg_encoder::Encoder::new(&mut jpeg_buf, quality.clamp(30, 95));
        encoder
            .encode(pixels, enc_u16_w, enc_u16_h, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| CodecError::Compression(e.to_string()))?;

        Self::wrap_jpeg(
            frame.width,
            frame.height,
            enc_w,
            enc_h,
            frame.pts_ms,
            &jpeg_buf,
        )
    }

    pub fn wrap_jpeg(
        src_width: u32,
        src_height: u32,
        enc_width: u32,
        enc_height: u32,
        pts_ms: u64,
        jpeg_bytes: &[u8],
    ) -> Result<Vec<u8>, CodecError> {
        if src_width == 0
            || src_height == 0
            || enc_width == 0
            || enc_height == 0
            || jpeg_bytes.len() < 4
            || jpeg_bytes.len() > MAX_JPEG_PACKET_BYTES
        {
            return Err(CodecError::FrameTooLarge);
        }
        let mut out = Vec::with_capacity(JPEG_HEADER_LEN + jpeg_bytes.len());
        out.extend_from_slice(JPEG_PACKET_MAGIC);
        out.push(JPEG_PACKET_VERSION);
        out.extend_from_slice(&src_width.to_le_bytes());
        out.extend_from_slice(&src_height.to_le_bytes());
        out.extend_from_slice(&enc_width.to_le_bytes());
        out.extend_from_slice(&enc_height.to_le_bytes());
        out.extend_from_slice(&pts_ms.to_le_bytes());
        out.extend_from_slice(jpeg_bytes);
        Ok(out)
    }

    pub fn decode_header(packet: &[u8]) -> Result<DecodedJpegFrame<'_>, CodecError> {
        if packet.len() < JPEG_HEADER_LEN || &packet[..4] != JPEG_PACKET_MAGIC {
            return Err(CodecError::InvalidHeader);
        }
        if packet[4] != JPEG_PACKET_VERSION {
            return Err(CodecError::UnsupportedVersion(packet[4]));
        }
        let src_width = u32::from_le_bytes(packet[5..9].try_into().unwrap());
        let src_height = u32::from_le_bytes(packet[9..13].try_into().unwrap());
        let enc_width = u32::from_le_bytes(packet[13..17].try_into().unwrap());
        let enc_height = u32::from_le_bytes(packet[17..21].try_into().unwrap());
        let pts_ms = u64::from_le_bytes(packet[21..29].try_into().unwrap());
        if src_width == 0 || src_height == 0 || enc_width == 0 || enc_height == 0 {
            return Err(CodecError::FrameTooLarge);
        }
        let jpeg_data = &packet[JPEG_HEADER_LEN..];
        if jpeg_data.len() < 4 || jpeg_data.len() > MAX_JPEG_PACKET_BYTES {
            return Err(CodecError::InvalidHeader);
        }
        Ok(DecodedJpegFrame {
            src_width,
            src_height,
            enc_width,
            enc_height,
            pts_ms,
            jpeg_data,
        })
    }
}

/// Computes a fast strided FNV-1a hash over raw frame bytes to detect static screens.
pub fn frame_quick_hash(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let step = (data.len() / 2048).max(1);
    let mut idx = 0;
    while idx < data.len() {
        hash ^= u64::from(data[idx]);
        hash = hash.wrapping_mul(0x100000001b3);
        idx += step;
    }
    hash ^ (data.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_matches_rgb_reference_at_native_and_scaled_sizes() {
        let frame = generate_test_pattern_bgra(127, 71, 13);
        for width in [127, 97, 64] {
            let packet = JpegVideoPacket::encode_bgra(&frame, width, 68).unwrap();
            let decoded = JpegVideoPacket::decode_header(&packet).unwrap();
            let height = decoded.enc_height;
            let mut rgb = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let pixel = (y * frame.height / height) * frame.width + x * frame.width / width;
                    let i = pixel as usize * 4;
                    rgb.extend([frame.data[i + 2], frame.data[i + 1], frame.data[i]]);
                }
            }
            let mut reference = Vec::new();
            jpeg_encoder::Encoder::new(&mut reference, 68)
                .encode(
                    &rgb,
                    width as u16,
                    height as u16,
                    jpeg_encoder::ColorType::Rgb,
                )
                .unwrap();
            assert_eq!(decoded.jpeg_data, reference);
        }
    }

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

    #[test]
    fn jpeg_packet_encodes_downscales_and_decodes_header() {
        let mut src = TestPatternFrameSource::new(1920, 1080);
        let frame = src.capture_frame().unwrap();
        let pkt = JpegVideoPacket::encode_bgra(&frame, 960, 75).unwrap();
        assert!(pkt.len() < frame.byte_len() / 10);

        let decoded = JpegVideoPacket::decode_header(&pkt).unwrap();
        assert_eq!(decoded.src_width, 1920);
        assert_eq!(decoded.src_height, 1080);
        assert_eq!(decoded.enc_width, 960);
        assert_eq!(decoded.enc_height, 540);
        assert_eq!(decoded.pts_ms, frame.pts_ms);
        assert_eq!(&decoded.jpeg_data[..2], &[0xFF, 0xD8]);
        let n = decoded.jpeg_data.len();
        assert_eq!(&decoded.jpeg_data[n - 2..], &[0xFF, 0xD9]);
        assert_ne!(frame_quick_hash(&frame.data), 0);
    }
}
