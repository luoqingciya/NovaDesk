use novadesk_media::{
    convert_bgra_to_rgba, generate_test_pattern_bgra, percentile, BoundedFrameQueue, LatencyStats,
    RawFrame,
};
use serde::Serialize;
use std::time::Instant;

#[derive(Serialize)]
struct BenchReport {
    tool: &'static str,
    arch: &'static str,
    os: &'static str,
    results: Vec<LatencyStats>,
}

fn bench_resolution(label: &str, width: u32, height: u32, iterations: usize) -> LatencyStats {
    let base = generate_test_pattern_bgra(width, height, 1);
    let frame_bytes = base.byte_len();
    let mut rgba_scratch = vec![0u8; frame_bytes];
    let mut queue = BoundedFrameQueue::new(3);
    let mut durations_ms = Vec::with_capacity(iterations);

    let total_start = Instant::now();
    for i in 0..iterations {
        let t0 = Instant::now();
        let cloned = RawFrame {
            width: base.width,
            height: base.height,
            pts_ms: i as u64 * 16,
            data: base.data.clone(),
        };
        queue.push(cloned);
        if let Some(popped) = queue.pop() {
            convert_bgra_to_rgba(&popped.data, &mut rgba_scratch);
        }
        durations_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let total_secs = total_start.elapsed().as_secs_f64();

    // Backpressure + revoke cleanup check
    let mut bp_queue = BoundedFrameQueue::new(3);
    for i in 0..10 {
        bp_queue.push(RawFrame {
            width,
            height,
            pts_ms: i,
            data: base.data.clone(),
        });
    }
    let dropped = bp_queue.dropped_frames();
    bp_queue.clear();
    let post_revoke_buffered_bytes = bp_queue.buffered_bytes();

    durations_ms.sort_by(|a, b| a.total_cmp(b));
    let sum_ms: f64 = durations_ms.iter().sum();
    let avg_ms = sum_ms / durations_ms.len() as f64;
    let total_mb = (frame_bytes as f64 * iterations as f64) / (1024.0 * 1024.0);

    LatencyStats {
        resolution: label.to_string(),
        width,
        height,
        frame_bytes,
        iterations,
        min_ms: *durations_ms.first().unwrap_or(&0.0),
        avg_ms,
        p50_ms: percentile(&durations_ms, 0.50),
        p95_ms: percentile(&durations_ms, 0.95),
        p99_ms: percentile(&durations_ms, 0.99),
        throughput_mb_per_sec: if total_secs > 0.0 {
            total_mb / total_secs
        } else {
            0.0
        },
        backpressure_pushed: 10,
        backpressure_dropped: dropped,
        post_revoke_buffered_bytes,
    }
}

fn main() {
    let report = BenchReport {
        tool: "novadesk-media-bench",
        arch: std::env::consts::ARCH,
        os: std::env::consts::OS,
        results: vec![
            bench_resolution("720p", 1280, 720, 60),
            bench_resolution("1080p", 1920, 1080, 60),
        ],
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
