use super::state::encode_quality;
use super::types::{ClientSnapshot, EngineCommand, OutgoingControl, WaylandPortalStatus};
use super::url::normalize_signal_url;
use super::AppState;
use crate::config::{encode_hex, normalize_device_id_input, Unattended, VideoQuality};
use novadesk_domain::{
    ConnectionStatus, DeviceId, EndReason, RemoteInputEvent, ScaleMode, SessionRole, SessionScope,
    SessionState,
};
use novadesk_platform_android::{AppLifecycleState, Orientation};
#[cfg(desktop)]
use novadesk_transport::E2EPacket;
use novadesk_transport::{derive_password_key, generate_one_time_password, InputPacket};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::Emitter;
use tokio::sync::oneshot;

impl AppState {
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

    pub(super) fn emit_snapshot_async(self: &Arc<Self>) {
        let engine = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            engine.emit_snapshot();
        });
    }

    #[cfg(desktop)]
    pub(super) fn reveal_main_window(&self) {
        let app = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = app {
            crate::restore_main_window(&app);
        }
    }

    #[cfg(desktop)]
    pub(super) fn open_remote_window_if_desktop(&self, peer_id: &str) {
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
    pub(super) fn close_remote_window_if_desktop(&self) {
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
        Ok(self.snapshot_from_guard(&mut guard))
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
                self.seed_clipboard_hash_async();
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
        let ch_for_send = {
            let mut guard = self
                .video_channel
                .lock()
                .map_err(|_| "video channel lock poisoned")?;
            let clone = channel.clone();
            *guard = Some(channel);
            clone
        };
        if let Some(payload) = cached_frame {
            let _ = ch_for_send.send(InvokeResponseBody::Raw(payload));
        }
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

    /// Mutates a cloned `PersistedConfig`, flushes it to disk **outside** `self.inner`,
    /// then commits the change in memory so `fsync` never stalls video/audio/input locks.
    fn persist_config_change<F, C>(&self, prepare: F, commit: C) -> Result<ClientSnapshot, String>
    where
        F: FnOnce(
            &super::state::MutableState,
            &mut crate::config::PersistedConfig,
        ) -> Result<(), String>,
        C: FnOnce(
            &mut super::state::MutableState,
            crate::config::PersistedConfig,
        ) -> Result<(), String>,
    {
        let (candidate, path) = {
            let guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            let mut cfg = guard.config.clone();
            prepare(&guard, &mut cfg)?;
            (cfg, guard.config_path.clone())
        };
        candidate.save_to(path.as_deref())?;
        let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
        commit(&mut guard, candidate)?;
        Ok(self.snapshot_from_guard(&mut guard))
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

        let url_clone = normalized_url.clone();
        let snap = self.persist_config_change(
            move |guard, cfg| {
                if !matches!(
                    guard.session,
                    SessionState::Idle | SessionState::Ended { .. }
                ) {
                    return Err(
                        "End active session before changing server configuration".to_string()
                    );
                }
                cfg.signal_url = url_clone;
                if !next_id.is_empty() {
                    cfg.device_id = next_id;
                }
                Ok(())
            },
            |guard, cfg| {
                if !matches!(
                    guard.session,
                    SessionState::Idle | SessionState::Ended { .. }
                ) {
                    return Err(
                        "End active session before changing server configuration".to_string()
                    );
                }
                guard.config = cfg;
                Ok(())
            },
        )?;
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
        let id = valid.as_str().to_string();
        let alias_owned = alias.to_string();
        let snap = self.persist_config_change(
            move |_, cfg| {
                cfg.upsert_saved_device(&id, Some(&alias_owned), None);
                Ok(())
            },
            |guard, cfg| {
                guard.config = cfg;
                Ok(())
            },
        )?;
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
        let snap = self.persist_config_change(
            move |_, cfg| {
                if recent {
                    cfg.recent_devices.retain(|d| d.id != normalized);
                } else {
                    cfg.remove_saved_device(&normalized);
                }
                Ok(())
            },
            |guard, cfg| {
                guard.config = cfg;
                Ok(())
            },
        )?;
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_scale_mode_sync(&self, mode: ScaleMode) -> Result<ClientSnapshot, String> {
        let snap = {
            let mut guard = self.inner.lock().map_err(|_| "state lock poisoned")?;
            guard.scale_mode = mode;
            self.snapshot_from_guard(&mut guard)
        };
        self.logs.push(format!("Scale mode -> {mode:?}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn set_video_quality_sync(&self, quality: VideoQuality) -> Result<ClientSnapshot, String> {
        self.quality_atomic
            .store(encode_quality(quality), Ordering::Relaxed);
        self.stream_profile_notify.notify_one();
        let snap = self.persist_config_change(
            move |_, cfg| {
                cfg.video_quality = quality;
                Ok(())
            },
            |guard, cfg| {
                guard.config = cfg;
                Ok(())
            },
        )?;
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
        let snap = self.persist_config_change(
            move |_, cfg| {
                cfg.close_to_tray = effective;
                Ok(())
            },
            |guard, cfg| {
                guard.config = cfg;
                Ok(())
            },
        )?;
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
        let snap = self.persist_config_change(
            move |_, cfg| {
                cfg.start_minimized = effective;
                Ok(())
            },
            |guard, cfg| {
                guard.config = cfg;
                Ok(())
            },
        )?;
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
        let snap = self.persist_config_change(
            move |_, cfg| {
                cfg.locale = normalized.to_string();
                Ok(())
            },
            |guard, cfg| {
                guard.config = cfg;
                Ok(())
            },
        )?;
        self.logs.push(format!("Locale -> {normalized}"));
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn refresh_one_time_password_sync(&self) -> Result<ClientSnapshot, String> {
        let snap = self.persist_config_change(
            |guard, cfg| {
                if !guard.capabilities.can_host {
                    return Err("One-time password is only available on host platforms".to_string());
                }
                cfg.one_time_password_enabled = true;
                Ok(())
            },
            |guard, cfg| {
                guard.auth_revision += 1;
                guard.config = cfg;
                guard.one_time_password = generate_one_time_password();
                Ok(())
            },
        )?;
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

        let snap = self.persist_config_change(
            move |guard, config| {
                if !guard.capabilities.can_host {
                    return Err(
                        "Host access passwords are only supported on desktop hosts".to_string()
                    );
                }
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
                Ok(())
            },
            |guard, config| {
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
                Ok(())
            },
        )?;
        self.logs
            .push("Updated host access password policy".to_string());
        self.emit_snapshot();
        Ok(snap)
    }

    pub fn trust_peer_sync(&self, peer_id: &str, trusted: bool) -> Result<ClientSnapshot, String> {
        let clean_id = normalize_device_id_input(peer_id);
        let valid = DeviceId::new(clean_id).map_err(|e| e.to_string())?;
        let id = valid.as_str().to_string();
        let mut log_entry: Option<String> = None;
        let snap = self.persist_config_change(
            |guard, config| {
                if !guard.capabilities.can_host {
                    return Err("Trusted peers are only supported on desktop hosts".to_string());
                }
                log_entry = if trusted {
                    let pin = config
                        .pinned_peers
                        .get(&id)
                        .filter(|p| p.len() == 64)
                        .cloned()
                        .ok_or_else(|| "Unknown device or changed public key".to_string())?;
                    config.unattended.trusted.insert(id.clone(), pin);
                    Some(format!("Trusted device added: {id}"))
                } else if config.unattended.trusted.remove(&id).is_some() {
                    Some(format!("Trusted device removed: {id}"))
                } else {
                    None
                };
                Ok(())
            },
            |guard, config| {
                guard.config = config;
                guard.auth_revision += 1;
                Ok(())
            },
        )?;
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
        if let Ok(mut guard) = self.last_video_payload.lock() {
            *guard = None;
        }
        self.res_w_atomic.store(0, Ordering::Relaxed);
        self.res_h_atomic.store(0, Ordering::Relaxed);
        self.fps_atomic.store(0, Ordering::Relaxed);
        self.active_display_id.store(1, Ordering::Relaxed);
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
            guard.controller_since = None;
            guard.active_display_id = 1;
            self.snapshot_from_guard(&mut guard)
        };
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
            self.snapshot_from_guard(&mut guard)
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

    pub(super) fn send_actor_cmd(&self, cmd: EngineCommand) -> Result<(), String> {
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
}
