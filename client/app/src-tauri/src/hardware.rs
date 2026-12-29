//! Persistent hardware encoder supporting both legacy all-IDR (`-g 1`) and
//! modern inter-frame P-frame (`-g 120 -bf 0`) H.264 streams with PLI keyframe reset,
//! SPS/PPS caching, and non-blocking single-backend probing.
//! No shell, files, network inputs, or software transcode.
use novadesk_media::RawFrame;
use std::sync::Arc;
use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

/// Key used to decide whether an active FFmpeg worker must be respawned.
/// Deliberately excludes `fps` and quantizes `qp` to coarse buckets (step 4) so
/// minor congestion-tier jitter does not kill/respawn FFmpeg and freeze video.
type Format = (u32, u32, u32, u8, bool);

pub struct EncodedH264 {
    pub bytes: Vec<u8>,
    pub keyframe: bool,
}

enum StartError {
    FfmpegMissing,
    Failed,
}

struct Worker {
    child: Child,
    input: SyncSender<Arc<RawFrame>>,
    output: Receiver<Vec<u8>>,
    format: Format,
    emitted_idr: bool,
    sps_pps: Vec<u8>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(format: Format, nominal_fps: u8, backend: &str) -> Result<Self, StartError> {
        let (w, h, limit, qp, pframe) = format;
        let capped_w = if limit == 0 { w } else { w.min(limit) };
        let width = capped_w.min(4096) & !1;
        let height = ((h as u64 * width as u64 / w as u64) as u32) & !1;
        if width < 16 || !(16..=4096).contains(&height) {
            return Err(StartError::Failed);
        }
        let fps = nominal_fps.clamp(10, 60);
        let mut cmd = Command::new("ffmpeg");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        // NOTE: Never pass `-fflags nobuffer -flags low_delay` before rawvideo `-i pipe:0` —
        // on modern FFmpeg (e.g. FFmpeg 7/8/9 + VAAPI/NVENC/QSV), that breaks filter graph
        // hardware frame initialization and causes immediate stalls/deadlocks.
        cmd.args(["-nostdin", "-loglevel", "quiet"]);
        if backend == "h264_vaapi" {
            let device = std::env::var("NOVADESK_VAAPI_DEVICE")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| {
                    (128..=135)
                        .map(|n| format!("/dev/dri/renderD{n}"))
                        .find(|p| std::path::Path::new(p).exists())
                })
                .unwrap_or_else(|| "/dev/dri/renderD128".to_string());
            cmd.args(["-vaapi_device", &device]);
        }
        let mut filter = format!("scale={width}:{height}:flags=fast_bilinear,format=nv12");
        if backend == "h264_vaapi" {
            filter.push_str(",hwupload");
        }
        cmd.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s",
            &format!("{w}x{h}"),
            "-r",
            &fps.to_string(),
            "-i",
            "pipe:0",
            "-map",
            "0:v",
            "-vf",
            &filter,
            "-c:v",
            backend,
        ]);
        if backend != "h264_mf" {
            cmd.args([
                "-profile:v",
                if backend == "h264_vaapi" {
                    "constrained_baseline"
                } else {
                    "baseline"
                },
            ]);
        }
        match backend {
            "h264_vaapi" => {
                cmd.args(["-async_depth", "1", "-qp", &qp.to_string()]);
            }
            "h264_nvenc" => {
                cmd.args([
                    "-preset",
                    "p1",
                    "-tune",
                    "ull",
                    "-zerolatency",
                    "1",
                    "-qp",
                    &qp.to_string(),
                ]);
                if pframe {
                    cmd.args(["-forced-idr", "1"]);
                }
            }
            "h264_qsv" => {
                cmd.args([
                    "-async_depth",
                    "1",
                    "-look_ahead",
                    "0",
                    "-global_quality",
                    &qp.to_string(),
                ]);
            }
            "h264_amf" => {
                cmd.args([
                    "-usage",
                    "ultralowlatency",
                    "-rc",
                    "cqp",
                    "-qp_i",
                    &qp.to_string(),
                ]);
                if pframe {
                    cmd.args(["-qp_p", &qp.saturating_add(2).min(51).to_string()]);
                }
            }
            "h264_mf" => {
                // Force low-delay hardware VBR so Media Foundation emits frames without
                // multi-frame lookahead buffering.
                let pixels = u64::from(width) * u64::from(height);
                let base_kbps = (pixels * 4 / 1000).clamp(1500, 12000);
                let q_scale = u64::from((52u8.saturating_sub(qp)).clamp(8, 36));
                let kbps = (base_kbps * q_scale / 24).clamp(800, 16000);
                cmd.args([
                    "-hw_encoding",
                    "1",
                    "-scenario",
                    "display_remoting",
                    "-rate_control",
                    "ld_vbr",
                    "-b:v",
                    &format!("{kbps}k"),
                    "-maxrate",
                    &format!("{}k", kbps * 3 / 2),
                    "-bufsize",
                    &format!("{}k", (kbps / 4).max(250)),
                ]);
            }
            _ => return Err(StartError::Failed),
        }
        let gop = if pframe { "120" } else { "1" };
        // framecrc emits the exact access unit size BEFORE each Annex B unit.
        let mut child = cmd
            .args([
                "-g",
                gop,
                "-bf",
                "0",
                "-f",
                "tee",
                "[f=framecrc:flush_packets=1]pipe:2|[f=h264:flush_packets=1]pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    StartError::FfmpegMissing
                } else {
                    StartError::Failed
                }
            })?;
        let mut stdin = child.stdin.take().ok_or(StartError::Failed)?;
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            extern "C" {
                fn fcntl(fd: i32, cmd: i32, ...) -> i32;
            }
            // Best-effort enlarge Linux stdin pipe from 64 KiB to 1 MiB to cut
            // kernel context switches when feeding 8–33 MB raw BGRA frames.
            const F_SETPIPE_SZ: i32 = 1031;
            unsafe {
                let _ = fcntl(stdin.as_raw_fd(), F_SETPIPE_SZ, 1024 * 1024);
            }
        }
        let mut stdout = child.stdout.take().ok_or(StartError::Failed)?;
        let mut lines = BufReader::new(child.stderr.take().ok_or(StartError::Failed)?).lines();
        let (input, rx) = mpsc::sync_channel::<Arc<RawFrame>>(1);
        let (tx, output) = mpsc::sync_channel(1);
        // Separate writer and reader threads so full OS pipes on large BGRA frames
        // never deadlock FFmpeg while it is emitting an encoded access unit.
        std::thread::spawn(move || {
            while let Ok(data) = rx.recv() {
                if stdin.write_all(&data.data).is_err() || stdin.flush().is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            while let Some(Ok(line)) = lines
                .by_ref()
                .find(|l| !matches!(l, Ok(s) if s.starts_with('#')))
            {
                let Some(size) = line
                    .split(',')
                    .nth(4)
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .filter(|n| (8..=8 * 1024 * 1024).contains(n))
                else {
                    break;
                };
                let mut unit = vec![0; size];
                if stdout.read_exact(&mut unit).is_err() || tx.send(unit).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            output,
            format,
            emitted_idr: false,
            sps_pps: Vec::new(),
        })
    }
}

