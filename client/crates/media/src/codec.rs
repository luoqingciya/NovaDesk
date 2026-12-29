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
pub const TILE_DIFF_MAGIC: &[u8; 4] = b"NDVT";
const TILE_SIZE: usize = 64;
const MAX_FRAME_BYTES: usize = 128 * 1024 * 1024;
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

        let decoder = ZlibDecoder::new(&packet[HEADER_LEN..]);
        let mut data = Vec::with_capacity(expected_len.min(4 * 1024 * 1024));
        decoder
            .take(expected_len as u64 + 1)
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
        let mut out = Vec::with_capacity(JPEG_HEADER_LEN + (pixels.len() / 8).max(4096));
        out.resize(JPEG_HEADER_LEN, 0);
        let encoder = jpeg_encoder::Encoder::new(&mut out, quality.clamp(30, 95));
        encoder
            .encode(pixels, enc_u16_w, enc_u16_h, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| CodecError::Compression(e.to_string()))?;

        let jpeg_len = out.len() - JPEG_HEADER_LEN;
        if !(4..=MAX_JPEG_PACKET_BYTES).contains(&jpeg_len) {
            return Err(CodecError::FrameTooLarge);
        }
        out[0..4].copy_from_slice(JPEG_PACKET_MAGIC);
        out[4] = JPEG_PACKET_VERSION;
        out[5..9].copy_from_slice(&frame.width.to_le_bytes());
        out[9..13].copy_from_slice(&frame.height.to_le_bytes());
        out[13..17].copy_from_slice(&enc_w.to_le_bytes());
        out[17..21].copy_from_slice(&enc_h.to_le_bytes());
        out[21..29].copy_from_slice(&frame.pts_ms.to_le_bytes());
        Ok(out)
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

/// Output of `JpegEncodeScratch::encode_incremental`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodedJpeg {
    /// Identical scaled pixels compared to the previously transmitted frame.
    Static,
    /// Full JPEG image bytes (SOI..EOI) for the entire frame.
    FullJpeg {
        enc_width: u32,
        enc_height: u32,
        jpeg_bytes: Vec<u8>,
    },
    /// Incremental `NDVT` tile-diff payload containing only changed rectangular patches.
    TileDiff {
        enc_width: u32,
        enc_height: u32,
        payload: Vec<u8>,
    },
}

/// Decoded patch inside an `NDVT` tile-diff packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedTilePatch<'a> {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub jpeg_data: &'a [u8],
}

/// Decoded `NDVT` tile-diff packet header + patch slices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedTileDiff<'a> {
    pub enc_width: u16,
    pub enc_height: u16,
    pub patches: Vec<DecodedTilePatch<'a>>,
}

/// Decodes an `NDVT` incremental tile-diff payload for validation or testing.
pub fn decode_tile_diff(payload: &[u8]) -> Result<DecodedTileDiff<'_>, CodecError> {
    if payload.len() < 10 || &payload[..4] != TILE_DIFF_MAGIC {
        return Err(CodecError::InvalidHeader);
    }
    let enc_width = u16::from_le_bytes([payload[4], payload[5]]);
    let enc_height = u16::from_le_bytes([payload[6], payload[7]]);
    let count = usize::from(u16::from_le_bytes([payload[8], payload[9]]));
    if enc_width == 0 || enc_height == 0 || count == 0 || count > 256 {
        return Err(CodecError::InvalidHeader);
    }
    let mut pos = 10usize;
    let mut patches = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 12 > payload.len() {
            return Err(CodecError::InvalidHeader);
        }
        let x = u16::from_le_bytes([payload[pos], payload[pos + 1]]);
        let y = u16::from_le_bytes([payload[pos + 2], payload[pos + 3]]);
        let width = u16::from_le_bytes([payload[pos + 4], payload[pos + 5]]);
        let height = u16::from_le_bytes([payload[pos + 6], payload[pos + 7]]);
        let jpeg_len = u32::from_le_bytes(payload[pos + 8..pos + 12].try_into().unwrap()) as usize;
        pos += 12;
        let end_pos = pos.checked_add(jpeg_len).ok_or(CodecError::InvalidHeader)?;
        if width == 0
            || height == 0
            || u32::from(x) + u32::from(width) > u32::from(enc_width)
            || u32::from(y) + u32::from(height) > u32::from(enc_height)
            || jpeg_len < 4
            || end_pos > payload.len()
        {
            return Err(CodecError::InvalidHeader);
        }
        patches.push(DecodedTilePatch {
            x,
            y,
            width,
            height,
            jpeg_data: &payload[pos..end_pos],
        });
        pos = end_pos;
    }
    if pos != payload.len() {
        return Err(CodecError::InvalidHeader);
    }
    Ok(DecodedTileDiff {
        enc_width,
        enc_height,
        patches,
    })
}

