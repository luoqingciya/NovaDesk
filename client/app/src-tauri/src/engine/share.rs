//! Desktop-only, opt-in transfers. NDF1 is an extension of the encrypted
//! media stream (using a distinct magic from NDS1 video packets). Only the
//! controller probes, so legacy hosts ignore it and legacy controllers never
//! receive unfamiliar frames.
mod bulk;
use super::{AppState, E2EPacket, OutgoingControl, SessionScope, SessionState};
pub(super) use bulk::Cache;
use bulk::{Bulk, CAPS, PIPE, RELEASE, STREAM};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

pub(super) const MAGIC: &[u8] = b"NDF1";
const CHUNK: usize = 64 * 1024;
const PIPE_WINDOW_CHUNKS: usize = 4;
const FILE_LIMIT: usize = 8 * 1024 * 1024;
const TEXT_LIMIT: usize = 64 * 1024;
const HELLO: u8 = 0;
const TEXT: u8 = 1;
const FILE: u8 = 2;
const NEXT: u8 = 3;
const DATA: u8 = 4;
const STOP: u8 = 5;
const HEADER: usize = 17;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Connecting,
    Idle,
    Offered,
    Incoming,
    Sending,
    Receiving,
    Received,
    Sent,
    WaitingSave,
    Failed,
    Stopped,
    Expired,
    Saved,
}

#[derive(Serialize)]
pub(crate) struct Status {
    phase: Phase,
    id: String,
    name: Option<String>,
    size: usize,
    done: usize,
    text: Option<String>,
    extended: bool,
    queue: Vec<String>,
    history: Vec<bulk::Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Status,
    Text,
    File,
    Accept,
    Cancel,
    Save,
    Dismiss,
    ClearHistory,
    ClearQueue,
}

struct Job {
    id: u64,
    name: Option<String>,
    bytes: Vec<u8>,
    size: usize,
    offset: usize,
    sent: usize,
    touched: Instant,
}

pub(super) struct Link {
    session: String,
    tx: UnboundedSender<OutgoingControl>,
    controller: bool,
    phase: Phase,
    job: Option<Job>,
    last_busy: Option<Instant>,
    bulk: Bulk,
    chunks: std::sync::Arc<tokio::sync::Semaphore>,
}

fn valid_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "" | "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) && !(stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
        && name.len() <= 240
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn valid_size(file: bool, size: usize) -> bool {
    size > 0 && size <= if file { FILE_LIMIT } else { TEXT_LIMIT }
}

impl Link {
    pub(super) fn new(
        session: &str,
        tx: UnboundedSender<OutgoingControl>,
        controller: bool,
    ) -> Self {
        let link = Self {
            session: session.into(),
            tx,
            controller,
            phase: Phase::Connecting,
            job: None,
            last_busy: None,
            bulk: Bulk::default(),
            chunks: std::sync::Arc::new(tokio::sync::Semaphore::new(4)),
        };
        if controller {
            link.send(HELLO, 0, 0, &[]);
        }
        link
    }

    pub(in crate::engine) fn negotiate_pipeline(&self) {
        if self.controller {
            self.send(PIPE, 0, 0, &[]);
        }
    }

    fn send(&self, kind: u8, id: u64, offset: usize, body: &[u8]) {
        self.send_with_permit(kind, id, offset, body, None);
    }

    fn send_with_permit(
        &self,
        kind: u8,
        id: u64,
        offset: usize,
        body: &[u8],
        permit: Option<tokio::sync::OwnedSemaphorePermit>,
    ) {
        let mut frame = Vec::with_capacity(HEADER + body.len());
        frame.extend_from_slice(MAGIC);
        frame.push(kind);
        frame.extend_from_slice(&id.to_be_bytes());
        frame.extend_from_slice(&(offset as u32).to_be_bytes());
        frame.extend_from_slice(body);
        let packet = E2EPacket::Video(frame);
        let outgoing = if kind == DATA {
            let Some(p) = permit.or_else(|| self.chunks.clone().try_acquire_owned().ok()) else {
                return;
            };
            OutgoingControl::FileChunk(packet, p)
        } else {
            OutgoingControl::Packet(packet)
        };
        let _ = self.tx.send(outgoing);
    }

    fn status(&self) -> Status {
        let job = self.job.as_ref();
        Status {
            phase: self.phase,
            extended: self.bulk.enabled,
            queue: self.bulk.names(),
            history: self.bulk.history.iter().cloned().collect(),
            id: job.map(|j| j.id.to_string()).unwrap_or_default(),
            name: job.and_then(|j| j.name.clone()),
            size: job.map_or(0, |j| j.size),
            done: job.map_or(0, |j| j.offset),
            text: job
                .filter(|j| self.phase == Phase::Received && j.name.is_none())
                .and_then(|j| String::from_utf8(j.bytes.clone()).ok()),
        }
    }

