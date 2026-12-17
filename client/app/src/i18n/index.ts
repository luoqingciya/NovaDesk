import type {
  AppLifecycleState,
  ConnectionPath,
  EndReason,
  Orientation,
  PlatformKind,
  ScaleMode,
  SessionRole,
  SessionScope,
  SignalConnectionState,
  VideoQuality,
} from "../types/session";

export type Locale = "zh-CN" | "en-US";

export const LOCALE_STORAGE_KEY = "novadesk.locale";
const APP_VERSION_LABEL = `v${typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : "0.1.0-Alpha.3"}`;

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
  navSettings: string;
  navLogs: string;
  tabDevices: string;
  tabSession: string;
  tabSettings: string;
  tabLogs: string;
  mobileNavAria: string;
  authorizingShareText: string;
  titleDevices: string;
  titleSession: string;
  titleSettings: string;
  titleLogs: string;
  subtitleDevices: string;
  subtitleSession: string;
  subtitleSettings: string;
  subtitleLogs: string;
  trayTitle: string;
  trayCloseToggle: string;
  trayHideBtn: string;
  localCardAria: string;
  localDevice: (id: string) => string;
  copyIdBtn: string;
  copiedIdBtn: string;
  keyFingerprint: string;
  controllerState: (enabled: boolean) => string;
  hostState: (canHost: boolean) => string;
  statusStripAria: string;
  platformBadge: (p: PlatformKind) => string;
  signalStatusBadge: (s: SignalConnectionState) => string;
  pathBadge: (path: ConnectionPath, endpoint?: string | null) => string;
  thisDeviceHeading: string;
  connectHeading: string;
  remoteIdLabel: string;
  remoteIdPlaceholder: string;
  remoteIdHint: string;
  requestControlBtn: string;
  requestViewOnlyBtn: string;
  offlineHintBanner: string;
  savedDevicesHeading: string;
  addDeviceHeading: string;
  addDeviceIdLabel: string;
  addDeviceIdPlaceholder: string;
  addDeviceAliasLabel: string;
  addDeviceAliasPlaceholder: string;
  saveDeviceBtn: string;
  emptySavedDevices: string;
  selectDeviceBtn: (id: string) => string;
  quickConnectBtn: string;
  removeDeviceBtn: string;
  sessionHeading: string;
  idleStageText: string;
  callingText: (peerId: string, scope: SessionScope) => string;
  callingSubtext: string;
  cancelCallBtn: string;
  incomingStageText: (peerId: string) => string;
  metricSession: (id: string) => string;
  metricPeer: (id: string) => string;
  metricRole: (role: SessionRole) => string;
  metricScope: (scope: SessionScope) => string;
  metricInput: (enabled: boolean) => string;
  metricResolution: (w: number, h: number, fps: number) => string;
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
  qualityGroupAria: string;
  qualitySmoothBtn: string;
  qualityBalancedBtn: string;
  qualitySharpBtn: string;
  fallbackReasonBanner: (reason: string) => string;
  canvasControlHint: string;
  canvasReadOnlyHint: string;
  canvasWaitingFrame: string;
  fullscreenBtn: string;
  exitFullscreenBtn: string;
  hostSharingHeading: (peerId: string) => string;
  hostSharingDesc: (enabled: boolean) => string;
  quickKeysAria: string;
  softKeyboardAria: string;
  softKeyboardInputAria: string;
  softKeyboardPlaceholder: string;
  sendSoftKeyboardBtn: string;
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
  serverHeading: string;
  serverUrlLabel: string;
  serverUrlPlaceholder: string;
  serverUrlHint: string;
  localIdEditLabel: string;
  saveReconnectBtn: string;
  reconnectBtn: string;
  serverGuideText: string;
  networkOverviewHeading: string;
  currentEndpointLabel: string;
  p2pCapabilitiesText: string;
  logsHeading: string;
  emptyLogsText: string;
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
  otpLabel: string;
  otpDisabledLabel: string;
  showPasswordBtn: string;
  hidePasswordBtn: string;
  copyPasswordBtn: string;
  copiedPasswordBtn: string;
  copyCredentialsBtn: string;
  copiedCredentialsBtn: string;
  refreshOtpBtn: string;
  permanentPwSetChip: string;
  permanentPwUnsetChip: string;
  requirePwChip: string;
  allowPromptChip: string;
  configureAuthBtn: string;
  peerPasswordLabel: string;
  peerPasswordPlaceholder: string;
  peerPasswordHint: string;
  hostAuthHeading: string;
  hostAuthDesc: string;
  enableOtpLabel: string;
  requirePwLabel: string;
  permanentPwInputLabel: string;
  permanentPwPlaceholder: string;
  permanentPwHint: string;
  saveAuthConfigBtn: string;
  clearPermanentPwBtn: string;
  rejectReasonText: (reason: string) => string;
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

