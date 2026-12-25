//! Persistent hardware encoder supporting both legacy all-IDR (`-g 1`) and
//! modern inter-frame P-frame (`-g 120 -bf 0`) H.264 streams with PLI keyframe reset
//! and transient-error retry cooldown. No shell, files, network inputs, or software transcode.
use novadesk_media::RawFrame;
use std::sync::Arc;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

type Format = (u32, u32, u32, u8, bool);

pub struct EncodedH264 {
    pub bytes: Vec<u8>,
    pub keyframe: bool,
}

struct Worker {
    child: Child,
    input: SyncSender<Arc<RawFrame>>,
    output: Receiver<Vec<u8>>,
    format: Format,
    emitted_idr: bool,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(format: Format, backend: &str) -> Option<Self> {
        let (w, h, limit, qp, pframe) = format;
        let width = w.min(limit) & !1;
        let height = ((h as u64 * width as u64 / w as u64) as u32) & !1;
        if width < 16 || !(16..=4096).contains(&height) {
            return None;
        }
        let mut cmd = Command::new("ffmpeg");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.args([
            "-nostdin",
            "-loglevel",
            "quiet",
            "-fflags",
            "nobuffer",
            "-flags",
            "low_delay",
        ]);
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
            "60",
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
                let mf_quality = (100u8.saturating_sub(qp.saturating_mul(2))).clamp(25, 95);
                cmd.args([
                    "-rate_control",
                    "quality",
                    "-quality",
                    &mf_quality.to_string(),
                ]);
            }
            _ => return None,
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
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let mut stdout = child.stdout.take()?;
        let mut lines = BufReader::new(child.stderr.take()?).lines();
        let (input, rx) = mpsc::sync_channel::<Arc<RawFrame>>(1);
        let (tx, output) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            while let Ok(data) = rx.recv() {
                if stdin.write_all(&data.data).is_err() {
                    break;
                }
                let Some(Ok(line)) = lines
                    .by_ref()
                    .find(|l| !matches!(l, Ok(s) if s.starts_with('#')))
                else {
                    break;
                };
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
        Some(Self {
            child,
            input,
            output,
            format,
            emitted_idr: false,
        })
    }
}

fn contains_nal(bytes: &[u8], kind: u8) -> bool {
    bytes
        .windows(4)
        .any(|s| s[..3] == [0, 0, 1] && (s[3] & 31) == kind)
}

#[derive(Default)]
pub struct HardwareEncoder {
    worker: Option<Worker>,
    backend: usize,
    retry_after: Option<Instant>,
    consecutive_failures: u8,
}

impl HardwareEncoder {
    pub fn reset(&mut self) {
        self.worker = None;
    }

    #[cfg(test)]
    pub fn encode(&mut self, frame: &Arc<RawFrame>, limit: u32, quality: u8) -> Option<Vec<u8>> {
        self.encode_ext(frame, limit, quality, false, false)
            .map(|out| out.bytes)
    }

    pub fn encode_ext(
        &mut self,
        frame: &Arc<RawFrame>,
        limit: u32,
        quality: u8,
        pframe: bool,
        force_keyframe: bool,
    ) -> Option<EncodedH264> {
        #[cfg(target_os = "linux")]
        const BACKENDS: &[&str] = &["h264_vaapi", "h264_nvenc", "h264_qsv"];
        #[cfg(not(target_os = "linux"))]
        const BACKENDS: &[&str] = &["h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"];

        if let Some(until) = self.retry_after {
            if Instant::now() < until {
                return None;
            }
            self.retry_after = None;
            self.backend = 0;
        }

        if frame.width == 0
            || frame.height == 0
            || frame.data.len() > 32 * 1024 * 1024
            || !frame.data.len().is_multiple_of(4)
            || frame.width as u64 * frame.height as u64 != (frame.data.len() / 4) as u64
        {
            return None;
        }
        let format = (
            frame.width,
            frame.height,
            limit,
            45 - quality.min(90) / 4,
            pframe,
        );
        while let Some(backend) = BACKENDS.get(self.backend) {
            let need_restart = self
                .worker
                .as_ref()
                .is_some_and(|w| w.format != format || (force_keyframe && pframe && w.emitted_idr));
            if need_restart {
                self.worker = None;
            }
            let starting = self.worker.is_none();
            if starting {
                self.worker = Worker::start(format, backend);
            }
            if let Some(worker) = self.worker.as_mut() {
                let timeout = Duration::from_millis(if starting { 1200 } else { 450 });
                if worker.input.try_send(Arc::clone(frame)).is_ok() {
                    if let Ok(bytes) = worker.output.recv_timeout(timeout) {
                        let is_idr = contains_nal(&bytes, 7)
                            && contains_nal(&bytes, 8)
                            && contains_nal(&bytes, 5);
                        if is_idr {
                            worker.emitted_idr = true;
                            self.consecutive_failures = 0;
                            return Some(EncodedH264 {
                                bytes,
                                keyframe: true,
                            });
                        }
                        if pframe && worker.emitted_idr && contains_nal(&bytes, 1) {
                            self.consecutive_failures = 0;
                            return Some(EncodedH264 {
                                bytes,
                                keyframe: false,
                            });
                        }
                    }
                }
            }
            let was_running = !starting;
            self.worker = None;
            if was_running && self.consecutive_failures == 0 {
                // Allow one transient GPU hiccup on a previously working backend before
                // giving up and falling back to another backend or software JPEG.
                self.consecutive_failures = 1;
                return None;
            }
            self.consecutive_failures = 0;
            self.backend += 1;
        }
        // Cooldown before retrying hardware backends rather than permanently disabling GPU.
        self.retry_after = Some(Instant::now() + Duration::from_secs(30));
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn nal_classifier_identifies_idr_and_delta_slices() {
        let idr = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 3,
        ];
        assert!(super::contains_nal(&idr, 7));
        assert!(super::contains_nal(&idr, 8));
        assert!(super::contains_nal(&idr, 5));

        let delta = [0, 0, 0, 1, 0x41, 0x9a, 0x22];
        assert!(super::contains_nal(&delta, 1));
        assert!(!super::contains_nal(&delta, 5));
    }

    #[test]
    #[ignore = "requires FFmpeg and a working H.264 GPU encoder"]
    fn gpu_encodes_independent_frames() {
        let mut encoder = super::HardwareEncoder::default();
        for i in 0..5 {
            let frame = novadesk_media::generate_test_pattern_bgra(1920, 1080, i);
            let data = encoder
                .encode(&std::sync::Arc::new(frame), 1280, 60)
                .expect("no hardware encoder");
            assert!(data.starts_with(&[0, 0, 0, 1]));
        }
    }
}
