import type {
  AppLifecycleState,
  ConnectionPath,
  EndReason,
  Orientation,
  PlatformKind,
  ScaleMode,
  SessionRole,
  SessionScope,
} from "../types/session";

export type Locale = "zh-CN" | "en-US";

export const LOCALE_STORAGE_KEY = "novadesk.locale";
const APP_VERSION_LABEL = `v${typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : "0.1.0-Alpha.2"}`;

export function detectInitialLocale(explicit?: Locale): Locale {
  if (explicit === "zh-CN" || explicit === "en-US") {
    return explicit;
  }
  try {
    const saved =
      typeof window !== "undefined" ? window.localStorage.getItem(LOCALE_STORAGE_KEY) : null;
    if (saved === "zh-CN" || saved === "en-US") {
      return saved;
    }
  } catch {
    // Ignore storage read errors in restricted environments
  }
  if (typeof navigator !== "undefined" && typeof navigator.language === "string") {
    if (navigator.language.toLowerCase().startsWith("zh")) {
      return "zh-CN";
    }
    return "en-US";
  }
  return "zh-CN";
}

export function persistLocale(locale: Locale): void {
  try {
    if (typeof window !== "undefined") {
      window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
    }
  } catch {
    // Ignore storage write errors in restricted environments
  }
}

export interface SavedDeviceCopy {
  id: string;
  label: string;
  platform: PlatformKind;
  hint: string;
}

export interface Messages {
  htmlLang: string;
  appTitle: string;
  loading: string;
  sidebarAria: string;
  brandSubtitle: string;
  langGroupAria: string;
  langZh: string;
  langEn: string;
  navDevices: string;
  navSession: string;
  navHost: string;
  navLogs: string;
  titleDevices: string;
  titleSession: string;
  titleHost: string;
  titleLogs: string;
  trayTitle: string;
  trayCloseToggle: string;
  trayHideBtn: string;
  trayQuitBtn: string;
  localCardAria: string;
  localDevice: (id: string) => string;
  keyFingerprint: string;
  controllerState: (enabled: boolean) => string;
  hostState: (canHost: boolean) => string;
  statusStripAria: string;
  platformBadge: (p: PlatformKind) => string;
  onlineBadge: (online: boolean) => string;
  pathBadge: (path: ConnectionPath) => string;
  connectHeading: string;
  remoteIdLabel: string;
  remoteIdPlaceholder: string;
  requestControlBtn: string;
  requestViewOnlyBtn: string;
  deviceCardsHeading: string;
  savedDevices: SavedDeviceCopy[];
  selectDeviceBtn: (id: string) => string;
  quickConnectBtn: string;
  sessionHeading: string;
  idleStageText: string;
  callingText: (peerId: string, scope: SessionScope) => string;
  simRemoteAcceptViewBtn: string;
  simRemoteAcceptControlBtn: string;
  simRemoteRejectBtn: string;
  cancelCallBtn: string;
  incomingStageText: (peerId: string) => string;
  metricSession: (id: string) => string;
  metricPeer: (id: string) => string;
  metricRole: (role: SessionRole) => string;
  metricScope: (scope: SessionScope) => string;
  metricInput: (enabled: boolean) => string;
  metricScale: (mode: ScaleMode) => string;
  metricOrientation: (o: Orientation) => string;
  metricZoom: (zoom: number) => string;
  metricLifecycle: (lc: AppLifecycleState) => string;
  metricEndpoint: (ep: string) => string;
  metricSas: (sas: string) => string;
  metricRtt: (ms: number) => string;
  scaleGroupAria: string;
  scaleFitBtn: string;
  scaleActualBtn: string;
  scaleStretchBtn: string;
  fallbackReasonBanner: (reason: string) => string;
  activeControlViewport: (mode: ScaleMode) => string;
  readOnlyViewport: (mode: ScaleMode) => string;
  connectionPathAria: string;
  useDirectBtn: string;
  simRelayBtn: string;
  simFailureBtn: string;
  softKeyboardAria: string;
  softKeyboardInputAria: string;
  softKeyboardPlaceholder: string;
  sendSoftKeyboardBtn: string;
  sendPointerBtn: string;
  toggleOrientationBtn: string;
  zoomInBtn: string;
  zoomOutBtn: string;
  resetZoomBtn: string;
  backgroundBtn: string;
  resumeBtn: string;
  revokeControlBtn: string;
  endSessionBtn: string;
  endedStageText: (sid: string, reason: EndReason) => string;
  returnIdleBtn: string;
  hostSimHeading: string;
  controllerLogsHeading: string;
  simCallerAria: string;
  simIncomingViewBtn: string;
  simIncomingControlBtn: string;
  activityLogAria: string;
  incomingDialogTitle: string;
  incomingDialogBody: (
    scope: SessionScope,
  ) => {
    prefix: string;
    middle: string;
    scopeLabel: string;
    suffix: string;
    closing: string;
  };
  rejectBtn: string;
  acceptViewOnlyBtn: string;
  allowControlBtn: string;
}

