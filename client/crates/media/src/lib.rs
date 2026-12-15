pub mod codec;

use serde::Serialize;
use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub pts_ms: u64,
    pub data: Vec<u8>,
}

impl RawFrame {
    pub fn byte_len(&self) -> usize {
        self.data.len()
    }
}

/// Generates a deterministic BGRA test pattern at `width` x `height` for M0 prototypes.
pub fn generate_test_pattern_bgra(width: u32, height: u32, frame_idx: u64) -> RawFrame {
    let pixel_count = (width as usize) * (height as usize);
    let mut data = vec![0u8; pixel_count * 4];
    let shift = ((frame_idx * 7) % 255) as u8;
    for y in 0..height as usize {
        let row_offset = y * (width as usize) * 4;
        let g = ((y * 255) / height.max(1) as usize) as u8;
        for x in 0..width as usize {
            let idx = row_offset + x * 4;
            let b = ((x * 255) / width.max(1) as usize) as u8;
            data[idx] = b;
            data[idx + 1] = g;
            data[idx + 2] = shift;
            data[idx + 3] = 255;
        }
    }
    RawFrame {
        width,
        height,
        pts_ms: frame_idx * 16,
        data,
    }
}

/// Converts a BGRA buffer into an RGBA buffer (simulating host capture -> WebView/GPU upload).
pub fn convert_bgra_to_rgba(src: &[u8], dst: &mut [u8]) {
    assert_eq!(src.len(), dst.len());
    let (src_chunks, _) = src.as_chunks::<4>();
    let (dst_chunks, _) = dst.as_chunks_mut::<4>();
    for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

/// Bounded FIFO frame queue that drops the oldest frame on overflow to bound latency & memory.
#[derive(Debug)]
pub struct BoundedFrameQueue {
    capacity: usize,
    queue: VecDeque<RawFrame>,
    dropped_frames: u64,
}

impl BoundedFrameQueue {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "queue capacity must be > 0");
        Self {
            capacity,
            queue: VecDeque::with_capacity(capacity),
            dropped_frames: 0,
        }
    }

    pub fn push(&mut self, frame: RawFrame) -> bool {
        let mut dropped = false;
        if self.queue.len() >= self.capacity {
            self.queue.pop_front();
            self.dropped_frames += 1;
            dropped = true;
        }
        self.queue.push_back(frame);
        dropped
    }

    pub fn pop(&mut self) -> Option<RawFrame> {
        self.queue.pop_front()
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    pub fn buffered_bytes(&self) -> usize {
        self.queue.iter().map(RawFrame::byte_len).sum()
    }

    /// Releases all queued frame buffers immediately (called on revoke / end).
    pub fn clear(&mut self) {
        self.queue.clear();
        self.queue.shrink_to_fit();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LatencyStats {
    pub resolution: String,
    pub width: u32,
    pub height: u32,
    pub frame_bytes: usize,
    pub iterations: usize,
    pub min_ms: f64,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub throughput_mb_per_sec: f64,
    pub backpressure_pushed: usize,
    pub backpressure_dropped: u64,
    pub post_revoke_buffered_bytes: usize,
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_queue_drops_oldest_and_releases_on_clear() {
        let mut q = BoundedFrameQueue::new(2);
        assert!(!q.push(generate_test_pattern_bgra(64, 64, 1)));
        assert!(!q.push(generate_test_pattern_bgra(64, 64, 2)));
        assert!(q.push(generate_test_pattern_bgra(64, 64, 3)));

        assert_eq!(q.len(), 2);
        assert_eq!(q.dropped_frames(), 1);
        assert_eq!(q.pop().unwrap().pts_ms, 32);
        assert_eq!(q.pop().unwrap().pts_ms, 48);
        assert!(q.is_empty());

        q.push(generate_test_pattern_bgra(64, 64, 4));
        assert!(q.buffered_bytes() > 0);
        q.clear();
        assert_eq!(q.len(), 0);
        assert_eq!(q.buffered_bytes(), 0);
    }

    #[test]
    fn bgra_to_rgba_swaps_red_and_blue_channels() {
        let src = [10u8, 20, 30, 255];
        let mut dst = [0u8; 4];
        convert_bgra_to_rgba(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 255]);
    }
}
