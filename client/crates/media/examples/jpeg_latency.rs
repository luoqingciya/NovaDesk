//! Run with cargo run -p novadesk-media --release --example jpeg_latency.
use novadesk_media::{codec::JpegVideoPacket, generate_test_pattern_bgra};
use std::{hint::black_box, time::Instant};

fn main() {
    let frame = generate_test_pattern_bgra(1920, 1080, 1);
    for (width, quality) in [(960, 52), (1280, 68), (1920, 80)] {
        let mut times = Vec::new();
        let mut bytes = 0;
        for i in 0..65 {
            let start = Instant::now();
            let packet = JpegVideoPacket::encode_bgra(black_box(&frame), width, quality).unwrap();
            let elapsed = start.elapsed();
            bytes = black_box(packet).len();
            if i >= 5 {
                times.push(elapsed.as_micros());
            }
        }
        times.sort_unstable();
        println!(
            "{width}w {bytes} bytes p50={}us p95={}us",
            times[29], times[56]
        );
    }
}
