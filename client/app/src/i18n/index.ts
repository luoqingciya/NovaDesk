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
const APP_VERSION_LABEL = `v${typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : "0.1.0-Beta.6"}`;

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
  dismissErrorAria: string;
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
  editConnection: string;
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
  cancel: string;
  confirmRemove: string;
  savedHint: string;
  invalidId: string;
  selfCall: string;
  copyError: string;
  recent: string;
  emptyRecent: string;
  recentHint: string;
  searchDevices: string;
  nothingFound: string;
  rename: string;
  pin: string;
  unpin: string;
  favorite: string;
  lastConnected: string;
  removeRecent: string;
  mode: string;
  controlMode: string;
  pasteHint: string;
  pasted: string;
  waiting: string;
  editRetry: string;
  retry: string;
  startSession: string;
  unsaved: string;
  discard: string;
  savedNotice: string;
  theme: string;
  system: string;
  light: string;
  dark: string;
  narrowNav: string;
  wideNav: string;
  details: string;
  resumeViewer: string;
  keyboard: string;
  touchHelp: string;
  readonlyHelp: string;
  confirmEnd: string;
  focusMode: string;
  exitFocus: string;
  sessionActive: string;
  showControls: string;
  controlCenter: string;
  primaryDisplay: string;
  maximize: string;
  restore: string;
  performance: string;
  elapsed: string;
  closePanel: string;
  windowFailed: string;
  closeWindow: string;
  lowLatency: string;
  lowLatencyHint: string;
  legacyStream: string;
  capture: string;
  encode: string;
  delivery: string;
  render: string;
  total: string;
  adaptive: string;
  frameTime: string;
  viewerPin: string;
  viewerUnpin: string;
  logSearch: string;
  errorsOnly: string;
  removePassword: string;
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
  loginStartup: string;
  startMinimized: string;
  unattended: string;
  unattendedHelp: string;
  autoControl: string;
  trustedPeers: string;
  trustedHelp: string;
  trustDisabled: string;
  unattendedReadinessTitle: string;
  presenceServiceLabel: string;
  presenceStatusText: (s: string) => string;
  presenceInstallHint: string;
  presenceRefreshBtn: string;
  unattendedNoCredentialWarn: string;
  unattendedRequirePwNoPermWarn: string;
  waylandPortalTitle: string;
  waylandTokenReady: string;
  waylandTokenMissing: string;
  waylandPreauthControlBtn: string;
  waylandPreauthViewBtn: string;
  waylandClearTokensBtn: string;
  trustThisDeviceBtn: string;
  untrustThisDeviceBtn: string;
  trustedBadge: string;
  hostAuthDesc: string;
  enableOtpLabel: string;
  requirePwLabel: string;
  permanentPwInputLabel: string;
  permanentPwPlaceholder: string;
  permanentPwHint: string;
  saveAuthConfigBtn: string;
  clearPermanentPwBtn: string;
  rejectReasonText: (reason: string) => string;
  deviceOnlineBadge: string;
  controllingBannerBadge: string;
  beingControlledBannerBadge: string;
  controllingBannerDesc: string;
  beingControlledBannerDesc: string;
  disconnectAllBtn: string;
  connectionEstablishedText: string;
  showRemoteWindowBtn: string;
  minimizeRemoteWindowBtn: string;
  remoteWindowTitle: (peer: string) => string;
  connectThisDeviceBtn: string;
  viewOnlyThisDeviceBtn: string;
  settingsTabAll: string;
  settingsTabGeneral: string;
  settingsTabSecurity: string;
  settingsTabNetwork: string;
  switchOnText: string;
  switchOffText: string;
  generalAppInfoTitle: string;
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
    low_latency: { "zh-CN": "低延迟", "en-US": "Low latency" },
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

const LOG_SCOPE_ZH: Record<string, string> = {
  Control: "完整控制",
  control: "完整控制",
  ViewOnly: "仅观看",
  view_only: "仅观看",
};

const LOG_SCALE_ZH: Record<string, string> = {
  Fit: "适应窗口",
  fit: "适应窗口",
  Actual: "100% 原尺寸",
  actual: "100% 原尺寸",
  Stretch: "拉伸填充",
  stretch: "拉伸填充",
};

const LOG_QUALITY_ZH: Record<string, string> = {
  Smooth: "流畅",
  smooth: "流畅",
  Balanced: "均衡",
  balanced: "均衡",
  Sharp: "高清",
  LowLatency: "低延迟",
  low_latency: "低延迟",
  sharp: "高清",
};

