//! Session-local audio sharing. Only capture a playback endpoint, never a
//! microphone. The controller must subscribe and the host must opt in.
use super::*;
use novadesk_domain::SessionRole;
use std::sync::Weak;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub(super) const MAGIC: &[u8] = b"NDA1";
pub(super) const LISTEN: &[u8] = b"NDA1?";
const ADPCM_CAP: &[u8] = b"NDA1C";
const OFF: &[u8] = b"NDA1-";
const LIVE: &[u8] = b"NDA1+";
const ERROR: &[u8] = b"NDA1!";
const PCM: &[u8] = b"NDA1P";
const ADPCM: &[u8] = b"NDA1A";
const IPC_ADPCM_MAGIC: &[u8; 4] = b"ADPC";

const IMA_INDEX_TABLE: [i8; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Encodes a 20ms mono s16le PCM block into a self-contained 4:1 IMA-ADPCM block:
/// `[i16 initial_sample (LE), u8 initial_index, packed 4-bit nibbles...]`.
/// Carrying `step_index` across consecutive blocks avoids 50 Hz slope-overload distortion
/// while keeping every packet independently decodable after packet loss.
pub(crate) fn encode_ima_adpcm_with_index(pcm_le: &[u8], step_index: &mut u8) -> Vec<u8> {
    let samples = pcm_le.len() / 2;
    if samples == 0 {
        return Vec::new();
    }
    let first = i16::from_le_bytes([pcm_le[0], pcm_le[1]]);
    let remaining = samples - 1;
    let nibble_bytes = remaining.div_ceil(2);
    let mut out = Vec::with_capacity(3 + nibble_bytes);
    out.extend_from_slice(&first.to_le_bytes());
    let mut index: i32 = i32::from((*step_index).min(88));
    let mut predictor: i32 = i32::from(first);
    out.push(index as u8);

    let mut cur_byte = 0u8;
    for i in 1..samples {
        let sample = i32::from(i16::from_le_bytes([pcm_le[i * 2], pcm_le[i * 2 + 1]]));
        let step = IMA_STEP_TABLE[index as usize];
        let mut diff = sample - predictor;
        let mut nibble = 0u8;
        if diff < 0 {
            nibble = 8;
            diff = -diff;
        }
        let mut delta = step >> 3;
        if diff >= step {
            nibble |= 4;
            diff -= step;
            delta += step;
        }
        if diff >= (step >> 1) {
            nibble |= 2;
            diff -= step >> 1;
            delta += step >> 1;
        }
        if diff >= (step >> 2) {
            nibble |= 1;
            delta += step >> 2;
        }
        if (nibble & 8) != 0 {
            predictor -= delta;
        } else {
            predictor += delta;
        }
        predictor = predictor.clamp(-32768, 32767);
        index = (index + i32::from(IMA_INDEX_TABLE[nibble as usize])).clamp(0, 88);

        if (i - 1) % 2 == 0 {
            cur_byte = nibble & 0x0F;
        } else {
            cur_byte |= (nibble & 0x0F) << 4;
            out.push(cur_byte);
            cur_byte = 0;
        }
    }
    if remaining % 2 == 1 {
        out.push(cur_byte);
    }
    *step_index = index as u8;
    out
}

#[derive(Default)]
pub(super) struct Audio {
    channel: Option<Channel<InvokeResponseBody>>,
    sender: Option<mpsc::UnboundedSender<OutgoingControl>>,
    capture: Option<Capture>,
    request: Option<Arc<()>>,
    status: Option<&'static str>,
    use_adpcm: bool,
}

struct Capture {
    token: Arc<()>,
    task: tokio::task::AbortHandle,
    use_adpcm: Arc<AtomicBool>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) struct Block {
    bytes: Vec<u8>,
    token: Weak<()>,
    created: Instant,
    _slot: tokio::sync::OwnedSemaphorePermit,
}

impl Block {
    pub(super) fn packet(self) -> Option<E2EPacket> {
        if self.token.upgrade().is_none() || self.created.elapsed() > Duration::from_millis(120) {
            return None;
        }
        Some(E2EPacket::Video(self.bytes))
    }
}

struct Output {
    tx: mpsc::UnboundedSender<OutgoingControl>,
    slots: Arc<Semaphore>,
    token: Weak<()>,
    use_adpcm: Arc<AtomicBool>,
    adpcm_index: AtomicU8,
}
impl Output {
    fn push(&self, rate: u32, pcm: &[u8]) {
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            return;
        };
        let bytes = if self.use_adpcm.load(Ordering::Relaxed) {
            let mut idx = self.adpcm_index.load(Ordering::Relaxed);
            let adpcm = encode_ima_adpcm_with_index(pcm, &mut idx);
            self.adpcm_index.store(idx, Ordering::Relaxed);
            let mut buf = Vec::with_capacity(9 + adpcm.len());
            buf.extend_from_slice(ADPCM);
            buf.extend_from_slice(&rate.to_le_bytes());
            buf.extend_from_slice(&adpcm);
            buf
        } else {
            let mut buf = Vec::with_capacity(9 + pcm.len());
            buf.extend_from_slice(PCM);
            buf.extend_from_slice(&rate.to_le_bytes());
            buf.extend_from_slice(pcm);
            buf
        };
        let _ = self.tx.send(OutgoingControl::Audio(Block {
            bytes,
            token: self.token.clone(),
            created: Instant::now(),
            _slot: slot,
        }));
    }
}

