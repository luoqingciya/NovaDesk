use crate::portal::{
    DesktopEnvironment, FileRestoreTokenStore, RestoreTokenKey, RestoreTokenStore,
};
use futures_util::StreamExt;
use novadesk_domain::{
    vk_to_evdev_keycode, DisplayTopology, MonitorGeometry, PointerButton, RemoteInputEvent,
    SessionScope,
};
use novadesk_media::codec::JpegVideoPacket;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::fd::{AsRawFd, OwnedFd as StdOwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE_REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";
const IFACE_SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
const IFACE_REQUEST: &str = "org.freedesktop.portal.Request";
const IFACE_SESSION: &str = "org.freedesktop.portal.Session";

#[derive(Debug, Clone)]
pub struct CapturedJpegFrame {
    pub src_width: u32,
    pub src_height: u32,
    pub enc_width: u32,
    pub enc_height: u32,
    pub pts_ms: u64,
    pub jpeg_bytes: Vec<u8>,
}

#[derive(Default)]
struct WaylandHeldInputs {
    keys: HashSet<i32>,
    buttons: HashSet<i32>,
}

/// Lightweight D-Bus input injector handle cloned out of `WaylandLiveSession`
/// so pointer/keyboard injection never contends with screen capture locks.
#[derive(Clone)]
pub struct WaylandInputHandle {
    conn: Connection,
    session_path: OwnedObjectPath,
    node_id: u32,
    src_width: u32,
    src_height: u32,
    scope: SessionScope,
    held: Arc<Mutex<WaylandHeldInputs>>,
}

impl WaylandInputHandle {
    pub async fn inject_input(&self, event: &RemoteInputEvent) -> Result<(), String> {
        if self.scope != SessionScope::Control {
            return Err("Wayland portal session is view-only".to_string());
        }
        let empty_opts: HashMap<&str, Value<'_>> = HashMap::new();
        match event {
            RemoteInputEvent::PointerMove {
                norm_x,
                norm_y,
                monitor_id: _,
            } => {
                let x = norm_x.clamp(0.0, 1.0) * f64::from(self.src_width.saturating_sub(1));
                let y = norm_y.clamp(0.0, 1.0) * f64::from(self.src_height.saturating_sub(1));
                self.conn
                    .call_method(
                        Some(PORTAL_BUS),
                        PORTAL_PATH,
                        Some(IFACE_REMOTE_DESKTOP),
                        "NotifyPointerMotionAbsolute",
                        &(&self.session_path, &empty_opts, self.node_id, x, y),
                    )
                    .await
                    .map_err(|e| format!("Portal NotifyPointerMotionAbsolute failed: {e}"))?;
            }
            RemoteInputEvent::PointerButton { button, pressed } => {
                // Linux input-event-codes.h BTN_LEFT=0x110 (272), BTN_RIGHT=0x111 (273), BTN_MIDDLE=0x112 (274)
                let code: i32 = match button {
                    PointerButton::Left => 272,
                    PointerButton::Right => 273,
                    PointerButton::Middle => 274,
                };
                if let Ok(mut held) = self.held.lock() {
                    if *pressed {
                        held.buttons.insert(code);
                    } else {
                        held.buttons.remove(&code);
                    }
                }
                let state: u32 = if *pressed { 1 } else { 0 };
                self.conn
                    .call_method(
                        Some(PORTAL_BUS),
                        PORTAL_PATH,
                        Some(IFACE_REMOTE_DESKTOP),
                        "NotifyPointerButton",
                        &(&self.session_path, &empty_opts, code, state),
                    )
                    .await
                    .map_err(|e| format!("Portal NotifyPointerButton failed: {e}"))?;
            }
            RemoteInputEvent::PointerScroll { dx, dy } => {
                if *dy != 0 {
                    // XDG Portal axis: 0 = Vertical, negative steps scroll up
                    self.conn
                        .call_method(
                            Some(PORTAL_BUS),
                            PORTAL_PATH,
                            Some(IFACE_REMOTE_DESKTOP),
                            "NotifyPointerAxisDiscrete",
                            &(&self.session_path, &empty_opts, 0u32, -*dy),
                        )
                        .await
                        .map_err(|e| format!("Portal NotifyPointerAxisDiscrete failed: {e}"))?;
                }
                if *dx != 0 {
                    self.conn
                        .call_method(
                            Some(PORTAL_BUS),
                            PORTAL_PATH,
                            Some(IFACE_REMOTE_DESKTOP),
                            "NotifyPointerAxisDiscrete",
                            &(&self.session_path, &empty_opts, 1u32, *dx),
                        )
                        .await
                        .map_err(|e| format!("Portal NotifyPointerAxisDiscrete failed: {e}"))?;
                }
            }
            RemoteInputEvent::Key { code, pressed } => {
                if let Some(evdev) = vk_to_evdev_keycode(*code) {
                    let ev_i32 = evdev as i32;
                    if let Ok(mut held) = self.held.lock() {
                        if *pressed {
                            if held.keys.len() < 64 {
                                held.keys.insert(ev_i32);
                            }
                        } else {
                            held.keys.remove(&ev_i32);
                        }
                    }
                    let state: u32 = if *pressed { 1 } else { 0 };
                    self.conn
                        .call_method(
                            Some(PORTAL_BUS),
                            PORTAL_PATH,
                            Some(IFACE_REMOTE_DESKTOP),
                            "NotifyKeyboardKeycode",
                            &(&self.session_path, &empty_opts, ev_i32, state),
                        )
                        .await
                        .map_err(|e| format!("Portal NotifyKeyboardKeycode failed: {e}"))?;
                }
            }
            RemoteInputEvent::ReleaseAll => {
                let (keys, buttons) = if let Ok(mut held) = self.held.lock() {
                    (
                        held.keys.drain().collect::<Vec<_>>(),
                        held.buttons.drain().collect::<Vec<_>>(),
                    )
                } else {
                    (Vec::new(), Vec::new())
                };
                for ev in keys {
                    let _ = self
                        .conn
                        .call_method(
                            Some(PORTAL_BUS),
                            PORTAL_PATH,
                            Some(IFACE_REMOTE_DESKTOP),
                            "NotifyKeyboardKeycode",
                            &(&self.session_path, &empty_opts, ev, 0u32),
                        )
                        .await;
                }
                for btn in buttons {
                    let _ = self
                        .conn
                        .call_method(
                            Some(PORTAL_BUS),
                            PORTAL_PATH,
                            Some(IFACE_REMOTE_DESKTOP),
                            "NotifyPointerButton",
                            &(&self.session_path, &empty_opts, btn, 0u32),
                        )
                        .await;
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct RawSlotState {
    frame: Option<novadesk_media::RawFrame>,
    recycled: Option<Vec<u8>>,
    wake_gen: u64,
}

type RawSlot = Arc<(Mutex<RawSlotState>, Condvar)>;

/// Live Wayland host session using `org.freedesktop.portal.{RemoteDesktop,ScreenCast}` +
/// `gst-launch-1.0 pipewiresrc` for real screen streaming and input injection.
pub struct WaylandLiveSession {
    conn: Connection,
    rt_handle: Option<tokio::runtime::Handle>,
    session_path: OwnedObjectPath,
    node_id: u32,
    src_width: u32,
    src_height: u32,
    scope: SessionScope,
    held_inputs: Arc<Mutex<WaylandHeldInputs>>,
    latest_frame: Arc<(Mutex<Option<CapturedJpegFrame>>, Condvar)>,
    last_emitted: Mutex<Option<(CapturedJpegFrame, Instant)>>,
    raw: RawSlot,
    running: Arc<AtomicBool>,
    gst_child: Mutex<Option<Child>>,
    stderr_buf: Arc<Mutex<String>>,
    _pw_fd: StdOwnedFd,
}

/// Builds deterministic `gst-launch-1.0` CLI arguments for PipeWire screen capture.
///
/// Forces system-memory `video/x-raw` negotiation out of `pipewiresrc` (preventing
/// DMABuf caps mismatch on Mutter/GNOME), enables 1s static-frame keepalives, and
/// normalizes output to `I420` + `1/1` pixel aspect ratio for `jpegenc`.
pub fn build_gst_pipeline_args(
    raw_pw_fd: i32,
    node_id: u32,
    enc_width: u32,
    enc_height: u32,
    quality: u8,
) -> Vec<String> {
    pipeline_args(
        raw_pw_fd,
        node_id,
        enc_width,
        enc_height,
        Some(quality),
        true,
    )
}

fn pipeline_args(
    raw_pw_fd: i32,
    node_id: u32,
    enc_width: u32,
    enc_height: u32,
    jpeg_quality: Option<u8>,
    needs_scale: bool,
) -> Vec<String> {
    let w = (enc_width.max(2)) & !1;
    let h = (enc_height.max(2)) & !1;
    let format = if jpeg_quality.is_some() {
        "I420"
    } else {
        "BGRA"
    };
    let mut args = vec![
        "-q".to_string(),
        "pipewiresrc".to_string(),
        format!("fd={raw_pw_fd}"),
        format!("path={node_id}"),
        "do-timestamp=true".to_string(),
        "keepalive-time=1000".to_string(),
        "max-buffers=2".to_string(),
        "!".to_string(),
        "video/x-raw".to_string(),
        "!".to_string(),
        "queue".to_string(),
        "max-size-buffers=1".to_string(),
        "leaky=downstream".to_string(),
        "!".to_string(),
        "videorate".to_string(),
        "drop-only=true".to_string(),
        "max-rate=60".to_string(),
        "!".to_string(),
        "videoconvert".to_string(),
        "n-threads=4".to_string(),
        "!".to_string(),
    ];
    if needs_scale {
        args.extend([
            "videoscale".to_string(),
            "method=0".to_string(),
            "!".to_string(),
        ]);
    }
    args.extend([
        format!("video/x-raw,format={format},width={w},height={h},pixel-aspect-ratio=1/1"),
        "!".to_string(),
    ]);
    if let Some(quality) = jpeg_quality {
        args.extend([
            "jpegenc".into(),
            format!("quality={}", quality.clamp(30, 95)),
            "!".into(),
        ]);
    }
    args.extend(["fdsink".into(), "fd=1".into(), "sync=false".into()]);
    args
}

/// Returns the primary portal session interface for the requested scope.
///
/// `RemoteDesktop` sessions already own persistence across `SelectDevices` + `SelectSources`,
/// whereas `ViewOnly` sessions use `ScreenCast` directly.
pub fn portal_session_interface(scope: SessionScope) -> &'static str {
    match scope {
        SessionScope::Control => IFACE_REMOTE_DESKTOP,
        SessionScope::ViewOnly => IFACE_SCREEN_CAST,
    }
}

/// Builds `org.freedesktop.portal.RemoteDesktop.SelectDevices` options.
pub fn build_select_devices_opts<'a>(
    handle_token: &'a str,
    include_persist: bool,
    restore_token: Option<&'a str>,
) -> HashMap<&'a str, Value<'a>> {
    let mut dev_opts: HashMap<&'a str, Value<'a>> = HashMap::new();
    dev_opts.insert("handle_token", Value::from(handle_token));
    dev_opts.insert("types", Value::from(3u32)); // KEYBOARD (1) | POINTER (2)
    if include_persist {
        dev_opts.insert("persist_mode", Value::from(2u32));
        if let Some(tok) = restore_token {
            dev_opts.insert("restore_token", Value::from(tok));
        }
    }
    dev_opts
}

/// Builds `org.freedesktop.portal.ScreenCast.SelectSources` options.
///
/// Never passes `persist_mode` or `restore_token` for `Control` (`RemoteDesktop`)
/// sessions because `xdg-desktop-portal` rejects them with `InvalidArgument`.
pub fn build_select_sources_opts<'a>(
    handle_token: &'a str,
    scope: SessionScope,
    include_cursor_mode: bool,
    include_persist: bool,
    restore_token: Option<&'a str>,
) -> HashMap<&'a str, Value<'a>> {
    let mut src_opts: HashMap<&'a str, Value<'a>> = HashMap::new();
    src_opts.insert("handle_token", Value::from(handle_token));
    src_opts.insert("types", Value::from(1u32)); // MONITOR
    src_opts.insert("multiple", Value::from(false));
    if include_cursor_mode {
        src_opts.insert("cursor_mode", Value::from(2u32)); // Embedded cursor
    }
    if scope == SessionScope::ViewOnly && include_persist {
        src_opts.insert("persist_mode", Value::from(2u32));
        if let Some(tok) = restore_token {
            src_opts.insert("restore_token", Value::from(tok));
        }
    }
    src_opts
}

impl WaylandLiveSession {
    pub async fn start(
        scope: SessionScope,
        max_width: u32,
        quality: u8,
        restore_store_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::open(scope, max_width, quality, restore_store_path, false).await
    }

    /// Feed the same encoder as X11 without an intermediate JPEG transcode.
    pub async fn start_raw(
        scope: SessionScope,
        restore_store_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::open(scope, 1920, 0, restore_store_path, true).await
    }

    async fn open_portal_session(
        conn: &Connection,
        scope: SessionScope,
        restore_store_path: Option<&std::path::Path>,
    ) -> Result<(OwnedObjectPath, HashMap<String, OwnedValue>, bool), String> {
        let desk_env = DesktopEnvironment::from_xdg_desktop(
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
        );
        let local_user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        let restore_key = RestoreTokenKey::new(local_user, desk_env, scope);

        let mut token_store =
            restore_store_path.and_then(|p| FileRestoreTokenStore::open(p.to_path_buf()).ok());
        let saved_token = token_store.as_ref().and_then(|s| s.get(&restore_key));

        let session_iface = portal_session_interface(scope);
        let session_token = unique_token("nvds");
        let create_req_token = unique_token("nvdcr");
        let mut create_opts: HashMap<&str, Value<'_>> = HashMap::new();
        create_opts.insert("handle_token", Value::from(create_req_token.as_str()));
        create_opts.insert("session_handle_token", Value::from(session_token.as_str()));

        let (_code, create_res) =
            portal_call_with_response(conn, session_iface, "CreateSession", &(create_opts,))
                .await?;

        let session_path_str: String = extract_string(&create_res, "session_handle")
            .ok_or_else(|| "Portal CreateSession missing session_handle".to_string())?;
        let session_path: OwnedObjectPath = session_path_str
            .as_str()
            .try_into()
            .map_err(|e| format!("invalid portal session handle: {e}"))?;

        // Ask portal for keyboard + pointer only when Control was granted
        if scope == SessionScope::Control {
            let dev_token = unique_token("nvddev");
            let dev_opts = build_select_devices_opts(&dev_token, true, saved_token.as_deref());
            let (code, _) = match portal_call_with_response(
                conn,
                IFACE_REMOTE_DESKTOP,
                "SelectDevices",
                &(&session_path, dev_opts),
            )
            .await
            {
                Ok(res) => res,
                Err(err) => {
                    let lower = err.to_ascii_lowercase();
                    if lower.contains("invalidargument")
                        || lower.contains("persist")
                        || lower.contains("restore_token")
                    {
                        if saved_token.is_some() {
                            if let Some(store) = &mut token_store {
                                let _ = store.remove(&restore_key);
                            }
                        }
                        let retry_token = unique_token("nvddevr");
                        let retry_opts = build_select_devices_opts(&retry_token, false, None);
                        portal_call_with_response(
                            conn,
                            IFACE_REMOTE_DESKTOP,
                            "SelectDevices",
                            &(&session_path, retry_opts),
                        )
                        .await?
                    } else {
                        return Err(err);
                    }
                }
            };
            if code != 0 {
                return Err(format!(
                    "Portal SelectDevices cancelled/denied (code {code})"
                ));
            }
        }

        // Select monitor ScreenCast source (never persist on RemoteDesktop sessions)
        let src_token = unique_token("nvdsrc");
        let src_opts =
            build_select_sources_opts(&src_token, scope, true, true, saved_token.as_deref());
        let (src_code, _) = match portal_call_with_response(
            conn,
            IFACE_SCREEN_CAST,
            "SelectSources",
            &(&session_path, src_opts),
        )
        .await
        {
            Ok(res) => res,
            Err(err) if err.to_ascii_lowercase().contains("invalidargument") => {
                // First strip persist/restore_token while keeping embedded cursor_mode.
                let retry_token = unique_token("nvdsrcp");
                let retry_opts = build_select_sources_opts(&retry_token, scope, true, false, None);
                match portal_call_with_response(
                    conn,
                    IFACE_SCREEN_CAST,
                    "SelectSources",
                    &(&session_path, retry_opts),
                )
                .await
                {
                    Ok(res) => res,
                    Err(err2) if err2.to_ascii_lowercase().contains("invalidargument") => {
                        let retry_token2 = unique_token("nvdsrcr");
                        let retry_opts2 =
                            build_select_sources_opts(&retry_token2, scope, false, false, None);
                        portal_call_with_response(
                            conn,
                            IFACE_SCREEN_CAST,
                            "SelectSources",
                            &(&session_path, retry_opts2),
                        )
                        .await?
                    }
                    Err(err2) => return Err(err2),
                }
            }
            Err(err) => return Err(err),
        };
        if src_code != 0 {
            return Err(format!("Portal SelectSources failed (code {src_code})"));
        }

        // Start session (prompts user via GNOME/KDE system dialog or restores token)
        let start_token = unique_token("nvdst");
        let mut start_opts: HashMap<&str, Value<'_>> = HashMap::new();
        start_opts.insert("handle_token", Value::from(start_token.as_str()));
        let (start_code, start_res) = portal_call_with_response(
            conn,
            session_iface,
            "Start",
            &(&session_path, "", start_opts),
        )
        .await?;
        if start_code != 0 {
            // Code 1 = user explicitly cancelled the dialog; keep any saved token intact.
            // Code 2 = portal/other error (e.g. stale restore token); purge token so next attempt re-prompts cleanly.
            if start_code != 1 {
                if let Some(store) = &mut token_store {
                    let _ = store.remove(&restore_key);
                }
            }
            return Err(format!(
                "User cancelled or denied Wayland screen sharing (code {start_code})"
            ));
        }

        let mut token_saved = false;
        if let Some(new_tok) = extract_string(&start_res, "restore_token") {
            if let Some(store) = &mut token_store {
                if store.put(restore_key, new_tok).is_ok() {
                    token_saved = true;
                }
            }
        }
        Ok((session_path, start_res, token_saved))
    }

    async fn open(
        scope: SessionScope,
        max_width: u32,
        quality: u8,
        restore_store_path: Option<PathBuf>,
        raw_mode: bool,
    ) -> Result<Self, String> {
        let conn = Connection::session()
            .await
            .map_err(|e| format!("D-Bus session connect failed: {e}"))?;

        let (session_path, start_res, _) =
            Self::open_portal_session(&conn, scope, restore_store_path.as_deref()).await?;

        // Clamp granted scope to ViewOnly if the compositor denied RemoteDesktop input devices.
        let effective_scope = if scope == SessionScope::Control {
            let granted_devices = start_res
                .get("devices")
                .and_then(|v| u32::try_from(v.clone()).ok());
            match granted_devices {
                Some(mask) if (mask & 3) == 0 => SessionScope::ViewOnly,
                _ => SessionScope::Control,
            }
        } else {
            SessionScope::ViewOnly
        };

        let (node_id, stream_w, stream_h) = extract_stream_info(&start_res)
            .ok_or_else(|| "Portal Start returned no PipeWire streams".to_string())?;
        let src_width = stream_w.unwrap_or(1920);
        let src_height = stream_h.unwrap_or(1080);

        let fd_reply = conn
            .call_method(
                Some(PORTAL_BUS),
                PORTAL_PATH,
                Some(IFACE_SCREEN_CAST),
                "OpenPipeWireRemote",
                &(&session_path, HashMap::<&str, Value<'_>>::new()),
            )
            .await
            .map_err(|e| format!("Portal OpenPipeWireRemote failed: {e}"))?;
        let zbus_fd: zbus::zvariant::OwnedFd = fd_reply
            .body()
            .deserialize()
            .map_err(|e| format!("OpenPipeWireRemote body deserialize failed: {e}"))?;
        let pw_fd: StdOwnedFd = zbus_fd.into();
        let raw_pw_fd = pw_fd.as_raw_fd();

        let (enc_width, enc_height) = if max_width > 0 && src_width > max_width {
            let scaled_h = ((u64::from(src_height) * u64::from(max_width)) / u64::from(src_width))
                .max(2) as u32;
            ((max_width.max(2)) & !1, (scaled_h.max(2)) & !1)
        } else {
            ((src_width.max(2)) & !1, (src_height.max(2)) & !1)
        };

        if raw_mode && enc_width as u64 * enc_height as u64 > 8 * 1024 * 1024 {
            return Err("Wayland frame too large".into());
        }
        let needs_scale = src_width != enc_width || src_height != enc_height;
        let gst_args = pipeline_args(
            raw_pw_fd,
            node_id,
            enc_width,
            enc_height,
            (!raw_mode).then_some(quality),
            needs_scale,
        );
        let mut cmd = Command::new("gst-launch-1.0");
        cmd.args(&gst_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Clear FD_CLOEXEC on `raw_pw_fd` in the forked child before exec.
        unsafe {
            cmd.pre_exec(move || {
                extern "C" {
                    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
                }
                const F_GETFD: i32 = 1;
                const F_SETFD: i32 = 2;
                const FD_CLOEXEC: i32 = 1;
                let flags = fcntl(raw_pw_fd, F_GETFD);
                if flags >= 0 {
                    let _ = fcntl(raw_pw_fd, F_SETFD, flags & !FD_CLOEXEC);
                }
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch gst-launch-1.0 pipewiresrc: {e}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "missing gst-launch stdout".to_string())?;
        if raw_mode {
            extern "C" {
                fn fcntl(fd: i32, cmd: i32, ...) -> i32;
            }
            const F_SETPIPE_SZ: i32 = 1031;
            unsafe {
                let _ = fcntl(stdout.as_raw_fd(), F_SETPIPE_SZ, 1024 * 1024);
            }
        }
        let stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| "missing gst-launch stderr".to_string())?;

        let latest_frame = Arc::new((Mutex::new(None), Condvar::new()));
        let running = Arc::new(AtomicBool::new(true));
        let stderr_buf = Arc::new(Mutex::new(String::new()));

        spawn_stderr_reader(stderr_pipe, Arc::clone(&stderr_buf));
        let raw: RawSlot = Arc::new((Mutex::new(RawSlotState::default()), Condvar::new()));
        if raw_mode {
            spawn_raw_reader(
                stdout,
                enc_width,
                enc_height,
                Arc::clone(&raw),
                Arc::clone(&running),
            );
        } else {
            spawn_jpeg_reader(
                stdout,
                src_width,
                src_height,
                enc_width,
                enc_height,
                Arc::clone(&latest_frame),
                Arc::clone(&running),
            );
        }
        // Wait briefly to detect immediate GStreamer / PipeWire negotiation failures.
        let startup_deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < startup_deadline {
            let has_frame = if raw_mode {
                raw.0.lock().is_ok_and(|g| g.frame.is_some())
            } else {
                latest_frame.0.lock().is_ok_and(|g| g.is_some())
            };
            if has_frame {
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    running.store(false, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(30));
                    let err_detail = stderr_buf
                        .lock()
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    let suffix = if err_detail.is_empty() {
                        "no stderr output".to_string()
                    } else {
                        err_detail
                    };
                    return Err(format!(
                        "GStreamer PipeWire capture exited early ({status}): {suffix}"
                    ));
                }
                Ok(None) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(_) => break,
            }
        }

        Ok(Self {
            conn,
            rt_handle: tokio::runtime::Handle::try_current().ok(),
            session_path,
            node_id,
            src_width,
            src_height,
            scope: effective_scope,
            held_inputs: Arc::new(Mutex::new(WaylandHeldInputs::default())),
            latest_frame,
            raw,
            last_emitted: Mutex::new(None),
            running,
            gst_child: Mutex::new(Some(child)),
            stderr_buf,
            _pw_fd: pw_fd,
        })
    }

    pub fn topology(&self) -> DisplayTopology {
        DisplayTopology {
            monitors: vec![MonitorGeometry {
                id: self.node_id,
                x: 0,
                y: 0,
                width: self.src_width,
                height: self.src_height,
                scale_factor: 1.0,
                primary: true,
            }],
        }
    }

    /// Wakes a blocked `next_raw` waiter immediately (e.g. on PLI or profile update).
    pub fn wake(&self) {
        if let Ok(mut guard) = self.raw.0.lock() {
            guard.wake_gen = guard.wake_gen.wrapping_add(1);
            self.raw.1.notify_all();
        }
    }

    /// Returns a consumed raw frame buffer to the reader thread to avoid per-frame
    /// 8–33 MB heap allocations and kernel page-fault overhead.
    pub fn recycle_buffer(&self, buf: Vec<u8>) {
        if let Ok(mut guard) = self.raw.0.lock() {
            guard.recycled = Some(buf);
        }
    }

    pub fn next_raw(&self, timeout: Duration) -> Result<Option<novadesk_media::RawFrame>, String> {
        let (slot, wake) = &*self.raw;
        let guard = slot.lock().map_err(|_| "raw capture lock poisoned")?;
        let start_gen = guard.wake_gen;
        let (mut guard, _) = wake
            .wait_timeout_while(guard, timeout, |g| {
                g.frame.is_none() && g.wake_gen == start_gen && self.running.load(Ordering::SeqCst)
            })
            .map_err(|_| "raw capture wait failed")?;
        if !self.running.load(Ordering::SeqCst) {
            return Err("Wayland capture stopped".into());
        }
        Ok(guard.frame.take())
    }

    pub fn next_encoded_packet(&self, timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        let (lock, cvar) = &*self.latest_frame;
        let mut guard = lock.lock().map_err(|_| "wayland frame lock poisoned")?;
        if guard.is_none() && self.running.load(Ordering::SeqCst) {
            let (g, _) = cvar
                .wait_timeout(guard, timeout)
                .map_err(|_| "wayland frame wait poisoned")?;
            guard = g;
        }
        if let Some(frame) = guard.take() {
            drop(guard);
            let pkt = JpegVideoPacket::wrap_jpeg(
                frame.src_width,
                frame.src_height,
                frame.enc_width,
                frame.enc_height,
                frame.pts_ms,
                &frame.jpeg_bytes,
            )
            .map_err(|e| e.to_string())?;
            if let Ok(mut last) = self.last_emitted.lock() {
                *last = Some((frame, Instant::now()));
            }
            return Ok(Some(pkt));
        }
        drop(guard);

        if !self.running.load(Ordering::SeqCst) {
            let status_part = self
                .gst_child
                .lock()
                .ok()
                .and_then(|mut c| c.as_mut().and_then(|child| child.try_wait().ok().flatten()))
                .map(|s| format!(" ({s})"))
                .unwrap_or_default();
            let stderr_part = self
                .stderr_buf
                .lock()
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let detail = if stderr_part.is_empty() {
                "pipeline stopped".to_string()
            } else {
                stderr_part
            };
            return Err(format!("Wayland capture stopped{status_part}: {detail}"));
        }

        if let Ok(mut last_guard) = self.last_emitted.lock() {
            if let Some((ref frame, ref mut emitted_at)) = *last_guard {
                if emitted_at.elapsed() >= Duration::from_secs(1) {
                    let pts_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    let pkt = JpegVideoPacket::wrap_jpeg(
                        frame.src_width,
                        frame.src_height,
                        frame.enc_width,
                        frame.enc_height,
                        pts_ms,
                        &frame.jpeg_bytes,
                    )
                    .map_err(|e| e.to_string())?;
                    *emitted_at = Instant::now();
                    return Ok(Some(pkt));
                }
            }
        }
        Ok(None)
    }

    pub fn input_handle(&self) -> WaylandInputHandle {
        WaylandInputHandle {
            conn: self.conn.clone(),
            session_path: self.session_path.clone(),
            node_id: self.node_id,
            src_width: self.src_width,
            src_height: self.src_height,
            scope: self.scope,
            held: Arc::clone(&self.held_inputs),
        }
    }

    pub async fn inject_input(&self, event: &RemoteInputEvent) -> Result<(), String> {
        self.input_handle().inject_input(event).await
    }

    pub fn stop(&self) {
        {
            let _g = self.raw.0.lock();
            self.running.store(false, Ordering::SeqCst);
            self.raw.1.notify_all();
        }
        {
            let (lock, cvar) = &*self.latest_frame;
            let _g = lock.lock();
            cvar.notify_all();
        }
        if let Ok(mut guard) = self.gst_child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let conn = self.conn.clone();
        let path = self.session_path.clone();
        let handle = self
            .rt_handle
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok());
        if let Some(handle) = handle {
            handle.spawn(async move {
                let _ = conn
                    .call_method(
                        Some(PORTAL_BUS),
                        path.as_str(),
                        Some(IFACE_SESSION),
                        "Close",
                        &(),
                    )
                    .await;
            });
        }
    }
}

impl Drop for WaylandLiveSession {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_stderr_reader<R: Read + Send + 'static>(mut stderr: R, stderr_buf: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 1024];
        while let Ok(n) = stderr.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&chunk[..n]);
            if let Ok(mut guard) = stderr_buf.lock() {
                guard.push_str(&text);
                if guard.len() > 4096 {
                    let excess = guard.len() - 4096;
                    let drain_to = guard
                        .char_indices()
                        .find(|(idx, _)| *idx >= excess)
                        .map(|(idx, _)| idx)
                        .unwrap_or(guard.len());
                    guard.drain(..drain_to);
                }
            }
        }
    });
}

