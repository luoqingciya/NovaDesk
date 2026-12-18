//! Persistent hardware encoder. No shell, files, network inputs or software
//! transcode. A failed backend falls back to the in-process JPEG encoder.
use novadesk_media::RawFrame;
use std::sync::Arc;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::Duration,
};

type Format = (u32, u32, u32, u8);

struct Worker {
    child: Child,
    input: SyncSender<Arc<RawFrame>>,
    output: Receiver<Vec<u8>>,
    format: Format,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(format: Format, backend: &str) -> Option<Self> {
        let (w, h, limit, qp) = format;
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
        cmd.args(["-nostdin", "-loglevel", "quiet"]);
        if backend == "h264_vaapi" {
            cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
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
            "-profile:v",
            if backend == "h264_vaapi" {
                "constrained_baseline"
            } else {
                "baseline"
            },
        ]);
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
            }
            _ => return None,
        }
        // Every frame must be independently decodable: both transport and UI
        // replace queued frames. framecrc emits the size BEFORE each access unit.
        let mut child = cmd
            .args([
                "-g",
                "1",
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
        })
    }
}

#[derive(Default)]
pub struct HardwareEncoder {
    worker: Option<Worker>,
    backend: usize,
}

impl HardwareEncoder {
    pub fn encode(&mut self, frame: &Arc<RawFrame>, limit: u32, quality: u8) -> Option<Vec<u8>> {
        #[cfg(target_os = "linux")]
        const BACKENDS: &[&str] = &["h264_vaapi", "h264_nvenc", "h264_qsv"];
        #[cfg(not(target_os = "linux"))]
        const BACKENDS: &[&str] = &["h264_nvenc", "h264_qsv", "h264_amf"];
        if frame.width == 0
            || frame.height == 0
            || frame.data.len() > 32 * 1024 * 1024
            || !frame.data.len().is_multiple_of(4)
            || frame.width as u64 * frame.height as u64 != (frame.data.len() / 4) as u64
        {
            return None;
        }
        let format = (frame.width, frame.height, limit, 45 - quality.min(90) / 4);
        while let Some(backend) = BACKENDS.get(self.backend) {
            if self.worker.as_ref().is_some_and(|w| w.format != format) {
                self.worker = None;
            }
            let starting = self.worker.is_none();
            if starting {
                self.worker = Worker::start(format, backend);
            }
            if let Some(worker) = &self.worker {
                let timeout = Duration::from_millis(if starting { 1200 } else { 180 });
                if worker.input.try_send(Arc::clone(frame)).is_ok() {
                    if let Ok(bytes) = worker.output.recv_timeout(timeout) {
                        if [7, 8, 5].iter().all(|kind| {
                            bytes
                                .windows(4)
                                .any(|s| s[..3] == [0, 0, 1] && s[3] & 31 == *kind)
                        }) {
                            return Some(bytes);
                        }
                    }
                }
            }
            self.worker = None;
            self.backend += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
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