#[derive(Default)]
struct BilinearScratch {
    x_map: Vec<(u32, u32, u16)>,
    x_map_key: (usize, usize),
    h_row_a: Vec<[u16; 4]>,
    h_row_b: Vec<[u16; 4]>,
}

/// Fast bit-exact separable bilinear BGRA downscaler using two L1-resident horizontal
/// row buffers (`[u16; 4]`) so overlapping source rows are filtered once and the
/// vertical blend auto-vectorizes cleanly with zero per-frame heap allocations.
fn downscale_bgra_bilinear_into(
    src: &[u8],
    src_dims: (usize, usize),
    dst: &mut Vec<u8>,
    dst_dims: (usize, usize),
    scratch: &mut BilinearScratch,
) {
    let (src_w, src_h) = src_dims;
    let (dst_w, dst_h) = dst_dims;
    dst.resize(dst_w * dst_h * 4, 0);
    let max_x = src_w.saturating_sub(1);
    let max_y = src_h.saturating_sub(1);
    if scratch.x_map_key != (src_w, dst_w) || scratch.x_map.len() != dst_w {
        scratch.x_map.clear();
        scratch.x_map.reserve(dst_w);
        for x in 0..dst_w {
            let fx = if dst_w > 1 {
                (x as u64 * (max_x as u64) * 256) / ((dst_w - 1) as u64)
            } else {
                0
            };
            let x0 = (fx >> 8) as u32;
            let x1 = (x0 + 1).min(max_x as u32);
            let wx = (fx & 0xFF) as u16;
            scratch.x_map.push((x0, x1, wx));
        }
        scratch.x_map_key = (src_w, dst_w);
    }

    scratch.h_row_a.resize(dst_w, [0; 4]);
    scratch.h_row_b.resize(dst_w, [0; 4]);
    let x_map = scratch.x_map.as_slice();
    let h_row_a = scratch.h_row_a.as_mut_slice();
    let h_row_b = scratch.h_row_b.as_mut_slice();
    let mut cached_a: Option<usize> = None;
    let mut cached_b: Option<usize> = None;

    let filter_row = |src_y: usize, out: &mut [[u16; 4]]| {
        let (row, _) = src[src_y * src_w * 4..(src_y + 1) * src_w * 4].as_chunks::<4>();
        for (dst_px, &(x0, x1, wx)) in out.iter_mut().zip(x_map.iter()) {
            let inv_wx = 256 - wx;
            let p0 = row[x0 as usize];
            let p1 = row[x1 as usize];
            dst_px[0] = u16::from(p0[0]) * inv_wx + u16::from(p1[0]) * wx;
            dst_px[1] = u16::from(p0[1]) * inv_wx + u16::from(p1[1]) * wx;
            dst_px[2] = u16::from(p0[2]) * inv_wx + u16::from(p1[2]) * wx;
            dst_px[3] = 0;
        }
    };

    for y in 0..dst_h {
        let fy = if dst_h > 1 {
            (y as u64 * (max_y as u64) * 256) / ((dst_h - 1) as u64)
        } else {
            0
        };
        let y0 = (fy >> 8) as usize;
        let y1 = (y0 + 1).min(max_y);
        let wy = (fy & 0xFF) as u32;
        let inv_wy = 256 - wy;

        // Reuse horizontally filtered rows when y0 matches the previous row's y0 or y1.
        let (r0_is_a, r1_is_a) = if y0 == y1 || wy == 0 {
            if cached_a == Some(y0) {
                (true, true)
            } else if cached_b == Some(y0) {
                (false, false)
            } else {
                filter_row(y0, h_row_a);
                cached_a = Some(y0);
                (true, true)
            }
        } else if cached_a == Some(y0) {
            if cached_b != Some(y1) {
                filter_row(y1, h_row_b);
                cached_b = Some(y1);
            }
            (true, false)
        } else if cached_b == Some(y0) {
            if cached_a != Some(y1) {
                filter_row(y1, h_row_a);
                cached_a = Some(y1);
            }
            (false, true)
        } else if cached_a == Some(y1) {
            filter_row(y0, h_row_b);
            cached_b = Some(y0);
            (false, true)
        } else if cached_b == Some(y1) {
            filter_row(y0, h_row_a);
            cached_a = Some(y0);
            (true, false)
        } else {
            filter_row(y0, h_row_a);
            filter_row(y1, h_row_b);
            cached_a = Some(y0);
            cached_b = Some(y1);
            (true, false)
        };

        let dst_row = &mut dst[y * dst_w * 4..(y + 1) * dst_w * 4];
        let (dst_pixels, _) = dst_row.as_chunks_mut::<4>();

        if r0_is_a == r1_is_a {
            let r0: &[[u16; 4]] = if r0_is_a { h_row_a } else { h_row_b };
            for (dst_px, &p0) in dst_pixels.iter_mut().zip(r0.iter()) {
                dst_px[0] = ((u32::from(p0[0]) + 128) >> 8) as u8;
                dst_px[1] = ((u32::from(p0[1]) + 128) >> 8) as u8;
                dst_px[2] = ((u32::from(p0[2]) + 128) >> 8) as u8;
                dst_px[3] = 255;
            }
        } else {
            let (r0, r1): (&[[u16; 4]], &[[u16; 4]]) = if r0_is_a {
                (h_row_a, h_row_b)
            } else {
                (h_row_b, h_row_a)
            };
            for ((dst_px, &p0), &p1) in dst_pixels.iter_mut().zip(r0.iter()).zip(r1.iter()) {
                dst_px[0] =
                    ((u32::from(p0[0]) * inv_wy + u32::from(p1[0]) * wy + 32768) >> 16) as u8;
                dst_px[1] =
                    ((u32::from(p0[1]) * inv_wy + u32::from(p1[1]) * wy + 32768) >> 16) as u8;
                dst_px[2] =
                    ((u32::from(p0[2]) * inv_wy + u32::from(p1[2]) * wy + 32768) >> 16) as u8;
                dst_px[3] = 255;
            }
        }
    }
}

