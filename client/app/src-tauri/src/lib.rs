pub mod clipboard;
pub mod config;
mod desktop;
pub mod engine;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod hardware;
pub mod host_runtime;
mod presence;
mod stream;
mod system_login;

use crate::config::VideoQuality;
use crate::engine::{AppState, ClientSnapshot};
use novadesk_domain::{EndReason, RemoteInputEvent, ScaleMode, SessionScope};
use novadesk_platform_android::Orientation;
use std::sync::Arc;
#[cfg(desktop)]
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
#[cfg(desktop)]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;
use tauri::{ipc::Channel, ipc::InvokeResponseBody, AppHandle, State};

#[tauri::command]
fn get_snapshot(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.get_snapshot_sync()
}

#[tauri::command]
fn update_server_config(
    state: State<'_, Arc<AppState>>,
    signal_url: String,
    local_device_id: Option<String>,
) -> Result<ClientSnapshot, String> {
    state.update_server_config_sync(&signal_url, local_device_id.as_deref())
}

#[tauri::command]
fn reconnect_signal(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.reconnect_signal_sync()
}

#[tauri::command]
fn save_device(
    state: State<'_, Arc<AppState>>,
    device_id: String,
    alias: String,
) -> Result<ClientSnapshot, String> {
    state.save_device_sync(&device_id, &alias)
}

#[tauri::command]
fn remove_device(
    state: State<'_, Arc<AppState>>,
    device_id: String,
    recent: Option<bool>,
) -> Result<ClientSnapshot, String> {
    state.remove_device_sync(&device_id, recent.unwrap_or(false))
}

#[tauri::command]
async fn check_desktop(
    state: State<'_, Arc<AppState>>,
    session_id: String,
) -> Result<String, String> {
    state.check_desktop(session_id).await
}

#[tauri::command]
async fn start_call(
    state: State<'_, Arc<AppState>>,
    peer_id: String,
    scope: SessionScope,
    access_password: Option<String>,
) -> Result<ClientSnapshot, String> {
    state
        .start_call_async(peer_id, scope, access_password)
        .await
}

#[tauri::command]
async fn accept_call(
    state: State<'_, Arc<AppState>>,
    session_id: String,
    granted_scope: SessionScope,
) -> Result<ClientSnapshot, String> {
    state.accept_call_async(session_id, granted_scope).await
}

#[tauri::command]
async fn reject_call(
    state: State<'_, Arc<AppState>>,
    session_id: String,
) -> Result<ClientSnapshot, String> {
    state.reject_call_async(session_id).await
}

#[cfg(desktop)]
#[tauri::command]
async fn share_action(
    state: State<'_, Arc<AppState>>,
    session_id: String,
    action: engine::share::Action,
    id: String,
    text: Option<String>,
) -> Result<engine::share::Status, String> {
    state.share_action(session_id, action, id, text).await
}

#[cfg(not(desktop))]
#[tauri::command]
fn share_action() -> Result<(), String> {
    Err("unsupported".into())
}

#[tauri::command]
async fn revoke_control(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.revoke_control_async().await
}

#[tauri::command]
async fn end_session(
    state: State<'_, Arc<AppState>>,
    reason: Option<EndReason>,
) -> Result<ClientSnapshot, String> {
    state
        .end_session_async(reason.unwrap_or(EndReason::UserEnded))
        .await
}

#[tauri::command]
fn reset_session(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.reset_session_sync()
}

#[tauri::command]
fn set_decoder_available(state: State<'_, Arc<AppState>>, available: bool) {
    state.set_decoder_available(available);
}

#[tauri::command]
fn set_active_display(state: State<'_, Arc<AppState>>, monitor_id: u32) {
    state.set_active_display(monitor_id);
}

#[tauri::command]
fn request_keyframe(state: State<'_, Arc<AppState>>) {
    state.request_keyframe();
}

