use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, EndReason, PlatformKind, SessionRole, SessionScope,
};
use novadesk_media::codec::{FrameSource, TestPatternFrameSource, VideoFramePacket};
use novadesk_media::BoundedFrameQueue;
use novadesk_protocol::pb;
use novadesk_transport::{
    DeviceKeypair, EncryptedRelayChannel, PeerEndpoint, PeerIdentityStore, RelayClient,
    SignalingClient,
};
use serde::Serialize;
use std::time::{Duration, Instant};

// Fixed storage so a longer test does not itself cause steady RSS growth.
// 10 us resolution below 1 second, then 1 ms up to 60 seconds.
struct Latency {
    bins: Vec<u64>,
    total: Duration,
    min: Duration,
    count: u64,
}

impl Latency {
    fn new() -> Self {
        Self {
            bins: vec![0; 159_001],
            total: Duration::ZERO,
            min: Duration::MAX,
            count: 0,
        }
    }

    fn record(&mut self, elapsed: Duration) {
        let bin = if elapsed.as_secs() == 0 {
            elapsed.as_micros() / 10
        } else {
            99_000 + elapsed.as_millis().min(60_000)
        };
        self.bins[bin as usize] += 1;
        self.total += elapsed;
        self.min = self.min.min(elapsed);
        self.count += 1;
    }

    fn percentile_ms(&self, fraction: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let mut rank = ((self.count - 1) as f64 * fraction).round() as u64;
        for (index, count) in self.bins.iter().copied().enumerate() {
            if rank < count {
                return if index < 100_000 {
                    index as f64 / 100.0
                } else {
                    (index - 99_000) as f64
                };
            }
            rank -= count;
        }
        unreachable!("rank exceeds sample count")
    }
}

#[derive(Serialize)]
struct SoakReport {
    signal_ws: String,
    duration_secs: f64,
    width: u32,
    height: u32,
    target_fps: u32,
    frames_sent: u64,
    frames_received: u64,
    achieved_fps: f64,
    ciphertext_bytes: u64,
    bandwidth_mbps: f64,
    heartbeat_rounds: u64,
    latency_min_ms: f64,
    latency_avg_ms: f64,
    latency_p50_ms: f64,
    latency_p95_ms: f64,
    latency_p99_ms: f64,
    rss_start_kb: Option<u64>,
    rss_end_kb: Option<u64>,
    rss_delta_kb: Option<i64>,
}

fn read_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.split_whitespace().next()?;
            return kb_str.parse::<u64>().ok();
        }
    }
    None
}