fn valid_pcm(frame: &[u8]) -> bool {
    if !frame.starts_with(PCM) || frame.len() < 11 {
        return false;
    }
    let rate = u32::from_le_bytes(frame[5..9].try_into().unwrap());
    (8000..=96000).contains(&rate) && frame.len() == 9 + 2 * (rate as usize / 50)
}

fn valid_adpcm(frame: &[u8]) -> bool {
    if !frame.starts_with(ADPCM) || frame.len() < 13 {
        return false;
    }
    let rate = u32::from_le_bytes(frame[5..9].try_into().unwrap());
    let samples = rate as usize / 50;
    let expected_adpcm = 3 + samples.saturating_sub(1).div_ceil(2);
    (8000..=96000).contains(&rate) && frame.len() == 9 + expected_adpcm
}

fn build_audio_ipc_payload(bytes: &[u8]) -> Option<Vec<u8>> {
    if valid_adpcm(bytes) {
        let mut ipc = Vec::with_capacity(4 + bytes.len() - 5);
        ipc.extend_from_slice(IPC_ADPCM_MAGIC);
        ipc.extend_from_slice(&bytes[5..]);
        Some(ipc)
    } else if valid_pcm(bytes) {
        Some(bytes[5..].to_vec())
    } else {
        None
    }
}

impl Audio {
    pub(super) fn connected(tx: mpsc::UnboundedSender<OutgoingControl>) -> Self {
        Self {
            sender: Some(tx),
            ..Default::default()
        }
    }
    pub(super) fn state(&self) -> &'static str {
        self.status.unwrap_or("off")
    }
    fn notify(&self, bytes: &[u8]) {
        if let Some(tx) = &self.sender {
            let _ = tx.send(OutgoingControl::Packet(E2EPacket::Video(bytes.to_vec())));
        }
    }
    fn stop(&mut self) {
        self.request = None;
        self.capture = None;
        self.channel = None;
        self.status = None;
        self.use_adpcm = false;
    }
    fn receive(&mut self, role: SessionRole, bytes: &[u8]) -> bool {
        let old = self.state();
        match role {
            SessionRole::Host => {
                if bytes == LISTEN && !matches!(self.state(), "requested" | "live") {
                    self.stop();
                    self.status = Some("requested");
                } else if bytes == ADPCM_CAP && matches!(self.state(), "requested" | "live") {
                    self.use_adpcm = true;
                    if let Some(cap) = &self.capture {
                        cap.use_adpcm.store(true, Ordering::Relaxed);
                    }
                }
                if bytes == OFF {
                    self.stop();
                }
            }
            SessionRole::Controller => {
                if let Some(ch) = &self.channel {
                    if bytes == OFF || bytes == ERROR {
                        self.stop();
                        if bytes == ERROR {
                            self.status = Some("failed");
                        }
                    } else if bytes == LIVE {
                        self.status = Some("live");
                    } else if self.state() == "live" {
                        if let Some(ipc) = build_audio_ipc_payload(bytes) {
                            if ch.send(InvokeResponseBody::Raw(ipc)).is_err() {
                                self.stop();
                                self.notify(OFF);
                            }
                        }
                    }
                }
            }
        }
        old != self.state()
    }
}

