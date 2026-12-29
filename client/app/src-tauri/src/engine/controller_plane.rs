use super::types::{ActiveSessionHandles, OutgoingControl, PendingControllerGrant};
use super::url::derive_stun_servers;
use super::AppState;
use crate::stream;
use novadesk_domain::{EndReason, RemoteInputEvent, SessionRole, SessionScope, SessionState};
use novadesk_media::codec::JpegVideoPacket;
use novadesk_protocol::pb;
use novadesk_transport::{
    ConnectPolicy, ControlPacket, E2EPacket, EncryptedSessionReceiver, EncryptedSessionSender,
    InputPacket, PeerEndpoint, SessionConnector, SignalingClient, TransportError,
};
#[cfg(desktop)]
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::ipc::InvokeResponseBody;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

/// Collapses consecutive queued `PointerMove` items while preserving exact ordering of
/// clicks, wheel scrolls, and keystrokes by stashing the first non-move event.
pub(super) fn coalesce_pointer_moves<T>(
    mut current: T,
    rx: &mut mpsc::UnboundedReceiver<T>,
    stashed: &mut Option<T>,
    is_move: impl Fn(&T) -> bool,
) -> T {
    if is_move(&current) {
        while let Ok(next) = rx.try_recv() {
            if is_move(&next) {
                current = next;
            } else {
                *stashed = Some(next);
                break;
            }
        }
    }
    current
}

pub(super) fn is_independent_video_frame(payload: &[u8]) -> bool {
    if payload.len() > 40 && payload.starts_with(b"NDS1") {
        matches!(payload[4], stream::CODEC_JPEG | stream::CODEC_H264_KEY)
    } else {
        true
    }
}