/// Reusable scratch buffers + previous-frame cache for smooth bilinear downscaling
/// and `NDVT` tile-diff incremental JPEG encoding without per-frame heap churn.
#[derive(Default)]
pub struct JpegEncodeScratch {
    scaled: Vec<u8>,
    prev_scaled: Vec<u8>,
    prev_dims: (u32, u32),
    prev_quality: u8,
    bilinear: BilinearScratch,
    runs_buf: Vec<(usize, usize, usize, usize)>,
    merged_buf: Vec<(usize, usize, usize, usize)>,
    tile_buf: Vec<u8>,
    jpeg_buf: Vec<u8>,
}

impl JpegEncodeScratch {
    pub fn reset(&mut self) {
        self.prev_dims = (0, 0);
        self.prev_scaled.clear();
    }

    pub fn encode_incremental(
        &mut self,
        frame: &RawFrame,
        max_width: u32,
        quality: u8,
        allow_tile_diff: bool,
        force_full: bool,
    ) -> Result<EncodedJpeg, CodecError> {
        self.encode_incremental_with_prefix(
            frame,
            max_width,
            quality,
            allow_tile_diff,
            force_full,
            0,
        )
    }

    /// Encodes incrementally while reserving `prefix_len` leading zero bytes inside the
    /// returned `FullJpeg::jpeg_bytes` or `TileDiff::payload` buffer so callers (such as
    /// `NDS1` packet framing) can write their header in-place with zero extra allocation/copy.
    pub fn encode_incremental_with_prefix(
        &mut self,
        frame: &RawFrame,
        max_width: u32,
        quality: u8,
        allow_tile_diff: bool,
        force_full: bool,
        prefix_len: usize,
    ) -> Result<EncodedJpeg, CodecError> {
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
        let enc_u16_w = u16::try_from(enc_w).map_err(|_| CodecError::FrameTooLarge)?;
        let enc_u16_h = u16::try_from(enc_h).map_err(|_| CodecError::FrameTooLarge)?;
        let quality = quality.clamp(30, 95);

        let cur_pixels: &[u8] = if enc_w == frame.width && enc_h == frame.height {
            frame.data.as_slice()
        } else {
            downscale_bgra_bilinear_into(
                &frame.data,
                (frame.width as usize, frame.height as usize),
                &mut self.scaled,
                (enc_w as usize, enc_h as usize),
                &mut self.bilinear,
            );
            self.scaled.as_slice()
        };

        let ew = enc_w as usize;
        let eh = enc_h as usize;
        let stride = ew * 4;
        let same_shape =
            self.prev_dims == (enc_w, enc_h) && self.prev_scaled.len() == cur_pixels.len();

        // Only force a full JPEG when quality increases (upgrading visual sharpness);
        // degrading quality under congestion must not trigger a bandwidth spike on static screens.
        let quality_compatible = quality <= self.prev_quality;
        if allow_tile_diff && !force_full && same_shape && quality_compatible {
            let tiles_x = ew.div_ceil(TILE_SIZE);
            let tiles_y = eh.div_ceil(TILE_SIZE);
            self.runs_buf.clear();
            let mut dirty_pixels = 0usize;

            for ty in 0..tiles_y {
                let y0 = ty * TILE_SIZE;
                let th = (eh - y0).min(TILE_SIZE);
                let mut run_start: Option<usize> = None;

                for tx in 0..tiles_x {
                    let x0 = tx * TILE_SIZE;
                    let tw = (ew - x0).min(TILE_SIZE);
                    let mut dirty = false;
                    for row in y0..y0 + th {
                        let off = row * stride + x0 * 4;
                        let end = off + tw * 4;
                        if cur_pixels[off..end] != self.prev_scaled[off..end] {
                            dirty = true;
                            break;
                        }
                    }
                    if dirty {
                        if run_start.is_none() {
                            run_start = Some(x0);
                        }
                    } else if let Some(rx) = run_start.take() {
                        let rw = x0 - rx;
                        dirty_pixels += rw * th;
                        self.runs_buf.push((rx, y0, rw, th));
                    }
                }
                if let Some(rx) = run_start.take() {
                    let rw = ew - rx;
                    dirty_pixels += rw * th;
                    self.runs_buf.push((rx, y0, rw, th));
                }
            }

            if dirty_pixels == 0 {
                return Ok(EncodedJpeg::Static);
            }

            // Vertically coalesce adjacent dirty tile strips that share the exact same
            // horizontal span `(rx, rw)` to cut JPEG header overhead and frontend decode calls.
            self.merged_buf.clear();
            for &(rx, ry, rw, rh) in &self.runs_buf {
                if let Some(prev) = self
                    .merged_buf
                    .iter_mut()
                    .rev()
                    .find(|m| m.0 == rx && m.2 == rw && m.1 + m.3 == ry && m.3 + rh <= 256)
                {
                    prev.3 += rh;
                } else {
                    self.merged_buf.push((rx, ry, rw, rh));
                }
            }

            let total_pixels = ew * eh;
            if dirty_pixels * 100 <= total_pixels * 45 && self.merged_buf.len() <= 64 {
                let mut payload =
                    Vec::with_capacity(prefix_len + 10 + self.merged_buf.len() * 1024);
                payload.resize(prefix_len, 0);
                payload.extend_from_slice(TILE_DIFF_MAGIC);
                payload.extend_from_slice(&enc_u16_w.to_le_bytes());
                payload.extend_from_slice(&enc_u16_h.to_le_bytes());
                payload.extend_from_slice(&(self.merged_buf.len() as u16).to_le_bytes());

                for idx in 0..self.merged_buf.len() {
                    let (rx, ry, rw, rh) = self.merged_buf[idx];
                    self.tile_buf.clear();
                    self.tile_buf.reserve(rw * rh * 4);
                    for row in ry..ry + rh {
                        let off = row * stride + rx * 4;
                        let end = off + rw * 4;
                        self.tile_buf.extend_from_slice(&cur_pixels[off..end]);
                    }
                    self.jpeg_buf.clear();
                    let encoder = jpeg_encoder::Encoder::new(&mut self.jpeg_buf, quality);
                    if let Err(e) = encoder.encode(
                        &self.tile_buf,
                        rw as u16,
                        rh as u16,
                        jpeg_encoder::ColorType::Bgra,
                    ) {
                        self.reset();
                        return Err(CodecError::Compression(e.to_string()));
                    }
                    payload.extend_from_slice(&(rx as u16).to_le_bytes());
                    payload.extend_from_slice(&(ry as u16).to_le_bytes());
                    payload.extend_from_slice(&(rw as u16).to_le_bytes());
                    payload.extend_from_slice(&(rh as u16).to_le_bytes());
                    payload.extend_from_slice(&(self.jpeg_buf.len() as u32).to_le_bytes());
                    payload.extend_from_slice(&self.jpeg_buf);
                }
                if payload.len() - prefix_len <= MAX_JPEG_PACKET_BYTES {
                    for &(rx, ry, rw, rh) in &self.merged_buf {
                        for row in ry..ry + rh {
                            let off = row * stride + rx * 4;
                            let end = off + rw * 4;
                            self.prev_scaled[off..end].copy_from_slice(&cur_pixels[off..end]);
                        }
                    }
                    return Ok(EncodedJpeg::TileDiff {
                        enc_width: enc_w,
                        enc_height: enc_h,
                        payload,
                    });
                }
            }
        } else if !force_full && same_shape && quality_compatible && self.prev_scaled == cur_pixels
        {
            return Ok(EncodedJpeg::Static);
        }

        let mut out = Vec::with_capacity(prefix_len + (cur_pixels.len() / 8).max(4096));
        out.resize(prefix_len, 0);
        let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
        encoder
            .encode(
                cur_pixels,
                enc_u16_w,
                enc_u16_h,
                jpeg_encoder::ColorType::Bgra,
            )
            .map_err(|e| CodecError::Compression(e.to_string()))?;

        self.prev_scaled.clear();
        self.prev_scaled.extend_from_slice(cur_pixels);
        self.prev_dims = (enc_w, enc_h);
        self.prev_quality = quality;

        Ok(EncodedJpeg::FullJpeg {
            enc_width: enc_w,
            enc_height: enc_h,
            jpeg_bytes: out,
        })
    }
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

