use crate::config::{SavedDevice, Unattended, VideoQuality};
use crate::desktop::Desktop;
use crate::host_runtime::{CaptureStopHandle, LiveHostInjector, LiveHostRuntime};
use novadesk_domain::{
    ConnectionStatus, DeviceCapabilities, DeviceId, EndReason, RemoteInputEvent, ScaleMode,
    SessionScope, SessionState,
};
#[cfg(not(target_os = "android"))]
use novadesk_host::PressedInputTracker;
use novadesk_platform_android::{AppLifecycleState, Orientation};
use novadesk_transport::E2EPacket;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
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
pub(super) enum Admission {
    Prompt,
    Automatic(SessionScope, &'static str),
}

pub(super) enum EngineCommand {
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
    HostRuntimeReady {
        session_id: String,
        result: Result<LiveHostRuntime, String>,
    },
    ChannelEnded {
        session_id: String,
        reason: EndReason,
        detail: String,
    },
}

pub(super) struct HostRuntimeControl {
    pub(super) injector: Arc<AsyncMutex<Option<LiveHostInjector>>>,
    pub(super) capture_stop: CaptureStopHandle,
    pub(super) capture_wake: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)>,
    pub(super) latest_video_wake: Arc<(
        Mutex<Option<crate::host_runtime::EncodedPacket>>,
        std::sync::Condvar,
        Notify,
    )>,
    pub(super) capture_thread: Option<std::thread::JoinHandle<()>>,
    pub(super) granted_scope: Arc<Mutex<SessionScope>>,
    pub(super) input_enabled: Arc<AtomicBool>,
    pub(super) last_input_seq: Arc<AtomicU64>,
    pub(super) tracker: TrackerHandle,
}

#[derive(Clone)]
pub(super) struct TrackerHandle {
    #[cfg(not(target_os = "android"))]
    inner: Arc<Mutex<PressedInputTracker>>,
}

impl TrackerHandle {
    pub(super) fn new() -> Self {
        Self {
            #[cfg(not(target_os = "android"))]
            inner: Arc::new(Mutex::new(PressedInputTracker::default())),
        }
    }

    pub(super) fn drain_releases(&self) -> Vec<RemoteInputEvent> {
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

    pub(super) fn record(&self, event: &RemoteInputEvent) {
        #[cfg(not(target_os = "android"))]
        if let Ok(mut t) = self.inner.lock() {
            t.record(event);
        }
        #[cfg(target_os = "android")]
        let _ = event;
    }
}

pub(super) enum OutgoingControl {
    Packet(E2EPacket),
    #[cfg(desktop)]
    FileChunk(E2EPacket, tokio::sync::OwnedSemaphorePermit),
    #[cfg(desktop)]
    Audio(super::audio::Block),
    Close,
}

pub(super) struct ActiveSessionHandles {
    pub(super) session_id: String,
    pub(super) ctrl_tx: mpsc::UnboundedSender<OutgoingControl>,
    pub(super) writer_done: Arc<Notify>,
    pub(super) tasks: Vec<JoinHandle<()>>,
    pub(super) host_ctrl: Option<HostRuntimeControl>,
}

pub(super) struct PendingIncoming {
    pub(super) session_id: String,
    pub(super) caller_id: DeviceId,
    pub(super) caller_pubkey: Vec<u8>,
    pub(super) requested_scope: SessionScope,
}

pub(super) struct PendingHostStart {
    pub(super) session_id: String,
    pub(super) peer_id: DeviceId,
    pub(super) peer_pubkey: Vec<u8>,
    pub(super) granted_scope: SessionScope,
    pub(super) desktop_at_start: Desktop,
    pub(super) auth_revision: Option<u64>,
    pub(super) response_reason: &'static str,
    pub(super) log_prefix: String,
    pub(super) reply: Option<oneshot::Sender<Result<ClientSnapshot, String>>>,
    pub(super) task: JoinHandle<()>,
}

pub(super) struct PendingHostGrant {
    pub(super) session_id: String,
    pub(super) peer_id: DeviceId,
    pub(super) peer_pubkey: Vec<u8>,
    pub(super) granted_scope: SessionScope,
    pub(super) runtime: LiveHostRuntime,
}

pub(super) struct PendingControllerGrant {
    pub(super) session_id: String,
    pub(super) peer_id: DeviceId,
    pub(super) requested_scope: SessionScope,
    pub(super) peer_pubkey: Option<Vec<u8>>,
    pub(super) granted_scope: Option<SessionScope>,
}
