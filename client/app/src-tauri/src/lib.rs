use novadesk_application::{
    ClientService, HostMediaPort, InputCommand, SessionEventSink, SignalingPort,
};
use novadesk_domain::{
    CallDecision, ConnectionPath, ConnectionStatus, DeviceCapabilities, DeviceId, EndReason,
    ScaleMode, SessionScope, SessionState,
};
use novadesk_platform_android::{AppLifecycleState, Orientation, SoftKeyboardTranslator};
use novadesk_transport::DeviceKeypair;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(desktop)]
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
#[cfg(desktop)]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
#[cfg(desktop)]
use tauri::Manager;
use tauri::{AppHandle, Emitter, State};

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
pub struct ClientSnapshot {
    pub local_device_id: String,
    pub device_fingerprint: String,
    pub online: bool,
    pub scale_mode: ScaleMode,
    pub connection: ConnectionStatus,
    pub mobile: MobileControlState,
    pub capabilities: DeviceCapabilities,
    pub session: SessionState,
    pub activity_log: Vec<String>,
    pub close_to_tray: bool,
    pub locale: String,
}

#[derive(Default)]
struct MockSignalingAdapter {
    sent_log: Vec<String>,
}

impl SignalingPort for MockSignalingAdapter {
    fn send_call_request(
        &mut self,
        session_id: &str,
        callee: &DeviceId,
        scope: SessionScope,
    ) -> Result<(), String> {
        self.sent_log
            .push(format!("call:{session_id}:{callee}:{scope:?}"));
        Ok(())
    }

    fn send_call_response(
        &mut self,
        session_id: &str,
        decision: CallDecision,
        granted_scope: Option<SessionScope>,
    ) -> Result<(), String> {
        self.sent_log
            .push(format!("resp:{session_id}:{decision:?}:{granted_scope:?}"));
        Ok(())
    }

    fn send_session_end(&mut self, session_id: &str, reason: EndReason) -> Result<(), String> {
        self.sent_log.push(format!("end:{session_id}:{reason:?}"));
        Ok(())
    }
}

#[derive(Default)]
struct MockHostMediaAdapter {
    active_capture: Option<String>,
    released_count: usize,
}

impl HostMediaPort for MockHostMediaAdapter {
    fn start_capture(&mut self, session_id: &str, _scope: SessionScope) -> Result<(), String> {
        #[cfg(target_os = "android")]
        {
            let _ = session_id;
            return Err("android cannot host capture".to_string());
        }
        #[cfg(not(target_os = "android"))]
        {
            self.active_capture = Some(session_id.to_string());
            Ok(())
        }
    }

    fn stop_capture(&mut self, _session_id: &str) {
        self.active_capture = None;
    }

    fn apply_input(&mut self, _cmd: InputCommand) -> Result<(), String> {
        #[cfg(target_os = "android")]
        {
            return Err("android cannot accept remote input".to_string());
        }
        #[cfg(not(target_os = "android"))]
        {
            Ok(())
        }
    }

    fn release_all_inputs(&mut self) {
        self.released_count += 1;
    }
}

#[derive(Clone, Default)]
struct LogSink {
    entries: Arc<Mutex<VecDeque<String>>>,
}

impl LogSink {
    fn push(&self, message: impl Into<String>) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.push_front(message.into());
            guard.truncate(12);
        }
    }

    fn list(&self) -> Vec<String> {
        self.entries
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }
}

impl SessionEventSink for LogSink {
    fn on_state_changed(&mut self, state: &SessionState) {
        self.push(format!("State -> {state:?}"));
    }
}

type AppClientService = ClientService<MockSignalingAdapter, MockHostMediaAdapter, LogSink>;

pub struct AppState {
    service: Mutex<AppClientService>,
    scale_mode: Mutex<ScaleMode>,
    connection: Mutex<ConnectionStatus>,
    mobile: Mutex<MobileControlState>,
    keyboard_translator: Mutex<SoftKeyboardTranslator>,
    device_fingerprint: String,
    logs: LogSink,
    close_to_tray: Mutex<bool>,
    locale: Mutex<String>,
    quitting: AtomicBool,
}