    fn finish(&mut self, phase: Phase, notify: bool) {
        if let Some(job) = self.job.take() {
            if self.phase != Phase::WaitingSave {
                let outgoing = matches!(self.phase, Phase::Sending | Phase::Offered);
                let result = if phase == Phase::Idle {
                    Phase::Received
                } else {
                    phase
                };
                self.bulk.record(&job, result, outgoing);
            }
            if notify {
                self.send(STOP, job.id, 0, &[]);
            } else if self.phase == Phase::Received && self.bulk.disk.is_some() {
                self.send(
                    if phase == Phase::Expired {
                        STOP
                    } else {
                        RELEASE
                    },
                    job.id,
                    0,
                    &[],
                );
            }
        }
        self.bulk.disk = None;
        if phase != Phase::Sent {
            self.bulk.queue.clear();
        }
        self.phase = phase;
    }

    pub(super) fn expire(&mut self) {
        // Never discard an already-received file while the user has the Save dialog open.
        if matches!(self.phase, Phase::Received | Phase::WaitingSave) {
            return;
        }
        if self
            .job
            .as_ref()
            .is_some_and(|j| j.touched.elapsed() >= Duration::from_secs(120))
        {
            self.finish(Phase::Expired, true);
        }
    }

    fn offer(&mut self, name: Option<String>, bytes: Vec<u8>) -> Result<(), String> {
        if self.phase == Phase::Connecting || self.job.is_some() {
            return Err("busy".into());
        }
        let size = bytes.len();
        if !valid_size(name.is_some(), size) {
            return Err("size".into());
        }
        if name.as_deref().is_some_and(|n| !valid_name(n)) {
            return Err("name".into());
        }
        let id = OsRng.next_u64().max(1);
        self.send(
            if name.is_some() { FILE } else { TEXT },
            id,
            size,
            name.as_deref().unwrap_or("").as_bytes(),
        );
        self.job = Some(Job {
            id,
            name,
            bytes,
            size,
            offset: 0,
            sent: 0,
            touched: Instant::now(),
        });
        self.phase = Phase::Offered;
        Ok(())
    }

    fn accept(&mut self) -> Result<(), String> {
        let job = self
            .job
            .as_mut()
            .filter(|_| self.phase == Phase::Incoming)
            .ok_or("stale")?;
        job.touched = Instant::now();
        let id = job.id;
        let offset = job.offset;
        self.phase = Phase::Receiving;
        self.send(NEXT, id, offset, &[]);
        Ok(())
    }

