//! Optional stream extensions live inside encrypted video packets. Legacy
//! hosts ignore reverse video, and receive no unknown control variants.
use crate::config::VideoQuality;
use std::time::{SystemTime, UNIX_EPOCH};

pub const CODEC_JPEG: u8 = 0;
pub const CODEC_H264_KEY: u8 = 1;
pub const CODEC_H264_DELTA: u8 = 2;
pub const CODEC_JPEG_TILES: u8 = 3;
pub const FLAG_HOST_CROPPED: u8 = 0x80;
pub const NDS1_HEADER_LEN: usize = 40;

const NDQ2_FLAG_H264: u8 = 0x01;
const NDQ2_FLAG_PFRAME: u8 = 0x02;
const NDQ2_FLAG_PLI: u8 = 0x04;
const NDQ2_FLAG_TILE_DIFF: u8 = 0x08;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub extended: bool,
    pub h264: bool,
    pub pframe: bool,
    pub tile_diff: bool,
    pub width: u32,
    pub quality: u8,
    pub fps: u8,
    pub tier: u8,
    pub monitor_id: u32,
}

impl Profile {
    /// Pace the next capture by the *actual* bytes produced. No extra queue
    /// and no artificial cap on a healthy link. Bound response time for a
    /// large isolated keyframe, even on the most constrained tier.
    pub fn interval(self, bytes: usize) -> std::time::Duration {
        let fps_interval = 1.0 / f64::from(self.fps.max(1));
        let mbps = [0, 12, 6, 2][self.tier.min(3) as usize];
        let byte_interval = if mbps == 0 {
            0.0
        } else {
            bytes as f64 * 8.0 / (mbps as f64 * 1e6)
        };
        std::time::Duration::from_secs_f64(fps_interval.max(byte_interval.min(0.15)))
    }

    pub fn new(mode: VideoQuality, feedback: Option<(bool, u8)>) -> Self {
        let (width, quality, fps) = mode.params();
        let (decoder, tier) = feedback.unwrap_or_default();
        let tier = tier.min(3);
        let i = tier as usize;
        Self {
            extended: feedback.is_some(),
            h264: decoder && mode == VideoQuality::LowLatency,
            pframe: false,
            tile_diff: false,
            width: width.min([1920, 1152, 960, 640][i]),
            quality: quality.saturating_sub(8 * tier).max(32),
            fps: ((fps * [100, 75, 50, 25][i]) / 100).max(10) as u8,
            tier,
            monitor_id: 1,
        }
    }

    pub fn new_v2(
        mode: VideoQuality,
        decoder: bool,
        pframe: bool,
        tile_diff: bool,
        tier: u8,
        monitor_id: u32,
    ) -> Self {
        let (width, quality, fps) = mode.params();
        let tier = tier.min(3);
        let i = tier as usize;
        Self {
            extended: true,
            // Modern v2 peers with P-frame support can use hardware H.264 across all quality tiers.
            h264: decoder && (pframe || mode == VideoQuality::LowLatency),
            pframe: decoder && pframe,
            tile_diff,
            width: width.min([1920, 1152, 960, 640][i]),
            quality: quality.saturating_sub(8 * tier).max(32),
            fps: ((fps * [100, 75, 50, 25][i]) / 100).max(10) as u8,
            tier,
            monitor_id: monitor_id.max(1),
        }
    }
}

pub fn request(quality: u8, decoder: bool, tier: u8, sent: u64) -> Vec<u8> {
    let mut out = b"NDQ1".to_vec();
    out.extend([quality, u8::from(decoder), tier]);
    out.extend(sent.to_le_bytes());
    out
}