fn parse_arg<T: std::str::FromStr>(args: &[String], flag: &str, default: T) -> T {
    args.windows(2)
        .find(|w| w[0] == flag)
        .and_then(|w| w[1].parse::<T>().ok())
        .unwrap_or(default)
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let signal_ws = parse_arg(
        &args,
        "--signal-ws",
        "ws://127.0.0.1:18081/ws/v1".to_string(),
    );
    let duration_secs: u64 = parse_arg(&args, "--duration-secs", 15);
    let width: u32 = parse_arg(&args, "--width", 1280);
    let height: u32 = parse_arg(&args, "--height", 720);
    let target_fps: u32 = parse_arg(&args, "--target-fps", 30);

    let rss_start_kb = read_rss_kb();
    let ctrl_id = DeviceId::new("soak-ctrl-01").unwrap();
    let host_id = DeviceId::new("soak-host-01").unwrap();
    let ctrl_kp = DeviceKeypair::generate();
    let host_kp = DeviceKeypair::generate();

    let mut ctrl_sig = SignalingClient::connect_and_register(
        &signal_ws,
        ctrl_id.clone(),
        DeviceCapabilities::controller_only(PlatformKind::Linux),
        ctrl_kp.clone(),
    )
    .await
    .expect("ctrl register");

    let mut host_sig = SignalingClient::connect_and_register(
        &signal_ws,
        host_id.clone(),
        DeviceCapabilities {
            can_control: true,
            can_host: true,
            platform: PlatformKind::Linux,
        },
        host_kp.clone(),
    )
    .await
    .expect("host register");

    let session_id = "sess-soak-m2";
    ctrl_sig
        .send_call(
            session_id,
            &host_id,
            SessionScope::ViewOnly,
            Duration::from_secs(15),
        )
        .await
        .expect("send call");

    let call_env = host_sig
        .recv_envelope(Duration::from_secs(5))
        .await
        .expect("host recv call");
    let caller_pubkey = match call_env.payload {
        Some(pb::envelope::Payload::CallRequest(r)) => r.caller_public_key,
        other => panic!("expected CallRequest, got {other:?}"),
    };

    host_sig
        .send_call_response(
            session_id,
            CallDecision::AcceptViewOnly,
            Some(SessionScope::ViewOnly),
            "soak view-only",
        )
        .await
        .expect("host accept");

    let _resp_env = ctrl_sig
        .recv_envelope(Duration::from_secs(5))
        .await
        .expect("ctrl recv CallResponse");

    let ctrl_grant = match ctrl_sig
        .recv_envelope(Duration::from_secs(5))
        .await
        .expect("ctrl recv RelayGrant")
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected RelayGrant for ctrl, got {other:?}"),
    };
    let host_grant = match host_sig
        .recv_envelope(Duration::from_secs(5))
        .await
        .expect("host recv RelayGrant")
        .payload
    {
        Some(pb::envelope::Payload::RelayGrant(g)) => g,
        other => panic!("expected RelayGrant for host, got {other:?}"),
    };

    let (ctrl_ws_res, host_ws_res) = tokio::join!(
        RelayClient::connect_and_pair(
            &ctrl_grant.relay_url,
            session_id,
            ctrl_id.as_str(),
            &ctrl_grant.role,
            &ctrl_grant.voucher,
            Duration::from_secs(5),
        ),
        RelayClient::connect_and_pair(
            &host_grant.relay_url,
            session_id,
            host_id.as_str(),
            &host_grant.role,
            &host_grant.voucher,
            Duration::from_secs(5),
        ),
    );
    let ctrl_ws = ctrl_ws_res.expect("ctrl relay pair");
    let host_ws = host_ws_res.expect("host relay pair");

    let mut ctrl_store = PeerIdentityStore::new();
    let mut host_store = PeerIdentityStore::new();
    let host_pub_bytes = host_kp.public_key_bytes();

    let (ctrl_chan_res, host_chan_res) = tokio::join!(
        EncryptedRelayChannel::establish(
            ctrl_ws,
            session_id,
            SessionRole::Controller,
            &ctrl_kp,
            PeerEndpoint {
                id: &host_id,
                ed25519_pub: &host_pub_bytes,
            },
            &mut ctrl_store,
            Duration::from_secs(5),
        ),
        EncryptedRelayChannel::establish(
            host_ws,
            session_id,
            SessionRole::Host,
            &host_kp,
            PeerEndpoint {
                id: &ctrl_id,
                ed25519_pub: &caller_pubkey,
            },
            &mut host_store,
            Duration::from_secs(5),
        ),
    );
    let mut ctrl_chan = ctrl_chan_res.expect("ctrl E2E establish");
    let mut host_chan = host_chan_res.expect("host E2E establish");
    assert_eq!(ctrl_chan.short_auth_code(), host_chan.short_auth_code());
    let heartbeat_interval = ctrl_sig
        .heartbeat_interval()
        .min(host_sig.heartbeat_interval());
    let mut next_heartbeat = Instant::now() + heartbeat_interval;
    let mut heartbeat_rounds = 0;

    let frame_interval = Duration::from_secs_f64(1.0 / target_fps.max(1) as f64);
    let run_dur = Duration::from_secs(duration_secs.max(1));
    let mut source = TestPatternFrameSource::new(width, height);
    let mut queue = BoundedFrameQueue::new(3);
    let mut latency = Latency::new();
    let mut total_ciphertext_bytes = 0u64;
    let mut frames_sent = 0u64;
    let mut frames_received = 0u64;

    let bench_start = Instant::now();
    let mut next_tick = Instant::now();
    while bench_start.elapsed() < run_dur {
        if Instant::now() >= next_heartbeat {
            tokio::try_join!(ctrl_sig.heartbeat(), host_sig.heartbeat())
                .expect("renew both leases");
            heartbeat_rounds += 1;
            next_heartbeat = Instant::now() + heartbeat_interval;
        }
        let frame_t0 = Instant::now();
        let frame = source.capture_frame().expect("capture");
        queue.push(frame);
        if let Some(queued) = queue.pop() {
            let encoded = VideoFramePacket::encode(&queued).expect("encode");
            total_ciphertext_bytes += (encoded.len() + 28) as u64;
            host_chan
                .send_encrypted(&encoded)
                .await
                .expect("send encrypted");
            frames_sent += 1;

            let decrypted = ctrl_chan
                .recv_decrypted(Duration::from_secs(5))
                .await
                .expect("recv decrypted");
            let decoded = VideoFramePacket::decode(&decrypted).expect("decode");
            assert_eq!(decoded.width, width);
            assert_eq!(decoded.height, height);
            assert_eq!(decoded.pts_ms, queued.pts_ms);
            assert!(decoded.data == queued.data, "frame content mismatch");
            frames_received += 1;
            latency.record(frame_t0.elapsed());
        }
        next_tick += frame_interval;
        let now = Instant::now();
        if next_tick > now {
            tokio::time::sleep(next_tick - now).await;
        }
    }
    let elapsed_secs = bench_start.elapsed().as_secs_f64();

    source.stop();
    queue.clear();
    ctrl_sig
        .send_session_end(session_id, EndReason::UserEnded, "soak finished")
        .await
        .expect("end session");
    let end = host_sig
        .recv_envelope(Duration::from_secs(5))
        .await
        .expect("host end notice");
    assert!(
        matches!(end.payload, Some(pb::envelope::Payload::SessionEnd(e)) if e.session_id == session_id)
    );
    let _ = host_chan.close().await;
    let _ = ctrl_chan.close().await;

    let rss_end_kb = read_rss_kb();
    let rss_delta_kb = match (rss_start_kb, rss_end_kb) {
        (Some(s), Some(e)) => Some(e as i64 - s as i64),
        _ => None,
    };

    let report = SoakReport {
        signal_ws,
        duration_secs: elapsed_secs,
        width,
        height,
        target_fps,
        frames_sent,
        frames_received,
        achieved_fps: frames_received as f64 / elapsed_secs.max(0.001),
        ciphertext_bytes: total_ciphertext_bytes,
        bandwidth_mbps: (total_ciphertext_bytes as f64 * 8.0)
            / (elapsed_secs.max(0.001) * 1_000_000.0),
        heartbeat_rounds,
        latency_min_ms: latency.min.as_secs_f64() * 1000.0,
        latency_avg_ms: latency.total.as_secs_f64() * 1000.0 / latency.count.max(1) as f64,
        latency_p50_ms: latency.percentile_ms(0.50),
        latency_p95_ms: latency.percentile_ms(0.95),
        latency_p99_ms: latency.percentile_ms(0.99),
        rss_start_kb,
        rss_end_kb,
        rss_delta_kb,
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[test]
fn histogram_handles_boundaries_and_repeated_frames() {
    let mut latency = Latency::new();
    assert_eq!(latency.percentile_ms(0.95), 0.0);
    for micros in [12_345, 12_345, 999_999, 1_000_000, 1_234_567, 61_000_000] {
        latency.record(Duration::from_micros(micros));
    }
    for (rank, value) in [12.34, 12.34, 999.99, 1000.0, 1234.0, 60000.0]
        .iter()
        .enumerate()
    {
        assert_eq!(latency.percentile_ms(rank as f64 / 5.0), *value);
    }
}