    pub(super) fn receive(&mut self, frame: &[u8]) {
        if !(HEADER..=HEADER + CHUNK).contains(&frame.len()) || !frame.starts_with(MAGIC) {
            return;
        }
        let kind = frame[4];
        let id = u64::from_be_bytes(frame[5..13].try_into().unwrap());
        let offset = u32::from_be_bytes(frame[13..17].try_into().unwrap()) as usize;
        let body = &frame[HEADER..];
        if kind == HELLO
            && self.phase == Phase::Connecting
            && id == 0
            && offset == 0
            && body.is_empty()
        {
            if !self.controller {
                self.send(HELLO, 0, 0, &[]);
            }
            self.phase = Phase::Idle;
            return;
        }
        if kind == CAPS
            && id == 0
            && offset == 0
            && body.is_empty()
            && self.phase != Phase::Connecting
            && !self.bulk.enabled
        {
            self.bulk.enabled = true;
            if !self.controller {
                self.send(CAPS, 0, 0, &[]);
            }
            return;
        }
        if kind == PIPE
            && id == 0
            && offset == 0
            && body.is_empty()
            && self.phase != Phase::Connecting
            && !self.bulk.pipelined
        {
            self.bulk.pipelined = true;
            if !self.controller {
                self.send(PIPE, 0, 0, &[]);
            }
            return;
        }
        if id == 0 || self.phase == Phase::Connecting {
            return;
        }
        if matches!(kind, FILE | TEXT | STREAM) {
            if self.job.is_some() {
                // In a simultaneous offer both senders must explicitly retry.
                if self.phase == Phase::Offered {
                    self.finish(Phase::Stopped, true);
                } else if self
                    .last_busy
                    .is_none_or(|at| at.elapsed() >= Duration::from_millis(500))
                {
                    self.send(STOP, id, 0, &[]);
                    self.last_busy = Some(Instant::now());
                }
                return;
            }
            let (digest, body) = if kind == STREAM {
                if !self.bulk.enabled || !(1..=bulk::LIMIT).contains(&offset) || body.len() <= 32 {
                    return;
                }
                (Some(body[..32].try_into().unwrap()), &body[32..])
            } else {
                (None, body)
            };
            if kind != STREAM && !valid_size(kind == FILE, offset) {
                return;
            }
            let name = if kind != TEXT {
                let Ok(name) = std::str::from_utf8(body) else {
                    return;
                };
                if !valid_name(name) {
                    return;
                }
                Some(name.into())
            } else if body.is_empty() {
                None
            } else {
                return;
            };
            let mut job = Job {
                id,
                name,
                bytes: Vec::new(),
                size: offset,
                offset: 0,
                sent: 0,
                touched: Instant::now(),
            };
            if let Some(digest) = digest {
                if self.bulk.restore(&mut job, digest).is_err() {
                    self.send(STOP, id, 0, &[]);
                    self.phase = Phase::Failed;
                    return;
                }
            }
            self.job = Some(job);
            self.phase = Phase::Incoming;
            return;
        }
        let Some(job) = self.job.as_mut().filter(|j| j.id == id) else {
            return;
        };
        match kind {
            RELEASE if self.phase == Phase::WaitingSave && body.is_empty() && offset == 0 => {
                self.finish(Phase::Sent, false);
                self.advance();
            }
            STOP if self.phase != Phase::Received => self.finish(Phase::Stopped, false),
            NEXT if matches!(self.phase, Phase::Offered | Phase::Sending)
                && body.is_empty()
                && ((self.bulk.pipelined
                    && offset <= job.sent
                    && offset >= job.offset
                    && (offset == job.size || offset.is_multiple_of(CHUNK)))
                    || offset == job.offset
                    || (self.phase == Phase::Offered
                        && self.bulk.disk.is_some()
                        && offset < job.size
                        && offset.is_multiple_of(CHUNK))) =>
            {
                if offset == job.size {
                    job.offset = offset;
                    if self.bulk.queue.is_empty() {
                        self.finish(Phase::Sent, false);
                    } else {
                        self.bulk.record(job, Phase::Sent, true);
                        self.bulk.disk = None;
                        job.touched = Instant::now();
                        self.phase = Phase::WaitingSave;
                    }
                    return;
                }
                if self.phase == Phase::Offered {
                    job.sent = offset;
                }
                job.offset = offset;
                let window_chunks = if self.bulk.pipelined {
                    PIPE_WINDOW_CHUNKS
                } else {
                    1
                };
                let target_sent = (offset + window_chunks * CHUNK).min(job.size);
                // Acquire permits BEFORE advancing job.sent so a chunk is never dropped
                // while job.sent moves forward (which would cause an offset mismatch abort).
                let mut to_send: Vec<(usize, Vec<u8>, tokio::sync::OwnedSemaphorePermit)> =
                    Vec::new();
                while job.sent < target_sent {
                    let Ok(permit) = self.chunks.clone().try_acquire_owned() else {
                        break;
                    };
                    let chunk_off = job.sent;
                    let end = (chunk_off + CHUNK).min(job.size);
                    let bytes = if let Some(disk) = self.bulk.disk.as_mut() {
                        let Ok(block) = disk.read(chunk_off, end - chunk_off) else {
                            self.finish(Phase::Failed, true);
                            return;
                        };
                        block
                    } else {
                        job.bytes[chunk_off..end].to_vec()
                    };
                    job.sent = end;
                    to_send.push((chunk_off, bytes, permit));
                }
                if to_send.is_empty() && job.sent < target_sent {
                    if !self.bulk.pipelined {
                        self.finish(Phase::Failed, true);
                    }
                    return;
                }
                if !self.bulk.pipelined {
                    job.offset = job.sent;
                }
                job.touched = Instant::now();
                self.phase = Phase::Sending;
                for (chunk_off, bytes, permit) in to_send {
                    self.send_with_permit(DATA, id, chunk_off, &bytes, Some(permit));
                }
            }
            DATA if self.phase == Phase::Receiving => {
                if offset != job.offset || body.len() != (job.size - job.offset).min(CHUNK) {
                    self.finish(Phase::Stopped, true);
                    return;
                }
                if let Some(disk) = self.bulk.disk.as_mut() {
                    if !disk.append(body, offset + body.len() == job.size) {
                        self.finish(Phase::Failed, true);
                        return;
                    }
                } else {
                    job.bytes.extend_from_slice(body);
                }
                job.offset += body.len();
                job.touched = Instant::now();
                let next = job.offset;
                if next == job.size {
                    if job.name.is_none() && std::str::from_utf8(&job.bytes).is_err() {
                        self.finish(Phase::Stopped, true);
                        return;
                    }
                    self.phase = Phase::Received;
                }
                self.send(NEXT, id, next, &[]);
            }
            _ => {}
        }
    }
}

