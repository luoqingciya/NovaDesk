//! Negotiated extension to NDS1. The sender snapshots selected files on disk,
//! so replacing a path later cannot change what a queued offer contains.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::sync::{Arc, Mutex};

pub(super) const CAPS: u8 = 6;
pub(super) const STREAM: u8 = 7;
pub(super) const RELEASE: u8 = 8;
pub(super) const PIPE: u8 = 9;
pub(super) const LIMIT: usize = 512 * 1024 * 1024;
const MAX_BATCH: usize = 16;
const KEEP: Duration = Duration::from_secs(600);
const PREPARE_BUF: usize = 256 * 1024;

#[derive(PartialEq, Clone)]
struct Peer {
    id: String,
    key: [u8; 32],
}

pub(super) struct Disk {
    pub(super) file: File,
    pub(super) digest: [u8; 32],
    hash: Sha256,
}

impl Disk {
    pub(super) fn new(digest: [u8; 32]) -> Result<Self, String> {
        Ok(Self {
            file: tempfile::tempfile().map_err(|_| "io")?,
            digest,
            hash: Sha256::new(),
        })
    }

    pub(super) fn read(&mut self, offset: usize, len: usize) -> std::io::Result<Vec<u8>> {
        let mut block = vec![0; len];
        self.file.seek(SeekFrom::Start(offset as u64))?;
        self.file.read_exact(&mut block)?;
        Ok(block)
    }

    pub(super) fn append(&mut self, body: &[u8], last: bool) -> bool {
        if self.file.write_all(body).is_err() {
            return false;
        }
        self.hash.update(body);
        !last || <[u8; 32]>::from(self.hash.clone().finalize()) == self.digest
    }
}

pub(super) struct Selected {
    name: String,
    size: usize,
    disk: Disk,
}

pub(super) fn prepare(paths: Vec<std::path::PathBuf>) -> Result<VecDeque<Selected>, String> {
    if paths.is_empty() || paths.len() > MAX_BATCH {
        return Err("batch".into());
    }
    let mut queue = VecDeque::new();
    let mut total: usize = 0;
    let mut buf = vec![0; PREPARE_BUF];
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| valid_name(s))
            .ok_or("name")?
            .to_owned();
        let meta = path.symlink_metadata().map_err(|_| "io")?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > LIMIT as u64 {
            return Err("size".into());
        }
        let size = usize::try_from(meta.len()).map_err(|_| "size")?;
        total = total.checked_add(size).ok_or("batch")?;
        if total > 2 * LIMIT {
            return Err("batch".into());
        }
        let mut input = File::open(path).map_err(|_| "io")?;
        let mut disk = Disk::new([0; 32])?;
        let mut hash = Sha256::new();
        let mut left = size;
        while left > 0 {
            let block = &mut buf[..left.min(PREPARE_BUF)];
            input.read_exact(block).map_err(|_| "io")?;
            hash.update(&*block);
            disk.file.write_all(block).map_err(|_| "io")?;
            left -= block.len();
        }
        // Reject files that grew concurrently while snapshotting so we never send truncated data.
        let mut extra = [0u8; 1];
        if input.read(&mut extra).map_err(|_| "io")? != 0 {
            return Err("io".into());
        }
        disk.digest = hash.finalize().into();
        queue.push_back(Selected { name, size, disk });
    }
    Ok(queue)
}

pub(in crate::engine) struct PartialFile {
    peer: Peer,
    job: Job,
    disk: Disk,
    until: Instant,
}

pub(in crate::engine) type Cache = Arc<Mutex<Option<PartialFile>>>;

#[derive(Default)]
pub(super) struct Bulk {
    pub(super) enabled: bool,
    pub(super) pipelined: bool,
    pub(super) disk: Option<Disk>,
    pub(super) queue: VecDeque<Selected>,
    pub(super) history: VecDeque<Entry>,
    peer: Option<Peer>,
    cache: Cache,
}