function formatSignalState(locale: Locale, s: SignalConnectionState): string {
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

export function formatQualityLabel(locale: Locale, q: VideoQuality): string {
  const map: Record<VideoQuality, Record<Locale, string>> = {
    smooth: { "zh-CN": "流畅", "en-US": "Smooth" },
    balanced: { "zh-CN": "均衡", "en-US": "Balanced" },
    sharp: { "zh-CN": "高清", "en-US": "Sharp" },
  };
  return map[q][locale];
}

function formatFallbackReason(locale: Locale, reason: string): string {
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

export const MESSAGES: Record<Locale, Messages> = {
  "zh-CN": {
    htmlLang: "zh-CN",
    appTitle: "NovaDesk 远程桌面",
    loading: "正在初始化 NovaDesk...",
    sidebarAria: "主导航",
    brandSubtitle: APP_VERSION_LABEL,
    langGroupAria: "界面语言切换",
    langZh: "简体中文",
    langEn: "English",
    navDevices: "我的设备",
    navSession: "远程桌面",
    navSettings: "服务器与设置",
    navLogs: "运行日志",
    tabDevices: "设备",
    tabSession: "远程",
    tabSettings: "设置",
    tabLogs: "日志",
    mobileNavAria: "移动端分页导航",
    authorizingShareText: "正在等待系统屏幕共享授权…",
    titleDevices: "我的设备与快速连接",
    titleSession: "远程桌面控制台",
    titleSettings: "服务器与设备设置",
    titleLogs: "运行与安全审计日志",
    subtitleDevices: "通过本机识别码与临时/长期访问密码快速发起或接受安全远程桌面",
    subtitleSession: "实时画面传输、端到端路径状态与交互控制",
    subtitleSettings: "配置信令地址、长期访问密码与安全接入策略",
    subtitleLogs: "查看连接协商、密码鉴权与安全审计事件",
    trayTitle: "系统托盘",
    trayCloseToggle: "关闭窗口时驻留托盘",
    trayHideBtn: "隐藏到托盘",
    localCardAria: "本机设备身份",
    localDevice: (id) => `本机识别码：${id}`,
    copyIdBtn: "复制识别码",
    copiedIdBtn: "已复制",
    keyFingerprint: "公钥指纹：",
    controllerState: (enabled) => `控制能力：${enabled ? "已启用" : "已禁用"}`,
    hostState: (canHost) => `被控能力：${canHost ? "允许被控" : "仅控制端"}`,
    statusStripAria: "设备状态",
    platformBadge: (p) => `平台：${PLATFORM_NAMES["zh-CN"][p]}`,
    signalStatusBadge: (s) => `信令：${formatSignalState("zh-CN", s)}`,
    pathBadge: (path, endpoint) =>
      `链路：${formatConnectionPathLabel("zh-CN", path, endpoint)}`,
    thisDeviceHeading: "本机设备身份",
    connectHeading: "连接远程设备",
    remoteIdLabel: "输入对端设备识别码",
    remoteIdPlaceholder: "例如 482 910 374",
    remoteIdHint: "输入对端 4-64 位识别码发起连接；被控端确认授权后立即建立端到端通道。",
    requestControlBtn: "请求远程控制",
    requestViewOnlyBtn: "仅观看模式",
    offlineHintBanner:
      "当前尚未连接到信令服务器，请先在「服务器与设置」中填写可用的域名或 ws:// / wss:// 地址。",
    savedDevicesHeading: "我的设备列表",
    addDeviceHeading: "添加常用设备",
    addDeviceIdLabel: "设备识别码",
    addDeviceIdPlaceholder: "输入 4-64 位设备码",
    addDeviceAliasLabel: "设备备注名",
    addDeviceAliasPlaceholder: "例如 办公室电脑",
    saveDeviceBtn: "保存设备",
    emptySavedDevices: "暂无保存的设备，可在下方添加或直接发起连接后自动记录。",
    selectDeviceBtn: (id) => `选中 ${id}`,
    quickConnectBtn: "立即控制",
    removeDeviceBtn: "移除",
    sessionHeading: "远程会话",
    idleStageText: "空闲中 — 输入对端识别码发起连接，或等待其他设备请求接入本机。",
    callingText: (peerId, scope) =>
      `正在呼叫 ${peerId}（请求权限：${SCOPE_NAMES["zh-CN"][scope]}）...`,
    callingSubtext: "等待对方在安全授权弹窗中点击同意（如对端运行在 Wayland 下还会弹出系统共享确认）。",
    cancelCallBtn: "取消呼叫",
    incomingStageText: (peerId) => `收到来自 ${peerId} 的连接请求，请在弹窗中确认授权...`,
    metricSession: (id) => `会话：${id}`,
    metricPeer: (id) => `对端：${id}`,
    metricRole: (role) => `角色：${ROLE_NAMES["zh-CN"][role]}`,
    metricScope: (scope) => `权限：${SCOPE_NAMES["zh-CN"][scope]}`,
    metricInput: (enabled) => `输入控制：${enabled ? "已授权" : "已阻止"}`,
    metricResolution: (w, h, fps) =>
      w > 0 && h > 0 ? `画面：${w}×${h} · ${fps} FPS` : `帧率：${fps} FPS`,
    metricScale: (mode) => `比例：${SCALE_NAMES["zh-CN"][mode]}`,
    metricOrientation: (o) => `方向：${ORIENTATION_NAMES["zh-CN"][o]}`,
    metricZoom: (zoom) => `缩放：${zoom.toFixed(1)}x`,
    metricLifecycle: (lc) => `状态：${LIFECYCLE_NAMES["zh-CN"][lc]}`,
    metricEndpoint: (ep) => `节点：${ep}`,
    metricSas: (sas) => `校验码：${sas}`,
    metricRtt: (ms) => `延迟：${ms}ms`,
    scaleGroupAria: "画面缩放模式",
    scaleFitBtn: "适应窗口",
    scaleActualBtn: "100% 原始",
    scaleStretchBtn: "拉伸铺满",
    qualityGroupAria: "画质与帧率预设",
    qualitySmoothBtn: "流畅",
    qualityBalancedBtn: "均衡",
    qualitySharpBtn: "高清",
    fallbackReasonBanner: (reason) =>
      `链路说明：${formatFallbackReason("zh-CN", reason)}`,
    canvasControlHint: "点击画面即可实时发送鼠标与键盘控制",
    canvasReadOnlyHint: "当前为只读观看模式 — 已禁止一切远端输入",
    canvasWaitingFrame: "端到端加密通道已建立，正在等待首帧画面传输...",
    fullscreenBtn: "全屏画面",
    exitFullscreenBtn: "退出全屏",
    hostSharingHeading: (peerId) => `正在向 ${peerId} 共享本机屏幕`,
    hostSharingDesc: (enabled) =>
      enabled
        ? "对端当前拥有桌面鼠标与键盘控制权限，您可以随时一键降级为仅观看或立即停止共享。"
        : "对端当前仅可观看屏幕，远程鼠标和键盘输入已被本机拦截。",
    quickKeysAria: "快捷组合键",
    softKeyboardAria: "文本与软键盘输入",
    softKeyboardInputAria: "远端输入文本",
    softKeyboardPlaceholder: "输入文本并一键发送到远端",
    sendSoftKeyboardBtn: "发送文本",
    toggleOrientationBtn: "横竖屏",
    zoomInBtn: "放大 +",
    zoomOutBtn: "缩小 -",
    resetZoomBtn: "1.0x",
    backgroundBtn: "释放所有按键",
    resumeBtn: "恢复前台",
    revokeControlBtn: "降级为仅观看",
    endSessionBtn: "结束会话",
    endedStageText: (sid, reason) =>
      `会话 ${sid} 已结束（${END_REASON_NAMES["zh-CN"][reason]}）。所有媒体采集与输入通道已安全释放。`,
    returnIdleBtn: "返回空闲",
    serverHeading: "信令服务器与域名连接",
    serverUrlLabel: "信令服务器地址 / 域名",
    serverUrlPlaceholder: "例如 desk.example.com 或 wss://desk.example.com/ws/v1",
    serverUrlHint:
      "支持直接输入域名（如 desk.example.com 自动使用 wss://）、ws://、wss://、IPv4 与 IPv6 地址。",
    localIdEditLabel: "本机设备识别码（4-64 位字母数字/下划线/短横线）",
    saveReconnectBtn: "保存并重新连接",
    reconnectBtn: "立即重连",
    serverGuideText:
      "两端设备需连接到同一台 NovaDesk Signal 服务器。本机使用持久化 Ed25519 密钥对完成注册并校验对端公钥指纹。",
    networkOverviewHeading: "身份指纹与 P2P 穿透能力",
    currentEndpointLabel: "当前信令地址",
    p2pCapabilitiesText:
      "系统默认优先协商 IPv6 P2P 直连与局域网直连，同时结合 Signal 内置 STUN（UDP 3478）与公共 STUN 并发执行 UDP NAT 打洞，严格防火墙或对称 NAT 下自动无感回落至端到端加密中继。",
    logsHeading: "运行与安全审计日志",
    emptyLogsText: "暂无运行日志记录。",
    activityLogAria: "运行日志列表",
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
    otpLabel: "一次性访问密码",
    otpDisabledLabel: "一次性密码已停用",
    showPasswordBtn: "显示",
    hidePasswordBtn: "隐藏",
    copyPasswordBtn: "复制密码",
    copiedPasswordBtn: "已复制密码",
    copyCredentialsBtn: "复制识别码+密码",
    copiedCredentialsBtn: "已复制识别码和密码",
    refreshOtpBtn: "刷新密码",
    permanentPwSetChip: "长期密码：已启用",
    permanentPwUnsetChip: "长期密码：未设置",
    requirePwChip: "策略：仅密码直连",
    allowPromptChip: "策略：允许弹窗授权",
    configureAuthBtn: "安全与密码设置",
    peerPasswordLabel: "访问密码（选填）",
    peerPasswordPlaceholder: "输入一次性密码或长期密码（留空则等待对方弹窗确认）",
    peerPasswordHint: "若对端已开启密码验证，输入密码可通过端到端会话摘要直接鉴权连接。",
    hostAuthHeading: "访问密码与安全策略",
    hostAuthDesc: "一次性密码每次使用后自动轮换；长期密码仅在本机派生并保存密钥摘要，不传输也不落盘明文。",
    enableOtpLabel: "启用 6 位一次性临时密码",
    requirePwLabel: "仅允许密码连接（关闭免密弹窗请求）",
    permanentPwInputLabel: "设置或更新长期访问密码",
    permanentPwPlaceholder: "输入 6-64 位长期密码（留空保持不变）",
    permanentPwHint: "保存后会覆盖原有长期密码；仅保存不可逆派生密钥。",
    saveAuthConfigBtn: "保存安全策略",
    clearPermanentPwBtn: "清除长期密码",
    rejectReasonText: (reason) => {
      switch (reason) {
        case "invalid_password":
          return "对端拒绝连接：访问密码错误。";
        case "password_required":
          return "对端要求输入访问密码，未允许免密弹窗接入。";
        case "too_many_password_attempts":
          return "对端拒绝连接：密码尝试次数过多，请 1 分钟后再试。";
        case "device_busy_or_controller_only":
          return "对端当前正忙或为仅控制端设备，无法被控。";
        default:
          return `连接未获批准（${reason}）。`;
      }
    },
  },
  "en-US": {
    htmlLang: "en-US",
    appTitle: "NovaDesk Remote Desktop",
    loading: "Initializing NovaDesk...",
    sidebarAria: "Primary navigation",
    brandSubtitle: APP_VERSION_LABEL,
    langGroupAria: "Interface language switcher",
    langZh: "简体中文",
    langEn: "English",
    navDevices: "My Devices",
    navSession: "Remote Desktop",
    navSettings: "Server & Settings",
    navLogs: "Activity Log",
    tabDevices: "Devices",
    tabSession: "Remote",
    tabSettings: "Settings",
    tabLogs: "Logs",
    mobileNavAria: "Mobile pagination navigation",
    authorizingShareText: "Waiting for system screen sharing authorization...",
    titleDevices: "My Devices & Quick Connect",
    titleSession: "Remote Desktop Console",
    titleSettings: "Server & Device Settings",
    titleLogs: "Runtime & Security Audit Log",
    subtitleDevices: "Share your device ID & access password or connect to a remote peer securely",
    subtitleSession: "Live stream viewport, E2E path telemetry, and remote input controls",
    subtitleSettings: "Manage signaling endpoint, permanent password, and access policy",
    subtitleLogs: "Inspect transport negotiation, password auth, and security events",
    trayTitle: "System Tray",
    trayCloseToggle: "Minimize to tray on close",
    trayHideBtn: "Hide to Tray",
    localCardAria: "Local device identity",
    localDevice: (id) => `Device ID: ${id}`,
    copyIdBtn: "Copy ID",
    copiedIdBtn: "Copied",
    keyFingerprint: "Key Fingerprint:",
    controllerState: (enabled) => `Controller: ${enabled ? "Enabled" : "Disabled"}`,
    hostState: (canHost) => `Host: ${canHost ? "Enabled" : "Controller-Only"}`,
    statusStripAria: "Device status",
    platformBadge: (p) => `Platform: ${PLATFORM_NAMES["en-US"][p]}`,
    signalStatusBadge: (s) => `Signaling: ${formatSignalState("en-US", s)}`,
    pathBadge: (path, endpoint) =>
      `Path: ${formatConnectionPathLabel("en-US", path, endpoint)}`,
    thisDeviceHeading: "This Device",
    connectHeading: "Connect to Remote Device",
    remoteIdLabel: "Remote Device ID",
    remoteIdPlaceholder: "e.g. 482 910 374",
    remoteIdHint: "Enter a 4–64 character peer Device ID; peer approval is required before streaming.",
    requestControlBtn: "Request Control",
    requestViewOnlyBtn: "View-Only",
    offlineHintBanner:
      "Not connected to signaling server. Configure your domain or ws:// / wss:// endpoint under Server & Settings.",
    savedDevicesHeading: "Saved Devices",
    addDeviceHeading: "Add Device",
    addDeviceIdLabel: "Device ID",
    addDeviceIdPlaceholder: "4-64 char ID",
    addDeviceAliasLabel: "Alias",
    addDeviceAliasPlaceholder: "e.g. Office Workstation",
    saveDeviceBtn: "Save Device",
    emptySavedDevices: "No saved devices yet. Add one below or connect to a peer to save it automatically.",
    selectDeviceBtn: (id) => `Select ${id}`,
    quickConnectBtn: "Connect",
    removeDeviceBtn: "Remove",
    sessionHeading: "Remote Session",
    idleStageText: "Idle — enter a peer Device ID to connect, or wait for an incoming request.",
    callingText: (peerId, scope) =>
      `Calling ${peerId} (${SCOPE_NAMES["en-US"][scope]})...`,
    callingSubtext:
      "Waiting for peer authorization in their prompt (Wayland hosts may also show a system screen-share dialog).",
    cancelCallBtn: "Cancel Call",
    incomingStageText: (peerId) =>
      `Incoming request from ${peerId} awaiting decision...`,
    metricSession: (id) => `Session: ${id}`,
    metricPeer: (id) => `Peer: ${id}`,
    metricRole: (role) => `Role: ${ROLE_NAMES["en-US"][role]}`,
    metricScope: (scope) => `Scope: ${SCOPE_NAMES["en-US"][scope]}`,
    metricInput: (enabled) => `Input: ${enabled ? "Authorized" : "Blocked"}`,
    metricResolution: (w, h, fps) =>
      w > 0 && h > 0 ? `Video: ${w}×${h} · ${fps} FPS` : `Video: ${fps} FPS`,
    metricScale: (mode) => `Scale: ${SCALE_NAMES["en-US"][mode]}`,
    metricOrientation: (o) => `Orientation: ${ORIENTATION_NAMES["en-US"][o]}`,
    metricZoom: (zoom) => `Zoom: ${zoom.toFixed(1)}x`,
    metricLifecycle: (lc) => `Lifecycle: ${LIFECYCLE_NAMES["en-US"][lc]}`,
    metricEndpoint: (ep) => `Endpoint: ${ep}`,
    metricSas: (sas) => `SAS: ${sas}`,
    metricRtt: (ms) => `RTT: ${ms}ms`,
    scaleGroupAria: "Scale mode",
    scaleFitBtn: "Fit",
    scaleActualBtn: "100% Actual",
    scaleStretchBtn: "Stretch",
    qualityGroupAria: "Stream quality",
    qualitySmoothBtn: "Smooth",
    qualityBalancedBtn: "Balanced",
    qualitySharpBtn: "Sharp",
    fallbackReasonBanner: (reason) =>
      `Path note: ${formatFallbackReason("en-US", reason)}`,
    canvasControlHint: "Click the viewport to send live mouse & keyboard input",
    canvasReadOnlyHint: "Read-Only mode — remote input is blocked",
    canvasWaitingFrame: "E2E encrypted channel established, waiting for first video frame...",
    fullscreenBtn: "Fullscreen",
    exitFullscreenBtn: "Exit Fullscreen",
    hostSharingHeading: (peerId) => `Sharing Local Screen with ${peerId}`,
    hostSharingDesc: (enabled) =>
      enabled
        ? "The controller currently has mouse and keyboard access. You can revoke control to view-only or stop sharing anytime."
        : "The controller is currently limited to view-only mode. Remote mouse and keyboard input are blocked.",
    quickKeysAria: "Shortcut keys",
    softKeyboardAria: "Soft keyboard & text input",
    softKeyboardInputAria: "Remote text input",
    softKeyboardPlaceholder: "Type text to send to remote host",
    sendSoftKeyboardBtn: "Send Text",
    toggleOrientationBtn: "Rotate",
    zoomInBtn: "Zoom +",
    zoomOutBtn: "Zoom -",
    resetZoomBtn: "1.0x",
    backgroundBtn: "Release Keys",
    resumeBtn: "Resume",
    revokeControlBtn: "Revoke Control",
    endSessionBtn: "End Session",
    endedStageText: (sid, reason) =>
      `Session ${sid} ended (${END_REASON_NAMES["en-US"][reason]}). Capture and input channels released.`,
    returnIdleBtn: "Return to Idle",
    serverHeading: "Signaling Server & Domain Setup",
    serverUrlLabel: "Signaling Server URL / Domain",
    serverUrlPlaceholder: "e.g. desk.example.com or wss://desk.example.com/ws/v1",
    serverUrlHint:
      "Supports bare domains (e.g. desk.example.com auto-uses wss://), ws://, wss://, IPv4, and IPv6 endpoints.",
    localIdEditLabel: "Local Device ID (4-64 chars: A-Za-z0-9_-)",
    saveReconnectBtn: "Save & Reconnect",
    reconnectBtn: "Reconnect",
    serverGuideText:
      "Both devices must connect to the same NovaDesk Signal server. Identity keys persist on disk and pin peers via TOFU verification.",
    networkOverviewHeading: "Identity & P2P NAT Traversal",
    currentEndpointLabel: "Active Signal Endpoint",
    p2pCapabilitiesText:
      "Prioritizes IPv6 P2P and LAN direct links concurrently with UDP NAT hole punching (using Signal's built-in UDP STUN responder plus public STUN), seamlessly falling back to E2E encrypted relay on symmetric NATs.",
    logsHeading: "Runtime & Security Audit Log",
    emptyLogsText: "No activity log entries yet.",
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
    otpLabel: "One-Time Password",
    otpDisabledLabel: "One-time password disabled",
    showPasswordBtn: "Show",
    hidePasswordBtn: "Hide",
    copyPasswordBtn: "Copy Password",
    copiedPasswordBtn: "Copied Password",
    copyCredentialsBtn: "Copy ID + Password",
    copiedCredentialsBtn: "Copied ID & Password",
    refreshOtpBtn: "Refresh",
    permanentPwSetChip: "Permanent Password: Set",
    permanentPwUnsetChip: "Permanent Password: Not Set",
    requirePwChip: "Policy: Password Required",
    allowPromptChip: "Policy: Prompt Allowed",
    configureAuthBtn: "Password Policy",
    peerPasswordLabel: "Access Password (optional)",
    peerPasswordPlaceholder: "One-time or permanent password (leave blank for prompt)",
    peerPasswordHint: "Verified via a session-bound cryptographic proof; plaintext is never sent over signaling.",
    hostAuthHeading: "Access Passwords & Security Policy",
    hostAuthDesc: "One-time passwords rotate automatically after each use; permanent passwords store only a locally derived key.",
    enableOtpLabel: "Enable 6-character one-time password",
    requirePwLabel: "Require password for incoming connections (block promptless calls)",
    permanentPwInputLabel: "Set or Update Permanent Password",
    permanentPwPlaceholder: "6-64 characters (leave blank to keep current)",
    permanentPwHint: "Saving replaces any existing permanent password with a derived key.",
    saveAuthConfigBtn: "Save Security Policy",
    clearPermanentPwBtn: "Clear Permanent Password",
    rejectReasonText: (reason) => {
      switch (reason) {
        case "invalid_password":
          return "Rejected by peer: invalid access password.";
        case "password_required":
          return "Peer requires an access password and blocks promptless requests.";
        case "too_many_password_attempts":
          return "Rejected by peer: too many failed password attempts (wait 60s).";
        case "device_busy_or_controller_only":
          return "Peer is busy or controller-only and cannot host a session.";
        default:
          return `Connection rejected by peer (${reason}).`;
      }
    },
  },
};