impl AppState {
    pub(super) async fn establish_controller_data_plane(
        self: &Arc<Self>,
        sig: &mut SignalingClient,
        signal_url: &str,
        grant: &pb::RelayGrant,
        pending: PendingControllerGrant,
    ) -> Result<ActiveSessionHandles, String> {
        let Some(peer_pubkey) = pending.peer_pubkey else {
            return Err("RelayGrant arrived before CallResponse public key".to_string());
        };
        let granted_scope = pending.granted_scope.unwrap_or(pending.requested_scope);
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

        let (tx, rx) = established.channel.split();
        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel::<OutgoingControl>();
        let (input_tx, input_rx) = mpsc::unbounded_channel::<InputPacket>();
        #[cfg(desktop)]
        if let Ok(mut guard) = self.inner.lock() {
            guard.audio = super::audio::Audio::connected(ctrl_tx.clone());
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
                let mut link = super::share::Link::new(&pending.session_id, ctrl_tx.clone(), true);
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

        let to_save = {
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
                let save = Some((guard.config.clone(), guard.config_path.clone()));
                guard.connection = established.status.clone();
                guard.session = SessionState::Active {
                    session_id: pending.session_id.clone(),
                    peer_id: pending.peer_id.clone(),
                    role: SessionRole::Controller,
                    granted_scope,
                    input_enabled: granted_scope == SessionScope::Control,
                };
                save
            } else {
                None
            }
        };
        if let Some((cfg, path)) = to_save {
            tokio::task::spawn_blocking(move || {
                let _ = cfg.save_to(path.as_deref());
            });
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

        let tier = Arc::new(AtomicU8::new(0));
        let peer_v2 = Arc::new(AtomicU8::new(0)); // 0=unknown, 1=v1 legacy, 2=v2 modern
        let writer_done = Arc::new(Notify::new());

        let writer_task = self.spawn_controller_writer(
            tx,
            ctrl_rx,
            input_rx,
            Arc::clone(&tier),
            Arc::clone(&peer_v2),
            pending.session_id.clone(),
            Arc::clone(&writer_done),
        );

        #[cfg(desktop)]
        let ctrl_clip_task =
            self.spawn_clipboard_poller(ctrl_tx.clone(), Arc::clone(&self.ctrl_input_enabled));

        let reader_task =
            self.spawn_controller_reader(rx, tier, peer_v2, pending.session_id.clone());

        let mut tasks = vec![writer_task, reader_task];
        #[cfg(desktop)]
        tasks.push(ctrl_clip_task);

        Ok(ActiveSessionHandles {
            session_id: pending.session_id,
            ctrl_tx,
            writer_done,
            tasks,
            host_ctrl: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_controller_writer(
        self: &Arc<Self>,
        mut tx: EncryptedSessionSender,
        mut ctrl_rx: mpsc::UnboundedReceiver<OutgoingControl>,
        mut input_rx: mpsc::UnboundedReceiver<InputPacket>,
        writer_tier: Arc<AtomicU8>,
        writer_peer_v2: Arc<AtomicU8>,
        sid_writer: String,
        writer_done: Arc<Notify>,
    ) -> JoinHandle<()> {
        let engine_writer = Arc::clone(self);
        let profile_notify = Arc::clone(&self.stream_profile_notify);
        tokio::spawn(async move {
            #[cfg(target_os = "windows")]
            let _timer_guard = novadesk_platform_windows::HighResTimerGuard::new();
            let data_slot = tx.data_lane_slot();
            #[cfg(desktop)]
            let mut deferred_chunks: VecDeque<(
                E2EPacket,
                tokio::sync::OwnedSemaphorePermit,
            )> = VecDeque::new();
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
                if let Some(first) = stashed_input.take() {
                    let inp =
                        coalesce_pointer_moves(first, &mut input_rx, &mut stashed_input, |p| {
                            matches!(p.event, RemoteInputEvent::PointerMove { .. })
                        });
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

                #[cfg(desktop)]
                let has_chunk = !deferred_chunks.is_empty();
                #[cfg(not(desktop))]
                let has_chunk = false;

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
                        let Some(first) = maybe_inp else { break };
                        let inp = coalesce_pointer_moves(
                            first,
                            &mut input_rx,
                            &mut stashed_input,
                            |p| matches!(p.event, RemoteInputEvent::PointerMove { .. }),
                        );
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
                            Some(OutgoingControl::FileChunk(pkt, permit)) => {
                                deferred_chunks.push_back((pkt, permit));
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
                    permit_res = data_slot.reserve(), if has_chunk => {
                        let Ok(permit) = permit_res else {
                            engine_writer.notify_channel_ended(
                                &sid_writer,
                                EndReason::Timeout,
                                "transfer_send_failed",
                            );
                            break;
                        };
                        #[cfg(desktop)]
                        if let Some((pkt, _sem_permit)) = deferred_chunks.pop_front() {
                            if tx.send_packet_with_permit(&pkt, permit).await.is_err() {
                                engine_writer.notify_channel_ended(
                                    &sid_writer,
                                    EndReason::Timeout,
                                    "transfer_send_failed",
                                );
                                break;
                            }
                        }
                    }
                }
            }
            writer_done.notify_waiters();
        })
    }

    fn spawn_controller_reader(
        self: &Arc<Self>,
        mut rx: EncryptedSessionReceiver,
        tier: Arc<AtomicU8>,
        reader_peer_v2: Arc<AtomicU8>,
        sid_reader: String,
    ) -> JoinHandle<()> {
        let video_ch_arc = Arc::clone(&self.video_channel);
        let last_video_arc = Arc::clone(&self.last_video_payload);
        let fps_atomic = Arc::clone(&self.fps_atomic);
        let res_w_atomic = Arc::clone(&self.res_w_atomic);
        let res_h_atomic = Arc::clone(&self.res_h_atomic);
        let engine_reader = Arc::clone(self);
        tokio::spawn(async move {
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
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(super::audio::MAGIC) => {
                        engine_reader.audio_frame(&sid_reader, &frame);
                    }
                    #[cfg(desktop)]
                    Ok(E2EPacket::Video(frame))
                        if frame.starts_with(super::share::MAGIC)
                            && !stream::is_video_packet(&frame) =>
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
                                // Rewrite legacy NDVJ 24-byte header into 16-byte IPC header in-place.
                                let w = frame.src_width;
                                let h = frame.src_height;
                                let pts = frame.pts_ms;
                                let jpeg_len = frame.jpeg_data.len();
                                let header_len = pkt.len() - jpeg_len;
                                pkt.copy_within(header_len..header_len + jpeg_len, 16);
                                pkt[0..4].copy_from_slice(&w.to_le_bytes());
                                pkt[4..8].copy_from_slice(&h.to_le_bytes());
                                pkt[8..16].copy_from_slice(&pts.to_le_bytes());
                                pkt.truncate(16 + jpeg_len);
                                (w, h, pkt)
                            } else {
                                continue;
                            };
                        res_w_atomic.store(width, Ordering::Relaxed);
                        res_h_atomic.store(height, Ordering::Relaxed);
                        let is_independent = is_independent_video_frame(&payload);

                        // Clone Tauri Channel out of mutex before calling `.send()` so IPC
                        // delivery never holds `video_channel` or nests `last_video_payload`.
                        let ch_opt = video_ch_arc.lock().ok().and_then(|g| g.clone());
                        if let Some(ch) = ch_opt {
                            let cache_due = last_cached_at
                                .is_none_or(|t| t.elapsed() >= Duration::from_millis(500));
                            if is_independent && cache_due {
                                if let Ok(mut last_guard) = last_video_arc.lock() {
                                    *last_guard = Some(payload.clone());
                                    last_cached_at = Some(Instant::now());
                                }
                            }
                            if ch.send(InvokeResponseBody::Raw(payload)).is_err() {
                                if let Ok(mut ch_guard) = video_ch_arc.lock() {
                                    *ch_guard = None;
                                }
                            }
                        } else if is_independent {
                            if let Ok(mut last_guard) = last_video_arc.lock() {
                                *last_guard = Some(payload);
                                last_cached_at = Some(Instant::now());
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
                                if matches!(&guard.session, SessionState::Active { session_id, .. } if session_id == &sid_reader)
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
        })
    }
}
