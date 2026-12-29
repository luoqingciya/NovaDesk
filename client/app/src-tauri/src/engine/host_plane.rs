use super::controller_plane::coalesce_pointer_moves;
use super::state::decode_quality;
use super::types::{
    ActiveSessionHandles, HostRuntimeControl, OutgoingControl, PendingHostGrant, TrackerHandle,
};
use super::url::derive_stun_servers;
use super::AppState;
use crate::desktop::Desktop;
use crate::host_runtime::{CaptureStopHandle, EncodedPacket, LiveHostCapture, LiveHostInjector};
use crate::stream;
use novadesk_domain::{EndReason, RemoteInputEvent, SessionRole, SessionScope, SessionState};
use novadesk_media::codec::JpegVideoPacket;
use novadesk_protocol::pb;
use novadesk_transport::{
    ConnectPolicy, ControlPacket, E2EPacket, EncryptedSessionReceiver, EncryptedSessionSender,
    PeerEndpoint, SessionConnector, SignalingClient, TransportError,
};
#[cfg(desktop)]
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;

type LatestVideoMailbox = Arc<(Mutex<Option<EncodedPacket>>, std::sync::Condvar, Notify)>;

impl AppState {
    pub(super) async fn establish_host_data_plane(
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

        let to_save = {
            if let Ok(mut guard) = self.inner.lock() {
                let save = if guard.config.absorb_identity_store(&identity_store) {
                    Some((guard.config.clone(), guard.config_path.clone()))
                } else {
                    None
                };
                guard.connection = established.status.clone();
                guard.session = SessionState::Active {
                    session_id: pending.session_id.clone(),
                    peer_id: pending.peer_id.clone(),
                    role: SessionRole::Host,
                    granted_scope: pending.granted_scope,
                    input_enabled: pending.granted_scope == SessionScope::Control,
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
        let (capture, injector) = pending.runtime.split();
        let capture_stop = capture.stop_handle();
        let capture_wake: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)> =
            Arc::new((Mutex::new((0u64, false)), std::sync::Condvar::new()));
        let injector_arc = Arc::new(AsyncMutex::new(Some(injector)));
        let latest_video: LatestVideoMailbox =
            Arc::new((Mutex::new(None), std::sync::Condvar::new(), Notify::new()));
        let host_force_keyframe = Arc::new(AtomicBool::new(false));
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

        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel::<OutgoingControl>();
        #[cfg(desktop)]
        if let Ok(mut guard) = self.inner.lock() {
            guard.audio = super::audio::Audio::connected(ctrl_tx.clone());
        }
        #[cfg(desktop)]
        if pending.granted_scope == SessionScope::Control {
            if let Ok(mut slot) = self.share.lock() {
                let mut link = super::share::Link::new(&pending.session_id, ctrl_tx.clone(), false);
                link.bind_peer(
                    pending.peer_id.as_str(),
                    &pending.peer_pubkey,
                    self.resume_file.clone(),
                );
                *slot = Some(link);
            }
        }

        let writer_done = Arc::new(Notify::new());
        let writer_task = self.spawn_host_writer(
            tx,
            ctrl_rx,
            Arc::clone(&latest_video),
            pending.session_id.clone(),
            Arc::clone(&writer_done),
        );

        let (profile_tx, profile_rx) = watch::channel(None::<stream::Profile>);
        host_ctrl.capture_thread = Some(self.spawn_host_capture_thread(
            capture,
            profile_rx,
            Arc::clone(&latest_video),
            Arc::clone(&capture_wake),
            Arc::clone(&host_force_keyframe),
            ctrl_tx.clone(),
            Arc::clone(&injector_arc),
        ));

        let (input_tx, input_rx) = mpsc::unbounded_channel::<RemoteInputEvent>();
        let input_worker_task = self.spawn_host_input_worker(
            input_rx,
            Arc::clone(&injector_arc),
            host_ctrl.tracker.clone(),
            Arc::clone(&host_ctrl.input_enabled),
            Arc::clone(&capture_wake),
        );

        #[cfg(desktop)]
        let host_clip_task =
            self.spawn_clipboard_poller(ctrl_tx.clone(), Arc::clone(&host_ctrl.input_enabled));

        let reader_task = self.spawn_host_reader(
            rx,
            ctrl_tx.clone(),
            input_tx,
            profile_tx,
            Arc::clone(&host_ctrl.input_enabled),
            Arc::clone(&host_ctrl.last_input_seq),
            Arc::clone(&capture_wake),
            capture_stop,
            Arc::clone(&host_force_keyframe),
            #[cfg(desktop)]
            Arc::clone(&injector_arc),
            #[cfg(desktop)]
            host_ctrl.tracker.clone(),
            pending.session_id.clone(),
        );

        let mut tasks = vec![writer_task, input_worker_task, reader_task];
        #[cfg(desktop)]
        tasks.push(host_clip_task);

        Ok(ActiveSessionHandles {
            session_id: pending.session_id,
            ctrl_tx,
            writer_done,
            tasks,
            host_ctrl: Some(host_ctrl),
        })
    }

    fn spawn_host_writer(
        self: &Arc<Self>,
        mut tx: EncryptedSessionSender,
        mut ctrl_rx: mpsc::UnboundedReceiver<OutgoingControl>,
        latest_video: LatestVideoMailbox,
        sid: String,
        writer_done: Arc<Notify>,
    ) -> JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let data_slot = tx.data_lane_slot();
            let mut pending_video: Option<EncodedPacket> = None;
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
                let has_bulk = pending_video.is_some() || has_chunk;

                tokio::select! {
                    biased;
                    maybe_ctrl = ctrl_rx.recv() => {
                        match maybe_ctrl {
                            #[cfg(desktop)]
                            Some(OutgoingControl::Audio(block)) => {
                                if let Some(pkt) = block.packet() {
                                    if tx.send_packet_priority(&pkt).await.is_err() {
                                        engine.notify_channel_ended(&sid, EndReason::Timeout, "audio_send_failed");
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
                                    engine.notify_channel_ended(&sid, EndReason::Timeout, "host_send_failed");
                                    break;
                                }
                            }
                            Some(OutgoingControl::Close) | None => {
                                let _ = tx.close().await;
                                break;
                            }
                        }
                    }
                    _ = latest_video.2.notified(), if pending_video.is_none() => {
                        pending_video = latest_video.0.lock().ok().and_then(|mut g| {
                            let pkt = g.take();
                            if pkt.is_some() {
                                latest_video.1.notify_one();
                            }
                            pkt
                        });
                    }
                    permit_res = data_slot.reserve(), if has_bulk => {
                        let Ok(permit) = permit_res else {
                            engine.notify_channel_ended(&sid, EndReason::Timeout, "host_video_send_failed");
                            break;
                        };
                        if let Some(encoded) = pending_video.take() {
                            if tx
                                .send_packet_with_permit(&E2EPacket::Video(encoded.bytes), permit)
                                .await
                                .is_err()
                            {
                                engine.notify_channel_ended(&sid, EndReason::Timeout, "host_video_send_failed");
                                break;
                            }
                        } else {
                            #[cfg(desktop)]
                            if let Some((pkt, _sem_permit)) = deferred_chunks.pop_front() {
                                if tx.send_packet_with_permit(&pkt, permit).await.is_err() {
                                    engine.notify_channel_ended(&sid, EndReason::Timeout, "transfer_send_failed");
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if let Ok(mut g) = latest_video.0.lock() {
                *g = None;
                latest_video.1.notify_all();
            }
            writer_done.notify_waiters();
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_host_capture_thread(
        self: &Arc<Self>,
        mut capture: LiveHostCapture,
        profile_rx: watch::Receiver<Option<stream::Profile>>,
        latest_video: LatestVideoMailbox,
        capture_wake: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)>,
        host_force_keyframe: Arc<AtomicBool>,
        topo_tx: mpsc::UnboundedSender<OutgoingControl>,
        topo_injector: Arc<AsyncMutex<Option<LiveHostInjector>>>,
    ) -> std::thread::JoinHandle<()> {
        let quality_cap = Arc::clone(&self.quality_atomic);
        let fps_cap = Arc::clone(&self.fps_atomic);
        let res_w_cap = Arc::clone(&self.res_w_atomic);
        let res_h_cap = Arc::clone(&self.res_h_atomic);
        let engine_cap = Arc::clone(self);
        std::thread::spawn(move || {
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
                        // Offload snapshot JSON serialization & WebView emit off the OS capture thread.
                        engine_cap.emit_snapshot_async();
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
                        host_force_keyframe.store(true, Ordering::Release);
                    }
                }

                // Backpressure: wait for writer to claim the previous frame before capturing
                // the next one so we never waste CPU/GPU or corrupt P-frame / tile-diff chains.
                if let Ok(slot_guard) = latest_video.0.lock() {
                    let (slot_guard, _) = latest_video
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
                let force_kf = host_force_keyframe.swap(false, Ordering::AcqRel);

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
                        if let Ok(mut slot) = latest_video.0.lock() {
                            if let Some(evicted) = slot.replace(encoded) {
                                if evicted.is_tile_diff
                                    || (profile.pframe
                                        && (evicted.is_h264_delta
                                            || evicted.bytes.get(4)
                                                == Some(&stream::CODEC_H264_KEY)))
                                {
                                    host_force_keyframe.store(true, Ordering::Release);
                                }
                            }
                        }
                        latest_video.2.notify_one();
                        frames_in_sec += 1;
                    }
                    Ok(None) => {
                        if force_kf {
                            host_force_keyframe.store(true, Ordering::Release);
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
                            engine_cap.emit_snapshot_async();
                        }
                    }
                }

                let elapsed = tick_start.elapsed();
                if elapsed < frame_interval && !capture.should_stop() {
                    let wait = frame_interval - elapsed;
                    if let Ok(guard) = capture_wake.0.lock() {
                        let (mut guard, _) = capture_wake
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
        })
    }

    fn spawn_host_input_worker(
        self: &Arc<Self>,
        mut input_rx: mpsc::UnboundedReceiver<RemoteInputEvent>,
        injector_arc: Arc<AsyncMutex<Option<LiveHostInjector>>>,
        tracker: TrackerHandle,
        worker_enabled: Arc<AtomicBool>,
        wake_worker: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)>,
    ) -> JoinHandle<()> {
        #[cfg(desktop)]
        let approval_state = Arc::clone(self);
        tokio::spawn(async move {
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
                    let mut inj_opt = injector_arc.lock().await;
                    let releases = tracker.drain_releases();
                    if let Some(inj) = inj_opt.as_mut() {
                        for ev in releases {
                            let _ = inj.inject_input(&ev).await;
                        }
                    }
                    continue;
                }

                let to_inject = coalesce_pointer_moves(first, &mut input_rx, &mut stashed, |ev| {
                    matches!(ev, RemoteInputEvent::PointerMove { .. })
                });

                let mut inj_opt = injector_arc.lock().await;
                #[cfg(desktop)]
                if approval_state.audio_pending() {
                    continue;
                }
                if !worker_enabled.load(Ordering::SeqCst) {
                    continue;
                }
                if let Some(inj) = inj_opt.as_mut() {
                    if inj.inject_input(&to_inject).await.is_ok() {
                        tracker.record(&to_inject);
                        if let Ok(mut g) = wake_worker.0.lock() {
                            g.0 = g.0.wrapping_add(1);
                            wake_worker.1.notify_one();
                        }
                    }
                }
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_host_reader(
        self: &Arc<Self>,
        mut rx: EncryptedSessionReceiver,
        reply_tx: mpsc::UnboundedSender<OutgoingControl>,
        input_tx: mpsc::UnboundedSender<RemoteInputEvent>,
        profile_tx: watch::Sender<Option<stream::Profile>>,
        input_enabled_in: Arc<AtomicBool>,
        last_seq_in: Arc<AtomicU64>,
        wake_reader: Arc<(Mutex<(u64, bool)>, std::sync::Condvar)>,
        capture_stop_reader: CaptureStopHandle,
        host_force_kf_reader: Arc<AtomicBool>,
        #[cfg(desktop)] approval_injector: Arc<AsyncMutex<Option<LiveHostInjector>>>,
        #[cfg(desktop)] approval_tracker: TrackerHandle,
        sid_reader: String,
    ) -> JoinHandle<()> {
        let engine_reader = Arc::clone(self);
        tokio::spawn(async move {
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
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(super::audio::MAGIC) => {
                        if frame == super::audio::LISTEN {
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
                    Ok(E2EPacket::Video(frame)) if frame.starts_with(super::share::MAGIC) => {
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
                            capture_stop_reader.wake_capture();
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
        })
    }
}
