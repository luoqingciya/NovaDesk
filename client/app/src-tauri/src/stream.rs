//! Optional stream extensions live inside encrypted video packets. Legacy
//! hosts ignore reverse video, and receive no unknown control variants.
use crate::config::VideoQuality;
use std::time::{SystemTime, UNIX_EPOCH};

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
    pub width: u32,
    pub quality: u8,
    pub fps: u8,
    pub tier: u8,
}

impl Profile {
    /// Pace the next capture by the *actual* bytes produced. No extra queue
    /// and no artificial cap on a healthy link. Bound response time for a
    /// large isolated keyframe, even on the most constrained tier.
    pub fn interval(self, bytes: usize) -> std::time::Duration {
        let fps_interval = 1.0 / f64::from(self.fps);
        let mbps = [0, 12, 6, 2][self.tier as usize];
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
            width: width.min([1920, 1152, 960, 640][i]),
            quality: quality.saturating_sub(8 * tier).max(32),
            fps: ((fps * [100, 75, 50, 25][i]) / 100).max(10) as u8,
            tier,
        }
    }
}

pub fn request(quality: u8, decoder: bool, tier: u8, sent: u64) -> Vec<u8> {
    let mut out = b"NDQ1".to_vec();
    out.extend([quality, u8::from(decoder), tier]);
    out.extend(sent.to_le_bytes());
    out
}

pub fn answer(bytes: &[u8], host: u64) -> Option<(u8, bool, u8, Vec<u8>)> {
    if bytes.len() != 15
        || !bytes.starts_with(b"NDQ1")
        || bytes[4] > 3
        || bytes[5] > 1
        || bytes[6] > 3
    {
        return None;
    }
    let mut reply = b"NDP1".to_vec();
    reply.extend(&bytes[7..]);
    reply.extend(host.to_le_bytes());
    Some((bytes[4], bytes[5] == 1, bytes[6], reply))
}

#[derive(Default)]
pub struct Network {
    pub tier: u8,
    healthy: u8,
    jitter_streak: u8,
    offset: Option<i64>,
    best: Option<u32>,
    worst_delivery: u64,
    synced_at: u64,
}

impl Network {
    pub fn observe(&mut self, bytes: &[u8], received: u64) -> Option<u32> {
        if bytes.len() != 20 || !bytes.starts_with(b"NDP1") {
            return None;
        }
        let sent = u64::from_le_bytes(bytes[4..12].try_into().ok()?);
        let host = u64::from_le_bytes(bytes[12..20].try_into().ok()?);
        let rtt = received.checked_sub(sent)?;
        if rtt > 10000 || host > i64::MAX as u64 {
            return None;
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
        let delivery = std::mem::take(&mut self.worst_delivery);
        if rtt >= 150 || delivery >= 100 {
            self.tier = (self.tier + 1).min(3);
            self.healthy = 0;
            self.jitter_streak = 0;
        } else if rtt > self.best.unwrap_or(rtt) + 60 {
            self.healthy = 0;
            self.jitter_streak = self.jitter_streak.saturating_add(1);
            if self.jitter_streak >= 2 {
                self.tier = (self.tier + 1).min(3);
                self.jitter_streak = 0;
            }
        } else if rtt < 95 && delivery < 60 {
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
            self.worst_delivery = self.worst_delivery.max(delivery);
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
        || packet[4] > 1
    {
        return None;
    }
    let width = u32::from_le_bytes(packet[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(packet[12..16].try_into().ok()?);
    (width > 0 && height > 0 && width <= 32768 && height <= 32768).then_some((width, height))
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
pub fn packet(
    profile: Profile,
    size: (u32, u32),
    started: u64,
    capture: u32,
    encode: u32,
    data: &[u8],
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(40 + data.len());
    buf.extend(b"NDS1");
    buf.extend([
        profile.h264 as u8,
        profile.fps,
        profile.quality,
        profile.tier,
    ]);
    buf.extend(size.0.to_le_bytes());
    buf.extend(size.1.to_le_bytes());
    buf.extend(started.to_le_bytes());
    buf.extend(capture.to_le_bytes());
    buf.extend(encode.to_le_bytes());
    buf.extend([0; 8]);
    buf.extend(data);
    buf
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
        assert_eq!(net.observe(&jitter, 1090), Some(90));
        assert_eq!(net.tier, 0);

        // Two consecutive moderate jitter spikes degrade once
        assert_eq!(net.observe(&jitter, 1090), Some(90));
        assert_eq!(net.tier, 1);

        // Severe spike degrades immediately
        let (_, _, _, severe) = answer(&request(3, true, 0, 1000), 1080).unwrap();
        assert_eq!(net.observe(&severe, 1160), Some(160));
        assert_eq!(net.tier, 2);
    }
}