impl AppState {
    pub fn new() -> Self {
        let caps = DeviceCapabilities::for_current_target();
        let default_id = match caps.platform {
            novadesk_domain::PlatformKind::Android => "android-ctrl-01",
            novadesk_domain::PlatformKind::Windows => "win-desk-01",
            novadesk_domain::PlatformKind::Linux => "linux-desk-01",
        };
        let keypair = DeviceKeypair::generate();
        let device_fingerprint = keypair.fingerprint();
        let logs = LogSink::default();
        logs.push(format!("Device identity ready ({device_fingerprint})"));
        let service = ClientService::new(
            DeviceId::new(default_id).expect("valid default device id"),
            caps,
            MockSignalingAdapter::default(),
            MockHostMediaAdapter::default(),
            logs.clone(),
        );
        Self {
            service: Mutex::new(service),
            scale_mode: Mutex::new(ScaleMode::Fit),
            connection: Mutex::new(ConnectionStatus::disconnected()),
            mobile: Mutex::new(MobileControlState::default()),
            keyboard_translator: Mutex::new(SoftKeyboardTranslator::default()),
            device_fingerprint,
            logs,
            close_to_tray: Mutex::new(cfg!(not(target_os = "android"))),
            locale: Mutex::new("zh-CN".to_string()),
            quitting: AtomicBool::new(false),
        }
    }

