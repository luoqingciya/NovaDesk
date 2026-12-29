use super::state::{decode_quality, pb_end_reason_to_domain, peer_id_of, session_id_of};
use super::types::{
    ActiveSessionHandles, Admission, ClientSnapshot, EngineCommand, OutgoingControl,
    PendingControllerGrant, PendingHostGrant, PendingHostStart, PendingIncoming,
    SignalConnectionState,
};
use super::url::rewrite_relay_url_host_if_loopback;
use super::AppState;
use crate::config::{encode_hex, normalize_device_id_input};
use crate::desktop::{checked_status, Desktop, PendingCheck};
use crate::host_runtime::LiveHostRuntime;
use novadesk_domain::{
    CallDecision, ConnectionStatus, DeviceId, EndReason, SessionRole, SessionScope, SessionState,
};
use novadesk_protocol::pb;
use novadesk_transport::{
    compute_session_password_proof, derive_password_key, ControlPacket, E2EPacket, SignalingClient,
};
use rand_core::{OsRng, RngCore};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch, Notify};
use tokio::task::JoinHandle;

struct DesktopWatcher {
    rx: watch::Receiver<Desktop>,
    active: Arc<AtomicBool>,
    wake: Arc<Notify>,
    task: JoinHandle<()>,
}

impl DesktopWatcher {
    fn spawn() -> Self {
        let (tx, rx) = watch::channel(Desktop::Unknown);
        let active = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(Notify::new());
        let active_bg = Arc::clone(&active);
        let wake_bg = Arc::clone(&wake);
        let task = tokio::spawn(async move {
            loop {
                if !active_bg.load(Ordering::Acquire) {
                    wake_bg.notified().await;
                    continue;
                }
                let next = Desktop::probe().await;
                if tx.send(next).is_err() {
                    break;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(750)) => {}
                    _ = wake_bg.notified() => {}
                }
            }
        });
        Self {
            rx,
            active,
            wake,
            task,
        }
    }

    fn set_active(&self, enabled: bool) {
        let prev = self.active.swap(enabled, Ordering::AcqRel);
        if enabled && !prev {
            self.wake.notify_one();
        }
    }

    fn latest(&self) -> Desktop {
        *self.rx.borrow()
    }
}

impl Drop for DesktopWatcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct ActorSessionCtx {
    pending_incoming: Option<PendingIncoming>,
    pending_start: Option<PendingHostStart>,
    pending_host: Option<PendingHostGrant>,
    pending_ctrl: Option<PendingControllerGrant>,
    active: Option<ActiveSessionHandles>,
    password_failures: HashMap<String, Vec<Instant>>,
    check: Option<PendingCheck>,
    previous_status: Option<(String, String)>,
    desktop: Desktop,
}

impl ActorSessionCtx {
    fn new() -> Self {
        Self {
            pending_incoming: None,
            pending_start: None,
            pending_host: None,
            pending_ctrl: None,
            active: None,
            password_failures: HashMap::new(),
            check: None,
            previous_status: None,
            desktop: Desktop::Unknown,
        }
    }

    fn needs_host_monitor(&self) -> bool {
        self.pending_incoming.is_some()
            || self.pending_start.is_some()
            || self.pending_host.is_some()
            || self.active.as_ref().is_some_and(|a| a.host_ctrl.is_some())
    }

    fn needs_monitor_tick(&self) -> bool {
        self.pending_incoming.is_some()
            || self.pending_start.is_some()
            || self.pending_host.is_some()
            || self.active.is_some()
    }

    fn cancel_pending_start(&mut self, err_msg: Option<&str>) -> Option<String> {
        let start = self.pending_start.take()?;
        start.task.abort();
        if let Some(reply) = start.reply {
            let msg = err_msg.unwrap_or("Session cancelled");
            let _ = reply.send(Err(msg.to_string()));
        }
        Some(start.session_id)
    }
}

