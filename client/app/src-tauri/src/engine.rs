mod actor;
#[cfg(desktop)]
mod audio;
#[cfg(desktop)]
mod clipboard_sync;
mod commands;
mod controller_plane;
mod host_plane;
#[cfg(desktop)]
pub(crate) mod share;
mod state;
mod types;
mod url;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "reconnect_test.rs"]
mod reconnect_test;

pub use types::{
    ClientSnapshot, HostAuthState, LogSink, MobileControlState, SignalConnectionState, VideoStats,
    WaylandPortalStatus,
};
pub use url::{derive_stun_servers, normalize_signal_url, rewrite_relay_url_host_if_loopback};

use crate::config::PersistedConfig;
use novadesk_domain::{
    ConnectionStatus, DeviceCapabilities, ScaleMode, SessionScope, SessionState,
};
use novadesk_platform_android::SoftKeyboardTranslator;
use novadesk_transport::{generate_one_time_password, E2EPacket, InputPacket};
use state::{encode_quality, MutableState};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::AppHandle;
use tokio::sync::{mpsc, Mutex as AsyncMutex, Notify};
use types::{EngineCommand, OutgoingControl};

pub struct AppState {
    inner: Mutex<MutableState>,
    logs: LogSink,
    quitting: AtomicBool,
    started: AtomicBool,
    app_handle: Mutex<Option<AppHandle>>,
    cmd_tx: Mutex<Option<mpsc::UnboundedSender<EngineCommand>>>,
    video_channel: Arc<Mutex<Option<Channel<InvokeResponseBody>>>>,
    last_video_payload: Arc<Mutex<Option<Vec<u8>>>>,
    #[cfg(desktop)]
    audio_playback_channel: Mutex<Option<(String, Channel<InvokeResponseBody>)>>,
    #[cfg(desktop)]
    audio_live_atomic: AtomicBool,
    #[cfg(desktop)]
    share: Mutex<Option<share::Link>>,
    #[cfg(desktop)]
    resume_file: share::Cache,
    #[cfg(desktop)]
    share_dialog: AsyncMutex<()>,
    active_ctrl_tx: Mutex<Option<mpsc::UnboundedSender<OutgoingControl>>>,
    active_input_tx: Mutex<Option<mpsc::UnboundedSender<InputPacket>>>,
    ctrl_input_enabled: Arc<AtomicBool>,
    #[cfg(desktop)]
    audio_pending_atomic: AtomicBool,
    stream_profile_notify: Arc<Notify>,
    ctrl_input_seq: AtomicU64,
    quality_atomic: Arc<AtomicU8>,
    decoder_available: AtomicBool,
    active_display_id: Arc<AtomicU32>,
    keyframe_requested: Arc<AtomicBool>,
    clipboard_sync_enabled: Arc<AtomicBool>,
    #[cfg(desktop)]
    clipboard_last_hash: Arc<Mutex<Option<[u8; 32]>>>,
    #[cfg(desktop)]
    clipboard_io_lock: Arc<Mutex<()>>,
    fps_atomic: Arc<AtomicU32>,
    res_w_atomic: Arc<AtomicU32>,
    res_h_atomic: Arc<AtomicU32>,
}

impl AppState {
    pub fn new_with_path(config_dir: Option<PathBuf>) -> Self {
        let (config, config_path, restore_store_path) = match config_dir {
            Some(dir) => {
                let (cfg, path) = PersistedConfig::load_or_create(dir.join("config.json"));
                (cfg, path, Some(dir.join("wayland_restore_tokens.json")))
            }
            None => (PersistedConfig::default(), None, None),
        };
        let capabilities = DeviceCapabilities::for_current_target();
        let one_time_password = if capabilities.can_host && config.one_time_password_enabled {
            generate_one_time_password()
        } else {
            String::new()
        };
        let fp = config.keypair().fingerprint();
        let quality_u8 = encode_quality(config.video_quality);
        let logs = LogSink::default();
        logs.push(format!("Device {} ready ({fp})", config.device_id));

        Self {
            inner: Mutex::new(MutableState {
                auth_revision: 0,
                config,
                device_fingerprint: fp,
                config_path,
                restore_store_path,
                capabilities,
                signal_state: SignalConnectionState::Disconnected,
                scale_mode: ScaleMode::Fit,
                video_stats: VideoStats::default(),
                displays: Vec::new(),
                active_display_id: 1,
                #[cfg(desktop)]
                audio: audio::Audio::default(),
                controller_since: None,
                connection: ConnectionStatus::disconnected(),
                mobile: MobileControlState::default(),
                keyboard_translator: SoftKeyboardTranslator::default(),
                session: SessionState::Idle,
                one_time_password,
                last_reject_reason: None,
            }),
            logs,
            quitting: AtomicBool::new(false),
            started: AtomicBool::new(false),
            app_handle: Mutex::new(None),
            cmd_tx: Mutex::new(None),
            video_channel: Arc::new(Mutex::new(None)),
            last_video_payload: Arc::new(Mutex::new(None)),
            #[cfg(desktop)]
            audio_playback_channel: Mutex::new(None),
            #[cfg(desktop)]
            audio_live_atomic: AtomicBool::new(false),
            #[cfg(desktop)]
            share: Mutex::new(None),
            #[cfg(desktop)]
            resume_file: Default::default(),
            #[cfg(desktop)]
            share_dialog: AsyncMutex::new(()),
            active_ctrl_tx: Mutex::new(None),
            active_input_tx: Mutex::new(None),
            ctrl_input_enabled: Arc::new(AtomicBool::new(false)),
            #[cfg(desktop)]
            audio_pending_atomic: AtomicBool::new(false),
            stream_profile_notify: Arc::new(Notify::new()),
            ctrl_input_seq: AtomicU64::new(1),
            quality_atomic: Arc::new(AtomicU8::new(quality_u8)),
            decoder_available: AtomicBool::new(false),
            active_display_id: Arc::new(AtomicU32::new(1)),
            keyframe_requested: Arc::new(AtomicBool::new(false)),
            clipboard_sync_enabled: Arc::new(AtomicBool::new(false)),
            #[cfg(desktop)]
            clipboard_last_hash: Arc::new(Mutex::new(None)),
            #[cfg(desktop)]
            clipboard_io_lock: Arc::new(Mutex::new(())),
            fps_atomic: Arc::new(AtomicU32::new(0)),
            res_w_atomic: Arc::new(AtomicU32::new(0)),
            res_h_atomic: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn new() -> Self {
        Self::new_with_path(None)
    }

    pub fn start(self: &Arc<Self>, app: AppHandle) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(app);
        }
        let (tx, rx) = mpsc::unbounded_channel();
        if let Ok(mut guard) = self.cmd_tx.lock() {
            *guard = Some(tx);
        }
        let engine = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            engine.run_actor(rx).await;
        });
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}