impl AppState {
    pub(super) fn audio_pending(&self) -> bool {
        self.audio_pending_atomic.load(Ordering::Acquire)
    }

    pub(super) fn clear_audio_fast_path(&self) {
        self.audio_live_atomic.store(false, Ordering::Release);
        if let Ok(mut ch) = self.audio_playback_channel.lock() {
            *ch = None;
        }
    }

    fn sync_audio_flags(&self, audio: &Audio) {
        let state = audio.state();
        self.audio_pending_atomic
            .store(state == "requested", Ordering::Release);
        let live_playback = state == "live" && audio.channel.is_some();
        self.audio_live_atomic
            .store(live_playback, Ordering::Release);
        if !live_playback && audio.channel.is_none() {
            if let Ok(mut ch) = self.audio_playback_channel.lock() {
                *ch = None;
            }
        }
    }

    fn expire_request(self: &Arc<Self>, audio: &mut Audio) {
        let app = Arc::downgrade(self);
        let token = Arc::new(());
        audio.request = Some(token.clone());
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let Some(app) = app.upgrade() else { return };
            if let Ok(mut g) = app.inner.lock() {
                if g.audio.state() != "requested"
                    || !g
                        .audio
                        .request
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return;
                }
                g.audio.stop();
                g.audio.notify(OFF);
                app.sync_audio_flags(&g.audio);
            }
            app.emit_snapshot();
        });
    }

    pub(super) fn audio_frame(self: &Arc<Self>, sid: &str, bytes: &[u8]) {
        // Lock-free 50 Hz audio media fast path: avoids acquiring the global `self.inner`
        // mutex or holding any lock across Tauri's `Channel::send`.
        if bytes.starts_with(ADPCM) || bytes.starts_with(PCM) {
            if !self.audio_live_atomic.load(Ordering::Acquire) {
                return;
            }
            let Some(ipc) = build_audio_ipc_payload(bytes) else {
                return;
            };
            let ch_opt = self.audio_playback_channel.lock().ok().and_then(|g| {
                g.as_ref()
                    .filter(|(s, _)| s == sid)
                    .map(|(_, ch)| ch.clone())
            });
            if let Some(ch) = ch_opt {
                if ch.send(InvokeResponseBody::Raw(ipc)).is_err() {
                    if let Ok(mut g) = self.inner.lock() {
                        if matches!(&g.session, SessionState::Active { session_id, .. } if session_id == sid)
                        {
                            g.audio.stop();
                            g.audio.notify(OFF);
                            self.sync_audio_flags(&g.audio);
                        }
                    }
                    self.emit_snapshot();
                }
            }
            return;
        }

        let changed = self.inner.lock().is_ok_and(|mut g| {
            let SessionState::Active {
                session_id, role, ..
            } = &g.session
            else {
                return false;
            };
            if session_id != sid {
                return false;
            }
            let role = *role;
            let changed = g.audio.receive(role, bytes);
            if changed && g.audio.state() == "requested" {
                self.expire_request(&mut g.audio);
            }
            if changed {
                self.sync_audio_flags(&g.audio);
            }
            changed
        });
        if changed {
            self.emit_snapshot();
        }
    }

    pub(crate) fn set_audio(
        self: &Arc<Self>,
        sid: String,
        enabled: bool,
        channel: Option<Channel<InvokeResponseBody>>,
    ) -> Result<(), String> {
        let mut g = self.inner.lock().map_err(|_| "state unavailable")?;
        let SessionState::Active {
            session_id, role, ..
        } = &g.session
        else {
            return Err("inactive".into());
        };
        if session_id != &sid || g.audio.sender.is_none() {
            return Err("inactive".into());
        }
        let role = *role;
        let audio = &mut g.audio;
        if !enabled {
            audio.stop();
            audio.notify(OFF);
        } else if role == SessionRole::Controller {
            let ch = channel.ok_or("missing playback channel")?;
            if let Ok(mut slot) = self.audio_playback_channel.lock() {
                *slot = Some((sid.clone(), ch.clone()));
            }
            audio.channel = Some(ch);
            audio.status = Some("requested");
            self.expire_request(audio);
            audio.notify(LISTEN);
            audio.notify(ADPCM_CAP);
        } else {
            if audio.capture.is_some() || audio.state() != "requested" {
                return Err("no pending audio request".into());
            }
            let token = Arc::new(());
            let weak = Arc::downgrade(&token);
            let use_adpcm = Arc::new(AtomicBool::new(audio.use_adpcm));
            let output = Output {
                tx: audio.sender.clone().unwrap(),
                slots: Arc::new(Semaphore::new(4)),
                token: weak.clone(),
                use_adpcm: Arc::clone(&use_adpcm),
                adpcm_index: AtomicU8::new(0),
            };
            let app = Arc::downgrade(self);
            let task = tauri::async_runtime::spawn(async move {
                capture(output).await;
                let Some(app) = app.upgrade() else { return };
                if let Ok(mut state) = app.inner.lock() {
                    if !state
                        .audio
                        .capture
                        .as_ref()
                        .is_some_and(|c| weak.ptr_eq(&Arc::downgrade(&c.token)))
                    {
                        return;
                    }
                    state.audio.stop();
                    state.audio.status = Some("failed");
                    state.audio.notify(ERROR);
                    app.sync_audio_flags(&state.audio);
                }
                app.emit_snapshot();
            });
            audio.capture = Some(Capture {
                token,
                task: task.inner().abort_handle(),
                use_adpcm,
            });
            audio.status = Some("live");
            audio.notify(LIVE);
        }
        self.sync_audio_flags(&g.audio);
        drop(g);
        self.emit_snapshot();
        Ok(())
    }
}

