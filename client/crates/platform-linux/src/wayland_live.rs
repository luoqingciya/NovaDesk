use crate::portal::{
    DesktopEnvironment, FileRestoreTokenStore, RestoreTokenKey, RestoreTokenStore,
};
use futures_util::StreamExt;
use novadesk_domain::{
    vk_to_evdev_keycode, DisplayTopology, MonitorGeometry, PointerButton, RemoteInputEvent,
    SessionScope,
};
use novadesk_media::codec::JpegVideoPacket;
use std::collections::HashMap;
use std::io::Read;
use std::os::fd::{AsRawFd, OwnedFd as StdOwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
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

/// Live Wayland host session using `org.freedesktop.portal.{RemoteDesktop,ScreenCast}` +
/// `gst-launch-1.0 pipewiresrc` for real screen streaming and input injection.
pub struct WaylandLiveSession {
    conn: Connection,
    session_path: OwnedObjectPath,
    node_id: u32,
    src_width: u32,
    src_height: u32,
    scope: SessionScope,
    latest_frame: Arc<(Mutex<Option<CapturedJpegFrame>>, Condvar)>,
    running: Arc<AtomicBool>,
    gst_child: Mutex<Option<Child>>,
    _pw_fd: StdOwnedFd,
}

impl WaylandLiveSession {
    pub async fn start(
        scope: SessionScope,
        max_width: u32,
        quality: u8,
        restore_store_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        let conn = Connection::session()
            .await
            .map_err(|e| format!("D-Bus session connect failed: {e}"))?;

        let desk_env = DesktopEnvironment::from_xdg_desktop(
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
        );
        let local_user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        let restore_key = RestoreTokenKey::new(local_user, desk_env, scope);

        let mut token_store = restore_store_path
            .as_ref()
            .and_then(|p| FileRestoreTokenStore::open(p.clone()).ok());
        let saved_token = token_store.as_ref().and_then(|s| s.get(&restore_key));

        let session_token = unique_token("nvds");
        let create_req_token = unique_token("nvdcr");
        let mut create_opts: HashMap<&str, Value<'_>> = HashMap::new();
        create_opts.insert("handle_token", Value::from(create_req_token.as_str()));
        create_opts.insert("session_handle_token", Value::from(session_token.as_str()));

        let (_code, create_res) = portal_call_with_response(
            &conn,
            IFACE_REMOTE_DESKTOP,
            "CreateSession",
            &(create_opts,),
        )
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
            let mut dev_opts: HashMap<&str, Value<'_>> = HashMap::new();
            dev_opts.insert("handle_token", Value::from(dev_token.as_str()));
            dev_opts.insert("types", Value::from(3u32)); // KEYBOARD (1) | POINTER (2)
            dev_opts.insert("persist_mode", Value::from(2u32));
            if let Some(tok) = &saved_token {
                dev_opts.insert("restore_token", Value::from(tok.as_str()));
            }
            let (code, _) = portal_call_with_response(
                &conn,
                IFACE_REMOTE_DESKTOP,
                "SelectDevices",
                &(&session_path, dev_opts),
            )
            .await?;
            if code != 0 {
                return Err(format!(
                    "Portal SelectDevices cancelled/denied (code {code})"
                ));
            }
        }

        // Select monitor ScreenCast source
        let src_token = unique_token("nvdsrc");
        let mut src_opts: HashMap<&str, Value<'_>> = HashMap::new();
        src_opts.insert("handle_token", Value::from(src_token.as_str()));
        src_opts.insert("types", Value::from(1u32)); // MONITOR
        src_opts.insert("multiple", Value::from(false));
        src_opts.insert("cursor_mode", Value::from(2u32)); // Embedded cursor
        src_opts.insert("persist_mode", Value::from(2u32));
        if scope == SessionScope::ViewOnly {
            if let Some(tok) = &saved_token {
                src_opts.insert("restore_token", Value::from(tok.as_str()));
            }
        }
        let (src_code, _) = portal_call_with_response(
            &conn,
            IFACE_SCREEN_CAST,
            "SelectSources",
            &(&session_path, src_opts),
        )
        .await?;
        if src_code != 0 {
            return Err(format!("Portal SelectSources failed (code {src_code})"));
        }

        // Start session (prompts user via GNOME/KDE system dialog or restores token)
        let start_token = unique_token("nvdst");
        let mut start_opts: HashMap<&str, Value<'_>> = HashMap::new();
        start_opts.insert("handle_token", Value::from(start_token.as_str()));
        let (start_code, start_res) = portal_call_with_response(
            &conn,
            IFACE_REMOTE_DESKTOP,
            "Start",
            &(&session_path, "", start_opts),
        )
        .await?;
        if start_code != 0 {
            if let Some(store) = &mut token_store {
                let _ = store.remove(&restore_key);
            }
            return Err(format!(
                "User cancelled or denied Wayland screen sharing (code {start_code})"
            ));
        }

        if let Some(new_tok) = extract_string(&start_res, "restore_token") {
            if let Some(store) = &mut token_store {
                let _ = store.put(restore_key, new_tok);
            }
        }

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
            (max_width & !1, scaled_h & !1)
        } else {
            (src_width, src_height)
        };

        let gst_caps = format!("video/x-raw,width={enc_width},height={enc_height}");
        let q_clamped = quality.clamp(30, 95);

        let mut cmd = Command::new("gst-launch-1.0");
        cmd.arg("-q")
            .arg("pipewiresrc")
            .arg(format!("fd={raw_pw_fd}"))
            .arg(format!("path={node_id}"))
            .arg("do-timestamp=true")
            .arg("always-copy=true")
            .arg("!")
            .arg("videoconvert")
            .arg("!")
            .arg("videoscale")
            .arg("!")
            .arg(gst_caps)
            .arg("!")
            .arg("jpegenc")
            .arg(format!("quality={q_clamped}"))
            .arg("!")
            .arg("fdsink")
            .arg("fd=1")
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

        let latest_frame = Arc::new((Mutex::new(None), Condvar::new()));
        let running = Arc::new(AtomicBool::new(true));

        spawn_jpeg_reader(
            stdout,
            src_width,
            src_height,
            enc_width,
            enc_height,
            Arc::clone(&latest_frame),
            Arc::clone(&running),
        );

        Ok(Self {
            conn,
            session_path,
            node_id,
            src_width,
            src_height,
            scope,
            latest_frame,
            running,
            gst_child: Mutex::new(Some(child)),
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

    pub fn next_encoded_packet(&self, timeout: Duration) -> Result<Vec<u8>, String> {
        let (lock, cvar) = &*self.latest_frame;
        let mut guard = lock.lock().map_err(|_| "wayland frame lock poisoned")?;
        if guard.is_none() && self.running.load(Ordering::SeqCst) {
            let (g, _) = cvar
                .wait_timeout(guard, timeout)
                .map_err(|_| "wayland frame wait poisoned")?;
            guard = g;
        }
        let frame = guard
            .take()
            .ok_or_else(|| "no PipeWire frame received yet".to_string())?;
        JpegVideoPacket::wrap_jpeg(
            frame.src_width,
            frame.src_height,
            frame.enc_width,
            frame.enc_height,
            frame.pts_ms,
            &frame.jpeg_bytes,
        )
        .map_err(|e| e.to_string())
    }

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
                    let state: u32 = if *pressed { 1 } else { 0 };
                    self.conn
                        .call_method(
                            Some(PORTAL_BUS),
                            PORTAL_PATH,
                            Some(IFACE_REMOTE_DESKTOP),
                            "NotifyKeyboardKeycode",
                            &(&self.session_path, &empty_opts, evdev as i32, state),
                        )
                        .await
                        .map_err(|e| format!("Portal NotifyKeyboardKeycode failed: {e}"))?;
                }
            }
            RemoteInputEvent::ReleaseAll => {}
        }
        Ok(())
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        let (_, cvar) = &*self.latest_frame;
        cvar.notify_all();
        if let Ok(mut guard) = self.gst_child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let conn = self.conn.clone();
        let path = self.session_path.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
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
        while running.load(Ordering::SeqCst) {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    // Extract all complete SOI..EOI JPEG frames currently buffered, keeping the latest.
                    let mut newest_jpeg: Option<Vec<u8>> = None;
                    while let Some(soi) = find_marker(&buf, 0xFF, 0xD8) {
                        if soi > 0 {
                            buf.drain(..soi);
                        }
                        if let Some(eoi) = find_marker(&buf[2..], 0xFF, 0xD9) {
                            let end = 2 + eoi + 2;
                            newest_jpeg = Some(buf.drain(..end).collect());
                        } else {
                            break;
                        }
                    }
                    if buf.len() > 8 * 1024 * 1024 {
                        buf.clear();
                    }
                    if let Some(jpeg_bytes) = newest_jpeg {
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
        }
    }
    Some((node_id, width, height))
}

fn unique_token(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}_{:x}", nanos & 0xFFFF_FFFF_FFFF)
}
