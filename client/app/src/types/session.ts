export type PlatformKind = "linux" | "windows" | "android";
export type SessionScope = "view_only" | "control";
export type SessionRole = "controller" | "host";
export type ScaleMode = "fit" | "actual" | "stretch";
export type Orientation = "portrait" | "landscape";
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

export interface ClientSnapshot {
  local_device_id: string;
  device_fingerprint: string;
  online: boolean;
  scale_mode: ScaleMode;
  connection: ConnectionStatus;
  mobile: MobileControlState;
  capabilities: DeviceCapabilities;
  session: SessionState;
  activity_log: string[];
  close_to_tray: boolean;
  locale: string;
}