#[allow(clippy::too_many_arguments)]
pub fn request_v2(
    quality: u8,
    decoder: bool,
    pframe: bool,
    pli: bool,
    tile_diff: bool,
    tier: u8,
    monitor_id: u32,
    sent: u64,
) -> Vec<u8> {
    let mut flags = 0u8;
    if decoder {
        flags |= NDQ2_FLAG_H264;
    }
    if pframe {
        flags |= NDQ2_FLAG_PFRAME;
    }
    if pli {
        flags |= NDQ2_FLAG_PLI;
    }
    if tile_diff {
        flags |= NDQ2_FLAG_TILE_DIFF;
    }
    let mut out = Vec::with_capacity(19);
    out.extend_from_slice(b"NDQ2");
    out.extend([quality, flags, tier]);
    out.extend_from_slice(&monitor_id.max(1).to_le_bytes());
    out.extend_from_slice(&sent.to_le_bytes());
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeAnswer {
    pub mode: u8,
    pub h264: bool,
    pub pframe: bool,
    pub pli: bool,
    pub tile_diff: bool,
    pub tier: u8,
    pub monitor_id: u32,
    pub is_v2: bool,
    pub reply: Vec<u8>,
}

pub fn answer_ext(bytes: &[u8], host: u64) -> Option<ProbeAnswer> {
    if bytes.len() == 19 && bytes.starts_with(b"NDQ2") {
        let mode = bytes[4];
        let flags = bytes[5];
        let tier = bytes[6];
        if mode > 3 || tier > 3 {
            return None;
        }
        let monitor_id = u32::from_le_bytes(bytes[7..11].try_into().ok()?).max(1);
        let mut reply = Vec::with_capacity(20);
        reply.extend_from_slice(b"NDP2");
        reply.extend_from_slice(&bytes[11..19]);
        reply.extend_from_slice(&host.to_le_bytes());
        return Some(ProbeAnswer {
            mode,
            h264: (flags & NDQ2_FLAG_H264) != 0,
            pframe: (flags & NDQ2_FLAG_PFRAME) != 0,
            pli: (flags & NDQ2_FLAG_PLI) != 0,
            tile_diff: (flags & NDQ2_FLAG_TILE_DIFF) != 0,
            tier,
            monitor_id,
            is_v2: true,
            reply,
        });
    }
    if bytes.len() == 15 && bytes.starts_with(b"NDQ1") {
        if bytes[4] > 3 || bytes[5] > 1 || bytes[6] > 3 {
            return None;
        }
        let mut reply = Vec::with_capacity(20);
        reply.extend_from_slice(b"NDP1");
        reply.extend_from_slice(&bytes[7..15]);
        reply.extend_from_slice(&host.to_le_bytes());
        return Some(ProbeAnswer {
            mode: bytes[4],
            h264: bytes[5] == 1,
            pframe: false,
            pli: false,
            tile_diff: false,
            tier: bytes[6],
            monitor_id: 1,
            is_v2: false,
            reply,
        });
    }
    None
}

#[cfg(test)]
pub fn answer(bytes: &[u8], host: u64) -> Option<(u8, bool, u8, Vec<u8>)> {
    let ans = answer_ext(bytes, host)?;
    Some((ans.mode, ans.h264, ans.tier, ans.reply))
}

#[derive(Default)]
pub struct Network {
    pub tier: u8,
    pub peer_v2: bool,
    healthy: u8,
    jitter_streak: u8,
    offset: Option<i64>,
    best: Option<u32>,
    worst_delivery: u64,
    second_worst_delivery: u64,
    delivery_samples: u32,
    synced_at: u64,
}

impl Network {
    pub fn observe(&mut self, bytes: &[u8], received: u64) -> Option<u32> {
        let is_v2 = if bytes.len() == 20 && bytes.starts_with(b"NDP2") {
            true
        } else if bytes.len() == 20 && bytes.starts_with(b"NDP1") {
            false
        } else {
            return None;
        };
        let sent = u64::from_le_bytes(bytes[4..12].try_into().ok()?);
        let host = u64::from_le_bytes(bytes[12..20].try_into().ok()?);
        let rtt = received.checked_sub(sent)?;
        if rtt > 10000 || host > i64::MAX as u64 {
            return None;
        }
        if is_v2 {
            self.peer_v2 = true;
        }
        let rtt = rtt as u32;
        let age = received.saturating_sub(self.synced_at);
        // The least queued round trip gives the best clock offset estimate.
        // Avoid re-baselining on a transient jitter spike right after 30s.
        if self.best.is_none_or(|best| rtt <= best)
            || (age > 30000 && self.best.is_none_or(|best| rtt <= best + 60))
            || age > 60000
        {
            self.synced_at = received;
            self.offset = Some(host as i64 - (sent + rtt as u64 / 2) as i64);
            self.best = Some(rtt);
        }
        let worst = std::mem::take(&mut self.worst_delivery);
        let second_worst = std::mem::take(&mut self.second_worst_delivery);
        let samples = std::mem::take(&mut self.delivery_samples);
        // At higher frame rates (>=4 frames/window), ignore a single isolated keyframe/GC
        // delivery outlier so adaptive quality doesn't oscillate and restart H.264 encoders.
        let delivery = if samples >= 4 { second_worst } else { worst };
        let base_rtt = self.best.unwrap_or(rtt);
        let excess_rtt = rtt.saturating_sub(base_rtt);
        let base_one_way = u64::from(base_rtt) / 2;
        let excess_delivery = delivery.saturating_sub(base_one_way);
        // Drive congestion tier from excess queuing delay above baseline RTT so high-bandwidth
        // WAN/relay links (e.g. 120-220ms stable RTT) aren't falsely pinned at Tier 3.
        if excess_rtt >= 130 || excess_delivery >= 90 || rtt >= 450 {
            self.tier = (self.tier + 1).min(3);
            self.healthy = 0;
            self.jitter_streak = 0;
        } else if excess_rtt > 60 {
            self.healthy = 0;
            self.jitter_streak = self.jitter_streak.saturating_add(1);
            if self.jitter_streak >= 2 {
                self.tier = (self.tier + 1).min(3);
                self.jitter_streak = 0;
            }
        } else if excess_rtt < 40 && excess_delivery < 50 && rtt < 350 {
            self.jitter_streak = 0;
            self.healthy += 1;
            if self.healthy >= 6 {
                self.tier = self.tier.saturating_sub(1);
                self.healthy = 0;
            }
        } else {
            self.jitter_streak = 0;
            self.healthy = 0;
        }
        Some(rtt)
    }

    // Replace host time with estimated local time, stamp IPC handoff.
    pub fn receive(&mut self, packet: &mut [u8], received: u64) -> Option<(u32, u32)> {
        let (w, h) = dimensions(packet)?;
        let start = u64::from_le_bytes(packet[16..24].try_into().ok()?);
        let local = self
            .offset
            .map(|offset| start.saturating_add_signed(-offset))
            .unwrap_or(0);
        let age = received.saturating_sub(local);
        if local != 0 && age < 30000 {
            let capture = u32::from_le_bytes(packet[24..28].try_into().ok()?);
            let encode = u32::from_le_bytes(packet[28..32].try_into().ok()?);
            let delivery = age.saturating_sub((capture as u64 + encode as u64) / 1000);
            self.delivery_samples = self.delivery_samples.saturating_add(1);
            if delivery >= self.worst_delivery {
                self.second_worst_delivery = self.worst_delivery;
                self.worst_delivery = delivery;
            } else if delivery > self.second_worst_delivery {
                self.second_worst_delivery = delivery;
            }
            packet[16..24].copy_from_slice(&local.to_le_bytes());
        } else {
            packet[16..24].fill(0);
        }
        packet[32..40].copy_from_slice(&received.to_le_bytes());
        Some((w, h))
    }
}

pub fn dimensions(packet: &[u8]) -> Option<(u32, u32)> {
    if packet.len() <= 40
        || packet.len() > 8 * 1024 * 1024 + 40
        || !packet.starts_with(b"NDS1")
        || packet[4] > CODEC_JPEG_TILES
        || packet[7] > 3
    {
        return None;
    }
    let width = u32::from_le_bytes(packet[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(packet[12..16].try_into().ok()?);
    (width > 0 && height > 0 && width <= 32768 && height <= 32768).then_some((width, height))
}

/// Strictly identifies an extended `NDS1` video packet (JPEG, H.264, or `NDVT` tile-diff)
/// so the controller demuxer never misroutes extended video frames to auxiliary extensions.
pub fn is_video_packet(packet: &[u8]) -> bool {
    if dimensions(packet).is_none() {
        return false;
    }
    let body = &packet[40..];
    match packet[4] {
        CODEC_JPEG => body.len() >= 2 && body[0] == 0xFF && body[1] == 0xD8,
        CODEC_H264_KEY | CODEC_H264_DELTA => {
            (body.len() >= 4 && body[..3] == [0, 0, 1])
                || (body.len() >= 5 && body[..4] == [0, 0, 0, 1])
        }
        CODEC_JPEG_TILES => body.len() >= 10 && body.starts_with(b"NDVT"),
        _ => false,
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[allow(clippy::too_many_arguments)]
pub fn write_packet_ext_header(
    buf: &mut [u8],
    profile: Profile,
    codec: u8,
    host_cropped: bool,
    size: (u32, u32),
    started: u64,
    capture: u32,
    encode: u32,
) {
    debug_assert!(buf.len() >= NDS1_HEADER_LEN);
    let quality_flags =
        (profile.quality.min(95)) | if host_cropped { FLAG_HOST_CROPPED } else { 0 };
    buf[0..4].copy_from_slice(b"NDS1");
    buf[4] = codec;
    buf[5] = profile.fps;
    buf[6] = quality_flags;
    buf[7] = profile.tier;
    buf[8..12].copy_from_slice(&size.0.to_le_bytes());
    buf[12..16].copy_from_slice(&size.1.to_le_bytes());
    buf[16..24].copy_from_slice(&started.to_le_bytes());
    buf[24..28].copy_from_slice(&capture.to_le_bytes());
    buf[28..32].copy_from_slice(&encode.to_le_bytes());
    buf[32..40].fill(0);
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[allow(clippy::too_many_arguments)]
pub fn packet_ext(
    profile: Profile,
    codec: u8,
    host_cropped: bool,
    size: (u32, u32),
    started: u64,
    capture: u32,
    encode: u32,
    data: &[u8],
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(NDS1_HEADER_LEN + data.len());
    buf.resize(NDS1_HEADER_LEN, 0);
    write_packet_ext_header(
        &mut buf,
        profile,
        codec,
        host_cropped,
        size,
        started,
        capture,
        encode,
    );
    buf.extend_from_slice(data);
    buf
}

#[cfg(test)]
pub fn packet(
    profile: Profile,
    size: (u32, u32),
    started: u64,
    capture: u32,
    encode: u32,
    data: &[u8],
) -> Vec<u8> {
    let codec = if profile.h264 {
        CODEC_H264_KEY
    } else {
        CODEC_JPEG
    };
    packet_ext(profile, codec, false, size, started, capture, encode, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adaptive_recovers_slowly_and_handles_clock_skew() {
        let mut net = Network::default();
        let ping = request(3, true, 0, 1000);
        let (_, _, _, pong) = answer(&ping, 5010).unwrap();
        assert_eq!(net.observe(&pong, 1020), Some(20));
        assert!(!net.peer_v2);
        let profile = Profile::new(VideoQuality::LowLatency, Some((true, 0)));
        assert_eq!(profile.fps, 60);
        assert!(profile.h264);
        assert_eq!(profile.interval(500_000), profile.interval(0));
        let mut bytes = packet(profile, (1920, 1080), 5020, 3000, 5000, &[1, 2]);
        assert_eq!(net.receive(&mut bytes, 1150), Some((1920, 1080)));
        assert_eq!(net.worst_delivery, 122);
        assert_eq!(u64::from_le_bytes(bytes[16..24].try_into().unwrap()), 1020);
        net.observe(&pong, 1020);
        assert_eq!(net.tier, 1);
        let lower = Profile::new(VideoQuality::LowLatency, Some((true, net.tier)));
        assert!(
            lower.fps < profile.fps
                && lower.width < profile.width
                && lower.quality < profile.quality
        );
        assert_eq!(lower.interval(150_000).as_millis(), 100);
        assert_eq!(lower.interval(1_000_000).as_millis(), 150);
        for _ in 0..5 {
            net.observe(&pong, 1020);
        }
        assert_eq!(net.tier, 1);
        net.observe(&pong, 1020);
        assert_eq!(net.tier, 0);
        assert!(answer(&request(3, true, 8, 0), 0).is_none());
        assert!(!Profile::new(VideoQuality::LowLatency, None).h264);
        assert!(dimensions(&bytes[..40]).is_none());
    }

    #[test]
    fn ndq2_negotiates_pframe_tile_diff_monitor_and_pli() {
        let mut net = Network::default();
        let req = request_v2(1, true, true, true, true, 0, 3, 2000);
        let ans = answer_ext(&req, 7010).unwrap();
        assert!(ans.is_v2 && ans.h264 && ans.pframe && ans.pli && ans.tile_diff);
        assert_eq!(ans.monitor_id, 3);
        assert_eq!(net.observe(&ans.reply, 2024), Some(24));
        assert!(net.peer_v2);

        let prof = Profile::new_v2(VideoQuality::Balanced, true, true, true, 0, 3);
        assert!(prof.h264 && prof.pframe && prof.tile_diff);
        assert_eq!(prof.monitor_id, 3);

        let pkt = packet_ext(
            prof,
            CODEC_H264_DELTA,
            true,
            (1920, 1080),
            7010,
            1000,
            2000,
            &[0, 0, 0, 1, 0x41],
        );
        assert_eq!(pkt[4], CODEC_H264_DELTA);
        assert_ne!(pkt[6] & FLAG_HOST_CROPPED, 0);
        assert_eq!(dimensions(&pkt), Some((1920, 1080)));
    }

    #[test]
    fn single_moderate_jitter_spike_does_not_degrade_tier() {
        let mut net = Network::default();
        let (_, _, _, base) = answer(&request(3, true, 0, 1000), 1010).unwrap();
        assert_eq!(net.observe(&base, 1020), Some(20));
        assert_eq!(net.tier, 0);

        // Single moderate jitter (+70ms over baseline, still < 150ms)
        let (_, _, _, jitter) = answer(&request(3, true, 0, 1000), 1045).unwrap();
        assert_eq!(net.observe(&jitter, 1090), Some(90));
        assert_eq!(net.tier, 0);

        // Healthy sample resets streak
        assert_eq!(net.observe(&base, 1020), Some(20));
        assert_eq!(net.tier, 0);

        // Two consecutive moderate jitter spikes degrade by 1 tier
        assert_eq!(net.observe(&jitter, 1090), Some(90));
        assert_eq!(net.tier, 0);
        assert_eq!(net.observe(&jitter, 1090), Some(90));
        assert_eq!(net.tier, 1);
    }

    #[test]
    fn isolated_single_frame_spike_at_high_fps_does_not_degrade_tier() {
        let mut net = Network::default();
        let (_, _, _, base) = answer(&request(3, true, 0, 1000), 5010).unwrap();
        assert_eq!(net.observe(&base, 1020), Some(20));
        assert_eq!(net.tier, 0);

        let profile = Profile::new_v2(VideoQuality::LowLatency, true, true, true, 0, 1);
        // 3 fast frames (~15ms delivery) + 1 isolated keyframe spike (130ms delivery)
        for recv in [1045u64, 1046, 1044, 1160] {
            let mut pkt = packet(profile, (1920, 1080), 5020, 3000, 5000, &[1, 2]);
            assert_eq!(net.receive(&mut pkt, recv), Some((1920, 1080)));
        }
        assert_eq!(net.observe(&base, 1020), Some(20));
        assert_eq!(net.tier, 0);

        // Two high-delivery frames in the window represent real congestion and degrade tier
        for recv in [1045u64, 1046, 1150, 1160] {
            let mut pkt = packet(profile, (1920, 1080), 5020, 3000, 5000, &[1, 2]);
            assert_eq!(net.receive(&mut pkt, recv), Some((1920, 1080)));
        }
        assert_eq!(net.observe(&base, 1020), Some(20));
        assert_eq!(net.tier, 1);
    }

    #[test]
    fn high_latency_stable_wan_link_stays_at_tier_zero() {
        let mut net = Network::default();
        // Stable 180ms RTT WAN link (90ms one-way) with ~15ms queuing delay
        let (_, _, _, wan_base) = answer(&request(3, true, 0, 1000), 5090).unwrap();
        assert_eq!(net.observe(&wan_base, 1180), Some(180));
        assert_eq!(net.tier, 0);

        let profile = Profile::new_v2(VideoQuality::Balanced, true, true, true, 0, 1);
        for _ in 0..4 {
            // Host started at 5100, captured+encoded in 8ms, received at local 1213 (~105ms total delivery = 90ms one-way + 15ms queue)
            let mut pkt = packet(profile, (1920, 1080), 5100, 3000, 5000, &[0, 0, 0, 1, 0x65]);
            assert!(is_video_packet(&pkt));
            assert_eq!(net.receive(&mut pkt, 1213), Some((1920, 1080)));
        }
        let jpeg_profile = Profile::new_v2(VideoQuality::Balanced, false, false, false, 0, 1);
        let jpeg_pkt = packet(
            jpeg_profile,
            (1920, 1080),
            5100,
            3000,
            5000,
            &[0xFF, 0xD8, 1, 2],
        );
        assert!(is_video_packet(&jpeg_pkt));
        assert_eq!(net.observe(&wan_base, 1185), Some(185));
        assert_eq!(net.tier, 0);
    }
}
