//! Session-local audio sharing. Only capture a playback endpoint, never a
//! microphone. The controller must subscribe and the host must opt in.
use super::*;
use std::sync::Weak;
use tokio::sync::Semaphore;

pub(super) const MAGIC: &[u8] = b"NDA1";
pub(super) const LISTEN: &[u8] = b"NDA1?";
const OFF: &[u8] = b"NDA1-";
const LIVE: &[u8] = b"NDA1+";
const ERROR: &[u8] = b"NDA1!";
const PCM: &[u8] = b"NDA1P";

#[derive(Default)]
pub(super) struct Audio {
    channel: Option<Channel<InvokeResponseBody>>,
    sender: Option<mpsc::UnboundedSender<OutgoingControl>>,
    capture: Option<Capture>,
    request: Option<Arc<()>>,
    status: Option<&'static str>,
}

struct Capture {
    token: Arc<()>,
    task: tokio::task::AbortHandle,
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
}
impl Output {
    fn push(&self, rate: u32, pcm: &[u8]) {
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            return;
        };
        let mut bytes = Vec::with_capacity(9 + pcm.len());
        bytes.extend_from_slice(PCM);
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(pcm);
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
    }
    fn receive(&mut self, role: SessionRole, bytes: &[u8]) -> bool {
        let old = self.state();
        match role {
            SessionRole::Host => {
                if bytes == LISTEN && self.state() != "requested" {
                    self.stop();
                    self.status = Some("requested");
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
                    } else if self.state() == "live"
                        && valid_pcm(bytes)
                        && ch
                            .send(InvokeResponseBody::Raw(bytes[5..].to_vec()))
                            .is_err()
                    {
                        self.stop();
                        self.notify(OFF);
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

    fn sync_audio_pending(&self, audio: &Audio) {
        self.audio_pending_atomic
            .store(audio.state() == "requested", Ordering::Release);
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
                app.sync_audio_pending(&g.audio);
            }
            app.emit_snapshot();
        });
    }

    pub(super) fn audio_frame(self: &Arc<Self>, sid: &str, bytes: &[u8]) {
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
                self.sync_audio_pending(&g.audio);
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
            audio.channel = Some(channel.ok_or("missing playback channel")?);
            audio.status = Some("requested");
            self.expire_request(audio);
            audio.notify(LISTEN);
        } else {
            if audio.capture.is_some() || audio.state() != "requested" {
                return Err("no pending audio request".into());
            }
            let token = Arc::new(());
            let weak = Arc::downgrade(&token);
            let output = Output {
                tx: audio.sender.clone().unwrap(),
                slots: Arc::new(Semaphore::new(4)),
                token: weak.clone(),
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
                }
                app.emit_snapshot();
            });
            audio.capture = Some(Capture {
                token,
                task: task.inner().abort_handle(),
            });
            audio.status = Some("live");
            audio.notify(LIVE);
        }
        self.sync_audio_pending(&g.audio);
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
        if channels == 0
            || !(8000..=96000).contains(&rate)
            || config.sample_format() != cpal::SampleFormat::F32
        {
            return;
        }
        let token = out.token.clone();
        let (failed, rx) = std::sync::mpsc::sync_channel(1);
        let len = 2 * (rate as usize / 50);
        let mut block = Vec::with_capacity(len);
        // CPAL's WASAPI backend requests loopback on a render device.
        let Ok(stream) = device.build_input_stream(
            &config.config(),
            move |data: &[f32], _| {
                for frame in data.chunks_exact(channels) {
                    let mono = frame.iter().sum::<f32>() / channels as f32;
                    block.extend_from_slice(&((mono.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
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
        ) else {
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
            self.sync_audio_pending(&g.audio);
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
}