    #[test]
    fn incremental_tile_diff_skips_static_and_cuts_partial_update_bandwidth() {
        let mut scratch = JpegEncodeScratch::default();
        let mut frame = generate_test_pattern_bgra(1280, 720, 1);

        // First frame must be a full JPEG
        let first = scratch
            .encode_incremental(&frame, 1280, 72, true, false)
            .unwrap();
        let full_len = match first {
            EncodedJpeg::FullJpeg {
                enc_width,
                enc_height,
                jpeg_bytes,
            } => {
                assert_eq!((enc_width, enc_height), (1280, 720));
                jpeg_bytes.len()
            }
            other => panic!("expected FullJpeg on first frame, got {other:?}"),
        };

        // Identical second frame returns Static (0 bytes)
        assert_eq!(
            scratch
                .encode_incremental(&frame, 1280, 72, true, false)
                .unwrap(),
            EncodedJpeg::Static
        );

        // Modify a small 40x24 caret/text region inside one 64x64 tile
        for y in 100..124usize {
            for x in 200..240usize {
                let off = (y * 1280 + x) * 4;
                frame.data[off] ^= 0xFF;
                frame.data[off + 1] ^= 0x7F;
                frame.data[off + 2] ^= 0x3F;
            }
        }
        let diff = scratch
            .encode_incremental(&frame, 1280, 72, true, false)
            .unwrap();
        match diff {
            EncodedJpeg::TileDiff {
                enc_width,
                enc_height,
                payload,
            } => {
                assert_eq!((enc_width, enc_height), (1280, 720));
                assert!(
                    payload.len() * 5 < full_len,
                    "expected >80% reduction: tile_diff={} vs full={}",
                    payload.len(),
                    full_len
                );
                let parsed = decode_tile_diff(&payload).unwrap();
                assert_eq!((parsed.enc_width, parsed.enc_height), (1280, 720));
                assert_eq!(parsed.patches.len(), 1);
                let p = &parsed.patches[0];
                assert_eq!(&p.jpeg_data[..2], &[0xFF, 0xD8]);
                assert_eq!(&p.jpeg_data[p.jpeg_data.len() - 2..], &[0xFF, 0xD9]);
            }
            other => panic!("expected TileDiff on small region update, got {other:?}"),
        }

        // Next identical frame is Static again (prev_scaled was updated in-place)
        assert_eq!(
            scratch
                .encode_incremental(&frame, 1280, 72, true, false)
                .unwrap(),
            EncodedJpeg::Static
        );

        // Large screen change (>45%) falls back to FullJpeg cleanly
        let next_full = generate_test_pattern_bgra(1280, 720, 99);
        assert!(matches!(
            scratch
                .encode_incremental(&next_full, 1280, 72, true, false)
                .unwrap(),
            EncodedJpeg::FullJpeg { .. }
        ));
    }

