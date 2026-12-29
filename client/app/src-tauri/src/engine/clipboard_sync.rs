use super::{AppState, OutgoingControl};
use novadesk_transport::E2EPacket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

impl AppState {
    pub(super) fn seed_clipboard_hash_async(&self) {
        let last_hash = Arc::clone(&self.clipboard_last_hash);
        let io_lock = Arc::clone(&self.clipboard_io_lock);
        tauri::async_runtime::spawn_blocking(move || {
            let _io = io_lock.lock();
            if let Some(cur) = crate::clipboard::read_text() {
                if let Ok(mut h) = last_hash.lock() {
                    *h = Some(crate::clipboard::text_hash(&cur));
                }
            }
        });
    }

    pub(super) fn handle_clipboard_frame(&self, frame: &[u8]) {
        if frame == crate::clipboard::ENABLE {
            self.clipboard_sync_enabled.store(true, Ordering::Release);
            self.seed_clipboard_hash_async();
            self.emit_snapshot();
            return;
        }
        if frame == crate::clipboard::DISABLE {
            self.clipboard_sync_enabled.store(false, Ordering::Release);
            self.emit_snapshot();
            return;
        }
        if !self.clipboard_sync_enabled.load(Ordering::Acquire) {
            return;
        }
        let Some(text) = crate::clipboard::decode_packet(frame) else {
            return;
        };
        let hash = crate::clipboard::text_hash(text);
        if self
            .clipboard_last_hash
            .lock()
            .is_ok_and(|h| *h == Some(hash))
        {
            return;
        }
        let owned = text.to_string();
        let last_hash = Arc::clone(&self.clipboard_last_hash);
        let io_lock = Arc::clone(&self.clipboard_io_lock);
        tauri::async_runtime::spawn_blocking(move || {
            let _io = io_lock.lock();
            if crate::clipboard::write_text(&owned).is_ok() {
                if let Ok(mut h) = last_hash.lock() {
                    *h = Some(hash);
                }
            }
        });
    }

    /// Unified desktop clipboard poller shared by both Host and Controller data planes.
    pub(super) fn spawn_clipboard_poller(
        self: &Arc<Self>,
        tx: mpsc::UnboundedSender<OutgoingControl>,
        input_enabled: Arc<AtomicBool>,
    ) -> JoinHandle<()> {
        let sync_flag = Arc::clone(&self.clipboard_sync_enabled);
        let last_hash = Arc::clone(&self.clipboard_last_hash);
        let io_lock = Arc::clone(&self.clipboard_io_lock);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(750));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if !sync_flag.load(Ordering::Acquire) || !input_enabled.load(Ordering::Acquire) {
                    continue;
                }
                let lock = Arc::clone(&io_lock);
                let hash_ref = Arc::clone(&last_hash);
                let Ok(Some(pkt)) = tokio::task::spawn_blocking(move || {
                    let _io = lock.lock();
                    let text = crate::clipboard::read_text()?;
                    let hash = crate::clipboard::text_hash(&text);
                    let changed = hash_ref.lock().is_ok_and(|mut h| {
                        if *h == Some(hash) {
                            false
                        } else {
                            *h = Some(hash);
                            true
                        }
                    });
                    if changed {
                        crate::clipboard::encode_packet(&text)
                    } else {
                        None
                    }
                })
                .await
                else {
                    continue;
                };
                let _ = tx.send(OutgoingControl::Packet(E2EPacket::Video(pkt)));
            }
        })
    }
}