#[tauri::command]
fn set_clipboard_sync(
    state: State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<ClientSnapshot, String> {
    state.set_clipboard_sync_sync(enabled)
}

#[cfg(desktop)]
#[tauri::command]
fn set_audio(
    state: State<'_, Arc<AppState>>,
    session_id: String,
    enabled: bool,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), String> {
    state.set_audio(session_id, enabled, Some(channel))
}

#[cfg(not(desktop))]
#[tauri::command]
fn set_audio() -> Result<(), String> {
    Err("unsupported".into())
}

#[tauri::command]
fn attach_video_channel(
    state: State<'_, Arc<AppState>>,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), String> {
    state.attach_video_channel_sync(channel)
}

#[tauri::command]
fn detach_video_channel(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.detach_video_channel_sync()
}

#[tauri::command]
fn send_remote_input(
    state: State<'_, Arc<AppState>>,
    event: RemoteInputEvent,
) -> Result<(), String> {
    state.send_remote_input_sync(event)
}

#[tauri::command]
fn send_soft_keyboard_text(
    state: State<'_, Arc<AppState>>,
    text: String,
) -> Result<ClientSnapshot, String> {
    state.send_soft_keyboard_text_sync(&text)
}

#[tauri::command]
fn release_all_inputs(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.release_all_inputs_sync()
}

#[tauri::command]
fn set_scale_mode(
    state: State<'_, Arc<AppState>>,
    mode: ScaleMode,
) -> Result<ClientSnapshot, String> {
    state.set_scale_mode_sync(mode)
}

#[tauri::command]
fn set_video_quality(
    state: State<'_, Arc<AppState>>,
    quality: VideoQuality,
) -> Result<ClientSnapshot, String> {
    state.set_video_quality_sync(quality)
}

#[tauri::command]
fn set_viewport_transform(
    state: State<'_, Arc<AppState>>,
    orientation: Orientation,
    zoom: f64,
) -> Result<ClientSnapshot, String> {
    state.set_viewport_transform_sync(orientation, zoom)
}

#[tauri::command]
fn trigger_app_background(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.trigger_app_background_sync()
}

#[tauri::command]
fn trigger_app_resume(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.trigger_app_resume_sync()
}

#[tauri::command]
fn set_close_to_tray(
    state: State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<ClientSnapshot, String> {
    state.set_close_to_tray_sync(enabled)
}

#[tauri::command]
fn set_start_minimized(
    state: State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<ClientSnapshot, String> {
    state.set_start_minimized_sync(enabled)
}

#[tauri::command]
fn trust_peer(
    state: State<'_, Arc<AppState>>,
    peer_id: String,
    trusted: bool,
) -> Result<ClientSnapshot, String> {
    state.trust_peer_sync(&peer_id, trusted)
}

#[tauri::command]
async fn presence_service_status() -> Result<&'static str, String> {
    tauri::async_runtime::spawn_blocking(presence::status)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn wayland_portal_status(
    state: State<'_, Arc<AppState>>,
) -> Result<engine::WaylandPortalStatus, String> {
    let app = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || app.wayland_portal_status_sync())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn preauthorize_wayland(
    state: State<'_, Arc<AppState>>,
    scope: SessionScope,
) -> Result<engine::WaylandPortalStatus, String> {
    state.preauthorize_wayland_async(scope).await
}

#[tauri::command]
fn clear_wayland_tokens(
    state: State<'_, Arc<AppState>>,
) -> Result<engine::WaylandPortalStatus, String> {
    state.clear_wayland_tokens_sync()
}

#[tauri::command]
fn set_locale(state: State<'_, Arc<AppState>>, locale: String) -> Result<ClientSnapshot, String> {
    state.set_locale_sync(&locale)
}

#[tauri::command]
fn refresh_one_time_password(state: State<'_, Arc<AppState>>) -> Result<ClientSnapshot, String> {
    state.refresh_one_time_password_sync()
}

#[tauri::command]
fn update_host_auth_config(
    state: State<'_, Arc<AppState>>,
    one_time_password_enabled: bool,
    require_password: bool,
    permanent_password: Option<String>,
    clear_permanent_password: bool,
    unattended: Option<config::Unattended>,
) -> Result<ClientSnapshot, String> {
    state.update_host_auth_config_sync(
        one_time_password_enabled,
        require_password,
        permanent_password.as_deref(),
        clear_permanent_password,
        unattended,
    )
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
async fn open_remote_window(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    #[cfg(desktop)]
    {
        let (peer, locale) = state
            .get_snapshot_sync()
            .map(|s| {
                let p = match s.session {
                    novadesk_domain::SessionState::Active { peer_id, .. } => peer_id.to_string(),
                    novadesk_domain::SessionState::Calling { peer_id, .. } => peer_id.to_string(),
                    _ => String::new(),
                };
                (p, s.locale)
            })
            .unwrap_or_else(|_| (String::new(), "zh-CN".to_string()));
        let title = if locale.starts_with("en") {
            if peer.is_empty() {
                "NovaDesk · Remote Desktop".to_string()
            } else {
                format!("NovaDesk · Remote {peer}")
            }
        } else if peer.is_empty() {
            "NovaDesk · 远程控制".to_string()
        } else {
            format!("NovaDesk · 远程控制 {peer}")
        };
        open_remote_viewer_window(&app, &title)?;
    }
    #[cfg(not(desktop))]
    let _ = (app, state);
    Ok(())
}

#[tauri::command]
fn close_remote_window(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let _ = state.release_all_inputs_sync();
    #[cfg(desktop)]
    close_remote_viewer_window(&app);
    #[cfg(not(desktop))]
    let _ = app;
    Ok(())
}

#[tauri::command]
async fn quit_app(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.mark_quitting();
    let _ = state.release_all_inputs_sync();
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        state.end_session_async(EndReason::UserEnded),
    )
    .await;
    app.exit(0);
    Ok(())
}

#[cfg(desktop)]
fn tray_labels(
    locale: &str,
    online: bool,
) -> (&'static str, &'static str, &'static str, &'static str) {
    if locale.starts_with("en") {
        (
            if online {
                "NovaDesk · Online"
            } else {
                "NovaDesk · Offline"
            },
            "Show NovaDesk",
            "Hide to Tray",
            "Quit NovaDesk",
        )
    } else {
        (
            if online {
                "NovaDesk · 在线"
            } else {
                "NovaDesk · 离线"
            },
            "显示主窗口",
            "隐藏到托盘",
            "退出 NovaDesk",
        )
    }
}

#[cfg(desktop)]
fn build_tray_menu(app: &AppHandle, locale: &str, online: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let (status_lbl, show_lbl, hide_lbl, quit_lbl) = tray_labels(locale, online);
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
pub fn refresh_tray_menu(app: &AppHandle, locale: &str, online: bool) {
    use std::sync::{Mutex, OnceLock};
    static LAST_TRAY_STATE: OnceLock<Mutex<Option<(String, bool)>>> = OnceLock::new();
    let cache = LAST_TRAY_STATE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cache.lock() {
        if guard.as_ref().is_some_and(|(prev_locale, prev_online)| {
            prev_locale == locale && *prev_online == online
        }) {
            return;
        }
        *guard = Some((locale.to_string(), online));
    }
    if let Some(tray) = app.tray_by_id("novadesk-tray") {
        if let Ok(menu) = build_tray_menu(app, locale, online) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

#[cfg(desktop)]
pub fn restore_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[cfg(desktop)]
pub fn open_remote_viewer_window(app: &AppHandle, title: &str) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("remote-viewer") {
        let _ = win.set_title(title);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(
        app,
        "remote-viewer",
        tauri::WebviewUrl::App("index.html?view=remote".into()),
    )
    .title(title)
    .decorations(false)
    .inner_size(1200.0, 760.0)
    .min_inner_size(640.0, 420.0)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(desktop)]
pub fn close_remote_viewer_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("remote-viewer") {
        let _ = win.close();
    }
}

#[cfg(desktop)]
fn setup_system_tray(app: &tauri::App, initial_locale: &str) -> tauri::Result<()> {
    let menu = build_tray_menu(app.handle(), initial_locale, false)?;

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
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    let state = Arc::clone(&state);
                    let app_clone = app.clone();
                    state.mark_quitting();
                    let _ = state.release_all_inputs_sync();
                    tauri::async_runtime::spawn(async move {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_millis(500),
                            state.end_session_async(EndReason::UserEnded),
                        )
                        .await;
                        app_clone.exit(0);
                    });
                } else {
                    app.exit(0);
                }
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

#[tauri::command]
async fn system_login_status() -> Result<&'static str, String> {
    tauri::async_runtime::spawn_blocking(system_login::status)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn system_login_settings() -> Result<(), &'static str> {
    system_login::settings()
}

#[tauri::command]
fn connect_system_login(host: String, port: u16) -> Result<(), &'static str> {
    system_login::connect(&host, port)
}

#[tauri::command]
fn login_startup(app: AppHandle, enabled: Option<bool>) -> Result<bool, String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        let manager = app.autolaunch();
        if let Some(on) = enabled {
            if on {
                manager.enable()
            } else {
                manager.disable()
            }
            .map_err(|e| e.to_string())?;
        }
        manager.is_enabled().map_err(|e| e.to_string())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, enabled);
        Err("Desktop only".into())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(
        tauri_plugin_autostart::Builder::new()
            .args(["--minimized"])
            .build(),
    );
    builder
        .setup(|app| {
            let config_dir = app.path().app_config_dir().ok();
            let engine = Arc::new(AppState::new_with_path(config_dir));
            let initial_locale = engine
                .get_snapshot_sync()
                .map(|s| s.locale)
                .unwrap_or_else(|_| "zh-CN".to_string());
            #[cfg(desktop)]
            {
                setup_system_tray(app, &initial_locale)?;
                let launch_minimized = std::env::args()
                    .any(|arg| arg == "--minimized" || arg == "--background")
                    || (engine.start_minimized_enabled() && engine.close_to_tray_enabled());
                if launch_minimized {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                    }
                }
            }
            #[cfg(not(desktop))]
            let _ = initial_locale;

            engine.start(app.handle().clone());
            app.manage(engine);
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "remote-viewer" {
                    if let Some(state) = window.app_handle().try_state::<Arc<AppState>>() {
                        state.stop_listening();
                        let _ = state.release_all_inputs_sync();
                    }
                } else if window.label() == "main" {
                    if let Some(state) = window.app_handle().try_state::<Arc<AppState>>() {
                        if !state.is_quitting() && state.close_to_tray_enabled() {
                            api.prevent_close();
                            let _ = window.hide();
                        }
                    }
                }
            }
            #[cfg(not(desktop))]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            update_server_config,
            reconnect_signal,
            save_device,
            remove_device,
            check_desktop,
            start_call,
            accept_call,
            reject_call,
            share_action,
            revoke_control,
            end_session,
            reset_session,
            set_audio,
            attach_video_channel,
            detach_video_channel,
            set_decoder_available,
            set_active_display,
            request_keyframe,
            set_clipboard_sync,
            send_remote_input,
            send_soft_keyboard_text,
            release_all_inputs,
            set_scale_mode,
            set_video_quality,
            set_viewport_transform,
            trigger_app_background,
            trigger_app_resume,
            system_login_status,
            system_login_settings,
            connect_system_login,
            login_startup,
            set_close_to_tray,
            set_start_minimized,
            trust_peer,
            presence_service_status,
            wayland_portal_status,
            preauthorize_wayland,
            clear_wayland_tokens,
            set_locale,
            refresh_one_time_password,
            update_host_auth_config,
            hide_to_tray,
            open_remote_window,
            close_remote_window,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("error while running NovaDesk Tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_locale_quality_and_offline_input_guards() {
        let state = AppState::new();
        let snap = state.get_snapshot_sync().unwrap();
        assert_eq!(snap.locale, "zh-CN");
        assert_eq!(snap.local_device_id.len(), 9);
        assert_eq!(snap.close_to_tray, cfg!(not(target_os = "android")));
        assert!(!snap.online);

        let snap = state.set_locale_sync("en-US").unwrap();
        assert_eq!(snap.locale, "en-US");
        assert!(state.set_locale_sync("fr-FR").is_err());

        let snap = state.set_video_quality_sync(VideoQuality::Sharp).unwrap();
        assert_eq!(snap.video_quality, VideoQuality::Sharp);

        let snap = state.set_scale_mode_sync(ScaleMode::Actual).unwrap();
        assert_eq!(snap.scale_mode, ScaleMode::Actual);

        let snap = state.save_device_sync("123456789", "Home Desktop").unwrap();
        assert_eq!(snap.saved_devices.len(), 1);
        assert_eq!(snap.saved_devices[0].alias, "Home Desktop");

        let snap = state.remove_device_sync("123456789", false).unwrap();
        assert!(snap.saved_devices.is_empty());

        // Remote input and soft keyboard must reject when not in an active control session
        assert!(state
            .send_remote_input_sync(RemoteInputEvent::ReleaseAll)
            .is_err());
        assert!(state.send_soft_keyboard_text_sync("abc").is_err());

        let snap = state.set_close_to_tray_sync(false).unwrap();
        assert!(!snap.close_to_tray);
        assert!(!state.close_to_tray_enabled());

        assert!(!state.is_quitting());
        state.mark_quitting();
        assert!(state.is_quitting());
    }
}