impl AppState {
    pub(super) async fn run_actor(
        self: Arc<Self>,
        mut cmd_rx: mpsc::UnboundedReceiver<EngineCommand>,
    ) {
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
                    if let Ok(mut guard) = self.inner.lock() {
                        guard.signal_state = SignalConnectionState::Connected;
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
                            guard.end_session(sid, None, EndReason::PeerOffline, false);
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

            // Wait backoff (with +/-20% jitter) unless Reconnect requested or quitting.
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
                            Some(cmd) => self.fail_offline_command(cmd),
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
            EngineCommand::StartCall { reply, .. }
            | EngineCommand::AcceptCall { reply, .. }
            | EngineCommand::RejectCall { reply, .. } => {
                let _ = reply.send(Err("Not connected to signaling server".to_string()));
            }
            EngineCommand::RevokeControl { reply } => {
                let _ = reply.send(Err("No active session".to_string()));
            }
            EngineCommand::EndSession { reason: _, reply } => {
                let _ = reply.send(self.reset_session_sync());
            }
            EngineCommand::HostRuntimeReady { result, .. } => {
                if let Ok(mut rt) = result {
                    rt.stop();
                }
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
        hb_interval.tick().await;

        let mut ctx = ActorSessionCtx::new();
        let watcher = DesktopWatcher::spawn();
        let mut monitor = tokio::time::interval(Duration::from_millis(750));
        monitor.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            watcher.set_active(ctx.needs_host_monitor());
            let tick_enabled = ctx.needs_monitor_tick();

            tokio::select! {
                _ = monitor.tick(), if tick_enabled => {
                    self.on_monitor_tick(sig, &mut ctx, &watcher).await;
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
                        self.on_signal_payload(sig, signal_url, payload, &mut ctx).await;
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        if let Some(a) = ctx.active.take() {
                            self.teardown_active(a).await;
                        }
                        ctx.cancel_pending_start(Some("Engine shutting down"));
                        return;
                    };
                    if !self.on_command(sig, cmd, &mut ctx).await {
                        break;
                    }
                }
            }
        }
        // A lost signaling socket must not leave unmonitored capture/input tasks alive.
        ctx.cancel_pending_start(Some("Signaling disconnected"));
        if let Some(handles) = ctx.active {
            self.teardown_active(handles).await;
        }
        if let Some(mut host) = ctx.pending_host {
            host.runtime.stop();
        }
    }

    async fn on_monitor_tick(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        ctx: &mut ActorSessionCtx,
        watcher: &DesktopWatcher,
    ) {
        #[cfg(desktop)]
        if let Ok(mut slot) = self.share.lock() {
            if let Some(link) = slot.as_mut() {
                link.expire();
            }
        }
        if !ctx.needs_host_monitor() {
            return;
        }
        let next = watcher.latest();
        if ctx.desktop.can_continue(next) {
            ctx.desktop = next;
            return;
        }
        let (sid, incoming) = if let Some(call) = ctx.pending_incoming.take() {
            (call.session_id, true)
        } else if let Some(sid) = ctx.cancel_pending_start(Some("desktop_unavailable")) {
            (sid, true)
        } else if let Some(mut host) = ctx.pending_host.take() {
            host.runtime.stop();
            (host.session_id, false)
        } else if let Some(handles) = ctx.active.take() {
            let sid = handles.session_id.clone();
            #[cfg(desktop)]
            self.clear_share();
            self.teardown_active(handles).await;
            (sid, false)
        } else {
            return;
        };
        self.mark_desktop_unavailable(&sid);
        if incoming {
            let _ = sig
                .send_call_response(&sid, CallDecision::Reject, None, "desktop_unavailable")
                .await;
        } else {
            let _ = sig
                .send_session_end(&sid, EndReason::Revoked, "desktop_unavailable")
                .await;
        }
    }