#[derive(Serialize, Clone)]
pub(super) struct Entry {
    name: Option<String>,
    size: usize,
    result: Phase,
    outgoing: bool,
    at: u64,
}

impl Bulk {
    pub(super) fn names(&self) -> Vec<String> {
        self.queue.iter().map(|s| s.name.clone()).collect()
    }
    pub(super) fn record(&mut self, job: &Job, result: Phase, outgoing: bool) {
        if self.history.len() >= 20 {
            self.history.pop_back();
        }
        self.history.push_front(Entry {
            name: job.name.clone(),
            size: job.size,
            result,
            outgoing,
            at: crate::stream::now(),
        });
    }

    pub(super) fn restore(&mut self, job: &mut Job, digest: [u8; 32]) -> Result<(), String> {
        if let Ok(mut cache) = self.cache.lock() {
            if cache.as_ref().is_some_and(|p| {
                Some(&p.peer) == self.peer.as_ref()
                    && p.until > Instant::now()
                    && p.job.size == job.size
                    && p.job.name == job.name
                    && p.disk.digest == digest
            }) {
                if let Some(p) = cache.take() {
                    job.offset = p.job.offset;
                    self.disk = Some(p.disk);
                    return Ok(());
                }
            }
        }
        self.disk = Some(Disk::new(digest)?);
        Ok(())
    }
}

impl Link {
    pub(in crate::engine) fn bind_peer(&mut self, id: &str, key: &[u8], cache: Cache) {
        let Ok(key) = key.try_into() else { return };
        self.bulk.peer = Some(Peer {
            id: id.to_string(),
            key,
        });
        self.bulk.cache = cache;
        if self.controller {
            self.send(CAPS, 0, 0, &[]);
        }
    }

    pub(in crate::engine) fn pause(mut self) {
        if self.phase != Phase::Receiving {
            return;
        }
        let (Some(job), Some(disk), Some(peer)) = (
            self.job.take(),
            self.bulk.disk.take(),
            self.bulk.peer.take(),
        ) else {
            return;
        };
        if job.offset == 0 || job.offset >= job.size {
            return;
        }
        let until = Instant::now() + KEEP;
        if let Ok(mut cache) = self.bulk.cache.lock() {
            *cache = Some(PartialFile {
                peer,
                job,
                disk,
                until,
            });
        }
        let weak = Arc::downgrade(&self.bulk.cache);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(KEEP).await;
            if let Some(cache) = weak.upgrade() {
                if let Ok(mut slot) = cache.lock() {
                    if slot.as_ref().is_some_and(|p| p.until == until) {
                        *slot = None;
                    }
                }
            }
        });
    }

    pub(super) fn start_batch(&mut self, files: VecDeque<Selected>) -> Result<(), String> {
        if !self.bulk.enabled || self.job.is_some() || files.is_empty() {
            return Err("busy".into());
        }
        self.bulk.queue = files;
        self.advance();
        Ok(())
    }

    pub(super) fn advance(&mut self) {
        let Some(Selected { name, size, disk }) = self.bulk.queue.pop_front() else {
            return;
        };
        let id = OsRng.next_u64().max(1);
        let mut body = disk.digest.to_vec();
        body.extend_from_slice(name.as_bytes());
        self.send(STREAM, id, size, &body);
        self.bulk.disk = Some(disk);
        self.job = Some(Job {
            id,
            name: Some(name),
            bytes: Vec::new(),
            size,
            offset: 0,
            sent: 0,
            touched: Instant::now(),
        });
        self.phase = Phase::Offered;
    }
}

pub(super) fn stage(
    path: &Path,
    mut source: File,
    size: usize,
) -> Result<tempfile::NamedTempFile, String> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("io")?).map_err(|_| "io")?;
    source.rewind().map_err(|_| "io")?;
    if std::io::copy(&mut source, &mut tmp).map_err(|_| "io")? != size as u64 {
        return Err("io".into());
    }
    Ok(tmp)
}
