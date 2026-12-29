import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { ClientSnapshot } from "../types/session";
import type {
  ClientBridge,
  DesktopStatus,
  LoginStatus,
  PresenceServiceStatus,
  ShareStatus,
  WaylandPortalStatus,
} from "./types";
import { decodeVideoFrameBuffer, toContiguousBytes } from "./wire";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function createTauriBridge(): ClientBridge {
  return {
    isNativeDesktopWindow: true,
    systemLoginStatus: () => invoke<LoginStatus>("system_login_status"),
    systemLoginSettings: () => invoke<void>("system_login_settings"),
    connectSystemLogin: (host, port) => invoke<void>("connect_system_login", { host, port }),
    presenceServiceStatus: () => invoke<PresenceServiceStatus>("presence_service_status"),
    waylandPortalStatus: () => invoke<WaylandPortalStatus>("wayland_portal_status"),
    preauthorizeWayland: (scope) => invoke<WaylandPortalStatus>("preauthorize_wayland", { scope }),
    clearWaylandTokens: () => invoke<WaylandPortalStatus>("clear_wayland_tokens"),
    trustPeer: (peerId, trusted) => invoke<ClientSnapshot>("trust_peer", { peerId, trusted }),
    setDecoderAvailable: (available) => invoke<void>("set_decoder_available", { available }),
    setActiveDisplay: (monitorId) => invoke<void>("set_active_display", { monitorId }),
    requestKeyframe: () => invoke<void>("request_keyframe"),
    setClipboardSync: (enabled) => invoke<ClientSnapshot>("set_clipboard_sync", { enabled }),
    loginStartup: (enabled) => invoke<boolean>("login_startup", { enabled: enabled ?? null }),
    getSnapshot: () => invoke<ClientSnapshot>("get_snapshot"),
    updateServerConfig: (signalUrl, localDeviceId) =>
      invoke<ClientSnapshot>("update_server_config", {
        signalUrl,
        localDeviceId: localDeviceId ?? null,
      }),
    reconnectSignal: () => invoke<ClientSnapshot>("reconnect_signal"),
    saveDevice: (deviceId, alias) =>
      invoke<ClientSnapshot>("save_device", { deviceId, alias }),
    removeDevice: (deviceId, recent = false) =>
      invoke<ClientSnapshot>("remove_device", { deviceId, recent }),
    shareAction: (sessionId, action, id = "", text) =>
      invoke<ShareStatus>("share_action", { sessionId, action, id, text: text ?? null }),
    checkDesktop: (sessionId) => invoke<DesktopStatus>("check_desktop", { sessionId }),
    startCall: (peerId, scope, accessPassword) =>
      invoke<ClientSnapshot>("start_call", {
        peerId,
        scope,
        accessPassword: accessPassword?.trim() || null,
      }),
    refreshOneTimePassword: () =>
      invoke<ClientSnapshot>("refresh_one_time_password"),
    updateHostAuthConfig: (options) =>
      invoke<ClientSnapshot>("update_host_auth_config", {
        oneTimePasswordEnabled: options.oneTimePasswordEnabled,
        unattended: options.unattended ?? null,
        requirePassword: options.requirePassword,
        permanentPassword: options.permanentPassword?.trim() || null,
        clearPermanentPassword: Boolean(options.clearPermanentPassword),
      }),
    acceptCall: (sessionId, grantedScope) =>
      invoke<ClientSnapshot>("accept_call", { sessionId, grantedScope }),
    rejectCall: (sessionId) =>
      invoke<ClientSnapshot>("reject_call", { sessionId }),
    revokeControl: () => invoke<ClientSnapshot>("revoke_control"),
    endSession: (reason = "user_ended") =>
      invoke<ClientSnapshot>("end_session", { reason }),
    resetSession: () => invoke<ClientSnapshot>("reset_session"),
    async setAudio(sessionId, enabled, onBlock) {
      const channel = new Channel<unknown>();
      channel.onmessage = enabled && onBlock
        ? (raw) => {
            const bytes = toContiguousBytes(raw);
            if (bytes) onBlock(bytes);
          }
        : () => {};
      await invoke<void>("set_audio", { sessionId, enabled, channel });
    },
    async attachVideoChannel(onFrame) {
      const channel = new Channel<unknown>();
      let disposed = false;
      channel.onmessage = (buf) => {
        if (disposed) {
          return;
        }
        const parsed = decodeVideoFrameBuffer(buf);
        if (parsed) {
          onFrame(parsed);
        }
      };
      await invoke<void>("attach_video_channel", { channel });
      return () => {
        if (disposed) return;
        disposed = true;
        channel.onmessage = () => {};
        void invoke<void>("detach_video_channel").catch(() => {});
      };
    },
    sendRemoteInput: (event) => invoke<void>("send_remote_input", { event }),
    sendSoftKeyboardText: (text) =>
      invoke<ClientSnapshot>("send_soft_keyboard_text", { text }),
    releaseAllInputs: () => invoke<void>("release_all_inputs"),
    setScaleMode: (mode) => invoke<ClientSnapshot>("set_scale_mode", { mode }),
    setVideoQuality: (quality) =>
      invoke<ClientSnapshot>("set_video_quality", { quality }),
    setViewportTransform: (orientation, zoom) =>
      invoke<ClientSnapshot>("set_viewport_transform", { orientation, zoom }),
    triggerAppBackground: () =>
      invoke<ClientSnapshot>("trigger_app_background"),
    triggerAppResume: () => invoke<ClientSnapshot>("trigger_app_resume"),
    setCloseToTray: (enabled) =>
      invoke<ClientSnapshot>("set_close_to_tray", { enabled }),
    setStartMinimized: (enabled) =>
      invoke<ClientSnapshot>("set_start_minimized", { enabled }),
    setLocale: (locale) => invoke<ClientSnapshot>("set_locale", { locale }),
    hideToTray: () => invoke<void>("hide_to_tray"),
    openRemoteWindow: () => invoke<void>("open_remote_window"),
    closeRemoteWindow: () => invoke<void>("close_remote_window"),
    quitApp: () => invoke<void>("quit_app"),
    subscribe: (onChange) =>
      listen<ClientSnapshot>("session-state-changed", (event) => {
        onChange(event.payload);
      }),
  };
}