fn read_selected(path: &Path) -> Result<(String, Vec<u8>), String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_name(n))
        .ok_or("name")?;
    let metadata = path.symlink_metadata().map_err(|_| "io")?;
    if !metadata.is_file() || metadata.len() > FILE_LIMIT as u64 {
        return Err("size".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "io")?
        .take(FILE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "io")?;
    Ok((name.to_owned(), bytes))
}

#[cfg(test)]
fn save_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    persist_new(stage_bytes(path, bytes)?, path)
}
fn stage_bytes(path: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile, String> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("io")?).map_err(|_| "io")?;
    tmp.write_all(bytes).map_err(|_| "io")?;
    Ok(tmp)
}
fn persist_new(tmp: tempfile::NamedTempFile, path: &Path) -> Result<(), String> {
    tmp.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            "exists"
        } else {
            "io"
        }
    })?;
    Ok(())
}

impl AppState {
    pub(super) fn clear_share(&self) {
        if let Ok(mut link) = self.share.lock() {
            *link = None;
        }
        if let Ok(mut cache) = self.resume_file.lock() {
            *cache = None;
        }
    }

    pub(super) fn receive_share(&self, sid: &str, bytes: &[u8]) {
        if let Ok(mut slot) = self.share.lock() {
            if let Some(link) = slot.as_mut().filter(|l| l.session == sid) {
                link.receive(bytes);
            }
        }
    }

    fn with_share<T>(
        &self,
        sid: &str,
        id: &str,
        f: impl FnOnce(&mut Link) -> Result<T, String>,
    ) -> Result<T, String> {
        let guard = self.inner.lock().map_err(|_| "stale")?;
        let SessionState::Active {
            session_id,
            granted_scope: SessionScope::Control,
            input_enabled: true,
            ..
        } = &guard.session
        else {
            return Err("stale".into());
        };
        if session_id != sid {
            return Err("stale".into());
        }
        let mut slot = self.share.lock().map_err(|_| "stale")?;
        let link = slot.as_mut().filter(|l| l.session == sid).ok_or("stale")?;
        link.expire();
        if !id.is_empty() && !link.job.as_ref().is_some_and(|j| j.id.to_string() == id) {
            return Err("stale".into());
        }
        f(link)
    }