fn spawn_raw_reader<R: Read + Send + 'static>(
    mut stdout: R,
    width: u32,
    height: u32,
    raw: RawSlot,
    running: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let len = width as usize * height as usize * 4;
        while running.load(Ordering::SeqCst) {
            let mut data = raw
                .0
                .lock()
                .ok()
                .and_then(|mut g| {
                    g.recycled
                        .take()
                        .filter(|b| b.len() == len || b.capacity() >= len)
                })
                .map(|mut b| {
                    if b.len() != len {
                        b.resize(len, 0);
                    }
                    b
                })
                .unwrap_or_else(|| vec![0; len]);
            if stdout.read_exact(&mut data).is_err() {
                break;
            }
            let pts_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let Ok(mut slot) = raw.0.lock() else { break };
            if let Some(prev) = slot.frame.replace(novadesk_media::RawFrame {
                data,
                width,
                height,
                pts_ms,
            }) {
                slot.recycled = Some(prev.data);
            }
            raw.1.notify_one();
        }
        running.store(false, Ordering::SeqCst);
        raw.1.notify_all();
    });
}

fn spawn_jpeg_reader<R: Read + Send + 'static>(
    mut stdout: R,
    src_width: u32,
    src_height: u32,
    enc_width: u32,
    enc_height: u32,
    latest_frame: Arc<(Mutex<Option<CapturedJpegFrame>>, Condvar)>,
    running: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut buf = Vec::<u8>::with_capacity(256 * 1024);
        let mut chunk = [0u8; 32 * 1024];
        let mut scanned = 0;
        while running.load(Ordering::SeqCst) {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(jpeg_bytes) = take_latest_jpeg(&mut buf, &mut scanned) {
                        let pts_ms = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis() as u64;
                        let frame = CapturedJpegFrame {
                            src_width,
                            src_height,
                            enc_width,
                            enc_height,
                            pts_ms,
                            jpeg_bytes,
                        };
                        let (lock, cvar) = &*latest_frame;
                        if let Ok(mut guard) = lock.lock() {
                            *guard = Some(frame);
                            cvar.notify_all();
                        }
                    }
                }
                Err(_) => break,
            }
        }
        running.store(false, Ordering::SeqCst);
        let (_, cvar) = &*latest_frame;
        cvar.notify_all();
    });
}