fn contains_nal(bytes: &[u8], kind: u8) -> bool {
    bytes
        .windows(4)
        .any(|s| s[..3] == [0, 0, 1] && (s[3] & 31) == kind)
}

/// Extracts Annex B SPS (type 7) and PPS (type 8) NAL units including start codes
/// so subsequent IDR keyframes remain self-contained across GPU vendors.
fn extract_sps_pps(bytes: &[u8]) -> Vec<u8> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == 0 && bytes[i + 1] == 0 {
            if bytes[i + 2] == 1 {
                starts.push((i, i + 3));
                i += 3;
                continue;
            }
            if i + 4 < bytes.len() && bytes[i + 2] == 0 && bytes[i + 3] == 1 {
                starts.push((i, i + 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    let mut out = Vec::new();
    for (idx, &(sc_pos, nal_pos)) in starts.iter().enumerate() {
        if nal_pos >= bytes.len() {
            continue;
        }
        let end = starts
            .get(idx + 1)
            .map(|&(next_sc, _)| next_sc)
            .unwrap_or(bytes.len());
        let nal_type = bytes[nal_pos] & 31;
        if nal_type == 7 || nal_type == 8 {
            out.extend_from_slice(&bytes[sc_pos..end]);
        }
    }
    out
}

#[derive(Default)]
pub struct HardwareEncoder {
    worker: Option<Worker>,
    backend: usize,
    retry_after: Option<Instant>,
    consecutive_failures: u8,
    probe_rounds: u8,
    had_working_backend: bool,
    permanently_disabled: bool,
}

impl HardwareEncoder {
    pub fn reset(&mut self) {
        self.worker = None;
    }

    #[cfg(test)]
    pub fn encode(&mut self, frame: &Arc<RawFrame>, limit: u32, quality: u8) -> Option<Vec<u8>> {
        self.encode_ext(frame, limit, quality, 60, false, false)
            .map(|out| out.bytes)
    }

    pub fn encode_ext(
        &mut self,
        frame: &Arc<RawFrame>,
        limit: u32,
        quality: u8,
        fps: u8,
        pframe: bool,
        force_keyframe: bool,
    ) -> Option<EncodedH264> {
        #[cfg(target_os = "linux")]
        const BACKENDS: &[&str] = &["h264_vaapi", "h264_nvenc", "h264_qsv"];
        #[cfg(not(target_os = "linux"))]
        const BACKENDS: &[&str] = &["h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"];

        if self.permanently_disabled {
            return None;
        }
        if let Some(until) = self.retry_after {
            if Instant::now() < until {
                return None;
            }
            self.retry_after = None;
            self.backend = 0;
        }

        if frame.width == 0
            || frame.height == 0
            || frame.data.len() > 128 * 1024 * 1024
            || !frame.data.len().is_multiple_of(4)
            || frame.width as u64 * frame.height as u64 != (frame.data.len() / 4) as u64
        {
            return None;
        }
        let raw_qp = 45 - quality.min(90) / 4;
        let qp_bucket = ((raw_qp + 1) / 4 * 4).clamp(20, 44);
        let format = (frame.width, frame.height, limit, qp_bucket, pframe);

        // Probe at most ONE hardware backend per encode_ext call so a failing/missing GPU
        // never blocks the capture thread across multiple sequential startup timeouts.
        let Some(&backend) = BACKENDS.get(self.backend) else {
            self.schedule_retry();
            return None;
        };

        let need_restart = self
            .worker
            .as_ref()
            .is_some_and(|w| w.format != format || (force_keyframe && pframe && w.emitted_idr));
        if need_restart {
            self.worker = None;
        }
        let starting = self.worker.is_none();
        if starting {
            match Worker::start(format, fps, backend) {
                Ok(worker) => self.worker = Some(worker),
                Err(StartError::FfmpegMissing) => {
                    self.permanently_disabled = true;
                    return None;
                }
                Err(StartError::Failed) => {
                    self.advance_backend(BACKENDS.len());
                    return None;
                }
            }
        }
        if let Some(worker) = self.worker.as_mut() {
            let timeout = Duration::from_millis(if starting { 650 } else { 250 });
            if worker.input.try_send(Arc::clone(frame)).is_ok() {
                if let Ok(mut bytes) = worker.output.recv_timeout(timeout) {
                    let has_idr = contains_nal(&bytes, 5);
                    let has_sps_pps = contains_nal(&bytes, 7) && contains_nal(&bytes, 8);
                    if has_idr && has_sps_pps {
                        worker.sps_pps = extract_sps_pps(&bytes);
                        worker.emitted_idr = true;
                        self.had_working_backend = true;
                        self.consecutive_failures = 0;
                        return Some(EncodedH264 {
                            bytes,
                            keyframe: true,
                        });
                    }
                    if has_idr && !worker.sps_pps.is_empty() {
                        let mut merged = Vec::with_capacity(worker.sps_pps.len() + bytes.len());
                        merged.extend_from_slice(&worker.sps_pps);
                        merged.append(&mut bytes);
                        worker.emitted_idr = true;
                        self.had_working_backend = true;
                        self.consecutive_failures = 0;
                        return Some(EncodedH264 {
                            bytes: merged,
                            keyframe: true,
                        });
                    }
                    if pframe && worker.emitted_idr && contains_nal(&bytes, 1) {
                        self.had_working_backend = true;
                        self.consecutive_failures = 0;
                        return Some(EncodedH264 {
                            bytes,
                            keyframe: false,
                        });
                    }
                }
            }
        }
        let was_running = !starting || self.had_working_backend;
        self.worker = None;
        if was_running && self.consecutive_failures == 0 {
            // Allow one transient GPU hiccup or slow PLI cold-start on a proven working
            // backend before falling through to another backend or software JPEG.
            self.consecutive_failures = 1;
            return None;
        }
        self.consecutive_failures = 0;
        self.advance_backend(BACKENDS.len());
        None
    }

    fn advance_backend(&mut self, total_backends: usize) {
        self.backend += 1;
        if self.backend >= total_backends {
            self.schedule_retry();
        }
    }

    fn schedule_retry(&mut self) {
        self.probe_rounds = self.probe_rounds.saturating_add(1);
        if !self.had_working_backend && self.probe_rounds >= 2 {
            self.permanently_disabled = true;
            return;
        }
        let cooldown_secs = if self.probe_rounds <= 1 { 30 } else { 120 };
        self.retry_after = Some(Instant::now() + Duration::from_secs(cooldown_secs));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn nal_classifier_and_sps_pps_extractor_work() {
        let idr = [
            0, 0, 0, 1, 0x67, 0x42, 0x40, 0x2a, 0, 0, 0, 1, 0x68, 0xce, 0x3c, 0, 0, 0, 1, 0x65,
            0x88, 0x84,
        ];
        assert!(super::contains_nal(&idr, 7));
        assert!(super::contains_nal(&idr, 8));
        assert!(super::contains_nal(&idr, 5));
        let params = super::extract_sps_pps(&idr);
        assert_eq!(
            params,
            vec![0, 0, 0, 1, 0x67, 0x42, 0x40, 0x2a, 0, 0, 0, 1, 0x68, 0xce, 0x3c]
        );

        let delta = [0, 0, 0, 1, 0x41, 0x9a, 0x22];
        assert!(super::contains_nal(&delta, 1));
        assert!(!super::contains_nal(&delta, 5));
        assert!(super::extract_sps_pps(&delta).is_empty());
    }

    #[test]
    #[ignore = "requires FFmpeg and a working H.264 GPU encoder"]
    fn gpu_encodes_independent_and_pframe_streams() {
        let mut encoder = super::HardwareEncoder::default();
        for i in 0..5 {
            let frame = novadesk_media::generate_test_pattern_bgra(1920, 1080, i);
            let data = encoder
                .encode(&std::sync::Arc::new(frame), 1280, 60)
                .expect("no hardware encoder");
            assert!(data.starts_with(&[0, 0, 0, 1]));
        }
        // Also verify inter-frame P-frame encoding produces IDR followed by delta slices.
        encoder.reset();
        for i in 0..5 {
            let frame = novadesk_media::generate_test_pattern_bgra(1920, 1080, i + 10);
            let out = encoder
                .encode_ext(&std::sync::Arc::new(frame), 1280, 68, 60, true, false)
                .expect("no hardware encoder for p-frames");
            assert_eq!(out.keyframe, i == 0);
        }
    }
}
