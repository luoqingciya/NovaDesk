import type {
  ClientSnapshot,
  RemoteInputEvent,
  VideoFrameMessage,
} from "../types/session";
import type { ClientBridge, TestBridgeHandle } from "./types";
import { isValidDeviceId, normalizeTestSignalUrl } from "./validators";

/**
 * In-memory bridge exclusively for automated Vitest UI tests and non-Tauri browser preview.
 */
export function createTestBridge(initialCanHost = true): TestBridgeHandle {
  let seq = 1;
  let state: ClientSnapshot = {
    active_display_id: 1,
    local_device_id: initialCanHost ? "482910374" : "719283645",
    device_fingerprint: "0102-0304-0506-0708",
    signal_url: "ws://127.0.0.1:18081/ws/v1",
    signal_state: { kind: "connected" },
    online: true,
    scale_mode: "fit",
    video_quality: "balanced",
    controller_elapsed_ms: 0,
    video_stats: { width: 0, height: 0, fps: 0 },
    connection: {
      path: "disconnected",
      endpoint: null,
      fallback_reason: null,
      rtt_ms: null,
      short_auth_code: null,
    },
    mobile: {
      orientation: "portrait",
      zoom: 1.0,
      lifecycle: "foreground",
      sticky_ctrl: false,
      sticky_alt: false,
    },
    capabilities: {
      can_control: true,
      can_host: initialCanHost,
      platform: initialCanHost ? "linux" : "android",
    },
    session: { kind: "idle" },
    saved_devices: [],
    recent_devices: [],
    activity_log: ["Client initialized"],
    close_to_tray: initialCanHost,
    start_minimized: false,
    locale: "zh-CN",
    host_auth: {
      unattended: { enabled: false, allow_control: false, trusted: {} },
      known_peers: {},
      one_time_password: initialCanHost ? "A3K9M2" : "",
      one_time_password_enabled: initialCanHost,
      has_permanent_password: false,
      require_password: false,
    },
    last_reject_reason: null,
  };
  let startup = false;
  const listeners = new Set<(snapshot: ClientSnapshot) => void>();
  const videoListeners = new Set<(frame: VideoFrameMessage) => void>();
  const sentInputs: RemoteInputEvent[] = [];
  const sentCallPasswords: (string | null)[] = [];
  let otpCounter = 0;
  let openedRemoteWindowCount = 0;

  const emit = (msg?: string): ClientSnapshot => {
    if (msg) {
      state = {
        ...state,
        activity_log: [msg, ...state.activity_log].slice(0, 30),
      };
    }
    const copy = structuredClone(state);
    for (const fn of listeners) {
      fn(copy);
    }
    return copy;
  };

  const bridge: ClientBridge = {
    isNativeDesktopWindow: false,
    async systemLoginStatus() { return "unavailable"; },
    async systemLoginSettings() { throw new Error("unsupported"); },
    async connectSystemLogin() { throw new Error("unsupported"); },
    async presenceServiceStatus() { return "not_installed"; },
    async waylandPortalStatus() {
      return { is_wayland: false, control_token_saved: false, view_token_saved: false };
    },
    async preauthorizeWayland() {
      return { is_wayland: false, control_token_saved: false, view_token_saved: false };
    },
    async clearWaylandTokens() {
      return { is_wayland: false, control_token_saved: false, view_token_saved: false };
    },
    async trustPeer(peerId, trusted) {
      if (!state.capabilities.can_host) {
        throw new Error("Trusted peers are only supported on desktop hosts");
      }
      const nextTrusted = { ...state.host_auth.unattended.trusted };
      if (trusted) {
        const pin = state.host_auth.known_peers[peerId];
        if (!pin || pin.length !== 64) {
          throw new Error("Unknown device or changed public key");
        }
        nextTrusted[peerId] = pin;
      } else {
        delete nextTrusted[peerId];
      }
      state.host_auth = {
        ...state.host_auth,
        unattended: { ...state.host_auth.unattended, trusted: nextTrusted },
      };
      return emit(trusted ? `Trusted device added: ${peerId}` : `Trusted device removed: ${peerId}`);
    },
    async loginStartup(enabled) {
      startup = enabled ?? startup;
      return startup;
    },
    async getSnapshot() {
      return structuredClone(state);
    },
    async updateServerConfig(signalUrl, localDeviceId) {
      const normalized = normalizeTestSignalUrl(signalUrl);
      state.signal_url = normalized;
      if (localDeviceId && localDeviceId.trim()) {
        const cleanId = localDeviceId.replace(/\s+/g, "");
        if (!isValidDeviceId(cleanId)) {
          throw new Error("invalid device id (4-64 chars: A-Za-z0-9_-)");
        }
        state.local_device_id = cleanId;
      }
      return emit(`Server config updated -> ${normalized}`);
    },
    async reconnectSignal() {
      state.signal_state = { kind: "connected" };
      state.online = true;
      return emit(`Connected & registered at ${state.signal_url}`);
    },
    async saveDevice(deviceId, alias) {
      const cleanId = deviceId.replace(/\s+/g, "");
      if (!isValidDeviceId(cleanId)) {
        throw new Error("invalid device id");
      }
      const cleanAlias = alias.trim() || cleanId;
      const existing = state.saved_devices.find((d) => d.id === cleanId);
      if (existing) {
        existing.alias = cleanAlias;
      } else {
        state.saved_devices = [
          { id: cleanId, alias: cleanAlias, last_connected_ms: null },
          ...state.saved_devices,
        ].slice(0, 32);
      }
      return emit(`Saved device ${cleanId}`);
    },
    async removeDevice(deviceId, recent = false) {
      const key = recent ? "recent_devices" : "saved_devices";
      state[key] = state[key].filter((d) => d.id !== deviceId);
      return emit();
    },
    async shareAction() { return { phase: "idle", id: "", name: null, size: 0, done: 0, text: null }; },
    async checkDesktop() { return "waiting"; },
    async startCall(peerId, scope, accessPassword) {
      const trimmed = peerId.replace(/\s+/g, "");
      if (!isValidDeviceId(trimmed)) {
        throw new Error("invalid device id (4-64 chars: A-Za-z0-9_-)");
      }
      if (trimmed === state.local_device_id) {
        throw new Error("Cannot call local device itself");
      }
      if (!state.online) {
        throw new Error("Not connected to signaling server");
      }
      if (state.session.kind !== "idle" && state.session.kind !== "ended") {
        throw new Error("Another session is already active or calling");
      }
      const sid = `sess-${String(seq++).padStart(4, "0")}`;
      const cleanPw = accessPassword?.trim() || null;
      sentCallPasswords.push(cleanPw);
      state.last_reject_reason = null;
      state.session = {
        kind: "calling",
        session_id: sid,
        peer_id: trimmed,
        requested_scope: scope,
      };
      return emit(`Calling ${trimmed} (${scope})`);
    },
    async refreshOneTimePassword() {
      if (!state.capabilities.can_host) {
        throw new Error("One-time password is only available on host platforms");
      }
      const codes = ["K7P4R9", "M2X8N5", "V6Q3T4"];
      state.host_auth = {
        ...state.host_auth,
        one_time_password_enabled: true,
        one_time_password: codes[otpCounter++ % codes.length],
      };
      return emit("Refreshed one-time access password");
    },
    async updateHostAuthConfig(options) {
      if (!state.capabilities.can_host) {
        throw new Error("Host access passwords are only supported on desktop hosts");
      }
      const cleanPw = options.permanentPassword?.trim() ?? "";
      if (cleanPw && (cleanPw.length < 6 || cleanPw.length > 64)) {
        throw new Error("Permanent password must be 6-64 characters long");
      }
      const nextHasPerm = cleanPw
        ? true
        : options.clearPermanentPassword
          ? false
          : state.host_auth.has_permanent_password;
      const nextOtp = options.oneTimePasswordEnabled
        ? state.host_auth.one_time_password || "A3K9M2"
        : "";
      state.host_auth = {
        ...state.host_auth,
        unattended: options.unattended ?? state.host_auth.unattended,
        one_time_password: nextOtp,
        one_time_password_enabled: options.oneTimePasswordEnabled,
        has_permanent_password: nextHasPerm,
        require_password: options.requirePassword,
      };
      return emit("Updated host access password policy");
    },
    async acceptCall(sessionId, grantedScope) {
      if (state.session.kind !== "incoming" || state.session.session_id !== sessionId) {
        throw new Error("no matching incoming call");
      }
      if (state.session.requested_scope === "view_only" && grantedScope === "control") {
        throw new Error("cannot escalate granted scope beyond requested scope");
      }
      state.session = {
        kind: "active",
        session_id: sessionId,
        peer_id: state.session.peer_id,
        role: "host",
        granted_scope: grantedScope,
        input_enabled: grantedScope === "control",
      };
      state.connection = {
        path: "direct",
        endpoint: "192.168.1.42:45123",
        fallback_reason: null,
        rtt_ms: 4,
        short_auth_code: "A1B2-C3D4",
      };
      return emit(`Accepted ${sessionId} as ${grantedScope}`);
    },
    async rejectCall(sessionId) {
      if (state.session.kind !== "incoming" || state.session.session_id !== sessionId) {
        throw new Error("no matching incoming call");
      }
      state.session = {
        kind: "ended",
        session_id: sessionId,
        peer_id: state.session.peer_id,
        reason: "revoked",
      };
      state.connection = {
        path: "disconnected",
        endpoint: null,
        fallback_reason: null,
        rtt_ms: null,
        short_auth_code: null,
      };
      return emit(`Rejected ${sessionId}`);
    },
    async revokeControl() {
      if (state.session.kind !== "active") {
        throw new Error("no active session");
      }
      state.session = {
        ...state.session,
        granted_scope: "view_only",
        input_enabled: false,
      };
      return emit("Control revoked -> downgraded to view_only, inputs released");
    },
    async endSession(reason = "user_ended") {
      if (
        state.session.kind !== "calling" &&
        state.session.kind !== "incoming" &&
        state.session.kind !== "active"
      ) {
        throw new Error("no active or pending session");
      }
      const sid = state.session.session_id;
      state.session = {
        kind: "ended",
        session_id: sid,
        peer_id: state.session.peer_id,
        reason,
      };
      state.connection = {
        path: "disconnected",
        endpoint: null,
        fallback_reason: null,
        rtt_ms: null,
        short_auth_code: null,
      };
      state.video_stats = { width: 0, height: 0, fps: 0 };
      return emit(`Ended ${sid} (${reason})`);
    },
    async resetSession() {
      state.session = { kind: "idle" };
      state.last_reject_reason = null;
      state.connection = {
        path: "disconnected",
        endpoint: null,
        fallback_reason: null,
        rtt_ms: null,
        short_auth_code: null,
      };
      state.video_stats = { width: 0, height: 0, fps: 0 };
      return emit("Reset session to idle");
    },
    async setAudio() {},
    async attachVideoChannel(onFrame) {
      videoListeners.add(onFrame);
      return () => {
        videoListeners.delete(onFrame);
      };
    },
    async sendRemoteInput(event) {
      if (state.session.kind !== "active" || !state.session.input_enabled) {
        throw new Error("remote input blocked in read-only mode");
      }
      sentInputs.push(event);
    },
    async sendSoftKeyboardText(text) {
      if (state.session.kind !== "active" || !state.session.input_enabled) {
        throw new Error("remote input blocked in read-only or inactive mode");
      }
      const keyEventCount = text.length * 2;
      state.mobile = {
        ...state.mobile,
        sticky_ctrl: false,
        sticky_alt: false,
      };
      return emit(`Sent soft keyboard batch (${keyEventCount} key events)`);
    },
    async releaseAllInputs() {
      sentInputs.push({ kind: "release_all" });
    },
    async setScaleMode(mode) {
      state.scale_mode = mode;
      return emit(`Scale mode -> ${mode}`);
    },
    async setVideoQuality(quality) {
      state.video_quality = quality;
      return emit(`Video quality -> ${quality}`);
    },
    async setViewportTransform(orientation, zoom) {
      const clamped = Number.isFinite(zoom)
        ? Math.min(5.0, Math.max(1.0, zoom))
        : 1.0;
      state.mobile = {
        ...state.mobile,
        orientation,
        zoom: clamped,
      };
      return emit(`Viewport transform -> ${orientation}, ${clamped.toFixed(1)}x`);
    },
    async triggerAppBackground() {
      state.mobile = {
        ...state.mobile,
        lifecycle: "background",
        sticky_ctrl: false,
        sticky_alt: false,
      };
      return emit("App backgrounded -> released all held inputs");
    },
    async triggerAppResume() {
      state.mobile = {
        ...state.mobile,
        lifecycle: "foreground",
      };
      return emit("App foregrounded -> resumed session viewport");
    },
    async setCloseToTray(enabled) {
      state.close_to_tray = state.capabilities.platform === "android" ? false : enabled;
      return emit(`Close to tray -> ${state.close_to_tray}`);
    },
    async setStartMinimized(enabled) {
      state.start_minimized = state.capabilities.platform === "android" ? false : enabled;
      return emit(`Start minimized -> ${state.start_minimized}`);
    },
    async setActiveDisplay(monitorId) {
      state.active_display_id = monitorId;
      emit(`Active display -> ${monitorId}`);
    },
    async requestKeyframe() {},
    async setClipboardSync(enabled) {
      state.clipboard_sync = state.capabilities.platform === "android" ? false : enabled;
      return emit(`Clipboard sync -> ${state.clipboard_sync}`);
    },
    async setLocale(locale) {
      state.locale = locale;
      return emit(`Locale -> ${locale}`);
    },
    async hideToTray() {
      emit("Window hidden to system tray");
    },
    async openRemoteWindow() {
      openedRemoteWindowCount += 1;
    },
    async closeRemoteWindow() {
      // Closed popup viewer in test bridge
    },
    async quitApp() {
      emit("Quit requested");
    },
    async subscribe(onChange) {
      listeners.add(onChange);
      return () => {
        listeners.delete(onChange);
      };
    },
  };

  return {
    bridge,
    sentInputs,
    sentCallPasswords,
    getOpenedRemoteWindowCount: () => openedRemoteWindowCount,
    pushIncomingCall(callerId, scope) {
      const sid = `sess-${String(seq++).padStart(4, "0")}`;
      state.session = {
        kind: "incoming",
        session_id: sid,
        peer_id: callerId,
        requested_scope: scope,
      };
      emit(`Incoming call from ${callerId}`);
    },
    pushRemoteAccept(grantedScope, path = "direct", customEndpoint) {
      if (state.session.kind !== "calling") {
        throw new Error("not calling");
      }
      const id = state.session.peer_id;
      const now = Date.now();
      const saved = state.saved_devices.find((d) => d.id === id);
      if (saved) saved.last_connected_ms = now;
      state.recent_devices = [
        { id, alias: id, last_connected_ms: now },
        ...state.recent_devices.filter((d) => d.id !== id),
      ].slice(0, 32);
      state.session = {
        kind: "active",
        session_id: state.session.session_id,
        peer_id: state.session.peer_id,
        role: "controller",
        granted_scope: grantedScope,
        input_enabled: grantedScope === "control",
      };
      state.connection =
        path === "direct"
          ? {
              path: "direct",
              endpoint: customEndpoint ?? "192.168.1.42:45123",
              fallback_reason: null,
              rtt_ms: 4,
              short_auth_code: "A1B2-C3D4",
            }
          : {
              path: "relay",
              endpoint: customEndpoint ?? "ws://127.0.0.1:18082/ws/relay/v1",
              fallback_reason: "direct_timeout",
              rtt_ms: 28,
              short_auth_code: "A1B2-C3D4",
            };
      emit(`Connected (${path})`);
    },
    pushRemoteReject(reason = "user_rejected") {
      if (state.session.kind !== "calling") {
        throw new Error("not calling");
      }
      state.last_reject_reason = reason;
      state.session = {
        kind: "ended",
        session_id: state.session.session_id,
        peer_id: state.session.peer_id,
        reason: "revoked",
      };
      emit(`Peer rejected session (${reason})`);
    },
    pushPeerRevokeControl() {
      if (state.session.kind === "active") {
        state.session = {
          ...state.session,
          granted_scope: "view_only",
          input_enabled: false,
        };
        emit("Host revoked remote control");
      }
    },
    pushVideoFrame(frame) {
      state.video_stats = {
        ...state.video_stats,
        width: frame.srcWidth,
        height: frame.srcHeight,
        fps: 20,
      };
      for (const listener of videoListeners) {
        listener(frame);
      }
    },
    pushOnlineState(online) {
      state.online = online;
      state.signal_state = online
        ? { kind: "connected" }
        : { kind: "disconnected" };
      emit();
    },
  };
}
