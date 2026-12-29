use super::types::{
    Admission, ClientSnapshot, HostAuthState, LogSink, MobileControlState, SignalConnectionState,
    VideoStats,
};
use super::AppState;
use crate::config::{PersistedConfig, VideoQuality};
use crate::desktop::Desktop;
use novadesk_domain::{
    ConnectionStatus, DeviceCapabilities, DeviceId, EndReason, ScaleMode, SessionRole,
    SessionScope, SessionState,
};
use novadesk_platform_android::SoftKeyboardTranslator;
use novadesk_protocol::pb;
use novadesk_transport::{
    derive_password_key, generate_one_time_password, verify_session_password_proof,
};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub(super) struct MutableState {
    pub(super) auth_revision: u64,
    pub(super) config: PersistedConfig,
    pub(super) device_fingerprint: String,
    pub(super) config_path: Option<PathBuf>,
    pub(super) restore_store_path: Option<PathBuf>,
    pub(super) capabilities: DeviceCapabilities,
    pub(super) signal_state: SignalConnectionState,
    pub(super) scale_mode: ScaleMode,
    pub(super) video_stats: VideoStats,
    pub(super) displays: Vec<novadesk_domain::MonitorGeometry>,
    pub(super) active_display_id: u32,
    #[cfg(desktop)]
    pub(super) audio: super::audio::Audio,
    pub(super) controller_since: Option<Instant>,
    pub(super) connection: ConnectionStatus,
    pub(super) mobile: MobileControlState,
    pub(super) keyboard_translator: SoftKeyboardTranslator,
    pub(super) session: SessionState,
    pub(super) one_time_password: String,
    pub(super) last_reject_reason: Option<String>,
}

impl MutableState {
    pub(super) fn note_remote_lock(&mut self, sid: &str) -> bool {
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

    /// Transitions the session into `SessionState::Ended` and resets connection status,
    /// optionally recording `"device_offline"` for controller timeouts/disconnects.
    pub(super) fn end_session(
        &mut self,
        session_id: String,
        peer_override: Option<DeviceId>,
        reason: EndReason,
        offline_hint_for_controller: bool,
    ) {
        let peer_id = peer_override
            .or_else(|| peer_id_of(&self.session))
            .unwrap_or_else(|| DeviceId::new("unknown").unwrap());
        if offline_hint_for_controller {
            let was_controller = matches!(
                &self.session,
                SessionState::Calling { .. }
                    | SessionState::Active {
                        role: SessionRole::Controller,
                        ..
                    }
            );
            if was_controller && self.last_reject_reason.is_none() {
                self.last_reject_reason = Some("device_offline".into());
            }
        }
        self.session = SessionState::Ended {
            session_id,
            peer_id,
            reason,
        };
        self.connection = ConnectionStatus::disconnected();
    }

    pub(super) fn admit_on_desktop(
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

    pub(super) fn admit(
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

    pub(super) fn snapshot(&self, logs: &LogSink, clipboard_sync: bool) -> ClientSnapshot {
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

impl AppState {
    /// Refreshes live atomic video stats before building a `ClientSnapshot` so mutations
    /// never return stale width/height/fps values.
    pub(super) fn snapshot_from_guard(&self, guard: &mut MutableState) -> ClientSnapshot {
        guard.video_stats = VideoStats {
            width: self.res_w_atomic.load(Ordering::Relaxed),
            height: self.res_h_atomic.load(Ordering::Relaxed),
            fps: self.fps_atomic.load(Ordering::Relaxed),
        };
        guard.snapshot(
            &self.logs,
            self.clipboard_sync_enabled.load(Ordering::Relaxed),
        )
    }
}

pub(super) fn encode_quality(q: VideoQuality) -> u8 {
    match q {
        VideoQuality::Smooth => 0,
        VideoQuality::Balanced => 1,
        VideoQuality::Sharp => 2,
        VideoQuality::LowLatency => 3,
    }
}

pub(super) fn decode_quality(v: u8) -> VideoQuality {
    match v {
        0 => VideoQuality::Smooth,
        2 => VideoQuality::Sharp,
        3 => VideoQuality::LowLatency,
        _ => VideoQuality::Balanced,
    }
}

pub(super) fn session_id_of(state: &SessionState) -> Option<String> {
    match state {
        SessionState::Idle => None,
        SessionState::Calling { session_id, .. }
        | SessionState::Incoming { session_id, .. }
        | SessionState::Active { session_id, .. }
        | SessionState::Ended { session_id, .. } => Some(session_id.clone()),
    }
}

pub(super) fn peer_id_of(state: &SessionState) -> Option<DeviceId> {
    match state {
        SessionState::Idle => None,
        SessionState::Calling { peer_id, .. }
        | SessionState::Incoming { peer_id, .. }
        | SessionState::Active { peer_id, .. }
        | SessionState::Ended { peer_id, .. } => Some(peer_id.clone()),
    }
}

pub(super) fn pb_end_reason_to_domain(r: i32) -> EndReason {
    match pb::EndReason::try_from(r) {
        Ok(pb::EndReason::UserEnded) => EndReason::UserEnded,
        Ok(pb::EndReason::Revoked) => EndReason::Revoked,
        Ok(pb::EndReason::Timeout) => EndReason::Timeout,
        Ok(pb::EndReason::PeerOffline) => EndReason::PeerOffline,
        _ => EndReason::ProtocolError,
    }
}