// A large frame arrives in many pipe reads. Scan each byte once, retaining
// one byte of overlap so either marker can straddle a read boundary.
fn take_latest_jpeg(buf: &mut Vec<u8>, scanned: &mut usize) -> Option<Vec<u8>> {
    let mut newest = None;
    loop {
        if *scanned == 0 {
            let Some(soi) = find_marker(buf, 0xff, 0xd8) else {
                let keep = usize::from(buf.last() == Some(&0xff));
                buf.drain(..buf.len() - keep);
                break;
            };
            buf.drain(..soi);
            *scanned = 2;
        }
        let Some(eoi) = find_marker(&buf[*scanned..], 0xff, 0xd9) else {
            *scanned = 2.max(buf.len() - 1);
            if buf.len() > 8 * 1024 * 1024 {
                buf.clear();
                *scanned = 0;
            }
            break;
        };
        let end = *scanned + eoi + 2;
        newest = Some(buf.drain(..end).collect());
        *scanned = 0;
    }
    newest
}

fn find_marker(haystack: &[u8], b0: u8, b1: u8) -> Option<usize> {
    haystack.windows(2).position(|w| w[0] == b0 && w[1] == b1)
}

async fn portal_call_with_response<B: serde::Serialize + zbus::zvariant::DynamicType>(
    conn: &Connection,
    iface: &str,
    method: &str,
    body: &B,
) -> Result<(u32, HashMap<String, OwnedValue>), String> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(IFACE_REQUEST)
        .and_then(|b| b.member("Response"))
        .map_err(|e| format!("invalid match rule: {e}"))?
        .build();
    let mut stream = MessageStream::for_match_rule(rule, conn, Some(16))
        .await
        .map_err(|e| format!("D-Bus signal subscribe failed: {e}"))?;

    let reply = conn
        .call_method(Some(PORTAL_BUS), PORTAL_PATH, Some(iface), method, body)
        .await
        .map_err(|e| format!("Portal {iface}.{method} failed: {e}"))?;
    let req_path: OwnedObjectPath = reply
        .body()
        .deserialize()
        .map_err(|e| format!("Portal {iface}.{method} reply parse failed: {e}"))?;

    let wait_res = tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(msg_res) = stream.next().await {
            let msg = msg_res.map_err(|e| format!("D-Bus signal error: {e}"))?;
            if msg.header().path().map(|p| p.as_str()) == Some(req_path.as_str()) {
                let (code, results): (u32, HashMap<String, OwnedValue>) = msg
                    .body()
                    .deserialize()
                    .map_err(|e| format!("Portal Response decode failed: {e}"))?;
                return Ok::<_, String>((code, results));
            }
        }
        Err("D-Bus signal stream ended before Portal Response".to_string())
    })
    .await;

    match wait_res {
        Ok(res) => res,
        Err(_) => Err(format!(
            "Timed out waiting for Portal {iface}.{method} response"
        )),
    }
}