    #[test]
    fn incremental_tile_diff_merges_vertically_adjacent_strips() {
        let mut scratch = JpegEncodeScratch::default();
        let mut frame = generate_test_pattern_bgra(640, 360, 5);
        assert!(matches!(
            scratch
                .encode_incremental(&frame, 640, 72, true, false)
                .unwrap(),
            EncodedJpeg::FullJpeg { .. }
        ));
        // Modify a 40x160 vertical region spanning 3 consecutive 64px tile rows at the same x span.
        for y in 64..220usize {
            for x in 128..168usize {
                let off = (y * 640 + x) * 4;
                frame.data[off] ^= 0xAA;
            }
        }
        let diff = scratch
            .encode_incremental(&frame, 640, 72, true, false)
            .unwrap();
        let EncodedJpeg::TileDiff { payload, .. } = diff else {
            panic!("expected TileDiff");
        };
        let parsed = decode_tile_diff(&payload).unwrap();
        // Adjacent rows sharing (x=128, w=64) must coalesce into a single vertical patch (h=192).
        assert_eq!(parsed.patches.len(), 1);
        assert_eq!(parsed.patches[0].x, 128);
        assert_eq!(parsed.patches[0].y, 64);
        assert_eq!(parsed.patches[0].width, 64);
        assert_eq!(parsed.patches[0].height, 192);
    }