    async fn on_signal_payload(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        signal_url: &str,
        payload: pb::envelope::Payload,
        ctx: &mut ActorSessionCtx,
    ) {
        match payload {
            pb::envelope::Payload::HeartbeatResponse(_) => {}
            pb::envelope::Payload::DesktopQuery(q) => self.answer_desktop_query(sig, q).await,
            pb::envelope::Payload::DesktopReply(msg) => {
                if !ctx
                    .check
                    .as_ref()
                    .is_some_and(|pending| pending.matches(&msg))
                {
                    return;
                }
                let Some(pending) = ctx.check.take() else {
                    return;
                };
                if pending.reply.is_closed() {
                    return;
                }
                let status = self
                    .inner
                    .lock()
                    .map(|g| checked_status(&g.config, &g.session, &msg))
                    .unwrap_or_else(|_| "expired".into());
                let entry = (msg.session_id, status.clone());
                if ctx.previous_status.as_ref() != Some(&entry) {
                    self.logs
                        .push(format!("Desktop wait {} -> {}", entry.0, status));
                    ctx.previous_status = Some(entry);
                    self.emit_snapshot();
                }
                let _ = pending.reply.send(Ok(status));
            }
            pb::envelope::Payload::CallRequest(req) => {
                self.on_call_request(sig, req, ctx).await;
            }
            pb::envelope::Payload::CallResponse(resp) => {
                self.on_call_response(sig, resp, ctx).await;
            }
            pb::envelope::Payload::RelayGrant(mut grant) => {
                grant.relay_url = rewrite_relay_url_host_if_loopback(&grant.relay_url, signal_url);
                self.on_relay_grant(sig, signal_url, &grant, ctx).await;
            }
            pb::envelope::Payload::SessionEnd(end) => {
                self.on_session_end(end, ctx).await;
            }
            pb::envelope::Payload::ErrorNotice(err) => {
                self.logs
                    .push(format!("Server notice ({}): {}", err.code, err.detail));
                if ctx
                    .pending_ctrl
                    .as_ref()
                    .is_some_and(|p| p.session_id == err.session_id)
                {
                    if let Some(p) = ctx.pending_ctrl.take() {
                        let reason = if err.code == "device_offline" {
                            EndReason::PeerOffline
                        } else {
                            EndReason::Timeout
                        };
                        if let Ok(mut guard) = self.inner.lock() {
                            if err.code == "device_offline" {
                                guard.last_reject_reason = Some(err.code);
                            }
                            guard.end_session(p.session_id, Some(p.peer_id), reason, false);
                        }
                        self.emit_snapshot();
                    }
                }
            }
            _ => {}
        }
    }

    async fn on_call_request(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        req: pb::CallRequest,
        ctx: &mut ActorSessionCtx,
    ) {
        let scope =
            novadesk_protocol::from_pb_scope(req.requested_scope).unwrap_or(SessionScope::ViewOnly);
        let Ok(caller_id) = DeviceId::new(&req.caller_device_id) else {
            return;
        };

        let available = ctx.pending_start.is_none()
            && self.inner.lock().is_ok_and(|guard| {
                guard.capabilities.can_host
                    && matches!(
                        guard.session,
                        SessionState::Idle | SessionState::Ended { .. }
                    )
            });
        if !available {
            let _ = sig
                .send_call_response(
                    &req.session_id,
                    CallDecision::Reject,
                    None,
                    "device_busy_or_controller_only",
                )
                .await;
            return;
        }
        ctx.desktop = Desktop::probe().await;
        let (admission, revision) = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            if ctx.password_failures.len() > 256 {
                ctx.password_failures.retain(|_, v| {
                    v.retain(|t| t.elapsed() < Duration::from_secs(60));
                    !v.is_empty()
                });
            }
            let entry = ctx
                .password_failures
                .entry(req.caller_device_id.clone())
                .or_default();
            let result = guard.admit_on_desktop(ctx.desktop, &req, scope, entry);
            (result, guard.auth_revision)
        };
        let admission = match admission {
            Ok(value) => value,
            Err(reason) => {
                let _ = sig
                    .send_call_response(&req.session_id, CallDecision::Reject, None, reason)
                    .await;
                let message = match reason {
                    "password_required" => "access password required",
                    "invalid_password" => "invalid access password",
                    "too_many_password_attempts" => "too many failed password attempts",
                    other => other,
                };
                self.logs
                    .push(format!("Rejected {}: {message}", req.caller_device_id));
                self.emit_snapshot();
                return;
            }
        };

        if let Admission::Automatic(granted_scope, kind_label) = admission {
            let response_reason = if req.access_password_proof.is_empty() {
                "trusted_device"
            } else {
                "password_authenticated"
            };
            let log_prefix = format!(
                "Auto-accepted {} via {kind_label} ({granted_scope:?})",
                req.caller_device_id
            );
            self.begin_host_start(
                ctx,
                req.session_id,
                caller_id,
                req.caller_public_key,
                granted_scope,
                Some(revision),
                response_reason,
                log_prefix,
                None,
            );
            return;
        }

