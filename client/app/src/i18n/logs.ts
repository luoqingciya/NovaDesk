import type { Locale, LogLevel } from "./types";

export function classifyLogEntry(entry: string): LogLevel {
  const lower = entry.toLowerCase();
  if (
    lower.includes("failed") ||
    lower.includes("rejected") ||
    lower.includes("error")
  ) {
    return "error";
  }
  if (
    lower.includes("disconnected") ||
    lower.includes("ended") ||
    lower.includes("revoked") ||
    lower.includes("fallback") ||
    lower.includes("timed out")
  ) {
    return "warn";
  }
  if (
    lower.includes("connected") ||
    lower.includes("accepted") ||
    lower.includes("auto-accepted") ||
    lower.includes("ready") ||
    lower.includes("saved") ||
    lower.includes("updated")
  ) {
    return "success";
  }
  return "info";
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

const EXACT_LOG_ZH: Record<string, string> = {
  "Desktop unavailable, sharing stopped": "桌面不可用，已停止共享",
  "Client initialized": "客户端已初始化",
  "Refreshed one-time access password": "已刷新一次性访问密码",
  "Updated host access password policy": "已更新本机访问密码策略",
  "App backgrounded -> released all held inputs": "应用进入后台，已释放所有按键",
  "App foregrounded -> resumed session viewport": "应用回到前台，已恢复画面",
  "Window hidden to system tray": "窗口已隐藏至系统托盘",
  "Quit requested": "正在退出程序",
  "Peer rejected remote session": "对方已拒绝远程连接",
  "CallResponse missing callee public key": "协议异常：对方应答缺少公钥",
  "Rejected incoming call": "已拒绝远程连接请求",
  "Control revoked -> downgraded to view_only, inputs released": "已撤销控制权，降级为仅观看并释放按键",
  "Host revoked remote control": "被控端已撤销远程控制权限",
  "Reset session to idle": "会话已重置为空闲",
  "Cleared saved Wayland portal tokens": "已清除已保存的 Wayland 共享令牌",
};

function translateLogToken(token: string, map: Record<string, string>): string {
  return map[token] ?? token;
}

const LOG_PATTERNS_ZH: [RegExp, (m: RegExpExecArray) => string][] = [
  [/^Trusted device (added|removed): (\S+)$/, (m) => (m[1] === "added" ? "已添加可信设备 " : "已移除可信设备 ") + m[2]],
  [/^Desktop wait (.+) -> (\w+)$/, (m) => `等待桌面（${m[1]}）· ${translateLogToken(m[2], {
    waiting: "等待系统登录", locked: "等待解锁", busy: "设备忙", ready: "桌面已就绪",
    offline: "设备离线", manual: "需要手动连接", expired: "已过期", identity_changed: "设备身份已变化",
  })}`],
  [/^Device (.+) ready \(([^)]+)\)$/, (m) => `设备 ${m[1]} 已就绪（指纹 ${m[2]}）`],
  [/^Server config updated -> (.+)$/, (m) => `信令地址已更新：${m[1]}`],
  [/^Connected & registered at (.+)$/, (m) => `已连接并注册到信令服务器：${m[1]}`],
  [/^Signaling connect error: (.+)$/, (m) => `信令连接失败：${m[1]}`],
  [/^Heartbeat failed: (.+)$/, (m) => `心跳检测失败：${m[1]}`],
  [/^Signaling disconnected: (.+)$/, (m) => `信令连接已断开：${m[1]}`],
  [/^Saved device (.+)$/, (m) => `已保存常用设备：${m[1]}`],
  [/^Scale mode -> (.+)$/, (m) => `画面缩放已切换：${translateLogToken(m[1], LOG_SCALE_ZH)}`],
  [/^Video quality -> (.+)$/, (m) => `画质预设已切换：${translateLogToken(m[1], LOG_QUALITY_ZH)}`],
  [/^Close to tray -> (true|false)$/, (m) => `关闭窗口驻留托盘：${m[1] === "true" ? "开启" : "关闭"}`],
  [/^Start minimized -> (true|false)$/, (m) => `启动时最小化到托盘：${m[1] === "true" ? "开启" : "关闭"}`],
  [/^Clipboard sync -> (true|false)$/, (m) => `剪贴板自动同步：${m[1] === "true" ? "开启" : "关闭"}`],
  [/^Active display -> (\d+)$/, (m) => `活动显示器已切换：${m[1] === "1" ? "全部屏幕" : `屏幕 ${Number(m[1]) - 1}`}`],
  [/^Pre-authorized Wayland portal \(([^)]+)\)$/, (m) => `已预授权 Wayland 屏幕共享（${translateLogToken(m[1], LOG_SCOPE_ZH)}）`],
  [/^Locale -> (.+)$/, (m) => `界面语言已切换：${m[1] === "zh-CN" ? "简体中文" : m[1] === "en-US" ? "English" : m[1]}`],
  [/^Sent soft keyboard batch \((\d+) key events\)$/, (m) => `已发送软键盘输入（共 ${m[1]} 个按键事件）`],
  [/^Viewport transform -> ([^,]+),\s*(.+)$/, (m) => {
    const orient = m[1].toLowerCase() === "portrait" ? "竖屏" : m[1].toLowerCase() === "landscape" ? "横屏" : m[1];
    return `视图已调整：${orient}，${m[2]}`;
  }],
  [/^Calling (.+) \(([^)]+)\)$/, (m) => `正在呼叫 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`],
  [/^Incoming call from (.+)$/, (m) => `收到来自 ${m[1]} 的连接请求`],
  [/^Rejected (.+): too many failed password attempts$/, (m) => `已拒绝 ${m[1]}：密码尝试次数过多`],
  [/^Rejected (.+): invalid access password$/, (m) => `已拒绝 ${m[1]}：访问密码错误`],
  [/^Rejected (.+): access password required$/, (m) => `已拒绝 ${m[1]}：需要提供访问密码`],
  [/^Rejected ([^:]+)$/, (m) => `已拒绝会话 ${m[1]}`],
  [/^Auto-accepted (.+) via one-time password \(OTP rotated\) \(([^)]+)\)$/, (m) => `已通过一次性密码自动放行 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}，临时密码已轮换）`],
  [/^Auto-accepted (.+) via permanent password \(([^)]+)\)$/, (m) => `已通过长期密码自动放行 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`],
  [/^Auto-accepted (.+) via trusted device \(([^)]+)\)$/, (m) => `已通过信任设备验证自动放行 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`],
  [/^Accepted (.+) \(([^)]+)\); negotiating transport\.\.\.$/, (m) => `已同意 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}），正在协商传输通道...`],
  [/^Accepted (.+) as ([^ ]+)$/, (m) => `已接受会话 ${m[1]}（${translateLogToken(m[2], LOG_SCOPE_ZH)}）`],
  [/^Peer accepted \(([^)]+)\); negotiating E2E transport\.\.\.$/, (m) => `对方已同意（${translateLogToken(m[1], LOG_SCOPE_ZH)}），正在建立端到端通道...`],
  [/^Peer rejected (?:remote )?session \(([^)]+)\)$/, (m) => `对方已拒绝连接（${translateLogToken(m[1], LOG_REJECT_REASON_ZH)}）`],
  [/^Host capture failed to start: (.+)$/, (m) => `本机画面采集启动失败：${m[1]}`],
  [/^Host transport setup failed: (.+)$/, (m) => `被控端传输通道建立失败：${m[1]}`],
  [/^Controller transport setup failed: (.+)$/, (m) => `控制端传输通道建立失败：${m[1]}`],
  [/^Host streaming live \(([^,]+),\s*SAS ([^)]+)\)$/, (m) => `本机画面已开始推送（${translateLogToken(m[1], LOG_PATH_ZH)}，校验码 ${m[2]}）`],
  [/^Connected to (.+) \(([^,]+),\s*SAS ([^)]+)\)$/, (m) => `已连接到 ${m[1]}（${translateLogToken(m[2], LOG_PATH_ZH)}，校验码 ${m[3]}）`],
  [/^Connected \(([^)]+)\)$/, (m) => `已建立连接（${translateLogToken(m[1], LOG_PATH_ZH)}）`],
  [/^Screen capture error: (.+)$/, (m) => `屏幕采集异常：${m[1]}`],
  [/^Host changed permission -> (.+)$/, (m) => `被控端已调整权限：${translateLogToken(m[1], LOG_SCOPE_ZH)}`],
  [/^Session ended by peer \(([^)]+)\)$/, (m) => `对方已结束会话（${translateLogToken(m[1], LOG_END_REASON_ZH)}）`],
  [/^Session ended \(([^)]+)\)$/, (m) => `会话已结束（${translateLogToken(m[1], LOG_END_REASON_ZH)}）`],
  [/^Ended (.+) \(([^)]+)\)$/, (m) => `会话 ${m[1]} 已结束（${translateLogToken(m[2], LOG_END_REASON_ZH)}）`],
  [/^Session disconnected: (.+)$/, (m) => `会话连接断开：${m[1]}`],
  [/^Server notice \(([^)]+)\): (.+)$/, (m) => `服务器提示（${m[1]}）：${m[2]}`],
];

export function formatLogEntry(entry: string, locale: Locale): string {
  if (locale === "en-US") {
    return entry;
  }
  const exact = EXACT_LOG_ZH[entry];
  if (exact) {
    return exact;
  }
  for (const [pattern, render] of LOG_PATTERNS_ZH) {
    const m = pattern.exec(entry);
    if (m) {
      return render(m);
    }
  }
  return entry;
}