    pub(crate) async fn share_action(
        &self,
        sid: String,
        action: Action,
        id: String,
        text: Option<String>,
    ) -> Result<Status, String> {
        if matches!(
            action,
            Action::Accept | Action::Cancel | Action::Save | Action::Dismiss
        ) && id.is_empty()
        {
            return Err("stale".into());
        }
        // The main window and viewer share a single transfer slot.
        let _dialog = if matches!(action, Action::File | Action::Save) {
            Some(self.share_dialog.try_lock().map_err(|_| "busy")?)
        } else {
            None
        };
        match action {
            Action::File => {
                let extended = self.with_share(&sid, "", |l| {
                    if l.phase != Phase::Connecting && l.job.is_none() {
                        Ok(l.bulk.enabled)
                    } else {
                        Err("busy".into())
                    }
                })?;
                if extended {
                    if let Some(files) = rfd::AsyncFileDialog::new().pick_files().await {
                        let paths = files
                            .into_iter()
                            .map(|file| file.path().to_owned())
                            .collect();
                        let batch = tokio::task::spawn_blocking(move || bulk::prepare(paths))
                            .await
                            .map_err(|_| "io")??;
                        self.with_share(&sid, "", |l| l.start_batch(batch))?;
                    }
                } else if let Some(file) = rfd::AsyncFileDialog::new().pick_file().await {
                    let (name, bytes) =
                        tokio::task::spawn_blocking(move || read_selected(file.path()))
                            .await
                            .map_err(|_| "io")??;
                    self.with_share(&sid, "", |l| l.offer(Some(name), bytes))?;
                }
            }
            Action::Save => {
                let name = self.with_share(&sid, &id, |l| {
                    l.job
                        .as_ref()
                        .filter(|_| l.phase == Phase::Received)
                        .and_then(|j| j.name.clone())
                        .ok_or("stale".into())
                })?;
                if let Some(file) = rfd::AsyncFileDialog::new()
                    .set_file_name(name)
                    .save_file()
                    .await
                {
                    let (source, size, bytes) = self.with_share(&sid, &id, |l| {
                        let job = l
                            .job
                            .as_ref()
                            .filter(|_| l.phase == Phase::Received)
                            .ok_or("stale")?;
                        let source = l
                            .bulk
                            .disk
                            .as_ref()
                            .map(|d| d.file.try_clone())
                            .transpose()
                            .map_err(|_| "io")?;
                        Ok((source, job.size, job.bytes.clone()))
                    })?;
                    let path = file.path().to_owned();
                    let dest = path.clone();
                    let tmp = tokio::task::spawn_blocking(move || {
                        if let Some(source) = source {
                            bulk::stage(&dest, source, size)
                        } else {
                            stage_bytes(&dest, &bytes)
                        }
                    })
                    .await
                    .map_err(|_| "io")??;
                    self.with_share(&sid, &id, |l| {
                        if l.phase != Phase::Received {
                            return Err("stale".into());
                        }
                        persist_new(tmp, &path)?;
                        l.finish(Phase::Saved, false);
                        Ok(())
                    })?;
                }
            }
            Action::Status => {}
            other => self.with_share(&sid, &id, |link| {
                match other {
                    Action::Text => link.offer(None, text.ok_or("size")?.into_bytes())?,
                    Action::Accept => link.accept()?,
                    Action::ClearHistory => link.bulk.history.clear(),
                    Action::ClearQueue if !id.is_empty() => {
                        link.bulk.queue.clear();
                        if link.phase == Phase::WaitingSave {
                            link.finish(Phase::Sent, false);
                        }
                    }
                    Action::Cancel => link.finish(Phase::Stopped, true),
                    Action::Dismiss if link.phase == Phase::Received => {
                        link.finish(Phase::Idle, false)
                    }
                    _ => return Err("stale".into()),
                }
                Ok(())
            })?,
        }
        self.with_share(&sid, "", |link| Ok(link.status()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    use std::io::Seek;
    type Rx = UnboundedReceiver<OutgoingControl>;
    fn pop(rx: &mut Rx) -> Vec<u8> {
        let (OutgoingControl::Packet(pkt) | OutgoingControl::FileChunk(pkt, _)) =
            rx.try_recv().unwrap()
        else {
            panic!("closed")
        };
        let E2EPacket::Video(frame) =
            E2EPacket::decode_payload(&pkt.encode_payload().unwrap()).unwrap()
        else {
            panic!("unexpected channel")
        };
        frame
    }

    fn pair() -> (Link, Rx, Link, Rx) {
        let (tx, mut rx) = unbounded_channel();
        let (back, mut replies) = unbounded_channel();
        let mut a = Link::new("sid", tx, true);
        let mut b = Link::new("sid", back, false);
        assert!(a.offer(None, vec![1]).is_err());
        assert!(replies.try_recv().is_err());
        b.receive(&pop(&mut rx));
        a.receive(&pop(&mut replies));
        (a, rx, b, replies)
    }

    #[test]
    fn approved_file_and_reverse_text_round_trip() {
        let (mut a, mut rx, mut b, mut replies) = pair();
        let bytes: Vec<_> = (0..FILE_LIMIT).map(|i| (i % 233) as u8).collect();
        a.offer(Some("报告.txt".into()), bytes.clone()).unwrap();
        let meta = pop(&mut rx);
        assert_eq!(&meta[HEADER..], "报告.txt".as_bytes());
        b.receive(&meta);
        assert!(rx.try_recv().is_err() && replies.try_recv().is_err());
        assert!(b.job.as_ref().unwrap().bytes.is_empty());
        b.accept().unwrap();
        for _ in 0..FILE_LIMIT.div_ceil(CHUNK) {
            a.receive(&pop(&mut replies));
            let data = pop(&mut rx);
            assert!(rx.try_recv().is_err());
            b.receive(&data);
        }
        a.receive(&pop(&mut replies));
        assert!(a.phase == Phase::Sent && a.job.is_none());
        assert!(b.phase == Phase::Received && b.job.as_ref().unwrap().bytes == bytes);
        b.finish(Phase::Saved, false);
        let text = "你好，NovaDesk\n🌱";
        b.offer(None, text.as_bytes().to_vec()).unwrap();
        let meta = pop(&mut replies);
        assert_eq!(meta.len(), HEADER);
        a.receive(&meta);
        a.accept().unwrap();
        b.receive(&pop(&mut rx));
        a.receive(&pop(&mut replies));
        b.receive(&pop(&mut rx));
        assert_eq!(a.status().text.as_deref(), Some(text));
    }

    #[test]
    fn declined_cancelled_or_stale_packets_do_not_deliver() {
        let (mut a, mut rx, mut b, mut replies) = pair();
        a.offer(None, b"test".to_vec()).unwrap();
        b.receive(&pop(&mut rx));
        b.finish(Phase::Stopped, true);
        a.receive(&pop(&mut replies));
        assert!(a.job.is_none() && rx.try_recv().is_err());
        a.offer(None, b"again".to_vec()).unwrap();
        b.receive(&pop(&mut rx));
        b.accept().unwrap();
        a.receive(&pop(&mut replies));
        let late = pop(&mut rx);
        b.finish(Phase::Stopped, true);
        b.receive(&late);
        a.receive(&pop(&mut replies));
        assert!(a.job.is_none() && b.job.is_none());
        a.offer(None, b"next".to_vec()).unwrap();
        b.receive(&pop(&mut rx));
        b.receive(&late);
        assert!(b.phase == Phase::Incoming && b.status().text.is_none());
        b.job.as_mut().unwrap().touched = Instant::now() - Duration::from_secs(121);
        b.expire();
        a.receive(&pop(&mut replies));
        assert!(b.phase == Phase::Expired && a.phase == Phase::Stopped);
    }

    #[test]
    fn invalid_names_sizes_offsets_and_overwrite_are_rejected() {
        let (mut a, mut rx, mut b, mut replies) = pair();
        for name in [
            "..",
            "../a",
            "C:\\file",
            "nul.txt",
            "x\u{202e}fdp",
            "file:stream",
            "bad\nname",
        ] {
            assert!(!valid_name(name));
        }
        assert!(a.offer(None, vec![1; TEXT_LIMIT + 1]).is_err());
        assert!(a.offer(Some("x".into()), Vec::new()).is_err());
        a.send(FILE, 1, FILE_LIMIT + 1, b"x");
        b.receive(&pop(&mut rx));
        assert!(b.job.is_none());
        a.offer(None, b"abc".to_vec()).unwrap();
        b.receive(&pop(&mut rx));
        b.accept().unwrap();
        a.receive(&pop(&mut replies));
        let mut data = pop(&mut rx);
        data[16] = 1;
        b.receive(&data);
        assert!(b.phase == Phase::Stopped && b.job.is_none());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.txt");
        save_new(&path, b"original").unwrap();
        assert!(save_new(&path, b"overwrite").is_err());
        assert_eq!(read_selected(&path).unwrap().1, b"original");
    }

    #[tokio::test]
    async fn stale_or_read_only_sessions_cannot_offer() {
        use novadesk_domain::{DeviceId, SessionRole};
        let app = AppState::new();
        let (a, _rx, _b, _replies) = pair();
        *app.share.lock().unwrap() = Some(a);
        app.inner.lock().unwrap().session = SessionState::Active {
            session_id: "sid".into(),
            peer_id: DeviceId::new("123456789").unwrap(),
            role: SessionRole::Host,
            granted_scope: SessionScope::ViewOnly,
            input_enabled: false,
        };
        for sid in ["sid", "previous"] {
            assert!(app
                .share_action(sid.into(), Action::Text, String::new(), Some("test".into()))
                .await
                .is_err());
        }
        app.clear_share();
        assert!(app.share.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn transfers_encrypted_chunks_alongside_video() {
        use novadesk_domain::{DeviceId, SessionRole};
        use novadesk_transport::{
            DeviceKeypair, EncryptedSessionChannel, PeerEndpoint, PeerIdentityStore,
        };
        use tokio::net::{TcpListener, TcpStream};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (client, server) = tokio::join!(
            TcpStream::connect(listener.local_addr().unwrap()),
            listener.accept()
        );
        let a_key = DeviceKeypair::generate();
        let b_key = DeviceKeypair::generate();
        let a_id = DeviceId::new("123456789").unwrap();
        let b_id = DeviceId::new("987654321").unwrap();
        let mut a_store = PeerIdentityStore::new();
        let mut b_store = PeerIdentityStore::new();
        let a_pub = a_key.public_key_bytes();
        let b_pub = b_key.public_key_bytes();
        let wait = Duration::from_secs(3);
        let (a_ch, b_ch) = tokio::join!(
            EncryptedSessionChannel::establish_over_tcp(
                client.unwrap(),
                "localhost",
                "sid",
                SessionRole::Controller,
                &a_key,
                PeerEndpoint {
                    id: &b_id,
                    ed25519_pub: &b_pub
                },
                &mut a_store,
                wait
            ),
            EncryptedSessionChannel::establish_over_tcp(
                server.unwrap().0,
                "localhost",
                "sid",
                SessionRole::Host,
                &b_key,
                PeerEndpoint {
                    id: &a_id,
                    ed25519_pub: &a_pub
                },
                &mut b_store,
                wait
            )
        );
        let mut a_ch = a_ch.unwrap();
        let mut b_ch = b_ch.unwrap();
        async fn forward(
            rx: &mut Rx,
            src: &mut EncryptedSessionChannel,
            dst: &mut EncryptedSessionChannel,
            link: &mut Link,
        ) {
            let (OutgoingControl::Packet(packet) | OutgoingControl::FileChunk(packet, _)) =
                rx.try_recv().unwrap()
            else {
                panic!("closed")
            };
            src.send_packet(&packet).await.unwrap();
            let E2EPacket::Video(frame) = dst.recv_packet(Duration::from_secs(3)).await.unwrap()
            else {
                panic!("unexpected channel")
            };
            link.receive(&frame);
        }
        let (a_tx, mut a_out) = unbounded_channel();
        let (b_tx, mut b_out) = unbounded_channel();
        let mut a = Link::new("sid", a_tx, true);
        let mut b = Link::new("sid", b_tx, false);
        forward(&mut a_out, &mut a_ch, &mut b_ch, &mut b).await;
        forward(&mut b_out, &mut b_ch, &mut a_ch, &mut a).await;
        a.bind_peer("host", &[1; 32], Cache::default());
        b.bind_peer("controller", &[2; 32], Cache::default());
        forward(&mut a_out, &mut a_ch, &mut b_ch, &mut b).await;
        forward(&mut b_out, &mut b_ch, &mut a_ch, &mut a).await;
        let bytes = vec![53; CHUNK * 2 + 17];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.bin");
        std::fs::write(&path, &bytes).unwrap();
        b.start_batch(bulk::prepare(vec![path]).unwrap()).unwrap();
        forward(&mut b_out, &mut b_ch, &mut a_ch, &mut a).await;
        a.accept().unwrap();
        for index in 0..3 {
            forward(&mut a_out, &mut a_ch, &mut b_ch, &mut b).await;
            let video = E2EPacket::Video(vec![index; 2000]);
            b_ch.send_packet(&video).await.unwrap();
            assert_eq!(a_ch.recv_packet(wait).await.unwrap(), video);
            forward(&mut b_out, &mut b_ch, &mut a_ch, &mut a).await;
        }
        forward(&mut a_out, &mut a_ch, &mut b_ch, &mut b).await;
        assert!(b.phase == Phase::Sent && a.phase == Phase::Received);
        let dest = dir.path().join("result.bin");
        let tmp = bulk::stage(&dest, a.bulk.disk.unwrap().file, bytes.len()).unwrap();
        persist_new(tmp, &dest).unwrap();
        assert!(std::fs::read(dest).unwrap() == bytes);
    }

    fn extended(cache: Cache, key: u8) -> (Link, Rx, Link, Rx) {
        let (mut a, mut rx, mut b, mut replies) = pair();
        a.bind_peer("recipient", &[7; 32], Cache::default());
        b.bind_peer("sender", &[key; 32], cache);
        b.receive(&pop(&mut rx));
        a.receive(&pop(&mut replies));
        assert!(a.bulk.enabled && b.bulk.enabled);
        (a, rx, b, replies)
    }

    #[tokio::test]
    async fn resumes_only_matching_content_and_peer_after_consent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.bin");
        let content = vec![89; 9 * 1024 * 1024 + 31];
        std::fs::write(&path, &content).unwrap();
        let cache = Cache::default();
        let (mut a, mut rx, mut b, mut replies) = extended(cache.clone(), 1);
        a.start_batch(bulk::prepare(vec![path.clone()]).unwrap())
            .unwrap();
        let offer = pop(&mut rx);
        b.receive(&offer);
        b.accept().unwrap();
        for _ in 0..3 {
            a.receive(&pop(&mut replies));
            b.receive(&pop(&mut rx));
        }
        b.pause();
        let (_, _, mut stranger, _) = extended(cache.clone(), 2);
        stranger.receive(&offer);
        assert_eq!(stranger.status().done, 0);
        let (_, _, mut changed, _) = extended(cache.clone(), 1);
        let mut other = offer.clone();
        other[HEADER] ^= 1;
        changed.receive(&other);
        assert_eq!(changed.status().done, 0);
        let (mut a, mut rx, mut b, mut replies) = extended(cache.clone(), 1);
        a.start_batch(bulk::prepare(vec![path]).unwrap()).unwrap();
        b.receive(&pop(&mut rx));
        assert_eq!(b.status().done, 3 * CHUNK);
        assert!(replies.try_recv().is_err());
        b.accept().unwrap();
        for _ in 3..content.len().div_ceil(CHUNK) {
            a.receive(&pop(&mut replies));
            b.receive(&pop(&mut rx));
        }
        a.receive(&pop(&mut replies));
        assert!(a.phase == Phase::Sent && b.phase == Phase::Received);
        let mut received = b.bulk.disk.unwrap().file;
        received.rewind().unwrap();
        let mut data = Vec::new();
        received.read_to_end(&mut data).unwrap();
        assert!(data == content);
        assert!(cache.lock().unwrap().is_none());
    }

    #[test]
    fn queue_waits_for_save_and_checks_content() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        let q = dir.path().join("b.txt");
        std::fs::write(&p, "first").unwrap();
        std::fs::write(&q, "second").unwrap();
        assert!(bulk::prepare(vec![q.clone(); 17]).is_err());
        let (mut a, mut rx, mut b, mut replies) = extended(Cache::default(), 3);
        a.start_batch(bulk::prepare(vec![p.clone(), q]).unwrap())
            .unwrap();
        std::fs::write(&p, "changed").unwrap();
        assert_eq!(a.status().queue, vec!["b.txt"]);
        b.receive(&pop(&mut rx));
        b.accept().unwrap();
        a.receive(&pop(&mut replies));
        let data = pop(&mut rx);
        assert_eq!(&data[HEADER..], b"first");
        b.receive(&data);
        a.receive(&pop(&mut replies));
        assert!(a.phase == Phase::WaitingSave && rx.try_recv().is_err());
        b.finish(Phase::Saved, false);
        a.receive(&pop(&mut replies));
        b.receive(&pop(&mut rx));
        assert_eq!(b.status().name.as_deref(), Some("b.txt"));
        b.accept().unwrap();
        a.receive(&pop(&mut replies));
        let mut broken = pop(&mut rx);
        broken[HEADER] ^= 1;
        b.receive(&broken);
        assert!(b.phase == Phase::Failed && b.bulk.disk.is_none());
        a.receive(&pop(&mut replies));
        assert!(a.phase == Phase::Stopped && a.bulk.queue.is_empty());
        assert_eq!(a.status().history.len(), 2);
    }

    #[test]
    fn pipelined_transfer_fills_four_chunk_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pipe.bin");
        let content: Vec<u8> = (0..(CHUNK * 6 + 13)).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &content).unwrap();

        let (mut a, mut a_rx, mut b, mut b_rx) = extended(Cache::default(), 9);
        a.negotiate_pipeline();
        b.receive(&pop(&mut a_rx));
        a.receive(&pop(&mut b_rx));
        assert!(a.bulk.pipelined && b.bulk.pipelined);

        a.start_batch(bulk::prepare(vec![path]).unwrap()).unwrap();
        b.receive(&pop(&mut a_rx));
        b.accept().unwrap();

        // Single initial NEXT must trigger 4 pipelined DATA chunks immediately!
        a.receive(&pop(&mut b_rx));
        let mut first_burst = Vec::new();
        while let Ok(OutgoingControl::FileChunk(E2EPacket::Video(pkt), _)) = a_rx.try_recv() {
            first_burst.push(pkt);
        }
        assert_eq!(first_burst.len(), PIPE_WINDOW_CHUNKS);

        // Deliver the first burst and drain remaining chunks to completion
        for pkt in first_burst {
            b.receive(&pkt);
        }
        while a.phase != Phase::Sent || b.phase != Phase::Received {
            while let Ok(msg) = b_rx.try_recv() {
                let (OutgoingControl::Packet(E2EPacket::Video(p))
                | OutgoingControl::FileChunk(E2EPacket::Video(p), _)) = msg
                else {
                    continue;
                };
                a.receive(&p);
            }
            while let Ok(msg) = a_rx.try_recv() {
                let (OutgoingControl::Packet(E2EPacket::Video(p))
                | OutgoingControl::FileChunk(E2EPacket::Video(p), _)) = msg
                else {
                    continue;
                };
                b.receive(&p);
            }
        }
        assert_eq!(b.status().done, content.len());
    }

    #[test]
    #[ignore = "writes two 512 MiB temporary files"]
    fn full_size_disk_transfer_keeps_payload_out_of_job_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("limit.bin");
        let mut source = std::fs::File::create(&path).unwrap();
        source.set_len((bulk::LIMIT + 1) as u64).unwrap();
        assert!(bulk::prepare(vec![path.clone()]).is_err());
        source.set_len(bulk::LIMIT as u64).unwrap();
        source.seek(std::io::SeekFrom::End(-4)).unwrap();
        source.write_all(b"tail").unwrap();
        drop(source);
        let (mut a, mut rx, mut b, mut replies) = extended(Cache::default(), 4);
        a.start_batch(bulk::prepare(vec![path]).unwrap()).unwrap();
        b.receive(&pop(&mut rx));
        b.accept().unwrap();
        for _ in 0..bulk::LIMIT.div_ceil(CHUNK) {
            a.receive(&pop(&mut replies));
            b.receive(&pop(&mut rx));
            assert_eq!(a.job.as_ref().unwrap().bytes.capacity(), 0);
            assert_eq!(b.job.as_ref().unwrap().bytes.capacity(), 0);
        }
        a.receive(&pop(&mut replies));
        assert!(a.phase == Phase::Sent && b.phase == Phase::Received);
        assert_eq!(b.status().done, bulk::LIMIT);
        assert_eq!(
            b.bulk
                .disk
                .as_mut()
                .unwrap()
                .read(bulk::LIMIT - 4, 4)
                .unwrap(),
            b"tail"
        );
    }
}
