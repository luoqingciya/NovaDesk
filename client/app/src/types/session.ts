export type PlatformKind = "linux" | "windows" | "android";
export type SessionScope = "view_only" | "control";
export type SessionRole = "controller" | "host";
export type ScaleMode = "fit" | "actual" | "stretch";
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

export interface ClientSnapshot {
  local_device_id: string;
  device_fingerprint: string;
  online: boolean;
  scale_mode: ScaleMode;
  capabilities: DeviceCapabilities;
  session: SessionState;
  activity_log: string[];
}