    fn snapshot_from(&self, svc: &AppClientService) -> ClientSnapshot {
        let scale_mode = self.scale_mode.lock().map(|g| *g).unwrap_or(ScaleMode::Fit);
        let connection = self
            .connection
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| ConnectionStatus::disconnected());
        let mobile = self.mobile.lock().map(|g| g.clone()).unwrap_or_default();
        let close_to_tray = self
            .close_to_tray
            .lock()
            .map(|g| *g)
            .unwrap_or(cfg!(not(target_os = "android")));
        let locale = self
            .locale
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "zh-CN".to_string());
        ClientSnapshot {
            local_device_id: svc.local_id().to_string(),
            device_fingerprint: self.device_fingerprint.clone(),
            online: true,
            scale_mode,
            connection,
            mobile,
            capabilities: svc.capabilities().clone(),
            session: svc.state().clone(),
            activity_log: self.logs.list(),
            close_to_tray,
            locale,
        }
    }

    #[cfg_attr(not(any(desktop, test)), allow(dead_code))]
    pub fn close_to_tray_enabled(&self) -> bool {
        self.close_to_tray.lock().map(|g| *g).unwrap_or(false)
    }

    pub fn mark_quitting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    #[cfg_attr(not(any(desktop, test)), allow(dead_code))]
    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    pub fn set_close_to_tray_sync(&self, enabled: bool) -> Result<ClientSnapshot, String> {
        let effective = if cfg!(target_os = "android") {
            false
        } else {
            enabled
        };
        {
            let mut guard = self
                .close_to_tray
                .lock()
                .map_err(|_| "close_to_tray lock poisoned".to_string())?;
            *guard = effective;
        }
        self.logs.push(format!("Close to tray -> {effective}"));
        self.get_snapshot_sync()
    }

    pub fn set_locale_sync(&self, locale: &str) -> Result<ClientSnapshot, String> {
        let normalized = match locale.trim() {
            "zh-CN" | "zh" => "zh-CN",
            "en-US" | "en" => "en-US",
            other => return Err(format!("unsupported locale: {other}")),
        };
        {
            let mut guard = self
                .locale
                .lock()
                .map_err(|_| "locale lock poisoned".to_string())?;
            *guard = normalized.to_string();
        }
        self.logs.push(format!("Locale -> {normalized}"));
        self.get_snapshot_sync()
    }

    fn set_connection(&self, status: ConnectionStatus) -> Result<(), String> {
        let mut guard = self
            .connection
            .lock()
            .map_err(|_| "connection lock poisoned".to_string())?;
        *guard = status;
        Ok(())
    }

    pub fn set_scale_mode_sync(&self, mode: ScaleMode) -> Result<ClientSnapshot, String> {
        {
            let mut guard = self.scale_mode.lock().map_err(|_| "scale lock poisoned")?;
            *guard = mode;
        }
        self.logs.push(format!("Scale mode -> {mode:?}"));
        self.get_snapshot_sync()
    }

    pub fn send_mock_input_sync(&self, x: i32, y: i32) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.handle_remote_input(InputCommand::PointerMove { x, y })
            .map_err(|e| e.to_string())?;
        self.logs.push(format!("Injected pointer move ({x}, {y})"));
        Ok(self.snapshot_from(&svc))
    }

    pub fn get_snapshot_sync(&self) -> Result<ClientSnapshot, String> {
        let svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn start_call_sync(
        &self,
        peer_id: &str,
        scope: SessionScope,
    ) -> Result<ClientSnapshot, String> {
        let peer = DeviceId::new(peer_id.trim()).map_err(|e| e.to_string())?;
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.start_call(peer, scope).map_err(|e| e.to_string())?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn simulate_incoming_call_sync(
        &self,
        caller_id: &str,
        scope: SessionScope,
    ) -> Result<ClientSnapshot, String> {
        #[cfg(target_os = "android")]
        {
            let _ = (caller_id, scope);
            return Err("android cannot act as host".to_string());
        }
        #[cfg(not(target_os = "android"))]
        {
            let caller = DeviceId::new(caller_id.trim()).map_err(|e| e.to_string())?;
            let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
            let sid = format!("in-{}", self.logs.list().len() + 1);
            svc.receive_incoming_call(sid, caller, scope)
                .map_err(|e| e.to_string())?;
            Ok(self.snapshot_from(&svc))
        }
    }

    pub fn accept_call_sync(
        &self,
        session_id: &str,
        granted_scope: SessionScope,
    ) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.accept_call(session_id, granted_scope)
            .map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::direct(
            "192.168.1.42:45123".to_string(),
            Some(4),
            Some("A1B2-C3D4".to_string()),
        ))?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn reject_call_sync(&self, session_id: &str) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.reject_call(session_id).map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::disconnected())?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn revoke_control_sync(&self) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.revoke_control().map_err(|e| e.to_string())?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn end_session_sync(&self, reason: EndReason) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.end_session(reason).map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::disconnected())?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn reset_session_sync(&self) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.reset_to_idle().map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::disconnected())?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn simulate_remote_accept_sync(
        &self,
        granted_scope: SessionScope,
    ) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        let sid = match svc.state() {
            SessionState::Calling { session_id, .. } => session_id.clone(),
            _ => return Err("no outgoing call in progress".to_string()),
        };
        let decision = match granted_scope {
            SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
            SessionScope::Control => CallDecision::AcceptControl,
        };
        svc.receive_call_response(&sid, decision, Some(granted_scope))
            .map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::direct(
            "192.168.1.42:45123".to_string(),
            Some(4),
            Some("A1B2-C3D4".to_string()),
        ))?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn simulate_remote_reject_sync(&self) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        let sid = match svc.state() {
            SessionState::Calling { session_id, .. } => session_id.clone(),
            _ => return Err("no outgoing call in progress".to_string()),
        };
        svc.receive_call_response(&sid, CallDecision::Reject, None)
            .map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::disconnected())?;
        Ok(self.snapshot_from(&svc))
    }

    pub fn switch_connection_path_sync(
        &self,
        path: ConnectionPath,
        fallback_reason: Option<String>,
    ) -> Result<ClientSnapshot, String> {
        let svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        if !matches!(svc.state(), SessionState::Active { .. }) {
            return Err("connection path switch requires an active session".to_string());
        }
        let next = match path {
            ConnectionPath::Direct => ConnectionStatus::direct(
                "192.168.1.42:45123".to_string(),
                Some(4),
                Some("A1B2-C3D4".to_string()),
            ),
            ConnectionPath::Relay => ConnectionStatus::relay(
                "ws://127.0.0.1:18082/ws/relay/v1".to_string(),
                Some(fallback_reason.unwrap_or_else(|| "direct_timeout".to_string())),
                Some(28),
                Some("A1B2-C3D4".to_string()),
            ),
            ConnectionPath::NegotiatingDirect => ConnectionStatus::negotiating_direct(),
            ConnectionPath::FallbackToRelay => ConnectionStatus::fallback_to_relay(
                fallback_reason.unwrap_or_else(|| "direct_timeout".to_string()),
            ),
            ConnectionPath::Disconnected => {
                return Err("use end_session or simulate_transport_failure to disconnect".into())
            }
        };
        self.set_connection(next)?;
        self.logs.push(format!("Connection path -> {path:?}"));
        Ok(self.snapshot_from(&svc))
    }

    pub fn simulate_transport_failure_sync(
        &self,
        reason: Option<String>,
    ) -> Result<ClientSnapshot, String> {
        let mut svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        svc.end_session(EndReason::Timeout)
            .map_err(|e| e.to_string())?;
        self.set_connection(ConnectionStatus::disconnected())?;
        let detail = reason.unwrap_or_else(|| "direct_and_relay_failed".to_string());
        self.logs.push(format!(
            "Transport failure ({detail}) -> session cleaned up"
        ));
        Ok(self.snapshot_from(&svc))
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
        {
            let mut mobile = self
                .mobile
                .lock()
                .map_err(|_| "mobile lock poisoned".to_string())?;
            mobile.orientation = orientation;
            mobile.zoom = clamped_zoom;
        }
        self.logs.push(format!(
            "Viewport transform -> {orientation:?}, {clamped_zoom:.1}x"
        ));
        self.get_snapshot_sync()
    }

    pub fn send_soft_keyboard_text_sync(&self, text: &str) -> Result<ClientSnapshot, String> {
        let svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        if !matches!(
            svc.state(),
            SessionState::Active {
                input_enabled: true,
                ..
            }
        ) {
            return Err("remote input blocked in read-only or inactive session".to_string());
        }
        let event_count = {
            let mut translator = self
                .keyboard_translator
                .lock()
                .map_err(|_| "keyboard lock poisoned".to_string())?;
            translator.translate_text(text).len()
        };
        {
            let mut mobile = self
                .mobile
                .lock()
                .map_err(|_| "mobile lock poisoned".to_string())?;
            mobile.sticky_ctrl = false;
            mobile.sticky_alt = false;
        }
        self.logs.push(format!(
            "Sent soft keyboard batch ({event_count} key events)"
        ));
        Ok(self.snapshot_from(&svc))
    }

    pub fn trigger_app_background_sync(&self) -> Result<ClientSnapshot, String> {
        let svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        if let Ok(mut translator) = self.keyboard_translator.lock() {
            let _ = translator.release_all_modifiers();
        }
        {
            let mut mobile = self
                .mobile
                .lock()
                .map_err(|_| "mobile lock poisoned".to_string())?;
            mobile.lifecycle = AppLifecycleState::Background;
            mobile.sticky_ctrl = false;
            mobile.sticky_alt = false;
        }
        self.logs
            .push("App backgrounded -> released all held inputs".to_string());
        Ok(self.snapshot_from(&svc))
    }

    pub fn trigger_app_resume_sync(&self) -> Result<ClientSnapshot, String> {
        let svc = self.service.lock().map_err(|_| "state lock poisoned")?;
        {
            let mut mobile = self
                .mobile
                .lock()
                .map_err(|_| "mobile lock poisoned".to_string())?;
            mobile.lifecycle = AppLifecycleState::Foreground;
        }
        self.logs
            .push("App foregrounded -> resumed session viewport".to_string());
        Ok(self.snapshot_from(&svc))
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn emit_snapshot(app: &AppHandle, snapshot: &ClientSnapshot) {
    let _ = app.emit("session-state-changed", snapshot);
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<ClientSnapshot, String> {
    state.get_snapshot_sync()
}

#[tauri::command]
fn start_call(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
    scope: SessionScope,
) -> Result<ClientSnapshot, String> {
    let snap = state.start_call_sync(&peer_id, scope)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn simulate_incoming_call(
    app: AppHandle,
    state: State<'_, AppState>,
    caller_id: String,
    scope: SessionScope,
) -> Result<ClientSnapshot, String> {
    let snap = state.simulate_incoming_call_sync(&caller_id, scope)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn accept_call(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    granted_scope: SessionScope,
) -> Result<ClientSnapshot, String> {
    let snap = state.accept_call_sync(&session_id, granted_scope)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn reject_call(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<ClientSnapshot, String> {
    let snap = state.reject_call_sync(&session_id)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn revoke_control(app: AppHandle, state: State<'_, AppState>) -> Result<ClientSnapshot, String> {
    let snap = state.revoke_control_sync()?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn end_session(
    app: AppHandle,
    state: State<'_, AppState>,
    reason: Option<EndReason>,
) -> Result<ClientSnapshot, String> {
    let snap = state.end_session_sync(reason.unwrap_or(EndReason::UserEnded))?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn reset_session(app: AppHandle, state: State<'_, AppState>) -> Result<ClientSnapshot, String> {
    let snap = state.reset_session_sync()?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn simulate_remote_accept(
    app: AppHandle,
    state: State<'_, AppState>,
    granted_scope: SessionScope,
) -> Result<ClientSnapshot, String> {
    let snap = state.simulate_remote_accept_sync(granted_scope)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn simulate_remote_reject(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ClientSnapshot, String> {
    let snap = state.simulate_remote_reject_sync()?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn set_scale_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: ScaleMode,
) -> Result<ClientSnapshot, String> {
    let snap = state.set_scale_mode_sync(mode)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn send_mock_input(
    app: AppHandle,
    state: State<'_, AppState>,
    x: i32,
    y: i32,
) -> Result<ClientSnapshot, String> {
    let snap = state.send_mock_input_sync(x, y)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn switch_connection_path(
    app: AppHandle,
    state: State<'_, AppState>,
    path: ConnectionPath,
    fallback_reason: Option<String>,
) -> Result<ClientSnapshot, String> {
    let snap = state.switch_connection_path_sync(path, fallback_reason)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn simulate_transport_failure(
    app: AppHandle,
    state: State<'_, AppState>,
    reason: Option<String>,
) -> Result<ClientSnapshot, String> {
    let snap = state.simulate_transport_failure_sync(reason)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn set_viewport_transform(
    app: AppHandle,
    state: State<'_, AppState>,
    orientation: Orientation,
    zoom: f64,
) -> Result<ClientSnapshot, String> {
    let snap = state.set_viewport_transform_sync(orientation, zoom)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn send_soft_keyboard_text(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> Result<ClientSnapshot, String> {
    let snap = state.send_soft_keyboard_text_sync(&text)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn trigger_app_background(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ClientSnapshot, String> {
    let snap = state.trigger_app_background_sync()?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn trigger_app_resume(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ClientSnapshot, String> {
    let snap = state.trigger_app_resume_sync()?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn set_close_to_tray(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<ClientSnapshot, String> {
    let snap = state.set_close_to_tray_sync(enabled)?;
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn set_locale(
    app: AppHandle,
    state: State<'_, AppState>,
    locale: String,
) -> Result<ClientSnapshot, String> {
    let snap = state.set_locale_sync(&locale)?;
    #[cfg(desktop)]
    refresh_tray_menu(&app, &snap.locale);
    emit_snapshot(&app, &snap);
    Ok(snap)
}

#[tauri::command]
fn hide_to_tray(app: AppHandle) -> Result<(), String> {
    #[cfg(desktop)]
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|e| e.to_string())?;
    }
    #[cfg(not(desktop))]
    let _ = app;
    Ok(())
}

#[tauri::command]
fn quit_app(app: AppHandle, state: State<'_, AppState>) {
    state.mark_quitting();
    app.exit(0);
}

#[cfg(desktop)]
fn tray_labels(locale: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    if locale.starts_with("en") {
        (
            "NovaDesk · Running",
            "Show NovaDesk",
            "Hide to Tray",
            "Quit NovaDesk",
        )
    } else {
        (
            "NovaDesk · 运行中",
            "显示主窗口",
            "隐藏到托盘",
            "退出 NovaDesk",
        )
    }
}

#[cfg(desktop)]
fn build_tray_menu(app: &AppHandle, locale: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let (status_lbl, show_lbl, hide_lbl, quit_lbl) = tray_labels(locale);
    let status_item = MenuItem::with_id(app, "tray-status", status_lbl, false, None::<&str>)?;
    let show_item = MenuItem::with_id(app, "tray-show", show_lbl, true, None::<&str>)?;
    let hide_item = MenuItem::with_id(app, "tray-hide", hide_lbl, true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", quit_lbl, true, None::<&str>)?;
    Menu::with_items(
        app,
        &[&status_item, &show_item, &hide_item, &separator, &quit_item],
    )
}

#[cfg(desktop)]
fn refresh_tray_menu(app: &AppHandle, locale: &str) {
    if let Some(tray) = app.tray_by_id("novadesk-tray") {
        if let Ok(menu) = build_tray_menu(app, locale) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

#[cfg(desktop)]
fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[cfg(desktop)]
fn setup_system_tray(app: &tauri::App) -> tauri::Result<()> {
    let initial_locale = app
        .try_state::<AppState>()
        .and_then(|st| st.locale.lock().map(|g| g.clone()).ok())
        .unwrap_or_else(|| "zh-CN".to_string());
    let menu = build_tray_menu(app.handle(), &initial_locale)?;

    let mut builder = TrayIconBuilder::with_id("novadesk-tray")
        .menu(&menu)
        .tooltip("NovaDesk")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => restore_main_window(app),
            "tray-hide" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            "tray-quit" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.mark_quitting();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    if window.is_visible().unwrap_or(false) {
                        let _ = window.hide();
                    } else {
                        restore_main_window(app);
                    }
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _ = builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .setup(|app| {
            #[cfg(desktop)]
            setup_system_tray(app)?;
            #[cfg(not(desktop))]
            let _ = app;
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.app_handle().state::<AppState>();
                if !state.is_quitting() && state.close_to_tray_enabled() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            #[cfg(not(desktop))]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            start_call,
            simulate_incoming_call,
            accept_call,
            reject_call,
            revoke_control,
            end_session,
            reset_session,
            simulate_remote_accept,
            simulate_remote_reject,
            set_scale_mode,
            send_mock_input,
            switch_connection_path,
            simulate_transport_failure,
            set_viewport_transform,
            send_soft_keyboard_text,
            trigger_app_background,
            trigger_app_resume,
            set_close_to_tray,
            set_locale,
            hide_to_tray,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("error while running NovaDesk Tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_state_round_trip() {
        let state = AppState::new();
        let snap = state
            .start_call_sync("win-host-01", SessionScope::Control)
            .unwrap();
        assert!(matches!(snap.session, SessionState::Calling { .. }));

        let snap = state
            .simulate_remote_accept_sync(SessionScope::ViewOnly)
            .unwrap();
        assert!(matches!(
            snap.session,
            SessionState::Active {
                granted_scope: SessionScope::ViewOnly,
                input_enabled: false,
                ..
            }
        ));

        let snap = state.end_session_sync(EndReason::UserEnded).unwrap();
        assert!(matches!(snap.session, SessionState::Ended { .. }));

        let snap = state.reset_session_sync().unwrap();
        assert!(matches!(snap.session, SessionState::Idle));
    }

    #[test]
    fn incoming_accept_revoke_and_reject_flow() {
        let state = AppState::new();
        let snap = state
            .simulate_incoming_call_sync("android-ctrl-02", SessionScope::Control)
            .unwrap();
        let sid = match snap.session {
            SessionState::Incoming { session_id, .. } => session_id,
            other => panic!("unexpected state: {other:?}"),
        };
        let snap = state.accept_call_sync(&sid, SessionScope::Control).unwrap();
        assert!(matches!(
            snap.session,
            SessionState::Active {
                input_enabled: true,
                ..
            }
        ));
        let snap = state.revoke_control_sync().unwrap();
        assert!(matches!(
            snap.session,
            SessionState::Active {
                granted_scope: SessionScope::ViewOnly,
                input_enabled: false,
                ..
            }
        ));
        state.end_session_sync(EndReason::Revoked).unwrap();
        state.reset_session_sync().unwrap();

        let snap = state
            .simulate_incoming_call_sync("android-ctrl-02", SessionScope::ViewOnly)
            .unwrap();
        let sid2 = match snap.session {
            SessionState::Incoming { session_id, .. } => session_id,
            other => panic!("unexpected state: {other:?}"),
        };
        let snap = state.reject_call_sync(&sid2).unwrap();
        assert!(matches!(
            snap.session,
            SessionState::Ended {
                reason: EndReason::Revoked,
                ..
            }
        ));
    }

    #[test]
    fn scale_mode_and_read_only_input_guard() {
        let state = AppState::new();
        let snap = state.set_scale_mode_sync(ScaleMode::Actual).unwrap();
        assert_eq!(snap.scale_mode, ScaleMode::Actual);

        let snap = state
            .simulate_incoming_call_sync("android-ctrl-02", SessionScope::Control)
            .unwrap();
        let sid = match snap.session {
            SessionState::Incoming { session_id, .. } => session_id,
            other => panic!("unexpected state: {other:?}"),
        };
        state.accept_call_sync(&sid, SessionScope::Control).unwrap();
        state.send_mock_input_sync(120, 240).unwrap();

        state.revoke_control_sync().unwrap();
        assert!(state.send_mock_input_sync(120, 240).is_err());
    }

    #[test]
    fn connection_path_switch_preserves_scope_and_failure_cleans_session() {
        let state = AppState::new();
        assert_eq!(
            state.get_snapshot_sync().unwrap().connection.path,
            ConnectionPath::Disconnected
        );
        assert!(state
            .switch_connection_path_sync(ConnectionPath::Relay, None)
            .is_err());

        let snap = state
            .simulate_incoming_call_sync("android-ctrl-02", SessionScope::Control)
            .unwrap();
        let sid = match snap.session {
            SessionState::Incoming { session_id, .. } => session_id,
            other => panic!("unexpected state: {other:?}"),
        };
        let snap = state.accept_call_sync(&sid, SessionScope::Control).unwrap();
        assert_eq!(snap.connection.path, ConnectionPath::Direct);

        let snap = state
            .switch_connection_path_sync(ConnectionPath::Relay, Some("direct_timeout".into()))
            .unwrap();
        assert_eq!(snap.connection.path, ConnectionPath::Relay);
        assert_eq!(
            snap.connection.fallback_reason.as_deref(),
            Some("direct_timeout")
        );
        assert!(matches!(
            snap.session,
            SessionState::Active {
                granted_scope: SessionScope::Control,
                input_enabled: true,
                ..
            }
        ));

        let snap = state
            .simulate_transport_failure_sync(Some("direct_and_relay_failed".into()))
            .unwrap();
        assert_eq!(snap.connection.path, ConnectionPath::Disconnected);
        assert!(matches!(
            snap.session,
            SessionState::Ended {
                reason: EndReason::Timeout,
                ..
            }
        ));
    }

    #[test]
    fn mobile_controls_respect_readonly_and_release_on_background() {
        let state = AppState::new();
        assert!(state.send_soft_keyboard_text_sync("abc").is_err());

        state
            .start_call_sync("win-host-01", SessionScope::Control)
            .unwrap();
        state
            .simulate_remote_accept_sync(SessionScope::Control)
            .unwrap();

        let snap = state
            .set_viewport_transform_sync(Orientation::Landscape, 9.0)
            .unwrap();
        assert_eq!(snap.mobile.orientation, Orientation::Landscape);
        assert_eq!(snap.mobile.zoom, 5.0);

        let snap = state.send_soft_keyboard_text_sync("SecretKey123").unwrap();
        assert!(snap
            .activity_log
            .iter()
            .all(|entry| !entry.contains("SecretKey123")));

        let snap = state.trigger_app_background_sync().unwrap();
        assert_eq!(snap.mobile.lifecycle, AppLifecycleState::Background);
        let snap = state.trigger_app_resume_sync().unwrap();
        assert_eq!(snap.mobile.lifecycle, AppLifecycleState::Foreground);

        state.revoke_control_sync().unwrap();
        assert!(state.send_soft_keyboard_text_sync("abc").is_err());
    }

    #[test]
    fn tray_and_locale_state_round_trip() {
        let state = AppState::new();
        let snap = state.get_snapshot_sync().unwrap();
        assert_eq!(snap.locale, "zh-CN");
        assert_eq!(snap.close_to_tray, cfg!(not(target_os = "android")));

        let snap = state.set_locale_sync("en-US").unwrap();
        assert_eq!(snap.locale, "en-US");
        assert!(state.set_locale_sync("fr-FR").is_err());

        let snap = state.set_close_to_tray_sync(false).unwrap();
        assert!(!snap.close_to_tray);
        assert!(!state.close_to_tray_enabled());

        assert!(!state.is_quitting());
        state.mark_quitting();
        assert!(state.is_quitting());
    }
}