    #[test]
    fn separable_bilinear_matches_2d_reference_exactly() {
        for (src_w, src_h, dst_w, dst_h) in [
            (1920, 1080, 1280, 720),
            (321, 181, 197, 111),
            (128, 72, 64, 36),
            (17, 13, 1, 1),
        ] {
            let frame = generate_test_pattern_bgra(src_w, src_h, 7);
            let mut dst = Vec::new();
            let mut scratch = BilinearScratch::default();
            downscale_bgra_bilinear_into(
                &frame.data,
                (src_w as usize, src_h as usize),
                &mut dst,
                (dst_w, dst_h),
                &mut scratch,
            );
            let max_x = (src_w as usize).saturating_sub(1);
            let max_y = (src_h as usize).saturating_sub(1);
            for y in 0..dst_h {
                let fy = if dst_h > 1 {
                    (y as u64 * max_y as u64 * 256) / ((dst_h - 1) as u64)
                } else {
                    0
                };
                let y0 = (fy >> 8) as usize;
                let y1 = (y0 + 1).min(max_y);
                let wy = (fy & 0xFF) as u32;
                let inv_wy = 256 - wy;
                for x in 0..dst_w {
                    let fx = if dst_w > 1 {
                        (x as u64 * max_x as u64 * 256) / ((dst_w - 1) as u64)
                    } else {
                        0
                    };
                    let x0 = (fx >> 8) as usize;
                    let x1 = (x0 + 1).min(max_x);
                    let wx = (fx & 0xFF) as u32;
                    let inv_wx = 256 - wx;
                    let i00 = (y0 * src_w as usize + x0) * 4;
                    let i10 = (y0 * src_w as usize + x1) * 4;
                    let i01 = (y1 * src_w as usize + x0) * 4;
                    let i11 = (y1 * src_w as usize + x1) * 4;
                    let di = (y * dst_w + x) * 4;
                    for c in 0..3 {
                        let expected = ((u32::from(frame.data[i00 + c]) * inv_wx * inv_wy
                            + u32::from(frame.data[i10 + c]) * wx * inv_wy
                            + u32::from(frame.data[i01 + c]) * inv_wx * wy
                            + u32::from(frame.data[i11 + c]) * wx * wy
                            + 32768)
                            >> 16) as u8;
                        assert_eq!(
                            dst[di + c],
                            expected,
                            "mismatch at ({x},{y}) ch={c} for {src_w}x{src_h}->{dst_w}x{dst_h}"
                        );
                    }
                    assert_eq!(dst[di + 3], 255);
                }
            }
        }
    }

    #[test]
    fn encode_incremental_with_prefix_reserves_exact_headroom() {
        let mut scratch = JpegEncodeScratch::default();
        let mut frame = generate_test_pattern_bgra(320, 180, 1);
        let first = scratch
            .encode_incremental_with_prefix(&frame, 320, 72, true, false, 40)
            .unwrap();
        let EncodedJpeg::FullJpeg { jpeg_bytes, .. } = first else {
            panic!("expected FullJpeg");
        };
        assert_eq!(&jpeg_bytes[..40], &[0u8; 40]);
        assert_eq!(&jpeg_bytes[40..42], &[0xFF, 0xD8]);

        for y in 16..32usize {
            for x in 16..32usize {
                frame.data[(y * 320 + x) * 4] ^= 0xFF;
            }
        }
        let diff = scratch
            .encode_incremental_with_prefix(&frame, 320, 72, true, false, 40)
            .unwrap();
        let EncodedJpeg::TileDiff { payload, .. } = diff else {
            panic!("expected TileDiff");
        };
        assert_eq!(&payload[..40], &[0u8; 40]);
        assert_eq!(&payload[40..44], TILE_DIFF_MAGIC);
        assert!(decode_tile_diff(&payload[40..]).is_ok());
    }
}
