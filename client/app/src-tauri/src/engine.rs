#[cfg(desktop)]
mod audio;
#[cfg(desktop)]
pub(crate) mod share;
use crate::config::{
    encode_hex, normalize_device_id_input, PersistedConfig, SavedDevice, Unattended, VideoQuality,
};
use crate::desktop::{checked_status, Desktop, PendingCheck};
use crate::host_runtime::{CaptureStopHandle, LiveHostInjector, LiveHostRuntime};
use crate::stream;
use novadesk_domain::{
    CallDecision, ConnectionStatus, DeviceCapabilities, DeviceId, EndReason, RemoteInputEvent,
    ScaleMode, SessionRole, SessionScope, SessionState,
};
#[cfg(not(target_os = "android"))]
use novadesk_host::PressedInputTracker;
use novadesk_media::codec::JpegVideoPacket;
use novadesk_platform_android::{AppLifecycleState, Orientation, SoftKeyboardTranslator};
use novadesk_protocol::pb;
use novadesk_transport::{
    compute_session_password_proof, derive_password_key, generate_one_time_password,
    verify_session_password_proof, ConnectPolicy, ControlPacket, E2EPacket, InputPacket,
    PeerEndpoint, SessionConnector, SignalingClient, TransportError,
};
use rand_core::{OsRng, RngCore};
use serde::Serialize;
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Serialize)]
pub struct MobileControlState {
    pub orientation: Orientation,
    pub zoom: f64,
    pub lifecycle: AppLifecycleState,
    pub sticky_ctrl: bool,
    pub sticky_alt: bool,
}