const LOG_PATH_ZH: Record<string, string> = {
  Direct: "直连",
  direct: "直连",
  Relay: "加密中继",
  relay: "加密中继",
  NegotiatingDirect: "正在协商通道",
  negotiating_direct: "正在协商通道",
  FallbackToRelay: "切换至中继",
  fallback_to_relay: "切换至中继",
  Disconnected: "未连接",
  disconnected: "未连接",
};

const LOG_END_REASON_ZH: Record<string, string> = {
  UserEnded: "用户主动结束",
  user_ended: "用户主动结束",
  Revoked: "权限已撤销或拒绝",
  revoked: "权限已撤销或拒绝",
  Timeout: "连接超时",
  timeout: "连接超时",
  PeerOffline: "对端离线",
  peer_offline: "对端离线",
  ProtocolError: "协议异常",
  protocol_error: "协议异常",
};

const LOG_REJECT_REASON_ZH: Record<string, string> = {
  invalid_password: "访问密码错误",
  desktop_unavailable: "对端桌面已锁定或会话不可用",
  device_offline: "设备离线",
  desktop_not_ready: "设备在线，桌面尚未就绪",
  policy_changed: "对端安全策略已更改",
  password_required: "需要访问密码",
  too_many_password_attempts: "密码尝试次数过多",
  device_busy_or_controller_only: "对方正忙或仅支持控制端",
  user_rejected: "对方手动拒绝",
  revoked: "已拒绝",
};

function translateLogToken(token: string, map: Record<string, string>): string {
  return map[token] ?? token;
}

