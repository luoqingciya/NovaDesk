import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Locale } from "../i18n";
import type {
  ClientSnapshot,
  ConnectionPath,
  EndReason,
  Orientation,
  ScaleMode,
  SessionScope,
} from "../types/session";

export interface ClientBridge {
  getSnapshot(): Promise<ClientSnapshot>;
  startCall(peerId: string, scope: SessionScope): Promise<ClientSnapshot>;
  simulateIncomingCall(callerId: string, scope: SessionScope): Promise<ClientSnapshot>;
  acceptCall(sessionId: string, grantedScope: SessionScope): Promise<ClientSnapshot>;
  rejectCall(sessionId: string): Promise<ClientSnapshot>;
  revokeControl(): Promise<ClientSnapshot>;
  endSession(reason?: EndReason): Promise<ClientSnapshot>;
  resetSession(): Promise<ClientSnapshot>;
  simulateRemoteAccept(grantedScope: SessionScope): Promise<ClientSnapshot>;
  simulateRemoteReject(): Promise<ClientSnapshot>;
  setScaleMode(mode: ScaleMode): Promise<ClientSnapshot>;
  sendMockInput(x: number, y: number): Promise<ClientSnapshot>;
  switchConnectionPath(
    path: ConnectionPath,
    fallbackReason?: string,
  ): Promise<ClientSnapshot>;
  simulateTransportFailure(reason?: string): Promise<ClientSnapshot>;
  setViewportTransform(
    orientation: Orientation,
    zoom: number,
  ): Promise<ClientSnapshot>;
  sendSoftKeyboardText(text: string): Promise<ClientSnapshot>;
  triggerAppBackground(): Promise<ClientSnapshot>;
  triggerAppResume(): Promise<ClientSnapshot>;
  setCloseToTray(enabled: boolean): Promise<ClientSnapshot>;
  setLocale(locale: Locale): Promise<ClientSnapshot>;
  hideToTray(): Promise<void>;
  quitApp(): Promise<void>;
  subscribe(onChange: (snapshot: ClientSnapshot) => void): Promise<UnlistenFn>;
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function createMockBridge(initialCanHost = true): ClientBridge {
  let seq = 1;
  let state: ClientSnapshot = {
    local_device_id: initialCanHost ? "linux-desk-01" : "android-ctrl-01",
    device_fingerprint: "0102-0304-0506-0708",
    online: true,
    scale_mode: "fit",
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
    activity_log: ["M0 prototype mock adapter ready"],
    close_to_tray: initialCanHost,
    locale: "zh-CN",
  };
  const listeners = new Set<(snapshot: ClientSnapshot) => void>();

  const emit = (msg?: string): ClientSnapshot => {
    if (msg) {
      state = {
        ...state,
        activity_log: [msg, ...state.activity_log].slice(0, 12),
      };
    }
    const copy = structuredClone(state);
    for (const fn of listeners) {
      fn(copy);
    }
    return copy;
  };

  const validPeer = (peerId: string) => /^[A-Za-z0-9_-]{4,64}$/.test(peerId);

  return {
    async getSnapshot() {
      return structuredClone(state);
    },
    async startCall(peerId, scope) {
      const trimmed = peerId.trim();
      if (!validPeer(trimmed)) {
        throw new Error("invalid device id (4-64 chars: A-Za-z0-9_-)");
      }
      if (trimmed === state.local_device_id) {
        throw new Error("cannot call self");
      }
      if (state.session.kind !== "idle") {
        throw new Error("session is not idle");
      }
      const sid = `sess-${String(seq++).padStart(4, "0")}`;
      state.session = {
        kind: "calling",
        session_id: sid,
        peer_id: trimmed,
        requested_scope: scope,
      };
      return emit(`Calling ${trimmed} (${scope})`);
    },
    async simulateIncomingCall(callerId, scope) {
      if (!state.capabilities.can_host) {
        throw new Error("device cannot act as host");
      }
      const trimmed = callerId.trim();
      if (!validPeer(trimmed)) {
        throw new Error("invalid caller device id");
      }
      if (state.session.kind !== "idle") {
        throw new Error("session is not idle");
      }
      const sid = `sess-${String(seq++).padStart(4, "0")}`;
      state.session = {
        kind: "incoming",
        session_id: sid,
        peer_id: trimmed,
        requested_scope: scope,
      };
      return emit(`Incoming call ${sid} from ${trimmed} (${scope})`);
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
      return emit(`Ended ${sid} (${reason})`);
    },
    async resetSession() {
      state.session = { kind: "idle" };
      state.connection = {
        path: "disconnected",
        endpoint: null,
        fallback_reason: null,
        rtt_ms: null,
        short_auth_code: null,
      };
      return emit("Reset session to idle");
    },
    async simulateRemoteAccept(grantedScope) {
      if (state.session.kind !== "calling") {
        throw new Error("no outgoing call in progress");
      }
      if (state.session.requested_scope === "view_only" && grantedScope === "control") {
        throw new Error("remote cannot escalate beyond view_only");
      }
      state.session = {
        kind: "active",
        session_id: state.session.session_id,
        peer_id: state.session.peer_id,
        role: "controller",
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
      return emit(`Peer accepted ${state.session.session_id} (${grantedScope})`);
    },
    async simulateRemoteReject() {
      if (state.session.kind !== "calling") {
        throw new Error("no outgoing call in progress");
      }
      const sid = state.session.session_id;
      state.session = {
        kind: "ended",
        session_id: sid,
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
      return emit(`Peer rejected ${sid}`);
    },
    async setScaleMode(mode) {
      state.scale_mode = mode;
      return emit(`Scale mode -> ${mode}`);
    },
    async sendMockInput(x, y) {
      if (state.session.kind !== "active" || !state.session.input_enabled) {
        throw new Error("remote input blocked in read-only mode");
      }
      return emit(`Input pointer move (${x}, ${y})`);
    },
    async switchConnectionPath(path, fallbackReason) {
      if (state.session.kind !== "active") {
        throw new Error("connection path switch requires an active session");
      }
      if (path === "direct") {
        state.connection = {
          path: "direct",
          endpoint: "192.168.1.42:45123",
          fallback_reason: null,
          rtt_ms: 4,
          short_auth_code: "A1B2-C3D4",
        };
      } else if (path === "relay") {
        state.connection = {
          path: "relay",
          endpoint: "ws://127.0.0.1:18082/ws/relay/v1",
          fallback_reason: fallbackReason ?? "direct_timeout",
          rtt_ms: 28,
          short_auth_code: "A1B2-C3D4",
        };
      } else if (path === "disconnected") {
        throw new Error("use endSession or simulateTransportFailure to disconnect");
      } else {
        state.connection = {
          path,
          endpoint: null,
          fallback_reason: fallbackReason ?? "direct_timeout",
          rtt_ms: null,
          short_auth_code: null,
        };
      }
      return emit(`Connection path -> ${path}`);
    },
    async simulateTransportFailure(reason = "direct_and_relay_failed") {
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
        reason: "timeout",
      };
      state.connection = {
        path: "disconnected",
        endpoint: null,
        fallback_reason: null,
        rtt_ms: null,
        short_auth_code: null,
      };
      return emit(`Transport failure (${reason}) -> session ${sid} cleaned up`);
    },
    async setViewportTransform(orientation, zoom) {
      const clamped = Number.isFinite(zoom) ? Math.min(5.0, Math.max(1.0, zoom)) : 1.0;
      state.mobile = {
        ...state.mobile,
        orientation,
        zoom: clamped,
      };
      return emit(`Viewport transform -> ${orientation}, ${clamped.toFixed(1)}x`);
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
    async setLocale(locale) {
      state.locale = locale;
      return emit(`Locale -> ${locale}`);
    },
    async hideToTray() {
      emit("Window hidden to system tray");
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
}

export function createClientBridge(): ClientBridge {
  if (!isTauriRuntime()) {
    return createMockBridge(true);
  }
  return {
    getSnapshot: () => invoke<ClientSnapshot>("get_snapshot"),
    startCall: (peerId, scope) =>
      invoke<ClientSnapshot>("start_call", { peerId, scope }),
    simulateIncomingCall: (callerId, scope) =>
      invoke<ClientSnapshot>("simulate_incoming_call", { callerId, scope }),
    acceptCall: (sessionId, grantedScope) =>
      invoke<ClientSnapshot>("accept_call", { sessionId, grantedScope }),
    rejectCall: (sessionId) =>
      invoke<ClientSnapshot>("reject_call", { sessionId }),
    revokeControl: () => invoke<ClientSnapshot>("revoke_control"),
    endSession: (reason = "user_ended") =>
      invoke<ClientSnapshot>("end_session", { reason }),
    resetSession: () => invoke<ClientSnapshot>("reset_session"),
    simulateRemoteAccept: (grantedScope) =>
      invoke<ClientSnapshot>("simulate_remote_accept", { grantedScope }),
    simulateRemoteReject: () => invoke<ClientSnapshot>("simulate_remote_reject"),
    setScaleMode: (mode) => invoke<ClientSnapshot>("set_scale_mode", { mode }),
    sendMockInput: (x, y) => invoke<ClientSnapshot>("send_mock_input", { x, y }),
    switchConnectionPath: (path, fallbackReason) =>
      invoke<ClientSnapshot>("switch_connection_path", {
        path,
        fallbackReason: fallbackReason ?? null,
      }),
    simulateTransportFailure: (reason) =>
      invoke<ClientSnapshot>("simulate_transport_failure", {
        reason: reason ?? null,
      }),
    setViewportTransform: (orientation, zoom) =>
      invoke<ClientSnapshot>("set_viewport_transform", { orientation, zoom }),
    sendSoftKeyboardText: (text) =>
      invoke<ClientSnapshot>("send_soft_keyboard_text", { text }),
    triggerAppBackground: () =>
      invoke<ClientSnapshot>("trigger_app_background"),
    triggerAppResume: () => invoke<ClientSnapshot>("trigger_app_resume"),
    setCloseToTray: (enabled) =>
      invoke<ClientSnapshot>("set_close_to_tray", { enabled }),
    setLocale: (locale) => invoke<ClientSnapshot>("set_locale", { locale }),
    hideToTray: () => invoke<void>("hide_to_tray"),
    quitApp: () => invoke<void>("quit_app"),
    subscribe: (onChange) =>
      listen<ClientSnapshot>("session-state-changed", (event) => {
        onChange(event.payload);
      }),
  };
}