#[cfg(target_os = "linux")]
async fn capture(out: Output) {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    let Ok(mut child) = tokio::process::Command::new("parec")
        .args([
            "--device=@DEFAULT_MONITOR@",
            "--format=s16le",
            "--rate=48000",
            "--channels=1",
            "--latency-msec=40",
            "--raw",
        ])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
    else {
        return;
    };
    let Some(mut pipe) = child.stdout.take() else {
        return;
    };
    let mut block = [0u8; 1920];
    while pipe.read_exact(&mut block).await.is_ok() {
        out.push(48000, &block);
    }
}

#[cfg(windows)]
async fn capture(out: Output) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let _ = tokio::task::spawn_blocking(move || {
        let Some(device) = cpal::default_host().default_output_device() else {
            return;
        };
        let Ok(config) = device.default_output_config() else {
            return;
        };
        let rate = config.sample_rate().0;
        let channels = config.channels() as usize;
        if channels == 0 || !(8000..=96000).contains(&rate) {
            return;
        }
        let token = out.token.clone();
        let (failed, rx) = std::sync::mpsc::sync_channel(1);
        let len = 2 * (rate as usize / 50);
        let mut block = Vec::with_capacity(len);
        // CPAL's WASAPI backend requests loopback on a render device; support F32, I16, and I32.
        let stream_res = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &config.config(),
                move |data: &[f32], _| {
                    for frame in data.chunks_exact(channels) {
                        let mono = frame.iter().sum::<f32>() / channels as f32;
                        block.extend_from_slice(
                            &((mono.clamp(-1., 1.) * 32767.) as i16).to_le_bytes(),
                        );
                        if block.len() == len {
                            out.push(rate, &block);
                            block.clear();
                        }
                    }
                },
                move |_| {
                    let _ = failed.try_send(());
                },
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                &config.config(),
                move |data: &[i16], _| {
                    for frame in data.chunks_exact(channels) {
                        let sum: i64 = frame.iter().map(|&s| i64::from(s)).sum();
                        let mono = (sum / channels as i64).clamp(-32768, 32767) as i16;
                        block.extend_from_slice(&mono.to_le_bytes());
                        if block.len() == len {
                            out.push(rate, &block);
                            block.clear();
                        }
                    }
                },
                move |_| {
                    let _ = failed.try_send(());
                },
                None,
            ),
            cpal::SampleFormat::I32 => device.build_input_stream(
                &config.config(),
                move |data: &[i32], _| {
                    for frame in data.chunks_exact(channels) {
                        let sum: i64 = frame.iter().map(|&s| i64::from(s >> 16)).sum();
                        let mono = (sum / channels as i64).clamp(-32768, 32767) as i16;
                        block.extend_from_slice(&mono.to_le_bytes());
                        if block.len() == len {
                            out.push(rate, &block);
                            block.clear();
                        }
                    }
                },
                move |_| {
                    let _ = failed.try_send(());
                },
                None,
            ),
            _ => return,
        };
        let Ok(stream) = stream_res else {
            return;
        };
        if stream.play().is_err() {
            return;
        }
        while token.strong_count() > 0
            && matches!(
                rx.recv_timeout(Duration::from_millis(40)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            )
        {}
    })
    .await;
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn capture(_out: Output) {}