export function formatLogEntry(entry: string, locale: Locale): string {
  if (locale === "en-US") {
    return entry;
  }

  const trust = /^Trusted device (added|removed): (\S+)$/.exec(entry);
  if (trust) return (trust[1] === "added" ? "已添加可信设备 " : "已移除可信设备 ") + trust[2];
  const wait = /^Desktop wait (.+) -> (\w+)$/.exec(entry);
  if (wait) {
    const state = translateLogToken(wait[2], {
      waiting: "等待系统登录", locked: "等待解锁", busy: "设备忙", ready: "桌面已就绪",
      offline: "设备离线", manual: "需要手动连接", expired: "已过期", identity_changed: "设备身份已变化",
    });
    return `等待桌面（${wait[1]}）· ${state}`;
  }

  switch (entry) {
    case "Desktop unavailable, sharing stopped":
      return "桌面不可用，已停止共享";
    case "Client initialized":
      return "客户端已初始化";
    case "Refreshed one-time access password":
      return "已刷新一次性访问密码";
    case "Updated host access password policy":
      return "已更新本机访问密码策略";
    case "App backgrounded -> released all held inputs":
      return "应用进入后台，已释放所有按键";
    case "App foregrounded -> resumed session viewport":
      return "应用回到前台，已恢复画面";
    case "Window hidden to system tray":
      return "窗口已隐藏至系统托盘";
    case "Quit requested":
      return "正在退出程序";
    case "Peer rejected remote session":
      return "对方已拒绝远程连接";
    case "CallResponse missing callee public key":
      return "协议异常：对方应答缺少公钥";
    case "Rejected incoming call":
      return "已拒绝远程连接请求";
    case "Control revoked -> downgraded to view_only, inputs released":
      return "已撤销控制权，降级为仅观看并释放按键";
    case "Host revoked remote control":
      return "被控端已撤销远程控制权限";
    case "Reset session to idle":
      return "会话已重置为空闲";
    default:
      break;
  }

  let m: RegExpMatchArray | null;

  if ((m = entry.match(/^Device (.+) ready \(([^)]+)\)$/))) {
    return `设备 ${m[1]} 已就绪（指纹 ${m[2]}）`;
  }
  if ((m = entry.match(/^Server config updated -> (.+)$/))) {
    return `信令地址已更新：${m[1]}`;
  }
  if ((m = entry.match(/^Connected & registered at (.+)$/))) {
    return `已连接并注册到信令服务器：${m[1]}`;
  }
  if ((m = entry.match(/^Signaling connect error: (.+)$/))) {
    return `信令连接失败：${m[1]}`;
  }
  if ((m = entry.match(/^Heartbeat failed: (.+)$/))) {
    return `心跳检测失败：${m[1]}`;
  }
  if ((m = entry.match(/^Signaling disconnected: (.+)$/))) {
    return `信令连接已断开：${m[1]}`;
  }
  if ((m = entry.match(/^Saved device (.+)$/))) {
    return `已保存常用设备：${m[1]}`;
  }
  if ((m = entry.match(/^Scale mode -> (.+)$/))) {
    return `画面缩放已切换：${translateLogToken(m[1], LOG_SCALE_ZH)}`;
  }
  if ((m = entry.match(/^Video quality -> (.+)$/))) {
    return `画质预设已切换：${translateLogToken(m[1], LOG_QUALITY_ZH)}`;
  }
  if ((m = entry.match(/^Close to tray -> (true|false)$/))) {
    return `关闭窗口驻留托盘：${m[1] === "true" ? "开启" : "关闭"}`;
  }
  if ((m = entry.match(/^Start minimized -> (true|false)$/))) {
    return `启动时最小化到托盘：${m[1] === "true" ? "开启" : "关闭"}`;
  }
  if ((m = entry.match(/^Clipboard sync -> (true|false)$/))) {
    return `剪贴板自动同步：${m[1] === "true" ? "开启" : "关闭"}`;
  }
  if ((m = entry.match(/^Active display -> (\d+)$/))) {
    return `活动显示器已切换：${m[1] === "1" ? "全部屏幕" : `屏幕 ${Number(m[1]) - 1}`}`;
  }
  if ((m = entry.match(/^Pre-authorized Wayland portal \(([^)]+)\)$/))) {
    return `已预授权 Wayland 屏幕共享（${translateLogToken(m[1], LOG_SCOPE_ZH)}）`;
  }
  if (entry === "Cleared saved Wayland portal tokens") {
    return "已清除已保存的 Wayland 共享令牌";
  }
  if ((m = entry.match(/^Locale -> (.+)$/))) {
    const label = m[1] === "zh-CN" ? "简体中文" : m[1] === "en-US" ? "English" : m[1];
    return `界面语言已切换：${label}`;
  }
  if ((m = entry.match(/^Sent soft keyboard batch \((\d+) key events\)$/))) {
    return `已发送软键盘输入（共 ${m[1]} 个按键事件）`;
  }
  if ((m = entry.match(/^Viewport transform -> ([^,]+),\s*(.+)$/))) {
    const orient =
      m[1].toLowerCase() === "portrait"
        ? "竖屏"
        : m[1].toLowerCase() === "landscape"
          ? "横屏"
          : m[1];
    return `视图已调整：${orient}，${m[2]}`;
  }
  if ((m = entry.match(/^Calling (.+) \(([^)]+)\)$/))) {
    return `正在呼叫 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`;
  }
  if ((m = entry.match(/^Incoming call from (.+)$/))) {
    return `收到来自 ${m[1]} 的连接请求`;
  }
  if ((m = entry.match(/^Rejected (.+): too many failed password attempts$/))) {
    return `已拒绝 ${m[1]}：密码尝试次数过多`;
  }
  if ((m = entry.match(/^Rejected (.+): invalid access password$/))) {
    return `已拒绝 ${m[1]}：访问密码错误`;
  }
  if ((m = entry.match(/^Rejected (.+): access password required$/))) {
    return `已拒绝 ${m[1]}：需要提供访问密码`;
  }
  if ((m = entry.match(/^Rejected ([^:]+)$/))) {
    return `已拒绝会话 ${m[1]}`;
  }
  if ((m = entry.match(/^Auto-accepted (.+) via one-time password \(OTP rotated\) \(([^)]+)\)$/))) {
    return `已通过一次性密码自动放行 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}，临时密码已轮换）`;
  }
  if ((m = entry.match(/^Auto-accepted (.+) via permanent password \(([^)]+)\)$/))) {
    return `已通过长期密码自动放行 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`;
  }
  if ((m = entry.match(/^Auto-accepted (.+) via trusted device \(([^)]+)\)$/))) {
    return `已通过信任设备验证自动放行 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`;
  }
  if ((m = entry.match(/^Accepted (.+) \(([^)]+)\); negotiating transport\.\.\.$/))) {
    return `已同意 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}），正在协商传输通道...`;
  }
  if ((m = entry.match(/^Accepted (.+) as ([^ ]+)$/))) {
    return `已接受会话 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`;
  }
  if ((m = entry.match(/^Peer accepted \(([^)]+)\); negotiating E2E transport\.\.\.$/))) {
    return `对方已同意（${translateLogToken(m[1], LOG_SCOPE_ZH)}），正在建立端到端通道...`;
  }
  if ((m = entry.match(/^Peer rejected (?:remote )?session \(([^)]+)\)$/))) {
    return `对方已拒绝连接（${translateLogToken(m[1], LOG_REJECT_REASON_ZH)}）`;
  }
  if ((m = entry.match(/^Host capture failed to start: (.+)$/))) {
    return `本机画面采集启动失败：${m[1]}`;
  }
  if ((m = entry.match(/^Host transport setup failed: (.+)$/))) {
    return `被控端传输通道建立失败：${m[1]}`;
  }
  if ((m = entry.match(/^Controller transport setup failed: (.+)$/))) {
    return `控制端传输通道建立失败：${m[1]}`;
  }
  if ((m = entry.match(/^Host streaming live \(([^,]+),\s*SAS ([^)]+)\)$/))) {
    return `本机画面已开始推送（${translateLogToken(m[1], LOG_PATH_ZH)}，校验码 ${m[2]}）`;
  }
  if ((m = entry.match(/^Connected to (.+) \(([^,]+),\s*SAS ([^)]+)\)$/))) {
    return `已连接到 ${m[1]}（${translateLogToken(m[2], LOG_PATH_ZH)}，校验码 ${m[3]}）`;
  }
  if ((m = entry.match(/^Connected \(([^)]+)\)$/))) {
    return `已建立连接（${translateLogToken(m[1], LOG_PATH_ZH)}）`;
  }
  if ((m = entry.match(/^Screen capture error: (.+)$/))) {
    return `屏幕采集异常：${m[1]}`;
  }
  if ((m = entry.match(/^Host changed permission -> (.+)$/))) {
    return `被控端已调整权限：${translateLogToken(m[1], LOG_SCOPE_ZH)}`;
  }
  if ((m = entry.match(/^Session ended by peer \(([^)]+)\)$/))) {
    return `对方已结束会话（${translateLogToken(m[1], LOG_END_REASON_ZH)}）`;
  }
  if ((m = entry.match(/^Session ended \(([^)]+)\)$/))) {
    return `会话已结束（${translateLogToken(m[1], LOG_END_REASON_ZH)}）`;
  }
  if ((m = entry.match(/^Ended (.+) \(([^)]+)\)$/))) {
    return `会话 ${m[1]} 已结束（${translateLogToken(m[2], LOG_END_REASON_ZH)}）`;
  }
  if ((m = entry.match(/^Session disconnected: (.+)$/))) {
    return `会话连接断开：${m[1]}`;
  }
  if ((m = entry.match(/^Server notice \(([^)]+)\): (.+)$/))) {
    return `服务器提示（${m[1]}）：${m[2]}`;
  }

  return entry;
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
    dismissErrorAria: "关闭错误提示",
    authorizingShareText: "正在等待系统屏幕共享授权…",
    titleDevices: "我的设备",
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
    localDevice: (id) => `本机识别码：${id}`,
    copyIdBtn: "复制识别码",
    copiedIdBtn: "已复制",
    keyFingerprint: "公钥指纹：",
    controllerState: (enabled) => `控制能力：${enabled ? "已启用" : "已禁用"}`,
    hostState: (canHost) => `被控能力：${canHost ? "允许被控" : "仅控制端"}`,
    statusStripAria: "设备状态",
    platformBadge: (p) => PLATFORM_NAMES["zh-CN"][p],
    signalStatusBadge: (s) => `信令服务器${formatSignalState("zh-CN", s)}`,
    pathBadge: (path, endpoint) =>
      `链路：${formatConnectionPathLabel("zh-CN", path, endpoint)}`,
    thisDeviceHeading: "本机设备",
    connectHeading: "连接远程设备",
    remoteIdLabel: "输入对端设备识别码",
    editConnection: "修改连接信息",
    remoteIdHint: "输入对端 4-64 位识别码发起连接；被控端确认授权后立即建立端到端通道。",
    requestControlBtn: "请求远程控制",
    requestViewOnlyBtn: "仅查看",
    offlineHintBanner:
      "未连接到信令服务器，请在「设置」中配置地址。",
    savedDevicesHeading: "常用设备",
    addDeviceHeading: "添加常用设备",
    addDeviceIdLabel: "设备识别码",
    addDeviceIdPlaceholder: "输入 4-64 位设备码",
    addDeviceAliasLabel: "设备备注名",
    addDeviceAliasPlaceholder: "例如 办公室电脑",
    saveDeviceBtn: "保存设备",
    cancel: "取消",
    confirmRemove: "确认移除",
    savedHint: "添加常用设备，下次可直接连接。",
    invalidId: "设备识别码需为 4–64 位，可包含字母、数字、下划线和短横线。",
    selfCall: "无法连接到本机，请输入其他设备的识别码。",
    copyError: "复制失败，请检查剪贴板权限。",
    recent: "最近连接",
    emptyRecent: "暂无成功连接的设备",
    recentHint: "成功连接后，最近使用的设备会显示在这里。",
    searchDevices: "搜索备注或识别码",
    nothingFound: "没有匹配的结果",
    rename: "修改备注",
    pin: "置顶",
    unpin: "取消置顶",
    favorite: "添加到常用设备",
    lastConnected: "上次连接",
    removeRecent: "移除连接记录",
    mode: "连接模式",
    controlMode: "远程控制",
    pasteHint: "可粘贴识别码或完整连接信息",
    pasted: "已填入识别码和密码，请核对后连接",
    waiting: "正在发起请求…",
    editRetry: "重新输入密码",
    retry: "重新连接",
    startSession: "前往连接",
    unsaved: "有未保存的更改",
    discard: "撤销更改",
    savedNotice: "设置已保存",
    theme: "外观主题",
    system: "跟随系统",
    light: "浅色",
    dark: "深色",
    narrowNav: "收起侧栏",
    wideNav: "展开侧栏",
    details: "连接详情",
    resumeViewer: "返回远控",
    keyboard: "键盘",
    touchHelp: "轻点左键 · 长按右键 · 双指缩放和平移",
    readonlyHelp: "仅查看 · 双指缩放和平移",
    confirmEnd: "确定结束远程会话？",
    focusMode: "隐藏工具栏",
    exitFocus: "显示工具栏",
    sessionActive: "连接已保留",
    showControls: "快捷操作",
    controlCenter: "控制中心",
    primaryDisplay: "显示屏 1（主显示器）",
    maximize: "最大化",
    restore: "还原",
    performance: "性能浮窗",
    elapsed: "连接时长",
    closePanel: "关闭面板",
    windowFailed: "无法执行窗口操作",
    closeWindow: "关闭窗口（保持连接）",
    lowLatency: "低延迟",
    lowLatencyHint: "最高 60 FPS，自动适应网络。优先使用 H.264，设备不支持时回退到 JPEG。",
    legacyStream: "对端未协商",
    capture: "采集",
    encode: "编码",
    delivery: "传输",
    render: "绘制",
    total: "采集到绘制",
    adaptive: "网络自适应",
    frameTime: "解码",
    viewerPin: "固定控制中心",
    viewerUnpin: "取消固定控制中心",
    logSearch: "搜索日志",
    errorsOnly: "仅错误和警告",
    removePassword: "确认清除长期密码",
    emptySavedDevices: "暂无保存的设备。",
    selectDeviceBtn: (id) => `选中 ${id}`,
    quickConnectBtn: "连接",
    removeDeviceBtn: "移除",
    sessionHeading: "远程会话",
    idleStageText: "暂无活动会话 — 发起连接或等待接入。",
    callingText: (peerId, scope) =>
      `正在呼叫 ${peerId}（${SCOPE_NAMES["zh-CN"][scope]}）...`,
    callingSubtext: "等待对方确认授权...",
    cancelCallBtn: "取消呼叫",
    incomingStageText: (peerId) => `收到来自 ${peerId} 的连接请求，请在弹窗中确认...`,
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
    canvasControlHint: "点击画面发送键鼠控制",
    canvasReadOnlyHint: "只读模式 · 已禁止远端输入",
    canvasWaitingFrame: "通道已建立，等待首帧画面...",
    fullscreenBtn: "全屏画面",
    exitFullscreenBtn: "退出全屏",
    hostSharingHeading: (peerId) => `正在向 ${peerId} 共享本机屏幕`,
    hostSharingDesc: (enabled) =>
      enabled
        ? "对方当前可控制鼠标与键盘。"
        : "对方当前仅可观看，输入已拦截。",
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
      `会话 ${sid} 已结束（${END_REASON_NAMES["zh-CN"][reason]}）。`,
    returnIdleBtn: "返回空闲",
    serverHeading: "信令服务器与域名连接",
    serverUrlLabel: "信令服务器地址 / 域名",
    serverUrlPlaceholder: "例如 desk.example.com 或 wss://desk.example.com/ws/v1",
    serverUrlHint: "支持域名（自动 wss://）、ws://、IPv4 与 IPv6。",
    localIdEditLabel: "本机设备识别码",
    saveReconnectBtn: "保存并重新连接",
    reconnectBtn: "立即重连",
    serverGuideText: "配置与对端一致的信令服务器，支持 Ed25519 指纹校验。",
    networkOverviewHeading: "身份指纹与 P2P 穿透能力",
    currentEndpointLabel: "当前信令地址",
    p2pCapabilitiesText:
      "优先 IPv6/局域网直连与 UDP STUN 打洞，受限时自动回落加密中继。",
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
    copyCredentialsBtn: "复制识别码和密码",
    copiedCredentialsBtn: "已复制识别码和密码",
    refreshOtpBtn: "刷新密码",
    permanentPwSetChip: "长期密码：已启用",
    permanentPwUnsetChip: "长期密码：未设置",
    requirePwChip: "策略：必须提供密码",
    allowPromptChip: "策略：允许弹窗授权",
    configureAuthBtn: "安全与密码设置",
    peerPasswordLabel: "访问密码（选填）",
    peerPasswordPlaceholder: "输入一次性或长期密码",
    peerPasswordHint: "若对端已开启密码验证，输入密码可通过端到端会话摘要直接鉴权连接。",
    hostAuthHeading: "访问密码与安全策略",
    loginStartup: "登录系统后自动启动 NovaDesk",
    startMinimized: "启动时最小化到系统托盘",
    unattended: "无人值守访问（信任设备免密）",
    unattendedHelp: "允许已勾选的信任设备免密自动接听；输入正确的一次性/长期密码默认即可直连控制，无需本机确认。",
    autoControl: "允许无人值守远程控制（关闭时仅查看）",
    trustedPeers: "信任设备免密访问",
    trustedHelp: "仅勾选已核对身份的设备。成功连接后设备会出现在这里。取消勾选并保存即可撤销。",
    trustDisabled: "已要求密码，信任设备也需输入密码。",
    unattendedReadinessTitle: "无人值守就绪状态",
    presenceServiceLabel: "登录前在线服务",
    presenceStatusText: (s) => {
      switch (s) {
        case "running":
          return "运行中";
        case "stopped":
          return "已启用但未运行";
        case "disabled":
          return "已安装未启用";
        case "not_installed":
          return "未安装";
        default:
          return "无法检测";
      }
    },
    presenceInstallHint: "如需在登录系统前显示在线状态，请运行安装包内 presence 目录的管理脚本。",
    presenceRefreshBtn: "刷新状态",
    unattendedNoCredentialWarn: "已开启无人值守，但尚未设置长期密码或信任设备，远端仍需本机确认。",
    unattendedRequirePwNoPermWarn: "已要求仅允许密码连接但未设置长期密码，请设置长期密码或启用一次性密码。",
    waylandPortalTitle: "Wayland 屏幕共享预授权",
    waylandTokenReady: "已保存",
    waylandTokenMissing: "未授权",
    waylandPreauthControlBtn: "预授权远程控制",
    waylandPreauthViewBtn: "预授权仅查看",
    waylandClearTokensBtn: "清除授权令牌",
    trustThisDeviceBtn: "设为信任设备",
    untrustThisDeviceBtn: "取消信任",
    trustedBadge: "已信任",
    hostAuthDesc: "输对一次性密码或长期密码将直接连接并授予权限（无需本机点确认）；一次性密码用后自动轮换，长期密码仅本地派生保存。",
    enableOtpLabel: "启用 6 位一次性密码",
    requirePwLabel: "仅允许密码连接",
    permanentPwInputLabel: "设置或更新长期访问密码",
    permanentPwPlaceholder: "6-64 位密码",
    permanentPwHint: "留空保持不变。",
    saveAuthConfigBtn: "保存安全策略",
    clearPermanentPwBtn: "清除长期密码",
    rejectReasonText: (reason) => {
      switch (reason) {
        case "desktop_unavailable":
          return "对端桌面已锁定或会话不可用。解锁或切回原用户后，请重新连接。";
        case "device_offline":
          return "设备离线。";
        case "desktop_not_ready":
          return "设备在线，桌面尚未就绪。请登录系统并启动 NovaDesk 后重试。";
        case "policy_changed":
          return "对端安全策略已更改，请重新连接。";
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
    deviceOnlineBadge: "在线",
    controllingBannerBadge: "远控中",
    beingControlledBannerBadge: "被控中",
    controllingBannerDesc: "本机正在控制此电脑",
    beingControlledBannerDesc: "对端正在连接此电脑",
    disconnectAllBtn: "断开所有远控",
    connectionEstablishedText: "已建立远程连接",
    showRemoteWindowBtn: "显示远控窗口",
    minimizeRemoteWindowBtn: "收起远控窗口",
    remoteWindowTitle: (peer) => `NovaDesk · 远程控制 ${peer}`,
    connectThisDeviceBtn: "远程控制",
    viewOnlyThisDeviceBtn: "观看模式",
    settingsTabAll: "全部",
    settingsTabGeneral: "常规",
    settingsTabSecurity: "安全",
    settingsTabNetwork: "网络",
    switchOnText: "开",
    switchOffText: "关",
    generalAppInfoTitle: "应用与环境信息",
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
    dismissErrorAria: "Dismiss error",
    authorizingShareText: "Waiting for system screen sharing authorization...",
    titleDevices: "My Devices",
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
    localDevice: (id) => `Device ID: ${id}`,
    copyIdBtn: "Copy ID",
    copiedIdBtn: "Copied",
    keyFingerprint: "Key Fingerprint:",
    controllerState: (enabled) => `Controller: ${enabled ? "Enabled" : "Disabled"}`,
    hostState: (canHost) => `Host: ${canHost ? "Enabled" : "Controller-Only"}`,
    statusStripAria: "Device status",
    platformBadge: (p) => PLATFORM_NAMES["en-US"][p],
    signalStatusBadge: (s) => `Server ${formatSignalState("en-US", s)}`,
    pathBadge: (path, endpoint) =>
      `Path: ${formatConnectionPathLabel("en-US", path, endpoint)}`,
    thisDeviceHeading: "This Device",
    connectHeading: "Connect to Remote Device",
    remoteIdLabel: "Remote Device ID",
    editConnection: "Edit connection",
    remoteIdHint: "Enter a 4–64 character peer Device ID; peer approval is required before streaming.",
    requestControlBtn: "Request Control",
    requestViewOnlyBtn: "View-Only",
    offlineHintBanner:
      "Offline. Set a signaling domain or URL in Server & Settings.",
    savedDevicesHeading: "Saved Devices",
    addDeviceHeading: "Add Device",
    addDeviceIdLabel: "Device ID",
    addDeviceIdPlaceholder: "4-64 char ID",
    addDeviceAliasLabel: "Alias",
    addDeviceAliasPlaceholder: "e.g. Office Workstation",
    saveDeviceBtn: "Save Device",
    cancel: "Cancel",
    confirmRemove: "Confirm removal",
    savedHint: "Add a device for quick access next time.",
    invalidId: "Use 4–64 letters, numbers, underscores or hyphens for the device ID.",
    selfCall: "Enter a different device ID to connect.",
    copyError: "Copy failed. Check clipboard permissions.",
    recent: "Recent",
    emptyRecent: "No successful connections yet",
    recentHint: "Devices appear here after you connect.",
    searchDevices: "Search by alias or ID",
    nothingFound: "No matches found",
    rename: "Edit alias",
    pin: "Pin",
    unpin: "Unpin",
    favorite: "Save to devices",
    lastConnected: "Last connected",
    removeRecent: "Remove from recent",
    mode: "Connection mode",
    controlMode: "Control",
    pasteHint: "Paste an ID or ID with password",
    pasted: "ID and password filled. Check before connecting.",
    waiting: "Sending request…",
    editRetry: "Re-enter password",
    retry: "Try again",
    startSession: "Start a connection",
    unsaved: "Unsaved changes",
    discard: "Discard changes",
    savedNotice: "Settings saved",
    theme: "Appearance",
    system: "System",
    light: "Light",
    dark: "Dark",
    narrowNav: "Collapse sidebar",
    wideNav: "Expand sidebar",
    details: "Connection details",
    resumeViewer: "Resume",
    keyboard: "Keyboard",
    touchHelp: "Tap to click · Hold for right-click · Pinch or pan with two fingers",
    readonlyHelp: "View only · Pinch or pan with two fingers",
    confirmEnd: "End this remote session?",
    focusMode: "Hide toolbar",
    exitFocus: "Show toolbar",
    sessionActive: "Session is still active",
    showControls: "Quick actions",
    controlCenter: "Control center",
    primaryDisplay: "Display 1 (Primary)",
    maximize: "Maximize",
    restore: "Restore",
    performance: "Performance overlay",
    elapsed: "Session duration",
    closePanel: "Close panel",
    windowFailed: "Window action unavailable",
    closeWindow: "Close window (keep session active)",
    lowLatency: "Low latency",
    lowLatencyHint: "Up to 60 FPS, adapted to the network. Uses H.264 when available, otherwise JPEG.",
    legacyStream: "Legacy peer",
    capture: "Capture",
    encode: "Encode",
    delivery: "Delivery",
    render: "Draw",
    total: "Capture to draw",
    adaptive: "Adaptive",
    frameTime: "Decode",
    viewerPin: "Pin control center",
    viewerUnpin: "Unpin control center",
    logSearch: "Search activity",
    errorsOnly: "Errors and warnings",
    removePassword: "Confirm password removal",
    emptySavedDevices: "No saved devices yet.",
    selectDeviceBtn: (id) => `Select ${id}`,
    quickConnectBtn: "Connect",
    removeDeviceBtn: "Remove",
    sessionHeading: "Remote Session",
    idleStageText: "Idle — start a connection or wait for an incoming request.",
    callingText: (peerId, scope) =>
      `Calling ${peerId} (${SCOPE_NAMES["en-US"][scope]})...`,
    callingSubtext: "Waiting for peer authorization...",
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
        ? "Controller has mouse and keyboard access."
        : "View-only mode; remote input is blocked.",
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
    serverUrlHint: "Supports domain (auto wss://), ws://, IPv4, or IPv6.",
    localIdEditLabel: "Local Device ID",
    saveReconnectBtn: "Save & Reconnect",
    reconnectBtn: "Reconnect",
    serverGuideText: "Connect both peers to the same Signal server (TOFU Ed25519 keys).",
    networkOverviewHeading: "Identity & P2P NAT Traversal",
    currentEndpointLabel: "Active Signal Endpoint",
    p2pCapabilitiesText:
      "Prioritizes IPv6/LAN direct & UDP STUN hole punching, with automatic E2E relay fallback.",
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
    peerPasswordPlaceholder: "OTP or permanent password",
    peerPasswordHint: "Verified via a session-bound cryptographic proof; plaintext is never sent over signaling.",
    hostAuthHeading: "Access Passwords & Security Policy",
    loginStartup: "Start NovaDesk at sign-in",
    startMinimized: "Start minimized to system tray",
    unattended: "Unattended access",
    unattendedHelp: "Automatically accept trusted devices without a password. Valid OTP or permanent passwords connect directly without a local prompt.",
    autoControl: "Allow unattended control (otherwise view only)",
    trustedPeers: "Passwordless access for trusted devices",
    trustedHelp: "Only select devices you verified. Devices appear after a successful connection. Uncheck and save to revoke.",
    trustDisabled: "Password required even for trusted devices.",
    unattendedReadinessTitle: "Unattended readiness",
    presenceServiceLabel: "Pre-login presence service",
    presenceStatusText: (s) => {
      switch (s) {
        case "running":
          return "Running";
        case "stopped":
          return "Enabled but stopped";
        case "disabled":
          return "Installed (disabled)";
        case "not_installed":
          return "Not installed";
        default:
          return "Unavailable";
      }
    },
    presenceInstallHint: "To show online status before sign-in, install the service from the bundled presence folder.",
    presenceRefreshBtn: "Refresh",
    unattendedNoCredentialWarn: "Unattended access is on, but no permanent password or trusted device is configured yet.",
    unattendedRequirePwNoPermWarn: "Password-only mode is on without a permanent password. Set one for reliable unattended access.",
    waylandPortalTitle: "Wayland screen-share pre-authorization",
    waylandTokenReady: "Saved",
    waylandTokenMissing: "Not authorized",
    waylandPreauthControlBtn: "Authorize control",
    waylandPreauthViewBtn: "Authorize view-only",
    waylandClearTokensBtn: "Clear tokens",
    trustThisDeviceBtn: "Trust this device",
    untrustThisDeviceBtn: "Remove trust",
    trustedBadge: "Trusted",
    hostAuthDesc: "Valid OTP or permanent passwords connect directly without local confirmation; OTP rotates per use and permanent passwords store only a derived key.",
    enableOtpLabel: "Enable 6-character one-time password",
    requirePwLabel: "Require password for incoming connections (block promptless calls)",
    permanentPwInputLabel: "Set or Update Permanent Password",
    permanentPwPlaceholder: "6-64 characters",
    permanentPwHint: "Leave blank to keep current.",
    saveAuthConfigBtn: "Save Security Policy",
    clearPermanentPwBtn: "Clear Permanent Password",
    rejectReasonText: (reason) => {
      switch (reason) {
        case "desktop_unavailable":
          return "Remote desktop locked or unavailable. Unlock or return to the original session, then reconnect.";
        case "device_offline":
          return "Device offline.";
        case "desktop_not_ready":
          return "Device online. Sign in to the OS and start NovaDesk, then retry.";
        case "policy_changed":
          return "The host access policy changed. Please reconnect.";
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
    deviceOnlineBadge: "Online",
    controllingBannerBadge: "Controlling",
    beingControlledBannerBadge: "Sharing",
    controllingBannerDesc: "Controlling this device",
    beingControlledBannerDesc: "Remote peer connected",
    disconnectAllBtn: "Disconnect All",
    connectionEstablishedText: "Remote Connection Established",
    showRemoteWindowBtn: "Show Remote Window",
    minimizeRemoteWindowBtn: "Minimize Window",
    remoteWindowTitle: (peer) => `NovaDesk · Remote ${peer}`,
    connectThisDeviceBtn: "Remote Control",
    viewOnlyThisDeviceBtn: "View-Only",
    settingsTabAll: "All",
    settingsTabGeneral: "General",
    settingsTabSecurity: "Security",
    settingsTabNetwork: "Network",
    switchOnText: "On",
    switchOffText: "Off",
    generalAppInfoTitle: "App & Runtime",
  },
};
