import type { UnlistenFn } from "@tauri-apps/api/event";
import type { Locale } from "../i18n";
import type {
  ClientSnapshot,
  EndReason,
  Orientation,
  RemoteInputEvent,
  ScaleMode,
  SessionScope,
  VideoFrameMessage,
  VideoQuality,
} from "../types/session";

export interface HostAuthConfigOptions {
  oneTimePasswordEnabled: boolean;
  unattended?: ClientSnapshot["host_auth"]["unattended"];
  requirePassword: boolean;
  permanentPassword?: string | null;
  clearPermanentPassword?: boolean;
}

export type LoginStatus = "running" | "disabled" | "temporary" | "stopped" | "unavailable";

export type PresenceServiceStatus = "running" | "stopped" | "disabled" | "not_installed" | "unavailable";

export interface WaylandPortalStatus {
  is_wayland: boolean;
  control_token_saved: boolean;
  view_token_saved: boolean;
}

export type DesktopStatus = "offline" | "waiting" | "locked" | "busy" | "ready" | "manual" | "expired" | "identity_changed";

export type ShareAction = "status" | "text" | "file" | "accept" | "cancel" | "save" | "dismiss" | "clear_history" | "clear_queue";

export interface ShareStatus {
  phase: "connecting" | "idle" | "offered" | "incoming" | "sending" | "receiving" | "received" | "sent" | "stopped" | "expired" | "saved" | "waiting_save" | "failed";
  extended?: boolean;
  queue?: string[];
  history?: { name: string | null; size: number; result: ShareStatus["phase"]; outgoing: boolean; at: number }[];
  id: string;
  name: string | null;
  size: number;
  done: number;
  text: string | null;
}

export interface ClientBridge {
  shareAction(sessionId: string, action: ShareAction, id?: string, text?: string): Promise<ShareStatus>;
  checkDesktop(sessionId: string): Promise<DesktopStatus>;
  systemLoginStatus(): Promise<LoginStatus>;
  systemLoginSettings(): Promise<void>;
  connectSystemLogin(host: string, port: number): Promise<void>;
  presenceServiceStatus(): Promise<PresenceServiceStatus>;
  waylandPortalStatus(): Promise<WaylandPortalStatus>;
  preauthorizeWayland(scope: SessionScope): Promise<WaylandPortalStatus>;
  clearWaylandTokens(): Promise<WaylandPortalStatus>;
  trustPeer(peerId: string, trusted: boolean): Promise<ClientSnapshot>;
  loginStartup(enabled?: boolean): Promise<boolean>;
  getSnapshot(): Promise<ClientSnapshot>;
  updateServerConfig(
    signalUrl: string,
    localDeviceId?: string,
  ): Promise<ClientSnapshot>;
  reconnectSignal(): Promise<ClientSnapshot>;
  saveDevice(deviceId: string, alias: string): Promise<ClientSnapshot>;
  removeDevice(deviceId: string, recent?: boolean): Promise<ClientSnapshot>;
  startCall(
    peerId: string,
    scope: SessionScope,
    accessPassword?: string,
  ): Promise<ClientSnapshot>;
  refreshOneTimePassword(): Promise<ClientSnapshot>;
  updateHostAuthConfig(options: HostAuthConfigOptions): Promise<ClientSnapshot>;
  acceptCall(
    sessionId: string,
    grantedScope: SessionScope,
  ): Promise<ClientSnapshot>;
  rejectCall(sessionId: string): Promise<ClientSnapshot>;
  revokeControl(): Promise<ClientSnapshot>;
  endSession(reason?: EndReason): Promise<ClientSnapshot>;
  resetSession(): Promise<ClientSnapshot>;
  setDecoderAvailable?: (available: boolean) => Promise<void>;
  setActiveDisplay?: (monitorId: number) => Promise<void>;
  requestKeyframe?: () => Promise<void>;
  setClipboardSync?: (enabled: boolean) => Promise<ClientSnapshot>;
  setAudio(sessionId: string, enabled: boolean, onBlock?: (bytes: Uint8Array) => void): Promise<void>;
  attachVideoChannel(
    onFrame: (frame: VideoFrameMessage) => void,
  ): Promise<() => void>;
  sendRemoteInput(event: RemoteInputEvent): Promise<void>;
  sendSoftKeyboardText(text: string): Promise<ClientSnapshot>;
  releaseAllInputs(): Promise<void>;
  setScaleMode(mode: ScaleMode): Promise<ClientSnapshot>;
  setVideoQuality(quality: VideoQuality): Promise<ClientSnapshot>;
  setViewportTransform(
    orientation: Orientation,
    zoom: number,
  ): Promise<ClientSnapshot>;
  triggerAppBackground(): Promise<ClientSnapshot>;
  triggerAppResume(): Promise<ClientSnapshot>;
  isNativeDesktopWindow?: boolean;
  setCloseToTray(enabled: boolean): Promise<ClientSnapshot>;
  setStartMinimized(enabled: boolean): Promise<ClientSnapshot>;
  setLocale(locale: Locale): Promise<ClientSnapshot>;
  hideToTray(): Promise<void>;
  openRemoteWindow(): Promise<void>;
  closeRemoteWindow(): Promise<void>;
  quitApp(): Promise<void>;
  subscribe(onChange: (snapshot: ClientSnapshot) => void): Promise<UnlistenFn>;
}

export interface TestBridgeHandle {
  bridge: ClientBridge;
  sentInputs: RemoteInputEvent[];
  sentCallPasswords: (string | null)[];
  getOpenedRemoteWindowCount(): number;
  pushIncomingCall(callerId: string, scope: SessionScope): void;
  pushRemoteAccept(
    grantedScope: SessionScope,
    path?: "direct" | "relay",
    customEndpoint?: string,
  ): void;
  pushRemoteReject(reason?: string): void;
  pushPeerRevokeControl(): void;
  pushVideoFrame(frame: VideoFrameMessage): void;
  pushOnlineState(online: boolean): void;
}