impl AppState {
    pub fn stop_listening(&self) {
        if let Ok(mut g) = self.inner.lock() {
            if g.audio.channel.is_none() {
                return;
            }
            g.audio.stop();
            g.audio.notify(OFF);
            self.sync_audio_flags(&g.audio);
        }
        self.emit_snapshot();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_requires_local_approval() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut audio = Audio::connected(tx);
        assert!(audio.receive(SessionRole::Host, LISTEN));
        assert!(!audio.receive(SessionRole::Host, LIVE));
        assert_eq!(audio.state(), "requested");
        assert!(audio.capture.is_none() && rx.try_recv().is_err());
        assert!(audio.receive(SessionRole::Host, OFF));
        assert_eq!(audio.state(), "off");
        assert!(!audio.receive(SessionRole::Controller, LIVE));
    }

    #[test]
    fn bounded_frames_expire_on_stop() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let token = Arc::new(());
        let out = Output {
            tx,
            slots: Arc::new(Semaphore::new(2)),
            token: Arc::downgrade(&token),
            use_adpcm: Arc::new(AtomicBool::new(false)),
            adpcm_index: AtomicU8::new(0),
        };
        for _ in 0..3 {
            out.push(48000, &[0; 1920]);
        }
        assert_eq!(rx.len(), 2);
        let OutgoingControl::Audio(first) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(valid_pcm(&first.bytes));
        assert!(!valid_pcm(&first.bytes[..1928]));
        assert!(first.packet().is_some());
        drop(token);
        let OutgoingControl::Audio(last) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(last.packet().is_none());
    }

    #[test]
    fn ima_adpcm_negotiates_and_compresses_4x() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut audio = Audio::connected(tx.clone());
        assert!(audio.receive(SessionRole::Host, LISTEN));
        assert!(!audio.use_adpcm);
        audio.receive(SessionRole::Host, ADPCM_CAP);
        assert!(audio.use_adpcm);

        let token = Arc::new(());
        let out = Output {
            tx,
            slots: Arc::new(Semaphore::new(2)),
            token: Arc::downgrade(&token),
            use_adpcm: Arc::new(AtomicBool::new(true)),
            adpcm_index: AtomicU8::new(0),
        };
        let mut pcm = Vec::with_capacity(1920);
        for i in 0..960 {
            let s = ((i as f32 * 0.1).sin() * 12000.0) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        out.push(48000, &pcm);
        let OutgoingControl::Audio(blk) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(valid_adpcm(&blk.bytes));
        assert!(
            blk.bytes.len() < 520,
            "expected ~4x compression, got {}",
            blk.bytes.len()
        );
    }
}
