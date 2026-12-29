import type {
  ConnectionPath,
  EndReason,
  PlatformKind,
  ScaleMode,
  SessionRole,
  SessionScope,
  SignalConnectionState,
} from "../types/session";
import type { Locale } from "./types";

export const PLATFORM_NAMES: Record<Locale, Record<PlatformKind, string>> = {
  "zh-CN": {
    linux: "Linux 桌面端",
    windows: "Windows 桌面端",
    android: "Android 移动控制端",
  },
  "en-US": {
    linux: "Linux Desktop",
    windows: "Windows Desktop",
    android: "Android Controller",
  },
};

export const CONNECTION_PATH_NAMES: Record<Locale, Record<ConnectionPath, string>> = {
  "zh-CN": {
    disconnected: "未连接",
    negotiating_direct: "正在协商通道",
    direct: "局域网直连",
    fallback_to_relay: "切换至中继",
    relay: "加密中继",
  },
  "en-US": {
    disconnected: "Disconnected",
    negotiating_direct: "Negotiating Path",
    direct: "Direct (LAN)",
    fallback_to_relay: "Falling Back to Relay",
    relay: "Encrypted Relay",
  },
};

export function formatConnectionPathLabel(
  locale: Locale,
  path: ConnectionPath,
  endpoint?: string | null,
): string {
  if (path === "direct" && endpoint) {
    if (endpoint.startsWith("p2p-udp://")) {
      return locale === "zh-CN" ? "P2P 打洞直连" : "P2P Hole Punch (UDP)";
    }
    if (endpoint.includes("[")) {
      return locale === "zh-CN" ? "IPv6 P2P 直连" : "IPv6 P2P Direct";
    }
  }
  return CONNECTION_PATH_NAMES[locale][path];
}

export const SCOPE_NAMES: Record<Locale, Record<SessionScope, string>> = {
  "zh-CN": {
    view_only: "仅观看",
    control: "完整控制",
  },
  "en-US": {
    view_only: "View-Only",
    control: "Control",
  },
};

export const ROLE_NAMES: Record<Locale, Record<SessionRole, string>> = {
  "zh-CN": {
    controller: "控制端",
    host: "被控主机",
  },
  "en-US": {
    controller: "Controller",
    host: "Host",
  },
};

export const SCALE_NAMES: Record<Locale, Record<ScaleMode, string>> = {
  "zh-CN": {
    fit: "适应窗口",
    actual: "100% 原尺寸",
    stretch: "拉伸填充",
  },
  "en-US": {
    fit: "Fit",
    actual: "100% Actual",
    stretch: "Stretch",
  },
};

export const END_REASON_NAMES: Record<Locale, Record<EndReason, string>> = {
  "zh-CN": {
    user_ended: "用户主动结束",
    revoked: "权限已撤销或拒绝",
    timeout: "连接超时",
    peer_offline: "对端离线",
    protocol_error: "协议异常",
  },
  "en-US": {
    user_ended: "User ended",
    revoked: "Revoked or rejected",
    timeout: "Timed out",
    peer_offline: "Peer offline",
    protocol_error: "Protocol error",
  },
};

export function formatSignalState(locale: Locale, s: SignalConnectionState): string {
  switch (s.kind) {
    case "connected":
      return locale === "zh-CN" ? "在线" : "Online";
    case "connecting":
      return locale === "zh-CN" ? "连接中..." : "Connecting...";
    case "error":
      return locale === "zh-CN" ? `离线（${s.message}）` : `Offline (${s.message})`;
    case "disconnected":
      return locale === "zh-CN" ? "离线" : "Offline";
  }
}

export function formatFallbackReason(locale: Locale, reason: string): string {
  const known: Record<string, Record<Locale, string>> = {
    direct_timeout: {
      "zh-CN": "直连打洞超时，已回落至加密中继",
      "en-US": "Direct LAN timed out; using encrypted relay",
    },
    no_direct_candidates: {
      "zh-CN": "未收到直连地址，已通过加密中继建连",
      "en-US": "No direct candidates; connected via encrypted relay",
    },
  };
  return known[reason]?.[locale] ?? reason;
}