const PLATFORM_NAMES: Record<Locale, Record<PlatformKind, string>> = {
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

const CONNECTION_PATH_NAMES: Record<Locale, Record<ConnectionPath, string>> = {
  "zh-CN": {
    disconnected: "未连接",
    negotiating_direct: "直连协商中",
    direct: "局域网直连",
    fallback_to_relay: "切换至中继",
    relay: "中继转发",
  },
  "en-US": {
    disconnected: "Disconnected",
    negotiating_direct: "Negotiating Direct",
    direct: "Direct (LAN)",
    fallback_to_relay: "Falling Back to Relay",
    relay: "Relay",
  },
};

const SCOPE_NAMES: Record<Locale, Record<SessionScope, string>> = {
  "zh-CN": {
    view_only: "仅观看",
    control: "完整控制",
  },
  "en-US": {
    view_only: "View-Only",
    control: "Control",
  },
};

const ROLE_NAMES: Record<Locale, Record<SessionRole, string>> = {
  "zh-CN": {
    controller: "控制端",
    host: "被控主机",
  },
  "en-US": {
    controller: "Controller",
    host: "Host",
  },
};

const SCALE_NAMES: Record<Locale, Record<ScaleMode, string>> = {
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

const ORIENTATION_NAMES: Record<Locale, Record<Orientation, string>> = {
  "zh-CN": {
    portrait: "竖屏",
    landscape: "横屏",
  },
  "en-US": {
    portrait: "Portrait",
    landscape: "Landscape",
  },
};

const LIFECYCLE_NAMES: Record<Locale, Record<AppLifecycleState, string>> = {
  "zh-CN": {
    foreground: "前台运行",
    background: "后台挂起",
    disconnected: "已断开",
    reconnecting: "重连中",
  },
  "en-US": {
    foreground: "Foreground",
    background: "Background",
    disconnected: "Disconnected",
    reconnecting: "Reconnecting",
  },
};

const END_REASON_NAMES: Record<Locale, Record<EndReason, string>> = {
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

function formatFallbackReason(locale: Locale, reason: string): string {
  const known: Record<string, Record<Locale, string>> = {
    direct_timeout: {
      "zh-CN": "直连打洞超时，已回落至加密中继",
      "en-US": "Direct P2P timed out; using encrypted relay",
    },
    direct_and_relay_failed: {
      "zh-CN": "直连与中继均失败",
      "en-US": "Direct and relay paths both failed",
    },
  };
  return known[reason]?.[locale] ?? reason;
}

export const MESSAGES: Record<Locale, Messages> = {
  "zh-CN": {
    htmlLang: "zh-CN",
    appTitle: "NovaDesk 远程桌面",
    loading: "正在加载 NovaDesk 客户端...",
    sidebarAria: "主导航",
    brandSubtitle: APP_VERSION_LABEL,
    langGroupAria: "界面语言切换",
    langZh: "简体中文",
    langEn: "English",
    navDevices: "我的设备",
    navSession: "远程桌面",
    navHost: "本机共享",
    navLogs: "运行日志",
    titleDevices: "我的设备与快速连接",
    titleSession: "远程桌面控制台",
    titleHost: "本机被控与共享管理",
    titleLogs: "运行与安全审计日志",
    trayTitle: "系统托盘",
    trayCloseToggle: "关闭窗口时驻留托盘",
    trayHideBtn: "隐藏到托盘",
    trayQuitBtn: "退出客户端",
    localCardAria: "本机设备身份",
    localDevice: (id) => `本机设备：${id}`,
    keyFingerprint: "密钥指纹：",
    controllerState: (enabled) => `控制能力：${enabled ? "已启用" : "已禁用"}`,
    hostState: (canHost) => `被控能力：${canHost ? "允许被控" : "仅控制端"}`,
    statusStripAria: "设备运行状态",
    platformBadge: (p) => `平台：${PLATFORM_NAMES["zh-CN"][p]}`,
    onlineBadge: (online) => `状态：${online ? "在线" : "离线"}`,
    pathBadge: (path) => `链路：${CONNECTION_PATH_NAMES["zh-CN"][path]}`,
    connectHeading: "连接远程设备",
    remoteIdLabel: "远程设备识别码",
    remoteIdPlaceholder: "例如 win-host-01",
    requestControlBtn: "请求远程控制",
    requestViewOnlyBtn: "仅观看模式",
    deviceCardsHeading: "常用远程设备",
    savedDevices: [
      {
        id: "win-host-01",
        label: "Windows 办公主机",
        platform: "windows",
        hint: "局域网直连 / 中继 · 双屏 1080p",
      },
      {
        id: "linux-desk-02",
        label: "Linux 工作站",
        platform: "linux",
        hint: "X11 / Wayland 桌面捕获",
      },
    ],
    selectDeviceBtn: (id) => `选中 ${id}`,
    quickConnectBtn: "立即连接",
    sessionHeading: "会话控制台",
    idleStageText: "空闲中 — 随时准备发起或接收 1:1 加密远程会话。",
    callingText: (peerId, scope) =>
      `正在呼叫 ${peerId}（请求权限：${SCOPE_NAMES["zh-CN"][scope]}）...`,
    simRemoteAcceptViewBtn: "模拟对端同意（仅观看）",
    simRemoteAcceptControlBtn: "模拟对端同意（完整控制）",
    simRemoteRejectBtn: "模拟对端拒绝",
    cancelCallBtn: "取消呼叫",
    incomingStageText: (peerId) => `收到来自 ${peerId} 的连接请求，等待确认...`,
    metricSession: (id) => `会话：${id}`,
    metricPeer: (id) => `对端：${id}`,
    metricRole: (role) => `角色：${ROLE_NAMES["zh-CN"][role]}`,
    metricScope: (scope) => `权限：${SCOPE_NAMES["zh-CN"][scope]}`,
    metricInput: (enabled) => `输入控制：${enabled ? "已授权" : "已阻止"}`,
    metricScale: (mode) => `画面比例：${SCALE_NAMES["zh-CN"][mode]}`,
    metricOrientation: (o) => `屏幕方向：${ORIENTATION_NAMES["zh-CN"][o]}`,
    metricZoom: (zoom) => `缩放：${zoom.toFixed(1)}x`,
    metricLifecycle: (lc) => `运行状态：${LIFECYCLE_NAMES["zh-CN"][lc]}`,
    metricEndpoint: (ep) => `节点：${ep}`,
    metricSas: (sas) => `安全校验码：${sas}`,
    metricRtt: (ms) => `延迟：${ms}ms`,
    scaleGroupAria: "画面缩放模式",
    scaleFitBtn: "比例：适应窗口",
    scaleActualBtn: "比例：100% 原尺寸",
    scaleStretchBtn: "比例：拉伸填充",
    fallbackReasonBanner: (reason) =>
      `回落原因：${formatFallbackReason("zh-CN", reason)}`,
    activeControlViewport: (mode) =>
      `远程控制画面（${SCALE_NAMES["zh-CN"][mode]}）`,
    readOnlyViewport: (mode) =>
      `只读观看画面（${SCALE_NAMES["zh-CN"][mode]}）— 已禁止远程输入`,
    connectionPathAria: "连接链路切换",
    useDirectBtn: "使用局域网直连",
    simRelayBtn: "模拟回落至中继",
    simFailureBtn: "模拟链路中断",
    softKeyboardAria: "软键盘输入控制",
    softKeyboardInputAria: "软键盘文本输入框",
    softKeyboardPlaceholder: "输入需要发送到远端的文本",
    sendSoftKeyboardBtn: "发送软键盘文本",
    sendPointerBtn: "发送测试指针输入",
    toggleOrientationBtn: "切换横竖屏",
    zoomInBtn: "放大 +",
    zoomOutBtn: "缩小 -",
    resetZoomBtn: "重置缩放",
    backgroundBtn: "切入后台（释放按键）",
    resumeBtn: "恢复前台运行",
    revokeControlBtn: "撤销控制权限",
    endSessionBtn: "结束会话",
    endedStageText: (sid, reason) =>
      `会话 ${sid} 已结束（${END_REASON_NAMES["zh-CN"][reason]}）。重新连接需再次获得授权。`,
    returnIdleBtn: "返回空闲状态",
    hostSimHeading: "来电请求模拟与运行日志",
    controllerLogsHeading: "控制端运行日志",
    simCallerAria: "模拟主叫设备 ID",
    simIncomingViewBtn: "模拟呼入（仅观看）",
    simIncomingControlBtn: "模拟呼入（完整控制）",
    activityLogAria: "活动审计日志",
    incomingDialogTitle: "收到远程桌面连接请求",
    incomingDialogBody: (scope) => ({
      prefix: "设备 ",
      middle: " 正在请求 ",
      scopeLabel: SCOPE_NAMES["zh-CN"][scope],
      suffix: " 访问权限（会话：",
      closing: "）。",
    }),
    rejectBtn: "拒绝",
    acceptViewOnlyBtn: "仅允许观看",
    allowControlBtn: "允许远程控制",
  },
  "en-US": {
    htmlLang: "en-US",
    appTitle: "NovaDesk Remote Desktop",
    loading: "Loading NovaDesk client...",
    sidebarAria: "Primary navigation",
    brandSubtitle: APP_VERSION_LABEL,
    langGroupAria: "Interface language switcher",
    langZh: "简体中文",
    langEn: "English",
    navDevices: "My Devices",
    navSession: "Remote Desktop",
    navHost: "Host Sharing",
    navLogs: "Activity Log",
    titleDevices: "My Devices & Quick Connect",
    titleSession: "Remote Desktop Console",
    titleHost: "Host Sharing & Access Control",
    titleLogs: "Runtime & Security Audit Log",
    trayTitle: "System Tray",
    trayCloseToggle: "Minimize to tray on close",
    trayHideBtn: "Hide to Tray",
    trayQuitBtn: "Quit Client",
    localCardAria: "Local device identity",
    localDevice: (id) => `Local Device: ${id}`,
    keyFingerprint: "Key Fingerprint:",
    controllerState: (enabled) => `Controller: ${enabled ? "Enabled" : "Disabled"}`,
    hostState: (canHost) => `Host: ${canHost ? "Enabled" : "Controller-Only"}`,
    statusStripAria: "Device capabilities",
    platformBadge: (p) => `Platform: ${PLATFORM_NAMES["en-US"][p]}`,
    onlineBadge: (online) => `Status: ${online ? "Online" : "Offline"}`,
    pathBadge: (path) => `Path: ${CONNECTION_PATH_NAMES["en-US"][path]}`,
    connectHeading: "Connect to Remote Device",
    remoteIdLabel: "Remote Device ID",
    remoteIdPlaceholder: "e.g. win-host-01",
    requestControlBtn: "Request Control",
    requestViewOnlyBtn: "Request View-Only",
    deviceCardsHeading: "Saved Remote Devices",
    savedDevices: [
      {
        id: "win-host-01",
        label: "Windows Desktop",
        platform: "windows",
        hint: "Direct LAN / Relay · Dual 1080p",
      },
      {
        id: "linux-desk-02",
        label: "Linux Workstation",
        platform: "linux",
        hint: "X11 / Wayland Portal",
      },
    ],
    selectDeviceBtn: (id) => `Select ${id}`,
    quickConnectBtn: "Quick Connect",
    sessionHeading: "Session Status",
    idleStageText: "Idle — ready to initiate or receive an encrypted 1:1 session.",
    callingText: (peerId, scope) =>
      `Calling ${peerId} (${SCOPE_NAMES["en-US"][scope]})...`,
    simRemoteAcceptViewBtn: "Simulate Peer Accept (View)",
    simRemoteAcceptControlBtn: "Simulate Peer Accept (Control)",
    simRemoteRejectBtn: "Simulate Peer Reject",
    cancelCallBtn: "Cancel Call",
    incomingStageText: (peerId) =>
      `Incoming request from ${peerId} awaiting decision...`,
    metricSession: (id) => `Session: ${id}`,
    metricPeer: (id) => `Peer: ${id}`,
    metricRole: (role) => `Role: ${ROLE_NAMES["en-US"][role]}`,
    metricScope: (scope) => `Scope: ${SCOPE_NAMES["en-US"][scope]}`,
    metricInput: (enabled) => `Input: ${enabled ? "Authorized" : "Blocked"}`,
    metricScale: (mode) => `Scale: ${SCALE_NAMES["en-US"][mode]}`,
    metricOrientation: (o) => `Orientation: ${ORIENTATION_NAMES["en-US"][o]}`,
    metricZoom: (zoom) => `Zoom: ${zoom.toFixed(1)}x`,
    metricLifecycle: (lc) => `Lifecycle: ${LIFECYCLE_NAMES["en-US"][lc]}`,
    metricEndpoint: (ep) => `Endpoint: ${ep}`,
    metricSas: (sas) => `SAS: ${sas}`,
    metricRtt: (ms) => `RTT: ${ms}ms`,
    scaleGroupAria: "Scale mode",
    scaleFitBtn: "Scale: Fit",
    scaleActualBtn: "Scale: 100% Actual",
    scaleStretchBtn: "Scale: Stretch",
    fallbackReasonBanner: (reason) =>
      `Fallback Reason: ${formatFallbackReason("en-US", reason)}`,
    activeControlViewport: (mode) =>
      `Active Control Viewport (${SCALE_NAMES["en-US"][mode]})`,
    readOnlyViewport: (mode) =>
      `Read-Only Viewport (${SCALE_NAMES["en-US"][mode]}) — remote input blocked`,
    connectionPathAria: "Connection path",
    useDirectBtn: "Use Direct (LAN)",
    simRelayBtn: "Simulate Relay Fallback",
    simFailureBtn: "Simulate Transport Failure",
    softKeyboardAria: "Soft keyboard controls",
    softKeyboardInputAria: "Soft keyboard input",
    softKeyboardPlaceholder: "Type text for soft keyboard",
    sendSoftKeyboardBtn: "Send Soft Keyboard",
    sendPointerBtn: "Send Test Pointer Input",
    toggleOrientationBtn: "Toggle Orientation",
    zoomInBtn: "Zoom +",
    zoomOutBtn: "Zoom -",
    resetZoomBtn: "Reset Zoom",
    backgroundBtn: "Background (Release Keys)",
    resumeBtn: "Resume Foreground",
    revokeControlBtn: "Revoke Control",
    endSessionBtn: "End Session",
    endedStageText: (sid, reason) =>
      `Session ${sid} ended (${END_REASON_NAMES["en-US"][reason]}). Fresh approval required to reconnect.`,
    returnIdleBtn: "Return to Idle",
    hostSimHeading: "Incoming Request Simulator & Activity Log",
    controllerLogsHeading: "Controller Activity Log",
    simCallerAria: "Simulated caller ID",
    simIncomingViewBtn: "Simulate Incoming (View-Only)",
    simIncomingControlBtn: "Simulate Incoming (Control)",
    activityLogAria: "Activity log",
    incomingDialogTitle: "Incoming Remote Session Request",
    incomingDialogBody: (scope) => ({
      prefix: "Peer ",
      middle: " is requesting ",
      scopeLabel: SCOPE_NAMES["en-US"][scope],
      suffix: " access (session ",
      closing: ").",
    }),
    rejectBtn: "Reject",
    acceptViewOnlyBtn: "Accept View-Only",
    allowControlBtn: "Allow Control",
  },
};