impl Default for MobileControlState {
    fn default() -> Self {
        Self {
            orientation: Orientation::Portrait,
            zoom: 1.0,
            lifecycle: AppLifecycleState::Foreground,
            sticky_ctrl: false,
            sticky_alt: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignalConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Error { message: String },
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct VideoStats {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HostAuthState {
    pub one_time_password: String,
    pub one_time_password_enabled: bool,
    pub has_permanent_password: bool,
    pub unattended: Unattended,
    pub known_peers: std::collections::BTreeMap<String, String>,
    pub require_password: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WaylandPortalStatus {
    pub is_wayland: bool,
    pub control_token_saved: bool,
    pub view_token_saved: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientSnapshot {
    pub local_device_id: String,
    pub device_fingerprint: String,
    pub signal_url: String,
    pub signal_state: SignalConnectionState,
    pub online: bool,
    pub scale_mode: ScaleMode,
    pub video_quality: VideoQuality,
    pub video_stats: VideoStats,
    pub displays: Vec<novadesk_domain::MonitorGeometry>,
    pub active_display_id: u32,
    #[cfg(desktop)]
    pub audio_state: &'static str,
    pub controller_elapsed_ms: u64,
    pub connection: ConnectionStatus,
    pub mobile: MobileControlState,
    pub capabilities: DeviceCapabilities,
    pub session: SessionState,
    pub saved_devices: Vec<SavedDevice>,
    pub recent_devices: Vec<SavedDevice>,
    pub activity_log: Vec<String>,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub clipboard_sync: bool,
    pub locale: String,
    pub host_auth: HostAuthState,
    pub last_reject_reason: Option<String>,
}

#[derive(Clone, Default)]
pub struct LogSink {
    entries: Arc<Mutex<VecDeque<String>>>,
}

impl LogSink {
    pub fn push(&self, message: impl Into<String>) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.push_front(message.into());
            guard.truncate(30);
        }
    }

    pub fn list(&self) -> Vec<String> {
        self.entries
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Admission {
    Prompt,
    Automatic(SessionScope, &'static str),
}

struct MutableState {
    auth_revision: u64,
    config: PersistedConfig,
    device_fingerprint: String,
    config_path: Option<PathBuf>,
    restore_store_path: Option<PathBuf>,
    capabilities: DeviceCapabilities,
    signal_state: SignalConnectionState,
    scale_mode: ScaleMode,
    video_stats: VideoStats,
    displays: Vec<novadesk_domain::MonitorGeometry>,
    active_display_id: u32,
    #[cfg(desktop)]
    audio: audio::Audio,
    controller_since: Option<Instant>,
    connection: ConnectionStatus,
    mobile: MobileControlState,
    keyboard_translator: SoftKeyboardTranslator,
    session: SessionState,
    one_time_password: String,
    last_reject_reason: Option<String>,
}

impl MutableState {
    fn note_remote_lock(&mut self, sid: &str) -> bool {
        match &self.session {
            SessionState::Calling { session_id, .. }
            | SessionState::Active {
                session_id,
                role: SessionRole::Controller,
                ..
            }
            | SessionState::Ended { session_id, .. }
                if session_id == sid =>
            {
                self.last_reject_reason = Some("desktop_unavailable".into());
                true
            }
            _ => false,
        }
    }

    fn admit_on_desktop(
        &mut self,
        desktop: Desktop,
        req: &pb::CallRequest,
        scope: SessionScope,
        failures: &mut Vec<Instant>,
    ) -> Result<Admission, &'static str> {
        if desktop == Desktop::Unavailable {
            return Err("desktop_unavailable");
        }
        let admission = self.admit(req, scope, failures)?;
        // Password-authenticated callers (valid OTP or permanent password) carry explicit
        // host credentials and auto-accept even when the OS session monitor reports
        // Desktop::Unknown; passwordless trusted peers still require Desktop::Ready.
        Ok(
            if desktop == Desktop::Ready || !req.access_password_proof.is_empty() {
                admission
            } else {
                Admission::Prompt
            },
        )
    }

    fn admit(
        &mut self,
        req: &pb::CallRequest,
        scope: SessionScope,
        failures: &mut Vec<Instant>,
    ) -> Result<Admission, &'static str> {
        let cfg = &self.config;
        if req.access_password_proof.is_empty() {
            if cfg.require_password {
                return Err("password_required");
            }
            if !cfg.trusted_caller(&req.caller_device_id, &req.caller_public_key) {
                return Ok(Admission::Prompt);
            }
            return Ok(match cfg.automatic_scope(scope) {
                Some(granted) => Admission::Automatic(granted, "trusted device"),
                None => Admission::Prompt,
            });
        }

        failures.retain(|t| t.elapsed() < Duration::from_secs(60));
        if failures.len() >= 5 {
            return Err("too_many_password_attempts");
        }
        let verify = |key: [u8; 32]| {
            verify_session_password_proof(
                &req.access_password_proof,
                &key,
                &req.session_id,
                &cfg.device_id,
            )
        };
        let otp = &self.one_time_password;
        let method = if cfg.one_time_password_enabled
            && !otp.is_empty()
            && (verify(derive_password_key(otp))
                || verify(derive_password_key(&otp.to_ascii_lowercase())))
        {
            self.one_time_password = generate_one_time_password();
            "one-time password (OTP rotated)"
        } else if cfg.permanent_password_key().is_some_and(verify) {
            "permanent password"
        } else {
            failures.push(Instant::now());
            return Err("invalid_password");
        };
        failures.clear();
        // Valid OTP or permanent password explicitly authorizes direct access with the
        // requested scope without requiring an extra local confirmation prompt.
        Ok(Admission::Automatic(scope, method))
    }

    fn snapshot(&self, logs: &LogSink, clipboard_sync: bool) -> ClientSnapshot {
        let online = matches!(self.signal_state, SignalConnectionState::Connected);
        let otp_active = self.capabilities.can_host && self.config.one_time_password_enabled;
        ClientSnapshot {
            local_device_id: self.config.device_id.clone(),
            device_fingerprint: self.device_fingerprint.clone(),
            signal_url: self.config.signal_url.clone(),
            signal_state: self.signal_state.clone(),
            online,
            scale_mode: self.scale_mode,
            video_quality: self.config.video_quality,
            video_stats: self.video_stats.clone(),
            displays: self.displays.clone(),
            active_display_id: self.active_display_id,
            #[cfg(desktop)]
            audio_state: self.audio.state(),
            controller_elapsed_ms: self
                .controller_since
                .map_or(0, |start| start.elapsed().as_millis() as u64),
            connection: self.connection.clone(),
            mobile: self.mobile.clone(),
            capabilities: self.capabilities.clone(),
            session: self.session.clone(),
            saved_devices: self.config.saved_devices.clone(),
            recent_devices: self.config.recent_devices.clone(),
            activity_log: logs.list(),
            close_to_tray: self.config.close_to_tray,
            start_minimized: self.config.start_minimized,
            clipboard_sync,
            locale: self.config.locale.clone(),
            host_auth: HostAuthState {
                one_time_password: if otp_active {
                    self.one_time_password.clone()
                } else {
                    String::new()
                },
                one_time_password_enabled: self.capabilities.can_host
                    && self.config.one_time_password_enabled,
                has_permanent_password: self.config.permanent_password_key().is_some(),
                unattended: self.config.unattended.clone(),
                known_peers: self.config.pinned_peers.clone().into_iter().collect(),
                require_password: self.config.require_password,
            },
            last_reject_reason: self.last_reject_reason.clone(),
        }
    }
}

enum EngineCommand {
    CheckDesktop {
        session_id: String,
        reply: oneshot::Sender<Result<String, String>>,
    },
    Reconnect,
    StartCall {
        peer_id: String,
        scope: SessionScope,
        access_password: Option<String>,
        reply: oneshot::Sender<Result<ClientSnapshot, String>>,
    },
    AcceptCall {
        session_id: String,
        granted_scope: SessionScope,
        reply: oneshot::Sender<Result<ClientSnapshot, String>>,
    },
    RejectCall {
        session_id: String,
        reply: oneshot::Sender<Result<ClientSnapshot, String>>,
    },
    RevokeControl {
        reply: oneshot::Sender<Result<ClientSnapshot, String>>,
    },
    EndSession {
        reason: EndReason,
        reply: oneshot::Sender<Result<ClientSnapshot, String>>,
    },
    ChannelEnded {
        session_id: String,
        reason: EndReason,
        detail: String,
    },
}

struct HostRuntimeControl {
    injector: Arc<AsyncMutex<Option<LiveHostInjector>>>,
    capture_stop: CaptureStopHandle,
    capture_wake: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)>,
    latest_video_wake: Arc<(
        Mutex<Option<crate::host_runtime::EncodedPacket>>,
        std::sync::Condvar,
        Notify,
    )>,
    capture_thread: Option<std::thread::JoinHandle<()>>,
    granted_scope: Arc<Mutex<SessionScope>>,
    input_enabled: Arc<AtomicBool>,
    last_input_seq: Arc<AtomicU64>,
    tracker: TrackerHandle,
}

#[derive(Clone)]
struct TrackerHandle {
    #[cfg(not(target_os = "android"))]
    inner: Arc<Mutex<PressedInputTracker>>,
}

impl TrackerHandle {
    fn new() -> Self {
        Self {
            #[cfg(not(target_os = "android"))]
            inner: Arc::new(Mutex::new(PressedInputTracker::default())),
        }
    }

    fn drain_releases(&self) -> Vec<RemoteInputEvent> {
        #[cfg(not(target_os = "android"))]
        {
            self.inner
                .lock()
                .map(|mut t| t.drain_release_events())
                .unwrap_or_default()
        }
        #[cfg(target_os = "android")]
        {
            Vec::new()
        }
    }

    fn record(&self, event: &RemoteInputEvent) {
        #[cfg(not(target_os = "android"))]
        if let Ok(mut t) = self.inner.lock() {
            t.record(event);
        }
        #[cfg(target_os = "android")]
        let _ = event;
    }
}

enum OutgoingControl {
    Packet(E2EPacket),
    #[cfg(desktop)]
    FileChunk(E2EPacket, tokio::sync::OwnedSemaphorePermit),
    #[cfg(desktop)]
    Audio(audio::Block),
    Close,
}

struct ActiveSessionHandles {
    session_id: String,
    ctrl_tx: mpsc::UnboundedSender<OutgoingControl>,
    tasks: Vec<JoinHandle<()>>,
    host_ctrl: Option<HostRuntimeControl>,
}

struct PendingIncoming {
    session_id: String,
    caller_id: DeviceId,
    caller_pubkey: Vec<u8>,
    requested_scope: SessionScope,
}

struct PendingHostGrant {
    session_id: String,
    peer_id: DeviceId,
    peer_pubkey: Vec<u8>,
    granted_scope: SessionScope,
    runtime: LiveHostRuntime,
}

struct PendingControllerGrant {
    session_id: String,
    peer_id: DeviceId,
    requested_scope: SessionScope,
    peer_pubkey: Option<Vec<u8>>,
    granted_scope: Option<SessionScope>,
}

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
    share: Mutex<Option<share::Link>>,
    #[cfg(desktop)]
    resume_file: share::Cache,
    #[cfg(desktop)]
    share_dialog: AsyncMutex<()>,
    active_ctrl_tx: Mutex<Option<mpsc::UnboundedSender<OutgoingControl>>>,
    active_input_tx: Mutex<Option<mpsc::UnboundedSender<InputPacket>>>,
    ctrl_input_enabled: AtomicBool,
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
            share: Mutex::new(None),
            #[cfg(desktop)]
            resume_file: Default::default(),
            #[cfg(desktop)]
            share_dialog: AsyncMutex::new(()),
            active_ctrl_tx: Mutex::new(None),
            active_input_tx: Mutex::new(None),
            ctrl_input_enabled: AtomicBool::new(false),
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

    pub fn emit_snapshot(&self) {
        let snap = match self.get_snapshot_sync() {
            Ok(s) => s,
            Err(_) => return,
        };
        let app = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = app {
            let _ = app.emit("session-state-changed", &snap);
            #[cfg(desktop)]
            crate::refresh_tray_menu(&app, &snap.locale, snap.online);
        }
    }

    #[cfg(desktop)]
    fn reveal_main_window(&self) {
        let app = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = app {
            crate::restore_main_window(&app);
        }
    }

    #[cfg(desktop)]
    fn open_remote_window_if_desktop(&self, peer_id: &str) {
        let app = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = app {
            let locale = self
                .inner
                .lock()
                .map(|g| g.config.locale.clone())
                .unwrap_or_else(|_| "zh-CN".to_string());
            let title = if locale.starts_with("en") {
                format!("NovaDesk · Remote {peer_id}")
            } else {
                format!("NovaDesk · 远程控制 {peer_id}")
            };
            let _ = crate::open_remote_viewer_window(&app, &title);
        }
    }

    #[cfg(desktop)]
    fn close_remote_window_if_desktop(&self) {
        let app = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = app {
            crate::close_remote_viewer_window(&app);
        }
    }

    pub fn close_to_tray_enabled(&self) -> bool {
        self.inner
            .lock()
            .map(|g| g.config.close_to_tray)
            .unwrap_or(false)
    }

    pub fn start_minimized_enabled(&self) -> bool {
        self.inner
            .lock()
            .map(|g| g.config.start_minimized)
            .unwrap_or(false)
    }

    pub fn mark_quitting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    pub fn get_snapshot_sync(&self) -> Result<ClientSnapshot, String> {
        let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
        guard.video_stats = VideoStats {
            width: self.res_w_atomic.load(Ordering::Relaxed),
            height: self.res_h_atomic.load(Ordering::Relaxed),
            fps: self.fps_atomic.load(Ordering::Relaxed),
        };
        Ok(guard.snapshot(
            &self.logs,
            self.clipboard_sync_enabled.load(Ordering::Relaxed),
        ))
    }

    pub fn set_decoder_available(&self, available: bool) {
        let prev = self.decoder_available.swap(available, Ordering::Relaxed);
        if prev != available {
            self.stream_profile_notify.notify_one();
        }
    }

    pub fn set_active_display(&self, monitor_id: u32) {
        let id = monitor_id.max(1);
        let prev = self.active_display_id.swap(id, Ordering::Relaxed);
        if let Ok(mut guard) = self.inner.lock() {
            guard.active_display_id = id;
        }
        if prev != id {
            self.keyframe_requested.store(true, Ordering::Release);
            self.stream_profile_notify.notify_one();
            self.emit_snapshot();
        }
    }

    pub fn request_keyframe(&self) {
        self.keyframe_requested.store(true, Ordering::Release);
        self.stream_profile_notify.notify_one();
    }

    pub fn set_clipboard_sync_sync(&self, enabled: bool) -> Result<ClientSnapshot, String> {
        let effective = if cfg!(desktop) { enabled } else { false };
        self.clipboard_sync_enabled
            .store(effective, Ordering::Release);
        #[cfg(desktop)]
        {
            if effective {
                // Seed current clipboard hash asynchronously off the UI thread so slow/hung
                // clipboard owners never freeze window interactions.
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
            if let Ok(tx_guard) = self.active_ctrl_tx.lock() {
                if let Some(tx) = tx_guard.as_ref() {
                    let signal = if effective {
                        crate::clipboard::ENABLE
                    } else {
                        crate::clipboard::DISABLE
                    };
                    let _ = tx.send(OutgoingControl::Packet(E2EPacket::Video(signal.to_vec())));
                }
            }
        }
        self.emit_snapshot();
        self.get_snapshot_sync()
    }

    pub fn attach_video_channel_sync(
        &self,
        channel: Channel<InvokeResponseBody>,
    ) -> Result<(), String> {
        let cached_frame = self.last_video_payload.lock().ok().and_then(|g| g.clone());
        let mut guard = self
            .video_channel
            .lock()
            .map_err(|_| "video channel lock poisoned")?;
        *guard = Some(channel);
        if let (Some(ch), Some(payload)) = (guard.as_ref(), cached_frame) {
            let _ = ch.send(InvokeResponseBody::Raw(payload));
        }
        drop(guard);
        // Always request a fresh keyframe when a viewer attaches so the newly mounted
        // canvas synchronizes immediately even if the desktop is static.
        self.request_keyframe();
        Ok(())
    }

    pub fn detach_video_channel_sync(&self) -> Result<(), String> {
        let mut guard = self
            .video_channel
            .lock()
            .map_err(|_| "video channel lock poisoned")?;
        *guard = None;
        Ok(())
    }

    pub fn update_server_config_sync(
        &self,
        signal_url: &str,
        local_device_id: Option<&str>,
    ) -> Result<ClientSnapshot, String> {
        let normalized_url = normalize_signal_url(signal_url)?;
        let next_id = match local_device_id {
            Some(raw) if !raw.trim().is_empty() => {
                let norm = normalize_device_id_input(raw);
                DeviceId::new(norm).map_err(|e| e.to_string())?.to_string()
            }
            _ => String::new(),
        };

        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if !matches!(
                guard.session,
                SessionState::Idle | SessionState::Ended { .. }
            ) {
                return Err("End active session before changing server configuration".to_string());
            }
            guard.config.signal_url = normalized_url.clone();
            if !next_id.is_empty() {
                guard.config.device_id = next_id;
            }
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs
            .push(format!("Server config updated -> {normalized_url}"));
        let _ = self.reconnect_signal_sync();
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn reconnect_signal_sync(&self) -> Result<ClientSnapshot, String> {
        if let Ok(guard) = self.cmd_tx.lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(EngineCommand::Reconnect);
            }
        }
        self.get_snapshot_sync()
    }

    pub fn save_device_sync(&self, device_id: &str, alias: &str) -> Result<ClientSnapshot, String> {
        let normalized = normalize_device_id_input(device_id);
        let valid = DeviceId::new(normalized).map_err(|e| e.to_string())?;
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard
                .config
                .upsert_saved_device(valid.as_str(), Some(alias), None);
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!("Saved device {}", valid.as_str()));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn remove_device_sync(
        &self,
        device_id: &str,
        recent: bool,
    ) -> Result<ClientSnapshot, String> {
        let normalized = normalize_device_id_input(device_id);
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if recent {
                guard.config.recent_devices.retain(|d| d.id != normalized);
            } else {
                guard.config.remove_saved_device(&normalized);
            }
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_scale_mode_sync(&self, mode: ScaleMode) -> Result<ClientSnapshot, String> {
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.scale_mode = mode;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!("Scale mode -> {mode:?}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_video_quality_sync(&self, quality: VideoQuality) -> Result<ClientSnapshot, String> {
        self.quality_atomic
            .store(encode_quality(quality), Ordering::Relaxed);
        self.stream_profile_notify.notify_one();
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.config.video_quality = quality;
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!("Video quality -> {quality:?}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_close_to_tray_sync(&self, enabled: bool) -> Result<ClientSnapshot, String> {
        let effective = if cfg!(target_os = "android") {
            false
        } else {
            enabled
        };
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.config.close_to_tray = effective;
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!("Close to tray -> {effective}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_start_minimized_sync(&self, enabled: bool) -> Result<ClientSnapshot, String> {
        let effective = if cfg!(target_os = "android") {
            false
        } else {
            enabled
        };
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.config.start_minimized = effective;
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!("Start minimized -> {effective}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_locale_sync(&self, locale: &str) -> Result<ClientSnapshot, String> {
        let normalized = match locale.trim() {
            "zh-CN" | "zh" => "zh-CN",
            "en-US" | "en" => "en-US",
            other => return Err(format!("unsupported locale: {other}")),
        };
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.config.locale = normalized.to_string();
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!("Locale -> {normalized}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn refresh_one_time_password_sync(&self) -> Result<ClientSnapshot, String> {
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if !guard.capabilities.can_host {
                return Err("One-time password is only available on host platforms".to_string());
            }
            guard.auth_revision += 1;
            guard.config.one_time_password_enabled = true;
            guard.one_time_password = generate_one_time_password();
            guard.config.save_to(guard.config_path.as_deref())?;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs
            .push("Refreshed one-time access password".to_string());
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn update_host_auth_config_sync(
        &self,
        one_time_password_enabled: bool,
        require_password: bool,
        permanent_password: Option<&str>,
        clear_permanent_password: bool,
        unattended: Option<Unattended>,
    ) -> Result<ClientSnapshot, String> {
        let trimmed_pw = permanent_password.map(str::trim).filter(|s| !s.is_empty());
        if let Some(pw) = trimmed_pw {
            let len = pw.chars().count();
            if !(6..=64).contains(&len) {
                return Err("Permanent password must be 6-64 characters long".to_string());
            }
        }
        let derived_hex = trimmed_pw.map(|pw| encode_hex(&derive_password_key(pw)));

        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if !guard.capabilities.can_host {
                return Err("Host access passwords are only supported on desktop hosts".to_string());
            }
            let mut config = guard.config.clone();
            if let Some(policy) = unattended {
                for (id, pin) in &policy.trusted {
                    if config.pinned_peers.get(id) != Some(pin) || pin.len() != 64 {
                        return Err("Unknown device or changed public key".into());
                    }
                }
                config.unattended = policy;
            }
            config.one_time_password_enabled = one_time_password_enabled;
            config.require_password = require_password;
            if let Some(hex) = derived_hex {
                config.permanent_password_key_hex = Some(hex);
            } else if clear_permanent_password {
                config.permanent_password_key_hex = None;
            }
            config.save_to(guard.config_path.as_deref())?;
            let trust_changes: Vec<_> = config
                .unattended
                .trusted
                .keys()
                .filter(|id| !guard.config.unattended.trusted.contains_key(*id))
                .map(|id| format!("Trusted device added: {id}"))
                .chain(
                    guard
                        .config
                        .unattended
                        .trusted
                        .keys()
                        .filter(|id| !config.unattended.trusted.contains_key(*id))
                        .map(|id| format!("Trusted device removed: {id}")),
                )
                .collect();
            for entry in trust_changes {
                self.logs.push(entry);
            }
            guard.config = config;
            guard.auth_revision += 1;
            if one_time_password_enabled && guard.one_time_password.is_empty() {
                guard.one_time_password = generate_one_time_password();
            } else if !one_time_password_enabled {
                guard.one_time_password.clear();
            }
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs
            .push("Updated host access password policy".to_string());
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn trust_peer_sync(&self, peer_id: &str, trusted: bool) -> Result<ClientSnapshot, String> {
        let clean_id = normalize_device_id_input(peer_id);
        let valid = DeviceId::new(clean_id).map_err(|e| e.to_string())?;
        let id = valid.as_str();
        let (snap, log_entry) = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if !guard.capabilities.can_host {
                return Err("Trusted peers are only supported on desktop hosts".to_string());
            }
            let mut config = guard.config.clone();
            let entry = if trusted {
                let pin = config
                    .pinned_peers
                    .get(id)
                    .filter(|p| p.len() == 64)
                    .cloned()
                    .ok_or_else(|| "Unknown device or changed public key".to_string())?;
                config.unattended.trusted.insert(id.to_string(), pin);
                Some(format!("Trusted device added: {id}"))
            } else if config.unattended.trusted.remove(id).is_some() {
                Some(format!("Trusted device removed: {id}"))
            } else {
                None
            };
            config.save_to(guard.config_path.as_deref())?;
            guard.config = config;
            guard.auth_revision += 1;
            (
                guard.snapshot(
                    &self.logs,
                    self.clipboard_sync_enabled.load(Ordering::Relaxed),
                ),
                entry,
            )
        };
        if let Some(msg) = log_entry {
            self.logs.push(msg);
        }
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn wayland_portal_status_sync(&self) -> WaylandPortalStatus {
        #[cfg(target_os = "linux")]
        {
            let is_wayland = novadesk_platform_linux::probe::LinuxHostProbe::from_system()
                .display_server
                == novadesk_platform_linux::DisplayServer::Wayland;
            if !is_wayland {
                return WaylandPortalStatus {
                    is_wayland: false,
                    control_token_saved: false,
                    view_token_saved: false,
                };
            }
            let path = self
                .inner
                .lock()
                .ok()
                .and_then(|g| g.restore_store_path.clone());
            let (control_token_saved, view_token_saved) = match path.as_deref() {
                Some(p) => (
                    novadesk_platform_linux::wayland_live::has_saved_restore_token(
                        SessionScope::Control,
                        p,
                    ),
                    novadesk_platform_linux::wayland_live::has_saved_restore_token(
                        SessionScope::ViewOnly,
                        p,
                    ),
                ),
                None => (false, false),
            };
            WaylandPortalStatus {
                is_wayland: true,
                control_token_saved,
                view_token_saved,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            WaylandPortalStatus {
                is_wayland: false,
                control_token_saved: false,
                view_token_saved: false,
            }
        }
    }

    pub async fn preauthorize_wayland_async(
        &self,
        scope: SessionScope,
    ) -> Result<WaylandPortalStatus, String> {
        #[cfg(target_os = "linux")]
        {
            let path = self
                .inner
                .lock()
                .ok()
                .and_then(|g| g.restore_store_path.clone())
                .ok_or_else(|| "Restore token storage unavailable".to_string())?;
            novadesk_platform_linux::wayland_live::preauthorize_portal(scope, path).await?;
            self.logs
                .push(format!("Pre-authorized Wayland portal ({scope:?})"));
            self.emit_snapshot();
            Ok(self.wayland_portal_status_sync())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = scope;
            Err("Wayland portal is only available on Linux".to_string())
        }
    }

    pub fn clear_wayland_tokens_sync(&self) -> Result<WaylandPortalStatus, String> {
        #[cfg(target_os = "linux")]
        {
            if let Some(path) = self
                .inner
                .lock()
                .ok()
                .and_then(|g| g.restore_store_path.clone())
            {
                novadesk_platform_linux::wayland_live::clear_saved_restore_tokens(&path)?;
            }
            self.logs
                .push("Cleared saved Wayland portal tokens".to_string());
            self.emit_snapshot();
            Ok(self.wayland_portal_status_sync())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(WaylandPortalStatus {
                is_wayland: false,
                control_token_saved: false,
                view_token_saved: false,
            })
        }
    }

    pub fn reset_session_sync(&self) -> Result<ClientSnapshot, String> {
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if !matches!(
                guard.session,
                SessionState::Idle | SessionState::Ended { .. }
            ) {
                return Err("cannot reset active session before ending it".to_string());
            }
            guard.session = SessionState::Idle;
            guard.connection = ConnectionStatus::disconnected();
            guard.last_reject_reason = None;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        if let Ok(mut guard) = self.last_video_payload.lock() {
            *guard = None;
        }
        self.res_w_atomic.store(0, Ordering::Relaxed);
        self.res_h_atomic.store(0, Ordering::Relaxed);
        self.fps_atomic.store(0, Ordering::Relaxed);
        self.active_display_id.store(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.inner.lock() {
            guard.controller_since = None;
            guard.active_display_id = 1;
        }
        #[cfg(desktop)]
        self.close_remote_window_if_desktop();
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_viewport_transform_sync(
        &self,
        orientation: Orientation,
        zoom: f64,
    ) -> Result<ClientSnapshot, String> {
        let clamped_zoom = if zoom.is_finite() {
            zoom.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.mobile.orientation = orientation;
            guard.mobile.zoom = clamped_zoom;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn send_remote_input_sync(&self, event: RemoteInputEvent) -> Result<(), String> {
        if !self.ctrl_input_enabled.load(Ordering::Acquire) {
            return Err("remote input blocked in read-only or inactive session".to_string());
        }
        if let Ok(tx_guard) = self.active_input_tx.lock() {
            if let Some(tx) = tx_guard.as_ref() {
                // Allocate sequence inside the mutex so concurrent IPC calls never enqueue out of order.
                let seq = self.ctrl_input_seq.fetch_add(1, Ordering::Relaxed);
                tx.send(InputPacket { seq, event })
                    .map_err(|_| "session input channel closed".to_string())?;
                return Ok(());
            }
        }
        Err("active session input channel not available".to_string())
    }

    pub fn release_all_inputs_sync(&self) -> Result<(), String> {
        let is_ctrl = {
            let guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            matches!(
                guard.session,
                SessionState::Active {
                    role: SessionRole::Controller,
                    ..
                }
            )
        };
        if !is_ctrl {
            return Ok(());
        }
        if let Ok(tx_guard) = self.active_input_tx.lock() {
            if let Some(tx) = tx_guard.as_ref() {
                let seq = self.ctrl_input_seq.fetch_add(1, Ordering::Relaxed);
                let _ = tx.send(InputPacket {
                    seq,
                    event: RemoteInputEvent::ReleaseAll,
                });
            }
        }
        Ok(())
    }

    pub fn send_soft_keyboard_text_sync(&self, text: &str) -> Result<ClientSnapshot, String> {
        if !self.ctrl_input_enabled.load(Ordering::Acquire) {
            return Err("remote input blocked in read-only or inactive session".to_string());
        }
        let events = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if !matches!(
                guard.session,
                SessionState::Active {
                    role: SessionRole::Controller,
                    input_enabled: true,
                    ..
                }
            ) {
                return Err("remote input blocked in read-only or inactive session".to_string());
            }
            let evs = guard.keyboard_translator.translate_text(text);
            guard.mobile.sticky_ctrl = false;
            guard.mobile.sticky_alt = false;
            evs
        };

        let count = events.len();
        if let Ok(tx_guard) = self.active_input_tx.lock() {
            let tx = tx_guard
                .as_ref()
                .ok_or_else(|| "active session input channel not available".to_string())?;
            for ev in events {
                let seq = self.ctrl_input_seq.fetch_add(1, Ordering::Relaxed);
                tx.send(InputPacket { seq, event: ev })
                    .map_err(|_| "session input channel closed".to_string())?;
            }
        }
        self.logs
            .push(format!("Sent soft keyboard batch ({count} key events)"));
        self.get_snapshot_sync()
    }

    pub fn trigger_app_background_sync(&self) -> Result<ClientSnapshot, String> {
        {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            let _ = guard.keyboard_translator.release_all_modifiers();
            guard.mobile.lifecycle = AppLifecycleState::Background;
            guard.mobile.sticky_ctrl = false;
            guard.mobile.sticky_alt = false;
        }
        let _ = self.release_all_inputs_sync();
        self.logs
            .push("App backgrounded -> released all held inputs".to_string());
        self.emit_snapshot();
        self.get_snapshot_sync()
    }

    pub fn trigger_app_resume_sync(&self) -> Result<ClientSnapshot, String> {
        {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.mobile.lifecycle = AppLifecycleState::Foreground;
        }
        self.logs
            .push("App foregrounded -> resumed session viewport".to_string());
        self.emit_snapshot();
        self.get_snapshot_sync()
    }

    fn send_actor_cmd(&self, cmd: EngineCommand) -> Result<(), String> {
        let guard = self.cmd_tx.lock().map_err(|_| "cmd lock poisoned")?;
        let tx = guard
            .as_ref()
            .ok_or_else(|| "signaling engine has not started".to_string())?;
        tx.send(cmd)
            .map_err(|_| "signaling engine channel closed".to_string())
    }

    pub async fn check_desktop(&self, session_id: String) -> Result<String, String> {
        let (reply, rx) = oneshot::channel();
        self.send_actor_cmd(EngineCommand::CheckDesktop { session_id, reply })?;
        tokio::time::timeout(Duration::from_secs(6), rx)
            .await
            .map_err(|_| "probe_timeout".to_string())?
            .map_err(|_| "disconnected".to_string())?
    }

    async fn answer_desktop_query(&self, sig: &mut SignalingClient, query: pb::DesktopQuery) {
        let state = {
            let Ok(g) = self.inner.lock() else { return };
            if !g
                .config
                .trusted_caller(&query.caller_device_id, &query.peer_public_key)
            {
                Some("manual")
            } else if !matches!(g.session, SessionState::Idle | SessionState::Ended { .. }) {
                Some("busy")
            } else {
                None
            }
        };
        let status = match state {
            Some(value) => value,
            None => match Desktop::probe().await {
                Desktop::Ready => "ready",
                Desktop::Unavailable => "locked",
                Desktop::Unknown => "manual",
            },
        };
        let env = sig.build_envelope(pb::envelope::Payload::DesktopReply(pb::DesktopReply {
            session_id: query.session_id,
            probe_id: query.probe_id,
            caller_device_id: query.caller_device_id,
            state: status.into(),
            peer_public_key: Vec::new(),
        }));
        let _ = sig.send_raw_envelope(&env).await;
    }

    pub async fn start_call_async(
        &self,
        peer_id: String,
        scope: SessionScope,
        access_password: Option<String>,
    ) -> Result<ClientSnapshot, String> {
        let (reply, rx) = oneshot::channel();
        self.send_actor_cmd(EngineCommand::StartCall {
            peer_id,
            scope,
            access_password,
            reply,
        })?;
        rx.await.map_err(|_| "engine dropped reply".to_string())?
    }

    pub async fn accept_call_async(
        &self,
        session_id: String,
        granted_scope: SessionScope,
    ) -> Result<ClientSnapshot, String> {
        let (reply, rx) = oneshot::channel();
        self.send_actor_cmd(EngineCommand::AcceptCall {
            session_id,
            granted_scope,
            reply,
        })?;
        rx.await.map_err(|_| "engine dropped reply".to_string())?
    }

    pub async fn reject_call_async(&self, session_id: String) -> Result<ClientSnapshot, String> {
        let (reply, rx) = oneshot::channel();
        self.send_actor_cmd(EngineCommand::RejectCall { session_id, reply })?;
        rx.await.map_err(|_| "engine dropped reply".to_string())?
    }

    pub async fn revoke_control_async(&self) -> Result<ClientSnapshot, String> {
        let (reply, rx) = oneshot::channel();
        self.send_actor_cmd(EngineCommand::RevokeControl { reply })?;
        rx.await.map_err(|_| "engine dropped reply".to_string())?
    }

    pub async fn end_session_async(&self, reason: EndReason) -> Result<ClientSnapshot, String> {
        let (reply, rx) = oneshot::channel();
        self.send_actor_cmd(EngineCommand::EndSession { reason, reply })?;
        rx.await.map_err(|_| "engine dropped reply".to_string())?
    }

    async fn run_actor(self: Arc<Self>, mut cmd_rx: mpsc::UnboundedReceiver<EngineCommand>) {
        let mut backoff_secs = 2u64;
        loop {
            if self.is_quitting() {
                break;
            }
            let (signal_url, device_id_str, caps, keypair) = {
                let mut guard = match self.inner.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                guard.signal_state = SignalConnectionState::Connecting;
                (
                    guard.config.signal_url.clone(),
                    guard.config.device_id.clone(),
                    guard.capabilities.clone(),
                    guard.config.keypair(),
                )
            };
            self.emit_snapshot();

            let device_id = match DeviceId::new(&device_id_str) {
                Ok(id) => id,
                Err(e) => {
                    self.set_signal_error(format!("Invalid local device id: {e}"));
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
            };

            match SignalingClient::connect_and_register(&signal_url, device_id, caps, keypair).await
            {
                Ok(mut sig) => {
                    backoff_secs = 2;
                    {
                        if let Ok(mut guard) = self.inner.lock() {
                            guard.signal_state = SignalConnectionState::Connected;
                        }
                    }
                    self.logs
                        .push(format!("Connected & registered at {signal_url}"));
                    self.emit_snapshot();

                    self.run_connected_loop(&mut sig, &signal_url, &mut cmd_rx)
                        .await;

                    // Stop reporting online during the reconnect backoff, even when idle.
                    if let Ok(mut guard) = self.inner.lock() {
                        guard.signal_state = SignalConnectionState::Disconnected;
                        if !matches!(
                            guard.session,
                            SessionState::Idle | SessionState::Ended { .. }
                        ) {
                            let sid = session_id_of(&guard.session).unwrap_or_default();
                            let peer = peer_id_of(&guard.session)
                                .unwrap_or_else(|| DeviceId::new("unknown").unwrap());
                            guard.session = SessionState::Ended {
                                session_id: sid,
                                peer_id: peer,
                                reason: EndReason::PeerOffline,
                            };
                            guard.connection = ConnectionStatus::disconnected();
                        }
                    }
                    self.emit_snapshot();
                }
                Err(err) => {
                    let msg = err.to_string();
                    let lower = msg.to_ascii_lowercase();
                    let hint = if signal_url.starts_with("ws://")
                        && (lower.contains("400")
                            || lower.contains("bad request")
                            || lower.contains("https"))
                    {
                        " (Hint: server requires TLS, switch signaling URL to wss://...)"
                    } else {
                        ""
                    };
                    self.logs
                        .push(format!("Signaling connect error: {msg}{hint}"));
                    self.set_signal_error(format!("{msg}{hint}"));
                }
            }

            // Wait backoff (with +/-20% jitter) unless Reconnect requested or quitting
            let base_ms = backoff_secs * 1000;
            let jitter_span = base_ms / 5;
            let jitter_offset = if jitter_span > 0 {
                (OsRng.next_u64() % (jitter_span * 2 + 1)) as i64 - jitter_span as i64
            } else {
                0
            };
            let wait_ms = (base_ms as i64 + jitter_offset).max(500) as u64;
            let sleep = tokio::time::sleep(Duration::from_millis(wait_ms));
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut sleep => {
                        backoff_secs = (backoff_secs * 2).min(10);
                        break;
                    }
                    maybe_cmd = cmd_rx.recv() => {
                        match maybe_cmd {
                            None => return,
                            Some(EngineCommand::Reconnect) => {
                                backoff_secs = 2;
                                break;
                            }
                            Some(cmd) => {
                                self.fail_offline_command(cmd);
                            }
                        }
                    }
                }
            }
        }
    }

    fn set_signal_error(&self, msg: String) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.signal_state = SignalConnectionState::Error { message: msg };
        }
        self.emit_snapshot();
    }

    fn fail_offline_command(&self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::CheckDesktop { reply, .. } => {
                let _ = reply.send(Err("disconnected".into()));
            }
            EngineCommand::StartCall { reply, .. } => {
                let _ = reply.send(Err("Not connected to signaling server".to_string()));
            }
            EngineCommand::AcceptCall { reply, .. } => {
                let _ = reply.send(Err("Not connected to signaling server".to_string()));
            }
            EngineCommand::RejectCall { reply, .. } => {
                let _ = reply.send(Err("Not connected to signaling server".to_string()));
            }
            EngineCommand::RevokeControl { reply } => {
                let _ = reply.send(Err("No active session".to_string()));
            }
            EngineCommand::EndSession { reason: _, reply } => {
                let _ = reply.send(self.reset_session_sync());
            }
            EngineCommand::Reconnect | EngineCommand::ChannelEnded { .. } => {}
        }
    }

    async fn run_connected_loop(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        signal_url: &str,
        cmd_rx: &mut mpsc::UnboundedReceiver<EngineCommand>,
    ) {
        let mut hb_interval = tokio::time::interval(sig.heartbeat_interval());
        hb_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        hb_interval.tick().await; // consume immediate first tick

        let mut pending_incoming: Option<PendingIncoming> = None;
        let mut pending_host: Option<PendingHostGrant> = None;
        let mut pending_ctrl: Option<PendingControllerGrant> = None;
        let mut active: Option<ActiveSessionHandles> = None;
        let mut password_failures: std::collections::HashMap<String, Vec<Instant>> =
            std::collections::HashMap::new();
        let mut check: Option<PendingCheck> = None;
        let mut previous_status: Option<(String, String)> = None;
        let mut desktop = Desktop::Unknown;
        let mut monitor = tokio::time::interval(Duration::from_millis(750));
        monitor.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = monitor.tick(), if pending_incoming.is_some() || pending_host.is_some() ||
                    active.is_some() => {
                    #[cfg(desktop)]
                    if let Ok(mut slot) = self.share.lock() {
                        if let Some(link) = slot.as_mut() { link.expire(); }
                    }
                    if active.as_ref().is_some_and(|a| a.host_ctrl.is_none()) {continue;}
                    let next = Desktop::probe().await;
                    if desktop.can_continue(next) {
                        desktop = next;
                        continue;
                    }
                    let (sid, incoming) = if let Some(call) = pending_incoming.take() {
                        (call.session_id, true)
                    } else if let Some(mut host) = pending_host.take() {
                        host.runtime.stop();
                        (host.session_id, false)
                    } else if let Some(handles) = active.take() {
                        let sid = handles.session_id.clone();
                        #[cfg(desktop)]
                        self.clear_share();
                        self.teardown_active(handles).await;
                        (sid, false)
                    } else { continue };
                    self.mark_desktop_unavailable(&sid);
                    if incoming {
                        let _ = sig.send_call_response(&sid, CallDecision::Reject, None, "desktop_unavailable").await;
                    } else {
                        let _ = sig.send_session_end(&sid, EndReason::Revoked, "desktop_unavailable").await;
                    }
                }
                _ = hb_interval.tick() => {
                    if let Err(err) = sig.send_heartbeat().await {
                        self.logs.push(format!("Heartbeat failed: {err}"));
                        break;
                    }
                }
                env_res = sig.next_envelope() => {
                    let env = match env_res {
                        Ok(e) => e,
                        Err(err) => {
                            self.logs.push(format!("Signaling disconnected: {err}"));
                            break;
                        }
                    };
                    if let Some(payload) = env.payload {
                        match payload {
                            pb::envelope::Payload::HeartbeatResponse(_) => {}
                            pb::envelope::Payload::DesktopQuery(q) => self.answer_desktop_query(sig, q).await,
                            pb::envelope::Payload::DesktopReply(msg) => {
                                if !check.as_ref().is_some_and(|pending| pending.matches(&msg)) {continue}
                                let Some(pending) = check.take() else {continue};
                                if pending.reply.is_closed() {continue}
                                let status=self.inner.lock().map(|g| checked_status(&g.config,&g.session,&msg)).unwrap_or_else(|_| "expired".into());
                                let entry=(msg.session_id,status.clone());
                                if previous_status.as_ref()!=Some(&entry) {
                                    self.logs.push(format!("Desktop wait {} -> {}",entry.0,status));
                                    previous_status=Some(entry);
                                    self.emit_snapshot();
                                }
                                let _=pending.reply.send(Ok(status));
                            }
                            pb::envelope::Payload::CallRequest(req) => {
                                let scope = novadesk_protocol::from_pb_scope(req.requested_scope)
                                    .unwrap_or(SessionScope::ViewOnly);
                                let caller_id = match DeviceId::new(&req.caller_device_id) {
                                    Ok(id) => id,
                                    Err(_) => continue,
                                };

                                let available = self.inner.lock().is_ok_and(|guard| guard.capabilities.can_host &&
                                    matches!(guard.session, SessionState::Idle | SessionState::Ended { .. }));
                                if !available {
                                    let _ = sig.send_call_response(&req.session_id, CallDecision::Reject, None, "device_busy_or_controller_only").await;
                                    continue;
                                }
                                desktop = Desktop::probe().await;
                                let (admission, revision, restore_path) = {
                                    let Ok(mut guard) = self.inner.lock() else { continue };
                                    if password_failures.len() > 256 {
                                        password_failures.retain(|_, v| {
                                            v.retain(|t| t.elapsed() < Duration::from_secs(60));
                                            !v.is_empty()
                                        });
                                    }
                                    let entry = password_failures
                                        .entry(req.caller_device_id.clone())
                                        .or_default();
                                    let result = guard.admit_on_desktop(desktop, &req, scope, entry);
                                    (result, guard.auth_revision, guard.restore_store_path.clone())
                                };
                                let admission = match admission {
                                    Ok(value) => value,
                                    Err(reason) => {
                                        let _ = sig.send_call_response(&req.session_id, CallDecision::Reject, None, reason).await;
                                        let message = match reason {
                                            "password_required" => "access password required",
                                            "invalid_password" => "invalid access password",
                                            "too_many_password_attempts" => "too many failed password attempts",
                                            other => other,
                                        };
                                        self.logs.push(format!("Rejected {}: {message}", req.caller_device_id));
                                        self.emit_snapshot();
                                        continue;
                                    }
                                };
                                if let Admission::Automatic(scope, kind_label) = admission {
                                    let quality_val = decode_quality(self.quality_atomic.load(Ordering::Relaxed));
                                    let (max_w, jpeg_q, _) = quality_val.params();
                                    let runtime = match LiveHostRuntime::start(scope, max_w, jpeg_q, restore_path).await {
                                        Ok(rt) => rt,
                                        Err(err) => {
                                            let _ = sig.send_call_response(
                                                &req.session_id,
                                                CallDecision::Reject,
                                                None,
                                                &err,
                                            ).await;
                                            if let Ok(mut guard) = self.inner.lock() {
                                                guard.session = SessionState::Ended {
                                                    session_id: req.session_id,
                                                    peer_id: caller_id,
                                                    reason: EndReason::Revoked,
                                                };
                                            }
                                            self.logs.push(format!("Host capture failed to start: {err}"));
                                            self.emit_snapshot();
                                            continue;
                                        }
                                    };

                                    if !desktop.can_continue(Desktop::probe().await) {
                                        let mut runtime = runtime;
                                        runtime.stop();
                                        let _ = sig.send_call_response(&req.session_id, CallDecision::Reject, None, "desktop_unavailable").await;
                                        continue;
                                    }
                                    // The system capture picker may have been open during a policy change.
                                    if !self.inner.lock().is_ok_and(|g| g.auth_revision == revision) {
                                        let mut runtime = runtime;
                                        runtime.stop();
                                        let _ = sig.send_call_response(&req.session_id, CallDecision::Reject, None, "policy_changed").await;
                                        continue;
                                    }
                                    let decision = match scope {
                                        SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
                                        SessionScope::Control => CallDecision::AcceptControl,
                                    };
                                    if sig.send_call_response(
                                        &req.session_id,
                                        decision,
                                        Some(scope),
                                        if req.access_password_proof.is_empty() { "trusted_device" } else { "password_authenticated" },
                                    ).await.is_ok() {
                                        pending_host = Some(PendingHostGrant {
                                            session_id: req.session_id.clone(),
                                            peer_id: caller_id.clone(),
                                            peer_pubkey: req.caller_public_key.clone(),
                                            granted_scope: scope,
                                            runtime,
                                        });
                                        if let Ok(mut guard) = self.inner.lock() {
                                            guard.session = SessionState::Active {
                                                session_id: req.session_id.clone(),
                                                role: SessionRole::Host,
                                                peer_id: caller_id.clone(),
                                                granted_scope: scope,
                                                input_enabled: scope == SessionScope::Control,
                                            };
                                            guard.connection = ConnectionStatus::negotiating_direct();
                                            guard.last_reject_reason = None;
                                        }
                                        self.logs.push(format!(
                                            "Auto-accepted {} via {kind_label} ({scope:?})",
                                            req.caller_device_id
                                        ));
                                        self.emit_snapshot();
                                    } else {
                                        let mut rt = runtime;
                                        rt.stop();
                                    }
                                    continue;
                                }

                                pending_incoming = Some(PendingIncoming {
                                    session_id: req.session_id.clone(),
                                    caller_id: caller_id.clone(),
                                    caller_pubkey: req.caller_public_key.clone(),
                                    requested_scope: scope,
                                });
                                if let Ok(mut guard) = self.inner.lock() {
                                    guard.session = SessionState::Incoming {
                                        session_id: req.session_id,
                                        peer_id: caller_id,
                                        requested_scope: scope,
                                    };
                                    guard.connection = ConnectionStatus::disconnected();
                                }
                                self.logs.push(format!("Incoming call from {}", req.caller_device_id));
                                #[cfg(desktop)]
                                self.reveal_main_window();
                                self.emit_snapshot();
                            }
                            pb::envelope::Payload::CallResponse(resp) => {
                                let Some(pending) = pending_ctrl.as_mut() else { continue; };
                                if pending.session_id != resp.session_id {
                                    continue;
                                }
                                let decision = pb::CallDecision::try_from(resp.decision).unwrap_or_default();
                                if decision == pb::CallDecision::Reject {
                                    let sid = pending.session_id.clone();
                                    let peer = pending.peer_id.clone();
                                    pending_ctrl = None;
                                    let reject_reason = resp.reason.trim().to_string();
                                    if let Ok(mut guard) = self.inner.lock() {
                                        guard.session = SessionState::Ended {
                                            session_id: sid,
                                            peer_id: peer,
                                            reason: EndReason::Revoked,
                                        };
                                        guard.connection = ConnectionStatus::disconnected();
                                        guard.last_reject_reason = if reject_reason.is_empty() {
                                            None
                                        } else {
                                            Some(reject_reason.clone())
                                        };
                                    }
                                    if reject_reason.is_empty() {
                                        self.logs.push("Peer rejected remote session".to_string());
                                    } else {
                                        self.logs.push(format!("Peer rejected remote session ({reject_reason})"));
                                    }
                                    self.emit_snapshot();
                                    continue;
                                }
                                let granted = match novadesk_protocol::from_pb_scope(resp.granted_scope) {
                                    Ok(s) => s,
                                    Err(_) => {
                                        let sid = pending.session_id.clone();
                                        let peer = pending.peer_id.clone();
                                        pending_ctrl = None;
                                        let _ = sig.send_session_end(&sid, EndReason::ProtocolError, "invalid_granted_scope").await;
                                        if let Ok(mut guard) = self.inner.lock() {
                                            guard.session = SessionState::Ended {
                                                session_id: sid,
                                                peer_id: peer,
                                                reason: EndReason::ProtocolError,
                                            };
                                            guard.connection = ConnectionStatus::disconnected();
                                        }
                                        self.emit_snapshot();
                                        continue;
                                    }
                                };
                                if pending.requested_scope == SessionScope::ViewOnly
                                    && granted == SessionScope::Control
                                {
                                    let sid = pending.session_id.clone();
                                    let peer = pending.peer_id.clone();
                                    pending_ctrl = None;
                                    self.logs.push("Rejected unexpected scope escalation from peer".to_string());
                                    let _ = sig.send_session_end(&sid, EndReason::ProtocolError, "scope_escalation").await;
                                    if let Ok(mut guard) = self.inner.lock() {
                                        guard.session = SessionState::Ended {
                                            session_id: sid,
                                            peer_id: peer,
                                            reason: EndReason::ProtocolError,
                                        };
                                        guard.connection = ConnectionStatus::disconnected();
                                    }
                                    self.emit_snapshot();
                                    continue;
                                }
                                if resp.callee_public_key.len() != 32 {
                                    let sid = pending.session_id.clone();
                                    let peer = pending.peer_id.clone();
                                    self.logs.push("CallResponse missing callee public key".to_string());
                                    let _ = sig.send_session_end(&sid, EndReason::ProtocolError, "missing_callee_public_key").await;
                                    pending_ctrl = None;
                                    if let Ok(mut guard) = self.inner.lock() {
                                        guard.session = SessionState::Ended {
                                            session_id: sid,
                                            peer_id: peer,
                                            reason: EndReason::ProtocolError,
                                        };
                                        guard.connection = ConnectionStatus::disconnected();
                                    }
                                    self.emit_snapshot();
                                    continue;
                                }
                                pending.peer_pubkey = Some(resp.callee_public_key);
                                pending.granted_scope = Some(granted);
                                if let Ok(mut guard) = self.inner.lock() {
                                    guard.connection = ConnectionStatus::negotiating_direct();
                                    guard.last_reject_reason = None;
                                }
                                self.logs.push(format!("Peer accepted ({granted:?}); negotiating E2E transport..."));
                                self.emit_snapshot();
                            }
                            pb::envelope::Payload::RelayGrant(mut grant) => {
                                grant.relay_url = rewrite_relay_url_host_if_loopback(&grant.relay_url, signal_url);
                                if let Some(host_p) = pending_host.take() {
                                    if host_p.session_id == grant.session_id {
                                        let peer_id = host_p.peer_id.clone();
                                        match self.establish_host_data_plane(sig, signal_url, &grant, host_p, desktop).await {
                                            Ok(handles) => {
                                                active = Some(handles);
                                            }
                                            Err(err) => {
                                                if err == "desktop_unavailable" {
                                                    self.mark_desktop_unavailable(&grant.session_id);
                                                    continue;
                                                }
                                                self.logs.push(format!("Host transport setup failed: {err}"));
                                                if let Ok(mut guard) = self.inner.lock() {
                                                    guard.session = SessionState::Ended {
                                                        session_id: grant.session_id.clone(),
                                                        peer_id,
                                                        reason: EndReason::Timeout,
                                                    };
                                                    guard.connection = ConnectionStatus::disconnected();
                                                }
                                                self.emit_snapshot();
                                            }
                                        }
                                        continue;
                                    }
                                    pending_host = Some(host_p);
                                }
                                if let Some(ctrl_p) = pending_ctrl.take() {
                                    if ctrl_p.session_id == grant.session_id {
                                        let peer_id = ctrl_p.peer_id.clone();
                                        match self.establish_controller_data_plane(sig, signal_url, &grant, ctrl_p).await {
                                            Ok(handles) => {
                                                active = Some(handles);
                                            }
                                            Err(err) => {
                                                self.logs.push(format!("Controller transport setup failed: {err}"));
                                                if let Ok(mut guard) = self.inner.lock() {
                                                    guard.session = SessionState::Ended {
                                                        session_id: grant.session_id.clone(),
                                                        peer_id,
                                                        reason: EndReason::Timeout,
                                                    };
                                                    guard.connection = ConnectionStatus::disconnected();
                                                }
                                                self.emit_snapshot();
                                            }
                                        }
                                        continue;
                                    }
                                    pending_ctrl = Some(ctrl_p);
                                }
                            }
                            pb::envelope::Payload::SessionEnd(end) => {
                                let matches_pending_in = pending_incoming.as_ref().is_some_and(|p| p.session_id == end.session_id);
                                let matches_pending_h = pending_host.as_ref().is_some_and(|p| p.session_id == end.session_id);
                                let matches_pending_c = pending_ctrl.as_ref().is_some_and(|p| p.session_id == end.session_id);
                                let matches_active = active.as_ref().is_some_and(|a| a.session_id == end.session_id);

                                // A data-channel close may arrive ahead of the signaling reason.
                                if end.detail == "desktop_unavailable" {
                                    let updated = self.inner.lock().is_ok_and(|mut state|
                                        state.note_remote_lock(&end.session_id));
                                    if updated && !matches_active && !matches_pending_c {
                                        self.emit_snapshot();
                                    }
                                }
                                if matches_pending_in { pending_incoming = None; }
                                if matches_pending_h {
                                    if let Some(mut p) = pending_host.take() { p.runtime.stop(); }
                                }
                                if matches_pending_c { pending_ctrl = None; }
                                if matches_active {
                                    if let Some(a) = active.take() {
                                        #[cfg(desktop)]
                                        if matches!(end.detail.as_str(),"user_ended"|"desktop_unavailable") { self.clear_share(); }
                                        self.teardown_active(a).await;
                                    }
                                }
                                if matches_pending_in || matches_pending_h || matches_pending_c || matches_active {
                                    let reason = pb_end_reason_to_domain(end.reason);

                                    if let Ok(mut guard) = self.inner.lock() {
                                        let peer = peer_id_of(&guard.session).unwrap_or_else(|| DeviceId::new("unknown").unwrap());
                                        let was_controller = matches!(
                                            &guard.session,
                                            SessionState::Calling { .. }
                                                | SessionState::Active {
                                                    role: SessionRole::Controller,
                                                    ..
                                                }
                                        );
                                        if reason == EndReason::PeerOffline
                                            && was_controller
                                            && guard.last_reject_reason.is_none()
                                        {
                                            guard.last_reject_reason =
                                                Some("device_offline".into());
                                        }
                                        guard.session = SessionState::Ended {
                                            session_id: end.session_id,
                                            peer_id: peer,
                                            reason,
                                        };
                                        guard.connection = ConnectionStatus::disconnected();
                                    }
                                    self.logs.push(format!("Session ended by peer ({reason:?})"));
                                    self.emit_snapshot();
                                }
                            }
                            pb::envelope::Payload::ErrorNotice(err) => {
                                self.logs.push(format!("Server notice ({}): {}", err.code, err.detail));
                                let matches_c = pending_ctrl.as_ref().is_some_and(|p| p.session_id == err.session_id);
                                if matches_c {
                                    if let Some(p) = pending_ctrl.take() {
                                        let reason = if err.code == "device_offline" {
                                            EndReason::PeerOffline
                                        } else {
                                            EndReason::Timeout
                                        };
                                        if let Ok(mut guard) = self.inner.lock() {
                                            if err.code == "device_offline" {guard.last_reject_reason=Some(err.code);}
                                            guard.session = SessionState::Ended {
                                                session_id: p.session_id,
                                                peer_id: p.peer_id,
                                                reason,
                                            };
                                            guard.connection = ConnectionStatus::disconnected();
                                        }
                                        self.emit_snapshot();
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        if let Some(a) = active.take() { self.teardown_active(a).await; }
                        return;
                    };
                    match cmd {
                        EngineCommand::Reconnect => {
                            if let Some(a) = active.take() {
                                let sid = a.session_id.clone();
                                #[cfg(desktop)]
                                self.clear_share();
                                self.teardown_active(a).await;
                                let _ = sig.send_session_end(&sid, EndReason::UserEnded, "reconnect").await;
                            }
                            if let Some(mut p) = pending_host.take() { p.runtime.stop(); }
                            let _ = (pending_incoming, pending_ctrl);
                            break;
                        }
                        EngineCommand::CheckDesktop {session_id,reply} => {
                            if reply.is_closed() {continue}
                            if !self.inner.lock().is_ok_and(|g| matches!(&g.session, SessionState::Ended{session_id:id,..} if id==&session_id)) {
                                let _=reply.send(Ok("expired".into()));
                                continue;
                            }
                            if check.as_ref().is_some_and(|p| !p.reply.is_closed()){
                                let _=reply.send(Err("probe_pending".into()));
                                continue;
                            }
                            let probe_id=generate_session_id();
                            let env=sig.build_envelope(pb::envelope::Payload::DesktopQuery(pb::DesktopQuery{
                                session_id:session_id.clone(),probe_id:probe_id.clone(),..Default::default()
                            }));
                            if sig.send_raw_envelope(&env).await.is_err(){
                                let _=reply.send(Err("disconnected".into()));
                            } else {
                                check=Some(PendingCheck{session_id,probe_id,reply});
                            }
                        }
                        EngineCommand::StartCall { peer_id, scope, access_password, reply } => {
                            let res = self.handle_start_call(sig, &peer_id, scope, access_password.as_deref(), &mut pending_ctrl).await;
                            let _ = reply.send(res);
                        }
                        EngineCommand::AcceptCall { session_id, granted_scope, reply } => {
                            let res = self.handle_accept_call(sig, &session_id, granted_scope, desktop, &mut pending_incoming, &mut pending_host).await;
                            let _ = reply.send(res);
                        }
                        EngineCommand::RejectCall { session_id, reply } => {
                            let res = self.handle_reject_call(sig, &session_id, &mut pending_incoming).await;
                            let _ = reply.send(res);
                        }
                        EngineCommand::RevokeControl { reply } => {
                            let res = self.handle_revoke_control(active.as_ref()).await;
                            let _ = reply.send(res);
                        }
                        EngineCommand::EndSession { reason, reply } => {
                            let sid = {
                                if let Some(a) = active.take() {
                                    let s = a.session_id.clone();
                                    #[cfg(desktop)]
                                    self.clear_share();
                                    self.teardown_active(a).await;
                                    Some(s)
                                } else if let Some(mut h) = pending_host.take() {
                                    h.runtime.stop();
                                    Some(h.session_id)
                                } else if let Some(c) = pending_ctrl.take() {
                                    Some(c.session_id)
                                } else if let Some(i) = pending_incoming.take() {
                                    Some(i.session_id)
                                } else {
                                    None
                                }
                            };
                            if let Some(session_id) = sid {
                                let _ = sig.send_session_end(&session_id, reason, "user_ended").await;
                                if let Ok(mut guard) = self.inner.lock() {
                                    let peer = peer_id_of(&guard.session).unwrap_or_else(|| DeviceId::new("unknown").unwrap());
                                    let was_controller = matches!(
                                        &guard.session,
                                        SessionState::Active {
                                            role: SessionRole::Controller,
                                            ..
                                        }
                                    );
                                    if reason == EndReason::Timeout
                                        && was_controller
                                        && guard.last_reject_reason.is_none()
                                    {
                                        guard.last_reject_reason = Some("device_offline".into());
                                    }
                                    guard.session = SessionState::Ended { session_id, peer_id: peer, reason };
                                    guard.connection = ConnectionStatus::disconnected();
                                }
                                self.logs.push(format!("Session ended ({reason:?})"));
                                self.emit_snapshot();
                                let _ = reply.send(self.get_snapshot_sync());
                            } else {
                                let _ = reply.send(Err("No active or pending session".to_string()));
                            }
                        }
                        EngineCommand::ChannelEnded { session_id, reason, detail } => {
                            if active.as_ref().is_some_and(|a| a.session_id == session_id) {
                                if let Some(a) = active.take() {
                                    self.teardown_active(a).await;
                                }
                                let _ = sig.send_session_end(&session_id, reason, &detail).await;
                                if let Ok(mut guard) = self.inner.lock() {
                                    let peer = peer_id_of(&guard.session).unwrap_or_else(|| DeviceId::new("unknown").unwrap());
                                    let was_controller = matches!(
                                        &guard.session,
                                        SessionState::Active {
                                            role: SessionRole::Controller,
                                            ..
                                        }
                                    );
                                    if reason == EndReason::Timeout
                                        && was_controller
                                        && guard.last_reject_reason.is_none()
                                    {
                                        guard.last_reject_reason = Some("device_offline".into());
                                    }
                                    guard.session = SessionState::Ended { session_id, peer_id: peer, reason };
                                    guard.connection = ConnectionStatus::disconnected();
                                }
                                self.logs.push(format!("Session disconnected: {detail}"));
                                self.emit_snapshot();
                            }
                        }
                    }
                }
            }
        }
        // A lost signaling socket must not leave unmonitored capture/input tasks alive.
        if let Some(handles) = active {
            self.teardown_active(handles).await;
        }
        if let Some(mut host) = pending_host {
            host.runtime.stop();
        }
    }

    fn mark_desktop_unavailable(&self, sid: &str) {
        if let Ok(mut g) = self.inner.lock() {
            if let Some(peer_id) = peer_id_of(&g.session) {
                g.session = SessionState::Ended {
                    session_id: sid.to_string(),
                    peer_id,
                    reason: EndReason::Revoked,
                };
                g.connection = ConnectionStatus::disconnected();
                g.last_reject_reason = None;
            }
        }
        self.logs.push("Desktop unavailable, sharing stopped");
        self.emit_snapshot();
    }

    async fn handle_start_call(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        peer_id: &str,
        scope: SessionScope,
        access_password: Option<&str>,
        pending_ctrl: &mut Option<PendingControllerGrant>,
    ) -> Result<ClientSnapshot, String> {
        let normalized = normalize_device_id_input(peer_id);
        let peer = DeviceId::new(&normalized).map_err(|e| e.to_string())?;
        {
            let guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if guard.config.device_id == peer.as_str() {
                return Err("Cannot call local device itself".to_string());
            }
            if !matches!(
                guard.session,
                SessionState::Idle | SessionState::Ended { .. }
            ) {
                return Err("Another session is already active or calling".to_string());
            }
        }

        let sid = generate_session_id();
        let proof = match access_password.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pw) => {
                let key = derive_password_key(pw);
                compute_session_password_proof(&key, &sid, peer.as_str()).to_vec()
            }
            None => Vec::new(),
        };
        sig.send_call_with_proof(&sid, &peer, scope, Duration::from_secs(60), proof)
            .await
            .map_err(|e| e.to_string())?;

        *pending_ctrl = Some(PendingControllerGrant {
            session_id: sid.clone(),
            peer_id: peer.clone(),
            requested_scope: scope,
            peer_pubkey: None,
            granted_scope: None,
        });

        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.last_reject_reason = None;
            guard.session = SessionState::Calling {
                session_id: sid,
                peer_id: peer.clone(),
                requested_scope: scope,
            };
            guard.connection = ConnectionStatus::disconnected();
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs
            .push(format!("Calling {} ({scope:?})", peer.as_str()));
        self.emit_snapshot();
        Ok(snap)
    }

    async fn handle_accept_call(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        session_id: &str,
        granted_scope: SessionScope,
        desktop: Desktop,
        pending_incoming: &mut Option<PendingIncoming>,
        pending_host: &mut Option<PendingHostGrant>,
    ) -> Result<ClientSnapshot, String> {
        let Some(inc) = pending_incoming.take() else {
            return Err("No incoming call waiting for authorization".to_string());
        };
        if inc.session_id != session_id {
            *pending_incoming = Some(inc);
            return Err("Session ID does not match incoming call".to_string());
        }
        if inc.requested_scope == SessionScope::ViewOnly && granted_scope == SessionScope::Control {
            *pending_incoming = Some(inc);
            return Err("Cannot escalate granted scope beyond requested scope".to_string());
        }

        let (max_w, jpeg_q, _) =
            decode_quality(self.quality_atomic.load(Ordering::Relaxed)).params();
        let restore_path = self
            .inner
            .lock()
            .ok()
            .and_then(|g| g.restore_store_path.clone());

        let runtime = match LiveHostRuntime::start(granted_scope, max_w, jpeg_q, restore_path).await
        {
            Ok(rt) => rt,
            Err(err) => {
                // Reject cleanly so caller isn't left waiting forever if host denied screen portal
                let _ = sig
                    .send_call_response(session_id, CallDecision::Reject, None, &err)
                    .await;
                if let Ok(mut guard) = self.inner.lock() {
                    guard.session = SessionState::Ended {
                        session_id: session_id.to_string(),
                        peer_id: inc.caller_id,
                        reason: EndReason::Revoked,
                    };
                }
                self.logs
                    .push(format!("Host capture failed to start: {err}"));
                self.emit_snapshot();
                return Err(err);
            }
        };

        if !desktop.can_continue(Desktop::probe().await) {
            let mut runtime = runtime;
            runtime.stop();
            self.mark_desktop_unavailable(session_id);
            let _ = sig
                .send_call_response(
                    session_id,
                    CallDecision::Reject,
                    None,
                    "desktop_unavailable",
                )
                .await;
            return self.get_snapshot_sync();
        }

        let decision = match granted_scope {
            SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
            SessionScope::Control => CallDecision::AcceptControl,
        };
        if let Err(err) = sig
            .send_call_response(session_id, decision, Some(granted_scope), "accepted")
            .await
        {
            let mut rt = runtime;
            rt.stop();
            if let Ok(mut guard) = self.inner.lock() {
                guard.session = SessionState::Ended {
                    session_id: inc.session_id,
                    peer_id: inc.caller_id,
                    reason: EndReason::Timeout,
                };
                guard.connection = ConnectionStatus::disconnected();
            }
            self.emit_snapshot();
            return Err(err.to_string());
        }

        *pending_host = Some(PendingHostGrant {
            session_id: inc.session_id.clone(),
            peer_id: inc.caller_id.clone(),
            peer_pubkey: inc.caller_pubkey,
            granted_scope,
            runtime,
        });

        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.session = SessionState::Active {
                session_id: inc.session_id.clone(),
                role: SessionRole::Host,
                peer_id: inc.caller_id.clone(),
                granted_scope,
                input_enabled: granted_scope == SessionScope::Control,
            };
            guard.connection = ConnectionStatus::negotiating_direct();
            guard.last_reject_reason = None;
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push(format!(
            "Accepted {} ({granted_scope:?}); negotiating transport...",
            inc.caller_id
        ));
        self.emit_snapshot();
        Ok(snap)
    }

    async fn handle_reject_call(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        session_id: &str,
        pending_incoming: &mut Option<PendingIncoming>,
    ) -> Result<ClientSnapshot, String> {
        let Some(inc) = pending_incoming.take() else {
            return Err("No incoming call to reject".to_string());
        };
        if inc.session_id != session_id {
            *pending_incoming = Some(inc);
            return Err("Session ID does not match incoming call".to_string());
        }
        let _ = sig
            .send_call_response(session_id, CallDecision::Reject, None, "user_rejected")
            .await;
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.session = SessionState::Ended {
                session_id: inc.session_id,
                peer_id: inc.caller_id,
                reason: EndReason::Revoked,
            };
            guard.connection = ConnectionStatus::disconnected();
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs.push("Rejected incoming call".to_string());
        self.emit_snapshot();
        Ok(snap)
    }

    async fn handle_revoke_control(
        self: &Arc<Self>,
        active: Option<&ActiveSessionHandles>,
    ) -> Result<ClientSnapshot, String> {
        let Some(handles) = active else {
            return Err("No active session".to_string());
        };
        #[cfg(desktop)]
        self.clear_share();
        if let Some(host_ctrl) = &handles.host_ctrl {
            host_ctrl.input_enabled.store(false, Ordering::SeqCst);
            if let Ok(mut gs) = host_ctrl.granted_scope.lock() {
                *gs = SessionScope::ViewOnly;
            }
            let mut inj_guard = host_ctrl.injector.lock().await;
            let releases = host_ctrl.tracker.drain_releases();
            if !releases.is_empty() {
                if let Some(inj) = inj_guard.as_mut() {
                    for ev in releases {
                        let _ = inj.inject_input(&ev).await;
                    }
                }
            }
        } else {
            let _ = self.release_all_inputs_sync();
        }
        let _ = handles
            .ctrl_tx
            .send(OutgoingControl::Packet(E2EPacket::Control(
                ControlPacket::ScopeChanged {
                    scope: SessionScope::ViewOnly,
                },
            )));
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            if let SessionState::Active {
                ref mut granted_scope,
                ref mut input_enabled,
                ..
            } = guard.session
            {
                *granted_scope = SessionScope::ViewOnly;
                *input_enabled = false;
            }
            guard.snapshot(
                &self.logs,
                self.clipboard_sync_enabled.load(Ordering::Relaxed),
            )
        };
        self.logs
            .push("Control revoked -> downgraded to view_only, inputs released".to_string());
        self.emit_snapshot();
        Ok(snap)
    }

    async fn establish_host_data_plane(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        signal_url: &str,
        grant: &pb::RelayGrant,
        mut pending: PendingHostGrant,
        desktop: Desktop,
    ) -> Result<ActiveSessionHandles, String> {
        let (keypair, mut identity_store) = {
            let guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            (guard.config.keypair(), guard.config.identity_store())
        };
        let policy = ConnectPolicy {
            stun_servers: derive_stun_servers(signal_url),
            ..ConnectPolicy::default()
        };
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
        let established = match SessionConnector::connect_as_host(
            sig,
            grant,
            bind_addr,
            None,
            &keypair,
            PeerEndpoint {
                id: &pending.peer_id,
                ed25519_pub: &pending.peer_pubkey,
            },
            &mut identity_store,
            &policy,
        )
        .await
        {
            Ok(est) => est,
            Err(err) => {
                pending.runtime.stop();
                return Err(err.to_string());
            }
        };

        if !desktop.can_continue(Desktop::probe().await) {
            pending.runtime.stop();
            let _ = sig
                .send_session_end(
                    &pending.session_id,
                    EndReason::Revoked,
                    "desktop_unavailable",
                )
                .await;
            return Err("desktop_unavailable".into());
        }
        let topology = pending.runtime.topology();
        let (mut tx, rx) = established.channel.split();
        let _ = tx
            .send_packet(&E2EPacket::Control(ControlPacket::DisplayTopology(
                topology.clone(),
            )))
            .await;

        {
            if let Ok(mut guard) = self.inner.lock() {
                if guard.config.absorb_identity_store(&identity_store) {
                    let _ = guard.config.save_to(guard.config_path.as_deref());
                }
                guard.connection = established.status.clone();
                guard.session = SessionState::Active {
                    session_id: pending.session_id.clone(),
                    peer_id: pending.peer_id.clone(),
                    role: SessionRole::Host,
                    granted_scope: pending.granted_scope,
                    input_enabled: pending.granted_scope == SessionScope::Control,
                };
            }
        }
        self.logs.push(format!(
            "Host streaming live ({:?}, SAS {})",
            established.status.path,
            established.status.short_auth_code.as_deref().unwrap_or("-")
        ));
        self.emit_snapshot();

        self.clipboard_sync_enabled.store(false, Ordering::Release);
        #[cfg(desktop)]
        if let Ok(mut h) = self.clipboard_last_hash.lock() {
            *h = None;
        }
        let (mut capture, injector) = pending.runtime.split();
        let capture_stop = capture.stop_handle();
        let capture_wake: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)> =
            Arc::new((Mutex::new((0u64, false)), std::sync::Condvar::new()));
        let injector_arc = Arc::new(AsyncMutex::new(Some(injector)));
        // Single-slot latest-frame mailbox with Condvar backpressure so the capture thread
        // waits for the writer to pick up the previous frame instead of evicting unsent
        // H.264 P-frames / NDVT tile diffs and triggering 500ms encoder restarts.
        let latest_video: Arc<(
            Mutex<Option<crate::host_runtime::EncodedPacket>>,
            std::sync::Condvar,
            Notify,
        )> = Arc::new((Mutex::new(None), std::sync::Condvar::new(), Notify::new()));
        let latest_video_writer = Arc::clone(&latest_video);
        let host_force_keyframe = Arc::new(AtomicBool::new(false));
        let host_force_kf_cap = Arc::clone(&host_force_keyframe);
        let host_force_kf_reader = Arc::clone(&host_force_keyframe);
        let mut host_ctrl = HostRuntimeControl {
            injector: Arc::clone(&injector_arc),
            capture_stop: capture_stop.clone(),
            capture_wake: Arc::clone(&capture_wake),
            latest_video_wake: Arc::clone(&latest_video),
            capture_thread: None,
            granted_scope: Arc::new(Mutex::new(pending.granted_scope)),
            input_enabled: Arc::new(AtomicBool::new(
                pending.granted_scope == SessionScope::Control,
            )),
            last_input_seq: Arc::new(AtomicU64::new(0)),
            tracker: TrackerHandle::new(),
        };

        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<OutgoingControl>();
        #[cfg(desktop)]
        if let Ok(mut guard) = self.inner.lock() {
            guard.audio = audio::Audio::connected(ctrl_tx.clone());
        }
        #[cfg(desktop)]
        if pending.granted_scope == SessionScope::Control {
            if let Ok(mut slot) = self.share.lock() {
                let mut link = share::Link::new(&pending.session_id, ctrl_tx.clone(), false);
                link.bind_peer(
                    pending.peer_id.as_str(),
                    &pending.peer_pubkey,
                    self.resume_file.clone(),
                );
                *slot = Some(link);
            }
        }

        // Writer task: prioritizes Control/Probe/Audio via express lane, then Video, then FileChunks
        // so active file transfers never starve interactive remote desktop frames.
        let sid_writer = pending.session_id.clone();
        let engine_writer = Arc::clone(self);
        let writer_task = tokio::spawn(async move {
            #[cfg(desktop)]
            let mut deferred_chunks: VecDeque<(
                E2EPacket,
                tokio::sync::OwnedSemaphorePermit,
            )> = VecDeque::new();
            loop {
                #[cfg(desktop)]
                let has_chunk = !deferred_chunks.is_empty();
                #[cfg(not(desktop))]
                let has_chunk = false;

                tokio::select! {
                    biased;
                    maybe_ctrl = ctrl_rx.recv() => {
                        match maybe_ctrl {
                            #[cfg(desktop)]
                            Some(OutgoingControl::Audio(block)) => {
                                if let Some(pkt)=block.packet() {
                                    if tx.send_packet_priority(&pkt).await.is_err() {
                                        engine_writer.notify_channel_ended(&sid_writer,EndReason::Timeout,"audio_send_failed");
                                        break;
                                    }
                                }
                            }
                            #[cfg(desktop)]
                            Some(OutgoingControl::FileChunk(pkt, permit)) => {
                                deferred_chunks.push_back((pkt, permit));
                            }
                            Some(OutgoingControl::Packet(pkt)) => {
                                if tx.send_packet_priority(&pkt).await.is_err() {
                                    engine_writer.notify_channel_ended(&sid_writer, EndReason::Timeout, "host_send_failed");
                                    break;
                                }
                            }
                            Some(OutgoingControl::Close) | None => {
                                let _ = tx.close().await;
                                break;
                            }
                        }
                    }
                    _ = latest_video_writer.2.notified() => {
                        let pkt_opt = latest_video_writer.0.lock().ok().and_then(|mut g| {
                            let pkt = g.take();
                            if pkt.is_some() {
                                latest_video_writer.1.notify_one();
                            }
                            pkt
                        });
                        if let Some(encoded) = pkt_opt {
                            if tx.send_packet(&E2EPacket::Video(encoded.bytes)).await.is_err() {
                                engine_writer.notify_channel_ended(&sid_writer, EndReason::Timeout, "host_video_send_failed");
                                break;
                            }
                        }
                    }
                    _ = tokio::task::yield_now(), if has_chunk => {
                        #[cfg(desktop)]
                        if let Some((pkt, _permit)) = deferred_chunks.pop_front() {
                            if tx.send_packet(&pkt).await.is_err() {
                                engine_writer.notify_channel_ended(&sid_writer, EndReason::Timeout, "transfer_send_failed");
                                break;
                            }
                        }
                    }
                }
            }
            if let Ok(mut g) = latest_video_writer.0.lock() {
                *g = None;
                latest_video_writer.1.notify_all();
            }
        });

        // Dedicated OS capture thread: never blocks Tokio executor or contends with input injection
        let quality_cap = Arc::clone(&self.quality_atomic);
        let (profile_tx, profile_rx) = tokio::sync::watch::channel(None::<stream::Profile>);
        let fps_cap = Arc::clone(&self.fps_atomic);
        let res_w_cap = Arc::clone(&self.res_w_atomic);
        let res_h_cap = Arc::clone(&self.res_h_atomic);
        let engine_cap = Arc::clone(self);
        let latest_video_cap = Arc::clone(&latest_video);
        let capture_wake_thread = Arc::clone(&capture_wake);
        let topo_tx = ctrl_tx.clone();
        let topo_injector = Arc::clone(&injector_arc);
        let capture_handle = std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            let _timer_guard = novadesk_platform_windows::HighResTimerGuard::new();
            let mut frames_in_sec = 0u32;
            let mut sec_started = Instant::now();
            let mut last_topo_check = Instant::now();
            let mut last_err_logged: Option<Instant> = None;
            let mut last_emitted = (0u32, 0u32, 0u32);
            let mut seen_wake_gen = 0u64;
            while !capture.should_stop() {
                if sec_started.elapsed() >= Duration::from_secs(1) {
                    fps_cap.store(frames_in_sec, Ordering::Relaxed);
                    let cur = (
                        frames_in_sec,
                        res_w_cap.load(Ordering::Relaxed),
                        res_h_cap.load(Ordering::Relaxed),
                    );
                    frames_in_sec = 0;
                    sec_started = Instant::now();
                    if cur != last_emitted {
                        last_emitted = cur;
                        engine_cap.emit_snapshot();
                    }
                }

                if last_topo_check.elapsed() >= Duration::from_secs(2) {
                    last_topo_check = Instant::now();
                    if let Some(new_topo) = capture.refresh_topology() {
                        let inj_ref = Arc::clone(&topo_injector);
                        let topo_for_inj = new_topo.clone();
                        tauri::async_runtime::spawn(async move {
                            let mut guard = inj_ref.lock().await;
                            if let Some(inj) = guard.as_mut() {
                                inj.update_topology(topo_for_inj);
                            }
                        });
                        let _ = topo_tx.send(OutgoingControl::Packet(E2EPacket::Control(
                            ControlPacket::DisplayTopology(new_topo),
                        )));
                        host_force_kf_cap.store(true, Ordering::Release);
                    }
                }

                // Backpressure: wait for writer to claim the previous frame before capturing
                // the next one so we never waste CPU/GPU or corrupt P-frame / tile-diff chains.
                if let Ok(slot_guard) = latest_video_cap.0.lock() {
                    let (slot_guard, _) = latest_video_cap
                        .1
                        .wait_timeout_while(slot_guard, Duration::from_millis(80), |slot| {
                            slot.is_some() && !capture.should_stop()
                        })
                        .unwrap_or_else(|e| e.into_inner());
                    if slot_guard.is_some() {
                        continue;
                    }
                }
                if capture.should_stop() {
                    break;
                }

                let profile = profile_rx.borrow().unwrap_or_else(|| {
                    stream::Profile::new(decode_quality(quality_cap.load(Ordering::Relaxed)), None)
                });
                let mut frame_interval = profile.interval(0);
                let tick_start = Instant::now();
                let force_kf = host_force_kf_cap.swap(false, Ordering::AcqRel);

                match capture.capture_packet(profile, frame_interval, force_kf) {
                    Ok(Some(encoded)) => {
                        frame_interval = profile.interval(encoded.bytes.len());
                        if let Some((w, h)) = stream::dimensions(&encoded.bytes).or_else(|| {
                            JpegVideoPacket::decode_header(&encoded.bytes)
                                .ok()
                                .map(|f| (f.src_width, f.src_height))
                        }) {
                            res_w_cap.store(w, Ordering::Relaxed);
                            res_h_cap.store(h, Ordering::Relaxed);
                        }
                        if let Ok(mut slot) = latest_video_cap.0.lock() {
                            if let Some(evicted) = slot.replace(encoded) {
                                if evicted.is_tile_diff
                                    || (profile.pframe
                                        && (evicted.is_h264_delta
                                            || evicted.bytes.get(4)
                                                == Some(&stream::CODEC_H264_KEY)))
                                {
                                    host_force_kf_cap.store(true, Ordering::Release);
                                }
                            }
                        }
                        latest_video_cap.2.notify_one();
                        frames_in_sec += 1;
                    }
                    Ok(None) => {
                        if force_kf {
                            host_force_kf_cap.store(true, Ordering::Release);
                        }
                    }
                    Err(err) => {
                        if capture.should_stop() {
                            break;
                        }
                        let should_log = last_err_logged
                            .map(|t| t.elapsed() >= Duration::from_secs(3))
                            .unwrap_or(true);
                        if should_log {
                            last_err_logged = Some(Instant::now());
                            engine_cap.logs.push(format!("Screen capture error: {err}"));
                            engine_cap.emit_snapshot();
                        }
                    }
                }

                let elapsed = tick_start.elapsed();
                if elapsed < frame_interval && !capture.should_stop() {
                    let wait = frame_interval - elapsed;
                    if let Ok(guard) = capture_wake_thread.0.lock() {
                        let (mut guard, _) = capture_wake_thread
                            .1
                            .wait_timeout_while(guard, wait, |state| {
                                let (gen, urgent) = *state;
                                let wake_allowed = urgent || profile.tier == 0;
                                !(gen != seen_wake_gen && wake_allowed) && !capture.should_stop()
                            })
                            .unwrap_or_else(|e| e.into_inner());
                        let (gen, urgent) = *guard;
                        if gen != seen_wake_gen {
                            seen_wake_gen = gen;
                            guard.1 = false;
                            drop(guard);
                            // Avoid spinning CPU on burst input while still waking early on healthy links.
                            if !urgent && !capture.should_stop() {
                                let floor = Duration::from_millis(4);
                                let sleep_rem = floor.saturating_sub(tick_start.elapsed());
                                if !sleep_rem.is_zero() {
                                    std::thread::sleep(sleep_rem);
                                }
                            }
                        }
                    } else {
                        std::thread::sleep(wait);
                    }
                }
            }
            capture.stop();
        });
        host_ctrl.capture_thread = Some(capture_handle);

        // Dedicated Input Injector worker: coalesces burst PointerMove events while keeping clicks/keys exact
        let (input_tx, mut input_rx) = mpsc::unbounded_channel::<RemoteInputEvent>();
        let injector_worker_ref = Arc::clone(&injector_arc);
        let tracker_worker = host_ctrl.tracker.clone();
        let worker_enabled = Arc::clone(&host_ctrl.input_enabled);
        let wake_worker = Arc::clone(&capture_wake);
        #[cfg(desktop)]
        let approval_state = Arc::clone(self);
        let input_worker_task = tokio::spawn(async move {
            let mut stashed: Option<RemoteInputEvent> = None;
            loop {
                let first = match stashed.take() {
                    Some(ev) => ev,
                    None => match input_rx.recv().await {
                        Some(ev) => ev,
                        None => break,
                    },
                };

                if matches!(first, RemoteInputEvent::ReleaseAll) {
                    let mut inj_opt = injector_worker_ref.lock().await;
                    let releases = tracker_worker.drain_releases();
                    if let Some(inj) = inj_opt.as_mut() {
                        for ev in releases {
                            let _ = inj.inject_input(&ev).await;
                        }
                    }
                    continue;
                }

                let mut to_inject = first;
                if matches!(to_inject, RemoteInputEvent::PointerMove { .. }) {
                    while let Ok(next_ev) = input_rx.try_recv() {
                        if matches!(next_ev, RemoteInputEvent::PointerMove { .. }) {
                            to_inject = next_ev;
                        } else {
                            stashed = Some(next_ev);
                            break;
                        }
                    }
                }

                let mut inj_opt = injector_worker_ref.lock().await;
                #[cfg(desktop)]
                if approval_state.audio_pending() {
                    continue;
                }
                if !worker_enabled.load(Ordering::SeqCst) {
                    continue;
                }
                if let Some(inj) = inj_opt.as_mut() {
                    if inj.inject_input(&to_inject).await.is_ok() {
                        tracker_worker.record(&to_inject);
                        if let Ok(mut g) = wake_worker.0.lock() {
                            g.0 = g.0.wrapping_add(1);
                            wake_worker.1.notify_one();
                        }
                    }
                }
            }
        });

        let reply_tx = ctrl_tx.clone();
        // Input & Control Receiver task
        let input_enabled_in = Arc::clone(&host_ctrl.input_enabled);
        let last_seq_in = Arc::clone(&host_ctrl.last_input_seq);
        let wake_reader = Arc::clone(&capture_wake);
        #[cfg(desktop)]
        let approval_injector = Arc::clone(&injector_arc);
        #[cfg(desktop)]
        let approval_tracker = host_ctrl.tracker.clone();
        let sid_reader = pending.session_id.clone();
        let engine_reader = Arc::clone(self);
        #[cfg(desktop)]
        let host_clip_task =
            self.spawn_clipboard_sync_task(ctrl_tx.clone(), Arc::clone(&host_ctrl.input_enabled));
        let reader_task = tokio::spawn(async move {
            let mut rx = rx;
            let mut last_request = None::<Instant>;
            let mut last_pli = None::<Instant>;
            let mut pending_pli = false;
            let mut last_profile: Option<stream::Profile> = None;
            let mut last_monitor_id = 1u32;
            let mut seen_modern_probe = false;
            loop {
                let pkt_res = if seen_modern_probe {
                    rx.recv_packet_timeout(Duration::from_secs(15)).await
                } else {
                    rx.recv_packet().await
                };
                match pkt_res {
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(crate::clipboard::MAGIC) => {
                        if input_enabled_in.load(Ordering::SeqCst) {
                            engine_reader.handle_clipboard_frame(&frame);
                        }
                    }
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(audio::MAGIC) => {
                        if frame == audio::LISTEN {
                            // Finish in-flight input before showing the host approval prompt.
                            let mut inj = approval_injector.lock().await;
                            if let Some(inj) = inj.as_mut() {
                                for event in approval_tracker.drain_releases() {
                                    let _ = inj.inject_input(&event).await;
                                }
                            }
                            engine_reader.audio_frame(&sid_reader, &frame);
                        } else {
                            engine_reader.audio_frame(&sid_reader, &frame);
                        }
                    }
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(share::MAGIC) => {
                        engine_reader.receive_share(&sid_reader, &frame);
                    }
                    Ok(E2EPacket::Video(bytes)) => {
                        let Some(ans) = stream::answer_ext(&bytes, stream::now()) else {
                            continue;
                        };
                        let next_profile = if ans.is_v2 {
                            stream::Profile::new_v2(
                                decode_quality(ans.mode),
                                ans.h264,
                                ans.pframe,
                                ans.tile_diff,
                                ans.tier,
                                ans.monitor_id,
                            )
                        } else {
                            stream::Profile::new(
                                decode_quality(ans.mode),
                                Some((ans.h264, ans.tier)),
                            )
                        };
                        let profile_changed = last_profile != Some(next_profile);
                        let monitor_changed = ans.monitor_id != last_monitor_id;
                        if ans.pli {
                            pending_pli = true;
                        }
                        let pli_ready = pending_pli
                            && last_pli.is_none_or(|at| at.elapsed() >= Duration::from_millis(80));
                        if !pli_ready
                            && !monitor_changed
                            && !profile_changed
                            && last_request
                                .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
                        {
                            continue;
                        }
                        seen_modern_probe = true;
                        last_request = Some(Instant::now());
                        last_profile = Some(next_profile);
                        if pli_ready || monitor_changed || profile_changed {
                            if pli_ready {
                                last_pli = Some(Instant::now());
                                pending_pli = false;
                            }
                            last_monitor_id = ans.monitor_id;
                            if pli_ready || monitor_changed {
                                host_force_kf_reader.store(true, Ordering::Release);
                            }
                            if let Ok(mut g) = wake_reader.0.lock() {
                                g.0 = g.0.wrapping_add(1);
                                g.1 = true;
                                wake_reader.1.notify_one();
                            }
                        }
                        profile_tx.send_replace(Some(next_profile));
                        let _ = reply_tx.send(OutgoingControl::Packet(E2EPacket::Video(ans.reply)));
                    }
                    Ok(E2EPacket::Input(pkt)) => {
                        #[cfg(desktop)]
                        if engine_reader.audio_pending() {
                            continue;
                        }
                        if !input_enabled_in.load(Ordering::SeqCst) {
                            continue;
                        }
                        let prev = last_seq_in.load(Ordering::Relaxed);
                        if pkt.seq <= prev {
                            continue;
                        }
                        last_seq_in.store(pkt.seq, Ordering::Relaxed);
                        let _ = input_tx.send(pkt.event);
                    }
                    Ok(E2EPacket::Control(
                        ControlPacket::RevokeControl
                        | ControlPacket::ScopeChanged {
                            scope: SessionScope::ViewOnly,
                        },
                    )) => {
                        #[cfg(desktop)]
                        engine_reader.clear_share();
                        input_enabled_in.store(false, Ordering::SeqCst);
                        let _ = input_tx.send(RemoteInputEvent::ReleaseAll);
                        if let Ok(mut guard) = engine_reader.inner.lock() {
                            if let SessionState::Active {
                                session_id,
                                granted_scope,
                                input_enabled,
                                ..
                            } = &mut guard.session
                            {
                                if session_id == &sid_reader {
                                    *granted_scope = SessionScope::ViewOnly;
                                    *input_enabled = false;
                                }
                            }
                        }
                        engine_reader.emit_snapshot();
                    }
                    Ok(_) => {}
                    Err(err) => {
                        let reason = match err {
                            TransportError::Closed => EndReason::UserEnded,
                            _ => EndReason::Timeout,
                        };
                        engine_reader.notify_channel_ended(&sid_reader, reason, err.to_string());
                        break;
                    }
                }
            }
        });

        let mut tasks = vec![writer_task, input_worker_task, reader_task];
        #[cfg(desktop)]
        tasks.push(host_clip_task);

        Ok(ActiveSessionHandles {
            session_id: pending.session_id,
            ctrl_tx,
            tasks,
            host_ctrl: Some(host_ctrl),
        })
    }

    async fn establish_controller_data_plane(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        signal_url: &str,
        grant: &pb::RelayGrant,
        pending: PendingControllerGrant,
    ) -> Result<ActiveSessionHandles, String> {
        let Some(peer_pubkey) = pending.peer_pubkey else {
            return Err("RelayGrant arrived before CallResponse public key".to_string());
        };
        let granted_scope = pending.granted_scope.unwrap_or(SessionScope::ViewOnly);

        let (keypair, mut identity_store) = {
            let guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            (guard.config.keypair(), guard.config.identity_store())
        };
        let policy = ConnectPolicy {
            stun_servers: derive_stun_servers(signal_url),
            ..ConnectPolicy::default()
        };
        let established = SessionConnector::connect_as_controller(
            sig,
            grant,
            &keypair,
            PeerEndpoint {
                id: &pending.peer_id,
                ed25519_pub: &peer_pubkey,
            },
            &mut identity_store,
            &policy,
        )
        .await
        .map_err(|e| e.to_string())?;

        let (mut tx, mut rx) = established.channel.split();
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<OutgoingControl>();
        let (input_tx, mut input_rx) = mpsc::unbounded_channel::<InputPacket>();
        #[cfg(desktop)]
        if let Ok(mut guard) = self.inner.lock() {
            guard.audio = audio::Audio::connected(ctrl_tx.clone());
        }
        if let Ok(mut guard) = self.active_ctrl_tx.lock() {
            *guard = Some(ctrl_tx.clone());
        }
        if let Ok(mut guard) = self.active_input_tx.lock() {
            *guard = Some(input_tx);
        }
        #[cfg(desktop)]
        if granted_scope == SessionScope::Control {
            if let Ok(mut slot) = self.share.lock() {
                let mut link = share::Link::new(&pending.session_id, ctrl_tx.clone(), true);
                link.bind_peer(
                    pending.peer_id.as_str(),
                    &peer_pubkey,
                    self.resume_file.clone(),
                );
                link.negotiate_pipeline();
                *slot = Some(link);
            }
        }
        self.ctrl_input_seq.store(1, Ordering::Relaxed);
        self.ctrl_input_enabled
            .store(granted_scope == SessionScope::Control, Ordering::Release);
        self.active_display_id.store(1, Ordering::Relaxed);
        self.keyframe_requested.store(false, Ordering::Relaxed);
        self.clipboard_sync_enabled.store(false, Ordering::Release);
        self.set_decoder_available(false);

        {
            if let Ok(mut guard) = self.inner.lock() {
                guard.controller_since = Some(Instant::now());
                guard.config.absorb_identity_store(&identity_store);
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                guard
                    .config
                    .record_connection(pending.peer_id.as_str(), now_ms);
                let _ = guard.config.save_to(guard.config_path.as_deref());
                guard.connection = established.status.clone();
                guard.session = SessionState::Active {
                    session_id: pending.session_id.clone(),
                    peer_id: pending.peer_id.clone(),
                    role: SessionRole::Controller,
                    granted_scope,
                    input_enabled: granted_scope == SessionScope::Control,
                };
            }
        }
        self.logs.push(format!(
            "Connected to {} ({:?}, SAS {})",
            pending.peer_id,
            established.status.path,
            established.status.short_auth_code.as_deref().unwrap_or("-")
        ));
        #[cfg(desktop)]
        self.open_remote_window_if_desktop(pending.peer_id.as_str());
        self.emit_snapshot();

        let sid_writer = pending.session_id.clone();
        let engine_writer = Arc::clone(self);
        let tier = Arc::new(AtomicU8::new(0));
        let writer_tier = Arc::clone(&tier);
        let peer_v2 = Arc::new(AtomicU8::new(0)); // 0=unknown, 1=v1 legacy, 2=v2 modern
        let writer_peer_v2 = Arc::clone(&peer_v2);
        let profile_notify = Arc::clone(&self.stream_profile_notify);
        let writer_task = tokio::spawn(async move {
            #[cfg(target_os = "windows")]
            let _timer_guard = novadesk_platform_windows::HighResTimerGuard::new();
            let mut probe = tokio::time::interval(Duration::from_millis(500));
            probe.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut stashed_input: Option<InputPacket> = None;
            let mut probe_seq: u32 = 0;
            let build_probe = |seq: u32| -> E2EPacket {
                let q = engine_writer.quality_atomic.load(Ordering::Relaxed);
                let dec = engine_writer.decoder_available.load(Ordering::Relaxed);
                let t = writer_tier.load(Ordering::Relaxed);
                let mode = writer_peer_v2.load(Ordering::Relaxed);
                let pli_pending = engine_writer.keyframe_requested.load(Ordering::Relaxed);
                let use_v2 = mode == 2 || (mode == 0 && (pli_pending || seq.is_multiple_of(2)));
                if use_v2 {
                    let pli = engine_writer
                        .keyframe_requested
                        .swap(false, Ordering::AcqRel);
                    let mon = engine_writer.active_display_id.load(Ordering::Relaxed);
                    E2EPacket::Video(stream::request_v2(
                        q,
                        dec,
                        true,
                        pli,
                        true,
                        t,
                        mon,
                        stream::now(),
                    ))
                } else {
                    E2EPacket::Video(stream::request(q, dec, t, stream::now()))
                }
            };
            loop {
                if let Some(mut inp) = stashed_input.take() {
                    if matches!(inp.event, RemoteInputEvent::PointerMove { .. }) {
                        while let Ok(next_inp) = input_rx.try_recv() {
                            if matches!(next_inp.event, RemoteInputEvent::PointerMove { .. }) {
                                inp = next_inp;
                            } else {
                                stashed_input = Some(next_inp);
                                break;
                            }
                        }
                    }
                    if tx
                        .send_packet_priority(&E2EPacket::Input(inp))
                        .await
                        .is_err()
                    {
                        engine_writer.notify_channel_ended(
                            &sid_writer,
                            EndReason::Timeout,
                            "controller_send_failed",
                        );
                        break;
                    }
                    continue;
                }
                tokio::select! {
                    biased;
                    _ = profile_notify.notified() => {
                        let req = build_probe(probe_seq);
                        probe_seq = probe_seq.wrapping_add(1);
                        if tx.send_packet_priority(&req).await.is_err() {
                            engine_writer.notify_channel_ended(
                                &sid_writer,
                                EndReason::Timeout,
                                "controller_send_failed",
                            );
                            break;
                        }
                    }
                    _ = probe.tick() => {
                        let req = build_probe(probe_seq);
                        probe_seq = probe_seq.wrapping_add(1);
                        if tx.send_packet_priority(&req).await.is_err() {
                            engine_writer.notify_channel_ended(
                                &sid_writer,
                                EndReason::Timeout,
                                "controller_send_failed",
                            );
                            break;
                        }
                    }
                    maybe_inp = input_rx.recv() => {
                        let Some(mut inp) = maybe_inp else { break };
                        if matches!(inp.event, RemoteInputEvent::PointerMove { .. }) {
                            while let Ok(next_inp) = input_rx.try_recv() {
                                if matches!(next_inp.event, RemoteInputEvent::PointerMove { .. }) {
                                    inp = next_inp;
                                } else {
                                    stashed_input = Some(next_inp);
                                    break;
                                }
                            }
                        }
                        if tx.send_packet_priority(&E2EPacket::Input(inp)).await.is_err() {
                            engine_writer.notify_channel_ended(
                                &sid_writer,
                                EndReason::Timeout,
                                "controller_send_failed",
                            );
                            break;
                        }
                    }
                    cmd = ctrl_rx.recv() => {
                        match cmd {
                            #[cfg(desktop)]
                            Some(OutgoingControl::Audio(_)) => continue,
                            #[cfg(desktop)]
                            Some(OutgoingControl::FileChunk(pkt, _permit)) => {
                                if tx.send_packet(&pkt).await.is_err() {
                                    engine_writer.notify_channel_ended(
                                        &sid_writer,
                                        EndReason::Timeout,
                                        "transfer_send_failed",
                                    );
                                    break;
                                }
                            }
                            Some(OutgoingControl::Packet(pkt)) => {
                                if tx.send_packet_priority(&pkt).await.is_err() {
                                    engine_writer.notify_channel_ended(
                                        &sid_writer,
                                        EndReason::Timeout,
                                        "controller_send_failed",
                                    );
                                    break;
                                }
                            }
                            Some(OutgoingControl::Close) | None => {
                                let _ = tx.close().await;
                                break;
                            }
                        }
                    }
                }
            }
        });

        #[cfg(desktop)]
        let ctrl_clip_task = self.spawn_clipboard_sync_task_controller(ctrl_tx.clone());
        let video_ch_arc = Arc::clone(&self.video_channel);
        let last_video_arc = Arc::clone(&self.last_video_payload);
        let fps_atomic = Arc::clone(&self.fps_atomic);
        let res_w_atomic = Arc::clone(&self.res_w_atomic);
        let res_h_atomic = Arc::clone(&self.res_h_atomic);
        let sid_reader = pending.session_id.clone();
        let engine_reader = Arc::clone(self);
        let reader_peer_v2 = Arc::clone(&peer_v2);
        let reader_task = tokio::spawn(async move {
            let mut network = stream::Network::default();
            let mut frames_in_sec = 0u32;
            let mut sec_started = Instant::now();
            let mut last_cached_at: Option<Instant> = None;
            let mut last_snapshot_at: Option<Instant> = None;
            let mut last_emitted = (0u32, 0u32, 0u32, None::<u32>);
            let mut latest_rtt: Option<u32> = None;
            loop {
                match rx.recv_packet_timeout(Duration::from_secs(15)).await {
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(crate::clipboard::MAGIC) => {
                        if engine_reader.ctrl_input_enabled.load(Ordering::Acquire) {
                            engine_reader.handle_clipboard_frame(&frame);
                        }
                    }
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(audio::MAGIC) => {
                        engine_reader.audio_frame(&sid_reader, &frame);
                    }
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame))
                        if frame.starts_with(share::MAGIC) && !stream::is_video_packet(&frame) =>
                    {
                        engine_reader.receive_share(&sid_reader, &frame);
                    }
                    Ok(E2EPacket::Video(mut pkt)) => {
                        let received = stream::now();
                        if let Some(rtt) = network.observe(&pkt, received) {
                            latest_rtt = Some(rtt);
                            reader_peer_v2
                                .store(if network.peer_v2 { 2 } else { 1 }, Ordering::Relaxed);
                            tier.store(network.tier, Ordering::Relaxed);
                            if let Ok(mut guard) = engine_reader.inner.lock() {
                                guard.connection.rtt_ms = Some(rtt);
                            }
                            continue;
                        }
                        let (width, height, payload) =
                            if let Some((w, h)) = network.receive(&mut pkt, received) {
                                (w, h, pkt)
                            } else if let Ok(frame) = JpegVideoPacket::decode_header(&pkt) {
                                let mut payload = Vec::with_capacity(16 + frame.jpeg_data.len());
                                payload.extend_from_slice(&frame.src_width.to_le_bytes());
                                payload.extend_from_slice(&frame.src_height.to_le_bytes());
                                payload.extend_from_slice(&frame.pts_ms.to_le_bytes());
                                payload.extend_from_slice(frame.jpeg_data);
                                (frame.src_width, frame.src_height, payload)
                            } else {
                                continue;
                            };
                        res_w_atomic.store(width, Ordering::Relaxed);
                        res_h_atomic.store(height, Ordering::Relaxed);
                        let is_independent = is_independent_video_frame(&payload);
                        let mut pending_cache = Some(payload);
                        if let Ok(mut ch_guard) = video_ch_arc.lock() {
                            if let Some(ch) = ch_guard.as_ref() {
                                if let Some(frame) = pending_cache.take() {
                                    let cache_due = last_cached_at
                                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
                                    if is_independent && cache_due {
                                        if let Ok(mut last_guard) = last_video_arc.lock() {
                                            *last_guard = Some(frame.clone());
                                            last_cached_at = Some(Instant::now());
                                        }
                                    }
                                    if ch.send(InvokeResponseBody::Raw(frame)).is_err() {
                                        // Clear closed channel so future keyframes populate cache cleanly.
                                        *ch_guard = None;
                                    }
                                }
                            }
                        }
                        if let Some(frame) = pending_cache {
                            if is_independent {
                                if let Ok(mut last_guard) = last_video_arc.lock() {
                                    *last_guard = Some(frame);
                                    last_cached_at = Some(Instant::now());
                                }
                            }
                        }
                        frames_in_sec += 1;
                        if sec_started.elapsed() >= Duration::from_secs(1) {
                            fps_atomic.store(frames_in_sec, Ordering::Relaxed);
                            let cur = (frames_in_sec, width, height, latest_rtt);
                            frames_in_sec = 0;
                            sec_started = Instant::now();
                            let dims_changed = width != last_emitted.1 || height != last_emitted.2;
                            let rtt_changed = match (latest_rtt, last_emitted.3) {
                                (Some(a), Some(b)) => a.abs_diff(b) >= 4,
                                (a, b) => a != b,
                            };
                            let fps_changed = (cur.0 == 0) != (last_emitted.0 == 0)
                                || cur.0.abs_diff(last_emitted.0) >= 3;
                            if dims_changed
                                || ((rtt_changed || fps_changed)
                                    && last_snapshot_at
                                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(1800)))
                            {
                                last_emitted = cur;
                                last_snapshot_at = Some(Instant::now());
                                engine_reader.emit_snapshot();
                            }
                        }
                    }
                    Ok(E2EPacket::Control(ctrl)) => match ctrl {
                        ControlPacket::ScopeChanged { scope } => {
                            engine_reader
                                .ctrl_input_enabled
                                .store(scope == SessionScope::Control, Ordering::Release);
                            #[cfg(desktop)]
                            if scope != SessionScope::Control {
                                engine_reader.clear_share();
                            }
                            if let Ok(mut guard) = engine_reader.inner.lock() {
                                if let SessionState::Active {
                                    ref mut granted_scope,
                                    ref mut input_enabled,
                                    ..
                                } = guard.session
                                {
                                    *granted_scope = scope;
                                    *input_enabled = scope == SessionScope::Control;
                                }
                            }
                            engine_reader
                                .logs
                                .push(format!("Host changed permission -> {scope:?}"));
                            engine_reader.emit_snapshot();
                        }
                        ControlPacket::RevokeControl => {
                            engine_reader
                                .ctrl_input_enabled
                                .store(false, Ordering::Release);
                            #[cfg(desktop)]
                            engine_reader.clear_share();
                            if let Ok(mut guard) = engine_reader.inner.lock() {
                                if let SessionState::Active {
                                    ref mut granted_scope,
                                    ref mut input_enabled,
                                    ..
                                } = guard.session
                                {
                                    *granted_scope = SessionScope::ViewOnly;
                                    *input_enabled = false;
                                }
                            }
                            engine_reader
                                .logs
                                .push("Host revoked remote control".to_string());
                            engine_reader.emit_snapshot();
                        }
                        ControlPacket::DisplayTopology(topo) => {
                            let cur_display =
                                engine_reader.active_display_id.load(Ordering::Relaxed);
                            let selected = topo.monitor(cur_display).or_else(|| topo.primary());
                            if let Some(m) = selected {
                                res_w_atomic.store(m.width, Ordering::Relaxed);
                                res_h_atomic.store(m.height, Ordering::Relaxed);
                            }
                            let display_removed =
                                cur_display != 1 && topo.monitor(cur_display).is_none();
                            if display_removed {
                                engine_reader.active_display_id.store(1, Ordering::Relaxed);
                                engine_reader.request_keyframe();
                            }
                            if let Ok(mut guard) = engine_reader.inner.lock() {
                                if matches!(&guard.session, SessionState::Active{session_id,..} if session_id==&sid_reader)
                                {
                                    guard.displays = topo.monitors.into_iter().take(65).collect();
                                    if display_removed {
                                        guard.active_display_id = 1;
                                    }
                                }
                            }
                            engine_reader.emit_snapshot();
                        }
                    },
                    Ok(_) => {}
                    Err(err) => {
                        let reason = match err {
                            TransportError::Closed => EndReason::UserEnded,
                            _ => EndReason::Timeout,
                        };
                        engine_reader.notify_channel_ended(&sid_reader, reason, err.to_string());
                        break;
                    }
                }
            }
        });

        let mut tasks = vec![writer_task, reader_task];
        #[cfg(desktop)]
        tasks.push(ctrl_clip_task);

        Ok(ActiveSessionHandles {
            session_id: pending.session_id,
            ctrl_tx,
            tasks,
            host_ctrl: None,
        })
    }

    #[cfg(desktop)]
    fn handle_clipboard_frame(&self, frame: &[u8]) {
        if frame == crate::clipboard::ENABLE {
            self.clipboard_sync_enabled.store(true, Ordering::Release);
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

    #[cfg(desktop)]
    fn spawn_clipboard_sync_task(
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

    #[cfg(desktop)]
    fn spawn_clipboard_sync_task_controller(
        self: &Arc<Self>,
        tx: mpsc::UnboundedSender<OutgoingControl>,
    ) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(750));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if !engine.clipboard_sync_enabled.load(Ordering::Acquire)
                    || !engine.ctrl_input_enabled.load(Ordering::Acquire)
                {
                    continue;
                }
                let lock = Arc::clone(&engine.clipboard_io_lock);
                let hash_ref = Arc::clone(&engine.clipboard_last_hash);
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

    fn notify_channel_ended(&self, session_id: &str, reason: EndReason, detail: impl Into<String>) {
        let _ = self.send_actor_cmd(EngineCommand::ChannelEnded {
            session_id: session_id.to_string(),
            reason,
            detail: detail.into(),
        });
    }

    async fn teardown_active(&self, handles: ActiveSessionHandles) {
        self.ctrl_input_enabled.store(false, Ordering::Release);
        self.active_display_id.store(1, Ordering::Relaxed);
        self.keyframe_requested.store(false, Ordering::Relaxed);
        self.clipboard_sync_enabled.store(false, Ordering::Release);
        #[cfg(desktop)]
        {
            self.audio_pending_atomic.store(false, Ordering::Release);
            if let Ok(mut h) = self.clipboard_last_hash.lock() {
                *h = None;
            }
        }
        if let Ok(mut guard) = self.inner.lock() {
            guard.displays.clear();
            guard.active_display_id = 1;
            guard.controller_since = None;
            #[cfg(desktop)]
            {
                guard.audio = audio::Audio::default();
            }
        }
        #[cfg(desktop)]
        if let Ok(mut slot) = self.share.lock() {
            if let Some(link) = slot.take() {
                link.pause();
            }
        }
        if let Ok(mut guard) = self.active_ctrl_tx.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.active_input_tx.lock() {
            *guard = None;
        }
        let _ = handles.ctrl_tx.send(OutgoingControl::Close);
        // Allow writer task a brief window to emit the transport Close packet cleanly.
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Some(mut host_ctrl) = handles.host_ctrl {
            host_ctrl.input_enabled.store(false, Ordering::SeqCst);
            host_ctrl.capture_stop.stop();
            if let Ok(mut g) = host_ctrl.capture_wake.0.lock() {
                g.0 = g.0.wrapping_add(1);
                g.1 = true;
                host_ctrl.capture_wake.1.notify_all();
            }
            if let Ok(mut slot) = host_ctrl.latest_video_wake.0.lock() {
                *slot = None;
                host_ctrl.latest_video_wake.1.notify_all();
            }
            if let Some(join) = host_ctrl.capture_thread.take() {
                let _ = tokio::time::timeout(
                    Duration::from_millis(400),
                    tokio::task::spawn_blocking(move || {
                        let _ = join.join();
                    }),
                )
                .await;
            }
            let mut inj_opt = host_ctrl.injector.lock().await;
            let releases = host_ctrl.tracker.drain_releases();
            if let Some(mut inj) = inj_opt.take() {
                for ev in releases {
                    let _ = inj.inject_input(&ev).await;
                }
            }
        }
        for handle in handles.tasks {
            handle.abort();
        }
        if let Ok(mut guard) = self.last_video_payload.lock() {
            *guard = None;
        }
        self.res_w_atomic.store(0, Ordering::Relaxed);
        self.res_h_atomic.store(0, Ordering::Relaxed);
        self.fps_atomic.store(0, Ordering::Relaxed);
        #[cfg(desktop)]
        self.close_remote_window_if_desktop();
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn generate_session_id() -> String {
    let mut buf = [0u8; 6];
    OsRng.fill_bytes(&mut buf);
    format!("sess-{}", encode_hex(&buf))
}

fn encode_quality(q: VideoQuality) -> u8 {
    match q {
        VideoQuality::Smooth => 0,
        VideoQuality::Balanced => 1,
        VideoQuality::Sharp => 2,
        VideoQuality::LowLatency => 3,
    }
}

fn decode_quality(v: u8) -> VideoQuality {
    match v {
        0 => VideoQuality::Smooth,
        2 => VideoQuality::Sharp,
        3 => VideoQuality::LowLatency,
        _ => VideoQuality::Balanced,
    }
}

fn session_id_of(state: &SessionState) -> Option<String> {
    match state {
        SessionState::Idle => None,
        SessionState::Calling { session_id, .. }
        | SessionState::Incoming { session_id, .. }
        | SessionState::Active { session_id, .. }
        | SessionState::Ended { session_id, .. } => Some(session_id.clone()),
    }
}

fn peer_id_of(state: &SessionState) -> Option<DeviceId> {
    match state {
        SessionState::Idle => None,
        SessionState::Calling { peer_id, .. }
        | SessionState::Incoming { peer_id, .. }
        | SessionState::Active { peer_id, .. }
        | SessionState::Ended { peer_id, .. } => Some(peer_id.clone()),
    }
}

fn pb_end_reason_to_domain(r: i32) -> EndReason {
    match pb::EndReason::try_from(r) {
        Ok(pb::EndReason::UserEnded) => EndReason::UserEnded,
        Ok(pb::EndReason::Revoked) => EndReason::Revoked,
        Ok(pb::EndReason::Timeout) => EndReason::Timeout,
        Ok(pb::EndReason::PeerOffline) => EndReason::PeerOffline,
        _ => EndReason::ProtocolError,
    }
}

/// Normalizes user-entered signaling endpoints, allowing bare domains
/// (`desk.example.com`), `https://`/`http://`, IPv4, bracketed/raw IPv6, and full `ws://`/`wss://` URLs.
pub fn normalize_signal_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Signaling URL must not be empty".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Signaling URL must not contain whitespace".to_string());
    }

    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        ("wss", r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        ("ws", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("wss", r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("ws", r)
    } else if let Some((other, _)) = trimmed.split_once("://") {
        return Err(format!("Unsupported URL scheme: {other}"));
    } else {
        // Bare host/domain or IPv6 literal without scheme
        if trimmed.parse::<IpAddr>().is_ok() && trimmed.contains(':') {
            return Ok(format!("ws://[{trimmed}]:18081/ws/v1"));
        }
        let (auth, _) = match trimmed.find('/') {
            Some(idx) => (&trimmed[..idx], &trimmed[idx..]),
            None => (trimmed, ""),
        };
        let (host, port) =
            split_host_port(auth).ok_or_else(|| "Invalid signaling server address".to_string())?;
        let is_ip_or_local =
            host == "localhost" || host.starts_with('[') || host.parse::<IpAddr>().is_ok();
        let inferred_scheme = if is_ip_or_local || port == Some("18081") {
            "ws"
        } else {
            "wss"
        };
        let default_rest = if is_ip_or_local && port.is_none() {
            if trimmed.contains('/') {
                let (a, p) = trimmed.split_once('/').unwrap();
                return Ok(format!("{inferred_scheme}://{a}:18081/{p}"));
            }
            return Ok(format!("{inferred_scheme}://{trimmed}:18081/ws/v1"));
        } else {
            trimmed
        };
        (inferred_scheme, default_rest)
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let (host, _port) = split_host_port(authority)
        .ok_or_else(|| "Signaling server host must not be empty".to_string())?;
    if host.is_empty() {
        return Err("Signaling server host must not be empty".to_string());
    }
    let normalized_path = if path.is_empty() || path == "/" {
        "/ws/v1"
    } else {
        path
    };
    Ok(format!("{scheme}://{authority}{normalized_path}"))
}

/// Derives STUN server endpoints for NAT hole punching: prefers the NovaDesk Signal host's
/// built-in UDP STUN responder (`:3478`), plus public fallback STUN servers when non-loopback.
pub fn derive_stun_servers(signal_url: &str) -> Vec<String> {
    let Some(host) = extract_url_host(signal_url) else {
        return Vec::new();
    };
    let mut servers = vec![format!("{host}:3478")];
    if !is_loopback_host(&host) {
        servers.push("stun.cloudflare.com:3478".to_string());
        servers.push("stun.miwifi.com:3478".to_string());
    }
    servers
}

/// Rewrites `ws(s)://127.0.0.1:<port>/...` or `localhost` in `relay_url` to the host
/// used in `signal_url` when `signal_url` points to a non-loopback address (including domains & IPv6).
pub fn rewrite_relay_url_host_if_loopback(relay_url: &str, signal_url: &str) -> String {
    let Some((sig_auth, _)) = split_scheme_authority_path(signal_url) else {
        return relay_url.to_string();
    };
    let (sig_scheme, sig_authority) = sig_auth;
    let Some((sig_host, sig_port)) = split_host_port(sig_authority) else {
        return relay_url.to_string();
    };
    if is_loopback_host(sig_host) {
        return relay_url.to_string();
    }
    let Some((scheme_rest, path)) = split_scheme_authority_path(relay_url) else {
        return relay_url.to_string();
    };
    let (relay_scheme, authority) = scheme_rest;
    let Some((relay_host, relay_port)) = split_host_port(authority) else {
        return relay_url.to_string();
    };
    if !is_loopback_host(relay_host) {
        return relay_url.to_string();
    }
    let out_scheme = if sig_scheme.eq_ignore_ascii_case("wss") {
        "wss"
    } else {
        relay_scheme
    };
    // When Caddy/Nginx terminates wss:// on default port 443, relay runs behind the same domain /ws/relay/v1.
    if out_scheme == "wss" && sig_port.is_none() {
        return format!("wss://{sig_host}{path}");
    }
    match relay_port {
        Some(port) => format!("{out_scheme}://{sig_host}:{port}{path}"),
        None => format!("{out_scheme}://{sig_host}{path}"),
    }
}

fn extract_url_host(url: &str) -> Option<String> {
    let ((_, authority), _) = split_scheme_authority_path(url)?;
    let (host, _) = split_host_port(authority)?;
    Some(host.to_string())
}

fn split_scheme_authority_path(url: &str) -> Option<((&str, &str), &str)> {
    let (scheme, rest) = url.split_once("://")?;
    match rest.find('/') {
        Some(idx) => Some(((scheme, &rest[..idx]), &rest[idx..])),
        None => Some(((scheme, rest), "")),
    }
}

fn split_host_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &authority[..end + 2];
        let after = &rest[end + 1..];
        let port = after.strip_prefix(':');
        return Some((host, port));
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !p.is_empty() => Some((h, Some(p))),
        _ if !authority.is_empty() => Some((authority, None)),
        _ => None,
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host,
        "127.0.0.1" | "localhost" | "[::1]" | "::1" | "0.0.0.0"
    )
}

fn is_independent_video_frame(payload: &[u8]) -> bool {
    if payload.len() > 40 && payload.starts_with(b"NDS1") {
        matches!(payload[4], stream::CODEC_JPEG | stream::CODEC_H264_KEY)
    } else {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_domain_https_ipv4_and_ipv6_signal_urls() {
        assert_eq!(
            normalize_signal_url("desk.example.com").unwrap(),
            "wss://desk.example.com/ws/v1"
        );
        assert_eq!(
            normalize_signal_url("https://desk.example.com").unwrap(),
            "wss://desk.example.com/ws/v1"
        );
        assert_eq!(
            normalize_signal_url("http://192.168.1.50:18081").unwrap(),
            "ws://192.168.1.50:18081/ws/v1"
        );
        assert_eq!(
            normalize_signal_url("192.168.1.50").unwrap(),
            "ws://192.168.1.50:18081/ws/v1"
        );
        assert_eq!(
            normalize_signal_url("2001:db8::1").unwrap(),
            "ws://[2001:db8::1]:18081/ws/v1"
        );
        assert_eq!(
            normalize_signal_url("wss://desk.example.com:8443/custom/ws").unwrap(),
            "wss://desk.example.com:8443/custom/ws"
        );
        assert!(normalize_signal_url("   ").is_err());
        assert!(normalize_signal_url("wss://bad host/ws/v1").is_err());
    }

    #[test]
    fn rewrites_loopback_relay_host_to_remote_signal_host() {
        assert_eq!(
            rewrite_relay_url_host_if_loopback(
                "ws://127.0.0.1:18082/ws/relay/v1",
                "ws://192.168.1.50:18081/ws/v1"
            ),
            "ws://192.168.1.50:18082/ws/relay/v1"
        );
        assert_eq!(
            rewrite_relay_url_host_if_loopback(
                "ws://127.0.0.1:18082/ws/relay/v1",
                "wss://desk.example.com/ws/v1"
            ),
            "wss://desk.example.com/ws/relay/v1"
        );
        assert_eq!(
            rewrite_relay_url_host_if_loopback(
                "ws://127.0.0.1:18082/ws/relay/v1",
                "wss://desk.example.com:18081/ws/v1"
            ),
            "wss://desk.example.com:18082/ws/relay/v1"
        );
        assert_eq!(
            rewrite_relay_url_host_if_loopback(
                "ws://127.0.0.1:18082/ws/relay/v1",
                "ws://[2001:db8::1]:18081/ws/v1"
            ),
            "ws://[2001:db8::1]:18082/ws/relay/v1"
        );
        assert_eq!(
            rewrite_relay_url_host_if_loopback(
                "wss://relay.example.com/ws/relay/v1",
                "wss://signal.example.com/ws/v1"
            ),
            "wss://relay.example.com/ws/relay/v1"
        );
    }

    #[test]
    fn derives_stun_servers_from_signal_url() {
        assert_eq!(
            derive_stun_servers("ws://127.0.0.1:18081/ws/v1"),
            vec!["127.0.0.1:3478".to_string()]
        );
        let domain_stuns = derive_stun_servers("wss://desk.example.com/ws/v1");
        assert_eq!(domain_stuns[0], "desk.example.com:3478");
        assert!(domain_stuns.iter().any(|s| s == "stun.cloudflare.com:3478"));
        assert_eq!(
            derive_stun_servers("ws://[2001:db8::1]:18081/ws/v1")[0],
            "[2001:db8::1]:3478"
        );
    }

    #[test]
    fn last_video_payload_initializes_empty_and_updates() {
        let state = AppState::new();
        assert!(state.last_video_payload.lock().unwrap().is_none());
        *state.last_video_payload.lock().unwrap() = Some(vec![1, 2, 3, 4]);
        assert_eq!(
            state.last_video_payload.lock().unwrap().as_deref(),
            Some(&[1, 2, 3, 4][..])
        );
        *state.last_video_payload.lock().unwrap() = None;
        assert!(state.last_video_payload.lock().unwrap().is_none());

        // Only independent keyframes may populate last_video_payload for late-mounting viewers.
        let mut nds = vec![0u8; 48];
        nds[..4].copy_from_slice(b"NDS1");
        nds[4] = stream::CODEC_JPEG;
        assert!(is_independent_video_frame(&nds));
        nds[4] = stream::CODEC_H264_KEY;
        assert!(is_independent_video_frame(&nds));
        nds[4] = stream::CODEC_H264_DELTA;
        assert!(!is_independent_video_frame(&nds));
        nds[4] = stream::CODEC_JPEG_TILES;
        assert!(!is_independent_video_frame(&nds));
        assert!(is_independent_video_frame(&[0u8; 24]));

        // Verify share::MAGIC never collides with extended NDS1 video packets.
        #[cfg(desktop)]
        {
            let prof = stream::Profile::new_v2(VideoQuality::Balanced, true, true, true, 0, 1);
            let jpeg_pkt = stream::packet_ext(
                prof,
                stream::CODEC_JPEG,
                false,
                (1920, 1080),
                1000,
                100,
                200,
                &[0xFF, 0xD8, 0xFF, 0xD9],
            );
            assert!(stream::is_video_packet(&jpeg_pkt));
            assert!(!jpeg_pkt.starts_with(share::MAGIC));
            let h264_pkt = stream::packet_ext(
                prof,
                stream::CODEC_H264_KEY,
                false,
                (1920, 1080),
                1000,
                100,
                200,
                &[0, 0, 0, 1, 0x67, 0x42, 0x40, 0x2a],
            );
            assert!(stream::is_video_packet(&h264_pkt));
            assert!(!h264_pkt.starts_with(share::MAGIC));
            let tile_pkt = stream::packet_ext(
                prof,
                stream::CODEC_JPEG_TILES,
                false,
                (1920, 1080),
                1000,
                100,
                200,
                b"NDVT\x00\x05\xd0\x02\x01\x00",
            );
            assert!(stream::is_video_packet(&tile_pkt));
            assert!(!tile_pkt.starts_with(share::MAGIC));
        }
    }

    #[test]
    fn late_lock_notice_must_match_the_session() {
        let app = AppState::new();
        let mut state = app.inner.lock().unwrap();
        state.session = SessionState::Ended {
            peer_id: DeviceId::new("123456789").unwrap(),
            session_id: "current".into(),
            reason: EndReason::PeerOffline,
        };
        assert!(!state.note_remote_lock("stale"));
        assert!(state.last_reject_reason.is_none());
        assert!(state.note_remote_lock("current"));
        assert_eq!(
            state.last_reject_reason.as_deref(),
            Some("desktop_unavailable")
        );
    }

    #[test]
    fn locked_desktop_does_not_consume_otp_or_allow_trusted_peers() {
        let app = AppState::new();
        let mut state = app.inner.lock().unwrap();
        state.config.unattended.enabled = true;
        state.config.one_time_password_enabled = true;
        state.one_time_password = "ABCDEF".to_string();
        let mut req = pb::CallRequest {
            session_id: "lock-test".into(),
            caller_device_id: "123456789".into(),
            caller_public_key: vec![7; 32],
            access_password_proof: compute_session_password_proof(
                &derive_password_key("ABCDEF"),
                "lock-test",
                &state.config.device_id,
            )
            .to_vec(),
            ..Default::default()
        };
        let mut failures = Vec::new();
        assert_eq!(
            state.admit_on_desktop(
                Desktop::Unavailable,
                &req,
                SessionScope::Control,
                &mut failures
            ),
            Err("desktop_unavailable")
        );
        assert_eq!(state.one_time_password, "ABCDEF");
        req.access_password_proof.clear();
        let pin = encode_hex(&req.caller_public_key);
        state
            .config
            .pinned_peers
            .insert(req.caller_device_id.clone(), pin.clone());
        state
            .config
            .unattended
            .trusted
            .insert(req.caller_device_id.clone(), pin);
        assert_eq!(
            state.admit_on_desktop(
                Desktop::Unavailable,
                &req,
                SessionScope::Control,
                &mut failures
            ),
            Err("desktop_unavailable")
        );
        assert_eq!(
            state.admit_on_desktop(Desktop::Unknown, &req, SessionScope::Control, &mut failures),
            Ok(Admission::Prompt)
        );
        assert_eq!(
            state.admit_on_desktop(Desktop::Ready, &req, SessionScope::Control, &mut failures),
            Ok(Admission::Automatic(
                SessionScope::ViewOnly,
                "trusted device"
            ))
        );
        assert!(failures.is_empty());
    }

    #[test]
    fn valid_passwords_auto_accept_directly_while_trusted_peers_respect_unattended_policy() {
        use SessionScope::{Control, ViewOnly};
        let app = AppState::new();
        let mut state = app.inner.lock().unwrap();
        let mut failures = Vec::new();
        let mut req = pb::CallRequest {
            session_id: "test".into(),
            caller_device_id: "123456789".into(),
            caller_public_key: vec![7; 32],
            ..Default::default()
        };
        let key = derive_password_key("example-password");
        state.config.permanent_password_key_hex = Some(encode_hex(&key));
        state.config.require_password = true;
        state.config.one_time_password_enabled = false;
        req.access_password_proof =
            compute_session_password_proof(&key, "test", &state.config.device_id).to_vec();

        // Valid permanent password connects directly even with unattended disabled
        // and even when the OS session monitor reports Desktop::Unknown.
        assert_eq!(
            state.admit_on_desktop(Desktop::Unknown, &req, Control, &mut failures),
            Ok(Admission::Automatic(Control, "permanent password"))
        );
        assert_eq!(
            state.admit_on_desktop(Desktop::Ready, &req, ViewOnly, &mut failures),
            Ok(Admission::Automatic(ViewOnly, "permanent password"))
        );
        // Locked desktop still blocks password login cleanly.
        assert_eq!(
            state.admit_on_desktop(Desktop::Unavailable, &req, Control, &mut failures),
            Err("desktop_unavailable")
        );

        // Wrong password triggers rate-limiting after 5 failures.
        req.session_id = "different".into();
        for _ in 0..5 {
            assert_eq!(
                state.admit(&req, Control, &mut failures),
                Err("invalid_password")
            );
        }
        assert_eq!(
            state.admit(&req, Control, &mut failures),
            Err("too_many_password_attempts")
        );
        failures.clear();

        // Valid OTP auto-accepts directly without unattended enabled and rotates immediately.
        state.config.one_time_password_enabled = true;
        state.one_time_password = "ABCDEF".into();
        req.access_password_proof = compute_session_password_proof(
            &derive_password_key("ABCDEF"),
            "different",
            &state.config.device_id,
        )
        .to_vec();
        assert!(matches!(
            state.admit_on_desktop(Desktop::Unknown, &req, Control, &mut failures),
            Ok(Admission::Automatic(Control, _))
        ));
        assert_eq!(
            state.admit(&req, Control, &mut failures),
            Err("invalid_password")
        );

        // Passwordless trusted device still requires explicit unattended opt-in and respects allow_control.
        req.access_password_proof.clear();
        state.config.require_password = false;
        let pin = encode_hex(&req.caller_public_key);
        state
            .config
            .pinned_peers
            .insert(req.caller_device_id.clone(), pin.clone());
        state
            .config
            .unattended
            .trusted
            .insert(req.caller_device_id.clone(), pin);
        assert_eq!(
            state.admit_on_desktop(Desktop::Ready, &req, Control, &mut failures),
            Ok(Admission::Prompt)
        );
        state.config.unattended.enabled = true;
        assert_eq!(
            state.admit_on_desktop(Desktop::Ready, &req, Control, &mut failures),
            Ok(Admission::Automatic(ViewOnly, "trusted device"))
        );
        state.config.unattended.allow_control = true;
        assert_eq!(
            state.admit_on_desktop(Desktop::Ready, &req, Control, &mut failures),
            Ok(Admission::Automatic(Control, "trusted device"))
        );
    }

    #[test]
    fn trust_requires_existing_pin_and_can_be_revoked() {
        use SessionScope::ViewOnly;
        let dir = std::env::temp_dir().join(format!(
            "nova-trust-{}",
            crate::config::generate_numeric_device_id()
        ));
        let app = AppState::new_with_path(Some(dir.clone()));
        if !app.get_snapshot_sync().unwrap().capabilities.can_host {
            return;
        }
        let mut req = pb::CallRequest {
            caller_device_id: "123456789".into(),
            caller_public_key: vec![8; 32],
            ..Default::default()
        };
        let mut policy = Unattended {
            enabled: true,
            ..Default::default()
        };
        policy.trusted.insert(
            req.caller_device_id.clone(),
            encode_hex(&req.caller_public_key),
        );
        let save =
            || app.update_host_auth_config_sync(false, false, None, false, Some(policy.clone()));
        assert!(save().is_err());
        app.inner
            .lock()
            .unwrap()
            .config
            .pinned_peers
            .extend(policy.trusted.clone());
        save().unwrap();
        let restored = AppState::new_with_path(Some(dir.clone()));
        let mut state = restored.inner.lock().unwrap();
        let mut failures = Vec::new();
        assert_eq!(
            state.admit(&req, ViewOnly, &mut failures),
            Ok(Admission::Automatic(ViewOnly, "trusted device"))
        );
        req.access_password_proof = vec![1; 32];
        assert_eq!(
            state.admit(&req, ViewOnly, &mut failures),
            Err("invalid_password")
        );
        req.access_password_proof.clear();
        state.config.require_password = true;
        assert_eq!(
            state.admit(&req, ViewOnly, &mut failures),
            Err("password_required")
        );
        state.config.require_password = false;
        req.caller_public_key[0] = 0;
        assert_eq!(
            state.admit(&req, ViewOnly, &mut failures),
            Ok(Admission::Prompt)
        );
        req.caller_public_key[0] = 8;
        state.config.unattended.trusted.clear();
        assert_eq!(
            state.admit(&req, ViewOnly, &mut failures),
            Ok(Admission::Prompt)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn host_password_config_and_otp_refresh_work_on_desktop() {
        let dir = std::env::temp_dir().join(format!(
            "novadesk-eng-{}",
            crate::config::generate_numeric_device_id()
        ));
        let state = AppState::new_with_path(Some(dir.clone()));
        let initial = state.get_snapshot_sync().unwrap();
        if initial.capabilities.can_host {
            assert!(initial.host_auth.one_time_password_enabled);
            assert_eq!(initial.host_auth.one_time_password.len(), 6);
            assert!(!initial.host_auth.has_permanent_password);
            assert!(!initial.host_auth.require_password);

            let refreshed = state.refresh_one_time_password_sync().unwrap();
            assert_eq!(refreshed.host_auth.one_time_password.len(), 6);

            // Reject <6 char permanent password
            assert!(state
                .update_host_auth_config_sync(true, false, Some("12345"), false, None)
                .is_err());

            let updated = state
                .update_host_auth_config_sync(true, true, Some("AlphaDesk#99"), false, None)
                .unwrap();
            assert!(updated.host_auth.has_permanent_password);
            assert!(updated.host_auth.require_password);

            let cleared = state
                .update_host_auth_config_sync(false, false, None, true, None)
                .unwrap();
            assert!(!cleared.host_auth.one_time_password_enabled);
            assert!(cleared.host_auth.one_time_password.is_empty());
            assert!(!cleared.host_auth.has_permanent_password);
            assert!(!cleared.host_auth.require_password);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trust_peer_toggles_pinned_device_and_rejects_unknown_peer() {
        let app = AppState::new();
        assert!(app.trust_peer_sync("123456789", true).is_err());
        let key = encode_hex(&[0xab; 32]);
        {
            let mut guard = app.inner.lock().unwrap();
            guard
                .config
                .pinned_peers
                .insert("123456789".into(), key.clone());
        }
        let snap = app.trust_peer_sync("123456789", true).unwrap();
        assert_eq!(
            snap.host_auth.unattended.trusted.get("123456789"),
            Some(&key)
        );
        let snap = app.trust_peer_sync("123456789", false).unwrap();
        assert!(snap.host_auth.unattended.trusted.is_empty());
    }
}

#[cfg(test)]
#[path = "reconnect_test.rs"]
mod reconnect_test;