fn extract_string(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let v = map.get(key)?;
    String::try_from(v.clone()).ok()
}

fn extract_stream_info(
    map: &HashMap<String, OwnedValue>,
) -> Option<(u32, Option<u32>, Option<u32>)> {
    let streams_val = map.get("streams")?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> =
        Vec::try_from(streams_val.clone()).ok()?;
    let (node_id, props) = streams.into_iter().next()?;
    let mut width = None;
    let mut height = None;
    if let Some(size_val) = props.get("size") {
        if let Ok((w, h)) = <(i32, i32)>::try_from(size_val.clone()) {
            if w > 0 && h > 0 {
                width = Some(w as u32);
                height = Some(h as u32);
            }
        } else if let Ok((w, h)) = <(u32, u32)>::try_from(size_val.clone()) {
            if w > 0 && h > 0 {
                width = Some(w);
                height = Some(h);
            }
        }
    }
    Some((node_id, width, height))
}

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn has_saved_restore_token(scope: SessionScope, restore_store_path: &std::path::Path) -> bool {
    let desk_env =
        DesktopEnvironment::from_xdg_desktop(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref());
    let local_user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
    let restore_key = RestoreTokenKey::new(local_user, desk_env, scope);
    FileRestoreTokenStore::open(restore_store_path.to_path_buf())
        .ok()
        .and_then(|s| s.get(&restore_key))
        .is_some()
}

