export type PlatformKind = "linux" | "windows" | "android";
export type SessionScope = "view_only" | "control";
export type SessionRole = "controller" | "host";
export type ScaleMode = "fit" | "actual" | "stretch";
export type VideoQuality = "smooth" | "balanced" | "sharp" | "low_latency";
export type Orientation = "portrait" | "landscape";
export type PointerButton = "left" | "right" | "middle";

export type AppLifecycleState =
  | "foreground"
  | "background"
  | "disconnected"
  | "reconnecting";

export type ConnectionPath =
  | "disconnected"
  | "negotiating_direct"
  | "direct"
  | "fallback_to_relay"
  | "relay";

export type EndReason =
  | "user_ended"
  | "revoked"
  | "timeout"
  | "peer_offline"
  | "protocol_error";

export type SignalConnectionState =
  | { kind: "disconnected" }
  | { kind: "connecting" }
  | { kind: "connected" }
  | { kind: "error"; message: string };

export interface VideoStats {
  width: number;
  height: number;
  fps: number;
}

export interface SavedDevice {
  id: string;
  alias: string;
  last_connected_ms: number | null;
}

export interface DeviceCapabilities {
  can_control: boolean;
  can_host: boolean;
  platform: PlatformKind;
}

export type SessionState =
  | { kind: "idle" }
  | {
      kind: "calling";
      session_id: string;
      peer_id: string;
      requested_scope: SessionScope;
    }
  | {
      kind: "incoming";
      session_id: string;
      peer_id: string;
      requested_scope: SessionScope;
    }
  | {
      kind: "active";
      session_id: string;
      peer_id: string;
      role: SessionRole;
      granted_scope: SessionScope;
      input_enabled: boolean;
    }
  | {
      kind: "ended";
      session_id: string;
      peer_id: string;
      reason: EndReason;
    };

export interface ConnectionStatus {
  path: ConnectionPath;
  endpoint: string | null;
  fallback_reason: string | null;
  rtt_ms: number | null;
  short_auth_code: string | null;
}

export interface MobileControlState {
  orientation: Orientation;
  zoom: number;
  lifecycle: AppLifecycleState;
  sticky_ctrl: boolean;
  sticky_alt: boolean;
}

export interface Unattended {
  enabled: boolean;
  allow_control: boolean;
  trusted: Record<string, string>;
}

export interface HostAuthState {
  unattended: Unattended;
  known_peers: Record<string, string>;
  one_time_password: string;
  one_time_password_enabled: boolean;
  has_permanent_password: boolean;
  require_password: boolean;
}

export interface ClientSnapshot {
  displays?: { id: number; x: number; y: number; width: number; height: number; primary: boolean; scale_factor: number }[];
  active_display_id?: number;
  audio_state?: "off" | "requested" | "live" | "failed";
  local_device_id: string;
  device_fingerprint: string;
  signal_url: string;
  signal_state: SignalConnectionState;
  online: boolean;
  scale_mode: ScaleMode;
  video_quality: VideoQuality;
  video_stats: VideoStats;
  controller_elapsed_ms: number;
  connection: ConnectionStatus;
  mobile: MobileControlState;
  capabilities: DeviceCapabilities;
  session: SessionState;
  saved_devices: SavedDevice[];
  recent_devices: SavedDevice[];
  activity_log: string[];
  close_to_tray: boolean;
  start_minimized?: boolean;
  clipboard_sync?: boolean;
  locale: string;
  host_auth: HostAuthState;
  last_reject_reason: string | null;
}

export type RemoteInputEvent =
  | {
      kind: "pointer_move";
      norm_x: number;
      norm_y: number;
      monitor_id: number;
    }
  | {
      kind: "pointer_button";
      button: PointerButton;
      pressed: boolean;
    }
  | {
      kind: "pointer_scroll";
      dx: number;
      dy: number;
    }
  | {
      kind: "key";
      code: number;
      pressed: boolean;
    }
  | {
      kind: "release_all";
    };

export interface VideoFrameMessage {
  srcWidth: number;
  srcHeight: number;
  ptsMs: number;
  encodedBytes: Uint8Array;
  stream?: {
    codec: "JPEG" | "H.264" | "JPEG-TILES";
    keyframe?: boolean;
    hostCropped?: boolean;
    targetFps: number;
    tier: number;
    captureMs: number;
    encodeMs: number;
    receivedMs: number;
  };
}