        ctx.pending_incoming = Some(PendingIncoming {
            session_id: req.session_id.clone(),
            caller_id: caller_id.clone(),
            caller_pubkey: req.caller_public_key,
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
        self.logs
            .push(format!("Incoming call from {}", req.caller_device_id));
        #[cfg(desktop)]
        self.reveal_main_window();
        self.emit_snapshot();
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_host_start(
        self: &Arc<Self>,
        ctx: &mut ActorSessionCtx,
        session_id: String,
        peer_id: DeviceId,
        peer_pubkey: Vec<u8>,
        granted_scope: SessionScope,
        auth_revision: Option<u64>,
        response_reason: &'static str,
        log_prefix: String,
        reply: Option<oneshot::Sender<Result<ClientSnapshot, String>>>,
    ) {
        let (max_w, jpeg_q, _) =
            decode_quality(self.quality_atomic.load(Ordering::Relaxed)).params();
        let restore_path = self
            .inner
            .lock()
            .ok()
            .and_then(|g| g.restore_store_path.clone());
        let engine = Arc::clone(self);
        let sid_bg = session_id.clone();
        // Run capture startup (including interactive Wayland portal dialogs) off the actor
        // loop so signaling heartbeats and SessionEnd cancellation remain live.
        let task = tokio::spawn(async move {
            let result = LiveHostRuntime::start(granted_scope, max_w, jpeg_q, restore_path).await;
            if engine
                .send_actor_cmd(EngineCommand::HostRuntimeReady {
                    session_id: sid_bg,
                    result,
                })
                .is_err()
            {
                // Engine stopped; drop cleans up.
            }
        });
        ctx.pending_start = Some(PendingHostStart {
            session_id,
            peer_id,
            peer_pubkey,
            granted_scope,
            desktop_at_start: ctx.desktop,
            auth_revision,
            response_reason,
            log_prefix,
            reply,
            task,
        });
    }

    async fn on_host_runtime_ready(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        session_id: String,
        result: Result<LiveHostRuntime, String>,
        ctx: &mut ActorSessionCtx,
    ) {
        let matches = ctx
            .pending_start
            .as_ref()
            .is_some_and(|p| p.session_id == session_id);
        if !matches {
            if let Ok(mut rt) = result {
                rt.stop();
            }
            return;
        }
        let start = ctx.pending_start.take().unwrap();
        let runtime = match result {
            Ok(rt) => rt,
            Err(err) => {
                let _ = sig
                    .send_call_response(&start.session_id, CallDecision::Reject, None, &err)
                    .await;
                if let Ok(mut guard) = self.inner.lock() {
                    guard.end_session(
                        start.session_id,
                        Some(start.peer_id),
                        EndReason::Revoked,
                        false,
                    );
                }
                self.logs
                    .push(format!("Host capture failed to start: {err}"));
                self.emit_snapshot();
                if let Some(reply) = start.reply {
                    let _ = reply.send(Err(err));
                }
                return;
            }
        };

        if !start.desktop_at_start.can_continue(Desktop::probe().await) {
            let mut runtime = runtime;
            runtime.stop();
            if start.reply.is_some() {
                self.mark_desktop_unavailable(&start.session_id);
            }
            let _ = sig
                .send_call_response(
                    &start.session_id,
                    CallDecision::Reject,
                    None,
                    "desktop_unavailable",
                )
                .await;
            if let Some(reply) = start.reply {
                let _ = reply.send(self.get_snapshot_sync());
            }
            return;
        }

        // The system capture picker may have been open during a policy change.
        if let Some(expected_rev) = start.auth_revision {
            if !self
                .inner
                .lock()
                .is_ok_and(|g| g.auth_revision == expected_rev)
            {
                let mut runtime = runtime;
                runtime.stop();
                let _ = sig
                    .send_call_response(
                        &start.session_id,
                        CallDecision::Reject,
                        None,
                        "policy_changed",
                    )
                    .await;
                return;
            }
        }

        let decision = match start.granted_scope {
            SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
            SessionScope::Control => CallDecision::AcceptControl,
        };
        if let Err(err) = sig
            .send_call_response(
                &start.session_id,
                decision,
                Some(start.granted_scope),
                start.response_reason,
            )
            .await
        {
            let mut rt = runtime;
            rt.stop();
            if start.reply.is_some() {
                if let Ok(mut guard) = self.inner.lock() {
                    guard.end_session(
                        start.session_id,
                        Some(start.peer_id),
                        EndReason::Timeout,
                        false,
                    );
                }
                self.emit_snapshot();
            }
            if let Some(reply) = start.reply {
                let _ = reply.send(Err(err.to_string()));
            }
            return;
        }

        ctx.pending_host = Some(PendingHostGrant {
            session_id: start.session_id.clone(),
            peer_id: start.peer_id.clone(),
            peer_pubkey: start.peer_pubkey,
            granted_scope: start.granted_scope,
            runtime,
        });

        let snap = {
            if let Ok(mut guard) = self.inner.lock() {
                guard.session = SessionState::Active {
                    session_id: start.session_id,
                    role: SessionRole::Host,
                    peer_id: start.peer_id,
                    granted_scope: start.granted_scope,
                    input_enabled: start.granted_scope == SessionScope::Control,
                };
                guard.connection = ConnectionStatus::negotiating_direct();
                guard.last_reject_reason = None;
                Ok(self.snapshot_from_guard(&mut guard))
            } else {
                Err("state lock poisoned".to_string())
            }
        };
        self.logs.push(start.log_prefix);
        self.emit_snapshot();
        if let Some(reply) = start.reply {
            let _ = reply.send(snap);
        }
    }

    async fn on_call_response(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        resp: pb::CallResponse,
        ctx: &mut ActorSessionCtx,
    ) {
        let Some(pending) = ctx.pending_ctrl.as_mut() else {
            return;
        };
        if pending.session_id != resp.session_id {
            return;
        }
        let decision = pb::CallDecision::try_from(resp.decision).unwrap_or_default();
        if decision == pb::CallDecision::Reject {
            let pending = ctx.pending_ctrl.take().unwrap();
            let reject_reason = resp.reason.trim().to_string();
            if let Ok(mut guard) = self.inner.lock() {
                guard.end_session(
                    pending.session_id,
                    Some(pending.peer_id),
                    EndReason::Revoked,
                    false,
                );
                guard.last_reject_reason = if reject_reason.is_empty() {
                    None
                } else {
                    Some(reject_reason.clone())
                };
            }
            if reject_reason.is_empty() {
                self.logs.push("Peer rejected remote session".to_string());
            } else {
                self.logs
                    .push(format!("Peer rejected remote session ({reject_reason})"));
            }
            self.emit_snapshot();
            return;
        }

        let granted = match novadesk_protocol::from_pb_scope(resp.granted_scope) {
            Ok(s) => s,
            Err(_) => {
                let pending = ctx.pending_ctrl.take().unwrap();
                let _ = sig
                    .send_session_end(
                        &pending.session_id,
                        EndReason::ProtocolError,
                        "invalid_granted_scope",
                    )
                    .await;
                if let Ok(mut guard) = self.inner.lock() {
                    guard.end_session(
                        pending.session_id,
                        Some(pending.peer_id),
                        EndReason::ProtocolError,
                        false,
                    );
                }
                self.emit_snapshot();
                return;
            }
        };
        if pending.requested_scope == SessionScope::ViewOnly && granted == SessionScope::Control {
            let pending = ctx.pending_ctrl.take().unwrap();
            self.logs
                .push("Rejected unexpected scope escalation from peer".to_string());
            let _ = sig
                .send_session_end(
                    &pending.session_id,
                    EndReason::ProtocolError,
                    "scope_escalation",
                )
                .await;
            if let Ok(mut guard) = self.inner.lock() {
                guard.end_session(
                    pending.session_id,
                    Some(pending.peer_id),
                    EndReason::ProtocolError,
                    false,
                );
            }
            self.emit_snapshot();
            return;
        }
        if resp.callee_public_key.len() != 32 {
            let pending = ctx.pending_ctrl.take().unwrap();
            self.logs
                .push("CallResponse missing callee public key".to_string());
            let _ = sig
                .send_session_end(
                    &pending.session_id,
                    EndReason::ProtocolError,
                    "missing_callee_public_key",
                )
                .await;
            if let Ok(mut guard) = self.inner.lock() {
                guard.end_session(
                    pending.session_id,
                    Some(pending.peer_id),
                    EndReason::ProtocolError,
                    false,
                );
            }
            self.emit_snapshot();
            return;
        }

        pending.peer_pubkey = Some(resp.callee_public_key);
        pending.granted_scope = Some(granted);
        if let Ok(mut guard) = self.inner.lock() {
            guard.connection = ConnectionStatus::negotiating_direct();
            guard.last_reject_reason = None;
        }
        self.logs.push(format!(
            "Peer accepted ({granted:?}); negotiating E2E transport..."
        ));
        self.emit_snapshot();
    }

    async fn on_relay_grant(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        signal_url: &str,
        grant: &pb::RelayGrant,
        ctx: &mut ActorSessionCtx,
    ) {
        if let Some(host_p) = ctx.pending_host.take() {
            if host_p.session_id == grant.session_id {
                let peer_id = host_p.peer_id.clone();
                match self
                    .establish_host_data_plane(sig, signal_url, grant, host_p, ctx.desktop)
                    .await
                {
                    Ok(handles) => ctx.active = Some(handles),
                    Err(err) => {
                        if err == "desktop_unavailable" {
                            self.mark_desktop_unavailable(&grant.session_id);
                            return;
                        }
                        self.logs
                            .push(format!("Host transport setup failed: {err}"));
                        if let Ok(mut guard) = self.inner.lock() {
                            guard.end_session(
                                grant.session_id.clone(),
                                Some(peer_id),
                                EndReason::Timeout,
                                false,
                            );
                        }
                        self.emit_snapshot();
                    }
                }
                return;
            }
            ctx.pending_host = Some(host_p);
        }

        if let Some(ctrl_p) = ctx.pending_ctrl.take() {
            if ctrl_p.session_id == grant.session_id {
                let peer_id = ctrl_p.peer_id.clone();
                match self
                    .establish_controller_data_plane(sig, signal_url, grant, ctrl_p)
                    .await
                {
                    Ok(handles) => ctx.active = Some(handles),
                    Err(err) => {
                        self.logs
                            .push(format!("Controller transport setup failed: {err}"));
                        if let Ok(mut guard) = self.inner.lock() {
                            guard.end_session(
                                grant.session_id.clone(),
                                Some(peer_id),
                                EndReason::Timeout,
                                false,
                            );
                        }
                        self.emit_snapshot();
                    }
                }
                return;
            }
            ctx.pending_ctrl = Some(ctrl_p);
        }
    }

    async fn on_session_end(self: &Arc<Self>, end: pb::SessionEnd, ctx: &mut ActorSessionCtx) {
        let matches_pending_in = ctx
            .pending_incoming
            .as_ref()
            .is_some_and(|p| p.session_id == end.session_id);
        let matches_pending_start = ctx
            .pending_start
            .as_ref()
            .is_some_and(|p| p.session_id == end.session_id);
        let matches_pending_h = ctx
            .pending_host
            .as_ref()
            .is_some_and(|p| p.session_id == end.session_id);
        let matches_pending_c = ctx
            .pending_ctrl
            .as_ref()
            .is_some_and(|p| p.session_id == end.session_id);
        let matches_active = ctx
            .active
            .as_ref()
            .is_some_and(|a| a.session_id == end.session_id);

        // A data-channel close may arrive ahead of the signaling reason.
        if end.detail == "desktop_unavailable" {
            let updated = self
                .inner
                .lock()
                .is_ok_and(|mut state| state.note_remote_lock(&end.session_id));
            if updated && !matches_active && !matches_pending_c {
                self.emit_snapshot();
            }
        }
        if matches_pending_in {
            ctx.pending_incoming = None;
        }
        if matches_pending_start {
            ctx.cancel_pending_start(Some("Session ended by peer"));
        }
        if matches_pending_h {
            if let Some(mut p) = ctx.pending_host.take() {
                p.runtime.stop();
            }
        }
        if matches_pending_c {
            ctx.pending_ctrl = None;
        }
        if matches_active {
            if let Some(a) = ctx.active.take() {
                #[cfg(desktop)]
                if matches!(end.detail.as_str(), "user_ended" | "desktop_unavailable") {
                    self.clear_share();
                }
                self.teardown_active(a).await;
            }
        }
        if matches_pending_in
            || matches_pending_start
            || matches_pending_h
            || matches_pending_c
            || matches_active
        {
            let reason = pb_end_reason_to_domain(end.reason);
            if let Ok(mut guard) = self.inner.lock() {
                guard.end_session(
                    end.session_id,
                    None,
                    reason,
                    reason == EndReason::PeerOffline,
                );
            }
            self.logs
                .push(format!("Session ended by peer ({reason:?})"));
            self.emit_snapshot();
        }
    }

    /// Returns `false` when the connected loop should break (e.g. `Reconnect`).
    async fn on_command(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        cmd: EngineCommand,
        ctx: &mut ActorSessionCtx,
    ) -> bool {
        match cmd {
            EngineCommand::Reconnect => {
                if let Some(a) = ctx.active.take() {
                    let sid = a.session_id.clone();
                    #[cfg(desktop)]
                    self.clear_share();
                    self.teardown_active(a).await;
                    let _ = sig
                        .send_session_end(&sid, EndReason::UserEnded, "reconnect")
                        .await;
                }
                ctx.cancel_pending_start(Some("Reconnecting"));
                if let Some(mut p) = ctx.pending_host.take() {
                    p.runtime.stop();
                }
                return false;
            }
            EngineCommand::CheckDesktop { session_id, reply } => {
                if reply.is_closed() {
                    return true;
                }
                if !self.inner.lock().is_ok_and(|g| {
                    matches!(&g.session, SessionState::Ended { session_id: id, .. } if id == &session_id)
                }) {
                    let _ = reply.send(Ok("expired".into()));
                    return true;
                }
                if ctx.check.as_ref().is_some_and(|p| !p.reply.is_closed()) {
                    let _ = reply.send(Err("probe_pending".into()));
                    return true;
                }
                let probe_id = generate_session_id();
                let env =
                    sig.build_envelope(pb::envelope::Payload::DesktopQuery(pb::DesktopQuery {
                        session_id: session_id.clone(),
                        probe_id: probe_id.clone(),
                        ..Default::default()
                    }));
                if sig.send_raw_envelope(&env).await.is_err() {
                    let _ = reply.send(Err("disconnected".into()));
                } else {
                    ctx.check = Some(PendingCheck {
                        session_id,
                        probe_id,
                        reply,
                    });
                }
            }
            EngineCommand::StartCall {
                peer_id,
                scope,
                access_password,
                reply,
            } => {
                let res = self
                    .handle_start_call(
                        sig,
                        &peer_id,
                        scope,
                        access_password.as_deref(),
                        &mut ctx.pending_ctrl,
                    )
                    .await;
                let _ = reply.send(res);
            }
            EngineCommand::AcceptCall {
                session_id,
                granted_scope,
                reply,
            } => {
                let Some(inc) = ctx.pending_incoming.take() else {
                    let _ = reply.send(Err("No incoming call waiting for authorization".into()));
                    return true;
                };
                if inc.session_id != session_id {
                    ctx.pending_incoming = Some(inc);
                    let _ = reply.send(Err("Session ID does not match incoming call".into()));
                    return true;
                }
                if inc.requested_scope == SessionScope::ViewOnly
                    && granted_scope == SessionScope::Control
                {
                    ctx.pending_incoming = Some(inc);
                    let _ = reply.send(Err(
                        "Cannot escalate granted scope beyond requested scope".into()
                    ));
                    return true;
                }
                let log_prefix = format!(
                    "Accepted {} ({granted_scope:?}); negotiating transport...",
                    inc.caller_id
                );
                self.begin_host_start(
                    ctx,
                    inc.session_id,
                    inc.caller_id,
                    inc.caller_pubkey,
                    granted_scope,
                    None,
                    "accepted",
                    log_prefix,
                    Some(reply),
                );
            }
            EngineCommand::HostRuntimeReady { session_id, result } => {
                self.on_host_runtime_ready(sig, session_id, result, ctx)
                    .await;
            }
            EngineCommand::RejectCall { session_id, reply } => {
                let res = self
                    .handle_reject_call(sig, &session_id, &mut ctx.pending_incoming)
                    .await;
                let _ = reply.send(res);
            }
            EngineCommand::RevokeControl { reply } => {
                let res = self.handle_revoke_control(ctx.active.as_ref()).await;
                let _ = reply.send(res);
            }
            EngineCommand::EndSession { reason, reply } => {
                let sid = if let Some(a) = ctx.active.take() {
                    let s = a.session_id.clone();
                    #[cfg(desktop)]
                    self.clear_share();
                    self.teardown_active(a).await;
                    Some(s)
                } else if let Some(s) = ctx.cancel_pending_start(Some("Session ended by user")) {
                    Some(s)
                } else if let Some(mut h) = ctx.pending_host.take() {
                    h.runtime.stop();
                    Some(h.session_id)
                } else if let Some(c) = ctx.pending_ctrl.take() {
                    Some(c.session_id)
                } else {
                    ctx.pending_incoming.take().map(|i| i.session_id)
                };
                if let Some(session_id) = sid {
                    let _ = sig
                        .send_session_end(&session_id, reason, "user_ended")
                        .await;
                    if let Ok(mut guard) = self.inner.lock() {
                        guard.end_session(session_id, None, reason, reason == EndReason::Timeout);
                    }
                    self.logs.push(format!("Session ended ({reason:?})"));
                    self.emit_snapshot();
                    let _ = reply.send(self.get_snapshot_sync());
                } else {
                    let _ = reply.send(Err("No active or pending session".to_string()));
                }
            }
            EngineCommand::ChannelEnded {
                session_id,
                reason,
                detail,
            } => {
                if ctx
                    .active
                    .as_ref()
                    .is_some_and(|a| a.session_id == session_id)
                {
                    if let Some(a) = ctx.active.take() {
                        self.teardown_active(a).await;
                    }
                    let _ = sig.send_session_end(&session_id, reason, &detail).await;
                    if let Ok(mut guard) = self.inner.lock() {
                        guard.end_session(session_id, None, reason, reason == EndReason::Timeout);
                    }
                    self.logs.push(format!("Session disconnected: {detail}"));
                    self.emit_snapshot();
                }
            }
        }
        true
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

    fn mark_desktop_unavailable(&self, sid: &str) {
        if let Ok(mut g) = self.inner.lock() {
            if let Some(peer_id) = peer_id_of(&g.session) {
                g.end_session(sid.to_string(), Some(peer_id), EndReason::Revoked, false);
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
            self.snapshot_from_guard(&mut guard)
        };
        self.logs
            .push(format!("Calling {} ({scope:?})", peer.as_str()));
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
            guard.end_session(
                inc.session_id,
                Some(inc.caller_id),
                EndReason::Revoked,
                false,
            );
            self.snapshot_from_guard(&mut guard)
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
            let _ = tokio::time::timeout(Duration::from_millis(300), async {
                let mut inj_guard = host_ctrl.injector.lock().await;
                let releases = host_ctrl.tracker.drain_releases();
                if let Some(inj) = inj_guard.as_mut() {
                    for ev in releases {
                        let _ = inj.inject_input(&ev).await;
                    }
                }
            })
            .await;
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
            self.snapshot_from_guard(&mut guard)
        };
        self.logs
            .push("Control revoked -> downgraded to view_only, inputs released".to_string());
        self.emit_snapshot();
        Ok(snap)
    }

    pub(super) fn notify_channel_ended(
        &self,
        session_id: &str,
        reason: EndReason,
        detail: impl Into<String>,
    ) {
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
            self.clear_audio_fast_path();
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
                guard.audio = super::audio::Audio::default();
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

        // Signal writer to flush transport Close cleanly, waiting only until writer_done fires (capped at 25ms).
        let writer_notified = handles.writer_done.notified();
        tokio::pin!(writer_notified);
        writer_notified.as_mut().enable();
        let _ = handles.ctrl_tx.send(OutgoingControl::Close);
        let _ = tokio::time::timeout(Duration::from_millis(25), writer_notified).await;

        // Abort async session tasks (including input_worker_task) BEFORE acquiring
        // host_ctrl.injector.lock() so a hung compositor D-Bus call cannot deadlock teardown.
        for handle in handles.tasks {
            handle.abort();
        }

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
            let _ = tokio::time::timeout(Duration::from_millis(300), async {
                let mut inj_opt = host_ctrl.injector.lock().await;
                let releases = host_ctrl.tracker.drain_releases();
                if let Some(mut inj) = inj_opt.take() {
                    for ev in releases {
                        let _ = inj.inject_input(&ev).await;
                    }
                }
            })
            .await;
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

fn generate_session_id() -> String {
    let mut buf = [0u8; 6];
    OsRng.fill_bytes(&mut buf);
    format!("sess-{}", encode_hex(&buf))
}