pub fn clear_saved_restore_tokens(restore_store_path: &std::path::Path) -> Result<(), String> {
    let mut store = FileRestoreTokenStore::open(restore_store_path.to_path_buf())?;
    store.clear_all()
}

pub async fn preauthorize_portal(
    scope: SessionScope,
    restore_store_path: PathBuf,
) -> Result<bool, String> {
    let conn = Connection::session()
        .await
        .map_err(|e| format!("D-Bus session connect failed: {e}"))?;
    let (session_path, _start_res, token_saved) =
        WaylandLiveSession::open_portal_session(&conn, scope, Some(&restore_store_path)).await?;
    let _ = conn
        .call_method(
            Some(PORTAL_BUS),
            session_path.as_str(),
            Some(IFACE_SESSION),
            "Close",
            &(),
        )
        .await;
    Ok(token_saved)
}

fn unique_token(prefix: &str) -> String {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}_{}_{:x}", seq, nanos & 0xFFFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::{
        build_gst_pipeline_args, build_select_devices_opts, build_select_sources_opts,
        portal_session_interface, IFACE_REMOTE_DESKTOP, IFACE_SCREEN_CAST,
    };
    #[test]
    fn jpeg_reader_handles_split_markers_and_drops_superseded_frames() {
        let mut bytes = vec![7, 0xff];
        let mut scanned = 0;
        assert_eq!(super::take_latest_jpeg(&mut bytes, &mut scanned), None);
        bytes.extend([0xd8, 1, 2, 0xff]);
        assert_eq!(super::take_latest_jpeg(&mut bytes, &mut scanned), None);
        assert_eq!(scanned, 4);
        bytes.extend([0xd9, 0xff, 0xd8, 3, 0xff, 0xd9, 0xff, 0xd8]);
        assert_eq!(
            super::take_latest_jpeg(&mut bytes, &mut scanned),
            Some(vec![0xff, 0xd8, 3, 0xff, 0xd9])
        );
        bytes.extend([4, 0xff, 0xd9]);
        assert_eq!(
            super::take_latest_jpeg(&mut bytes, &mut scanned),
            Some(vec![0xff, 0xd8, 4, 0xff, 0xd9])
        );
        assert!(bytes.is_empty());
    }

    use novadesk_domain::SessionScope;

    #[test]
    fn raw_pipeline_produces_fixed_size_bgra_without_jpeg_transcoding() {
        let scaled = super::pipeline_args(17, 42, 1281, 721, None, true).join(" ");
        assert!(
            scaled.contains("videoscale method=0 ! video/x-raw,format=BGRA,width=1280,height=720,pixel-aspect-ratio=1/1 ! fdsink")
        );
        assert!(!scaled.contains("jpegenc"));

        let native = super::pipeline_args(17, 42, 1920, 1080, None, false).join(" ");
        assert!(!native.contains("videoscale"));
        assert!(
            native.contains("videoconvert n-threads=4 ! video/x-raw,format=BGRA,width=1920,height=1080,pixel-aspect-ratio=1/1 ! fdsink")
        );
    }

    #[test]
    fn gst_pipeline_forces_system_memory_i420_and_keepalive() {
        let args = build_gst_pipeline_args(17, 42, 1281, 721, 80);
        let joined = args.join(" ");
        assert!(joined.contains(
            "pipewiresrc fd=17 path=42 do-timestamp=true keepalive-time=1000 max-buffers=2"
        ));
        assert!(joined.contains(
            "! video/x-raw ! queue max-size-buffers=1 leaky=downstream ! videorate drop-only=true max-rate=60 ! videoconvert n-threads=4 ! videoscale method=0 !"
        ));
        assert!(
            joined.contains("video/x-raw,format=I420,width=1280,height=720,pixel-aspect-ratio=1/1")
        );
        assert!(joined.contains("jpegenc quality=80 ! fdsink fd=1 sync=false"));
        assert!(!joined.contains("always-copy"));
    }

    #[test]
    fn control_session_uses_remote_desktop_and_omits_persist_from_select_sources() {
        assert_eq!(
            portal_session_interface(SessionScope::Control),
            IFACE_REMOTE_DESKTOP
        );
        let dev_opts = build_select_devices_opts("t_dev", true, Some("tok-1"));
        assert!(dev_opts.contains_key("persist_mode"));
        assert!(dev_opts.contains_key("restore_token"));

        let src_opts =
            build_select_sources_opts("t_src", SessionScope::Control, true, true, Some("tok-1"));
        assert!(src_opts.contains_key("cursor_mode"));
        assert!(!src_opts.contains_key("persist_mode"));
        assert!(!src_opts.contains_key("restore_token"));
    }

    #[test]
    fn view_only_session_uses_screen_cast_and_persists_in_select_sources() {
        assert_eq!(
            portal_session_interface(SessionScope::ViewOnly),
            IFACE_SCREEN_CAST
        );
        let src_opts =
            build_select_sources_opts("t_src", SessionScope::ViewOnly, true, true, Some("tok-2"));
        assert!(src_opts.contains_key("cursor_mode"));
        assert!(src_opts.contains_key("persist_mode"));
        assert!(src_opts.contains_key("restore_token"));
    }

    #[test]
    fn fallback_builders_strip_optional_portal_fields() {
        let dev_opts = build_select_devices_opts("t_dev", false, None);
        assert!(!dev_opts.contains_key("persist_mode"));
        assert!(!dev_opts.contains_key("restore_token"));

        let src_opts =
            build_select_sources_opts("t_src", SessionScope::ViewOnly, false, false, None);
        assert!(!src_opts.contains_key("cursor_mode"));
        assert!(!src_opts.contains_key("persist_mode"));
        assert!(!src_opts.contains_key("restore_token"));
    }
}
