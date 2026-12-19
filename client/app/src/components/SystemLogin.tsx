import { useEffect, useState, type FormEvent } from "react";
import type { ClientBridge, LoginStatus } from "../api/clientBridge";
import type { Locale } from "../i18n";

const labels = {
  "zh-CN": {
    remember: "启动时在本机记住此设备的地址和端口",
    forget: "忘记地址", storageError: "无法更新本机保存的地址。",
    title: "系统远程登录（RDP）",
    help: "重启后尚未登录或桌面已锁定时，可尝试系统远程登录。请通过可信局域网或 VPN 连接，在系统客户端中验证身份。此连接独立于 NovaDesk 的设备授权和仅查看设置。",
    host: "主机名或 IP 地址", port: "端口", launch: "打开远程桌面", launched: "已请求启动系统客户端，请在其中完成登录。",
    invalid: "请输入主机名或 IP 地址和有效端口，不能使用设备识别码。",
    missing: "请安装 GNOME 连接或 Remmina 后重试。",
    failed: "无法启动，请检查系统是否已安装对应的远程桌面组件。",
    windows: "在 Windows 远程桌面设置中启用服务并指定允许登录的用户。家庭版不支持作为被控端。",
    linux: "在 GNOME 的「系统 → 远程桌面 → 远程登录」中启用服务并配置凭据。远程登录可能创建新会话，无法保证接管已锁定的桌面。",
    separate: "此服务由操作系统管理。关闭 NovaDesk 无人值守不会停用系统远程登录。服务状态不代表网络可达。",
    open: "打开系统设置", refresh: "刷新状态", checking: "正在检测本机服务",
    running: "本机服务运行中", disabled: "本机服务未启用", temporary: "运行中，未设为开机启动",
    stopped: "已配置但未运行", unavailable: "无法检测本机服务",
  },
  "en-US": {
    remember: "Remember this address and port on this computer when launching",
    forget: "Forget address", storageError: "Could not update the locally saved address.",
    title: "System remote login (RDP)",
    help: "For a rebooted or locked PC, try signing in through the system client on a trusted LAN or VPN. NovaDesk device permissions and view-only limits do not apply to this connection.",
    host: "Hostname or IP address", port: "Port", launch: "Open Remote Desktop", launched: "Client launch requested. Complete sign-in in the system client.",
    invalid: "Enter a hostname or IP address and valid port. Device IDs cannot be used.",
    missing: "Install GNOME Connections or Remmina to continue.",
    failed: "Could not launch. Check that the remote desktop components are installed.",
    windows: "Enable Remote Desktop in Windows settings and select permitted users. Windows Home cannot host connections.",
    linux: "Configure Remote Login in GNOME under System → Remote Desktop. Remote Login may start a new session instead of resuming a locked desktop.",
    separate: "The OS manages this service independently of NovaDesk unattended access. Service status does not confirm network reachability.",
    open: "Open system settings", refresh: "Refresh status", checking: "Checking local service",
    running: "Local service running", disabled: "Local service disabled", temporary: "Running without boot startup",
    stopped: "Configured but stopped", unavailable: "Local service status unavailable",
  },
};

type Props = { bridge: ClientBridge; locale: Locale };

type LoginProps = Props & { peer: string; server: string; fingerprint: string };
type Address = { host: string; port: number };

function addressKey({ peer, server, fingerprint }: LoginProps) {
  if (!peer) return null;
  try {
    const url = new URL(server);
    return "novadesk.rdp." + JSON.stringify([url.origin, url.pathname, fingerprint, peer]);
  } catch { return null; }
}

function readAddress(key: string | null): Address | null {
  if (!key) return null;
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "null");
    return typeof saved?.host === "string" && saved.host.length <= 253 &&
      Number.isInteger(saved.port) && saved.port > 0 && saved.port <= 65535 ? saved : null;
  } catch { return null; }
}

export function SystemLogin(props: LoginProps) {
  const { bridge, locale, peer } = props;
  const key = addressKey(props);
  const [saved, setSaved] = useState(() => readAddress(key));
  const [remember, setRemember] = useState(false);
  const [storageError, setStorageError] = useState(false);
  const t = labels[locale];
  const [host, setHost] = useState(saved?.host ?? "");
  const [port, setPort] = useState(String(saved?.port ?? 3389));
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<"invalid" | "missing" | "failed" | "launched">();
  async function connect(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    if (!host.trim() || /^\d+$/.test(host.trim()) || !/^\d{1,5}$/.test(port) || +port < 1 || +port > 65535) {
      setResult("invalid");
      return;
    }
    setBusy(true);
    try {
      await bridge.connectSystemLogin(host.trim(), Number(port));
      setResult("launched");
      if (key && remember) {
        const address = { host: host.trim(), port: Number(port) };
        try {
          localStorage.setItem(key, JSON.stringify(address));
          setSaved(address);
          setRemember(false);
          setStorageError(false);
        } catch { setStorageError(true); }
      }
    } catch (err) {
      setResult(err === "invalid_endpoint" ? "invalid" : err === "client_missing" ? "missing" : "failed");
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className="uu-tiered-card system-login">
      <summary>{t.title}{peer && <span className="uu-device-sub"> · {peer}</span>}</summary>
      <form className="uu-tiered-body" onSubmit={connect} onChange={() => setResult(undefined)}>
        <span className="uu-device-sub">{t.help}</span>
        <div className="system-login-fields">
          <label className="uu-connect-field">{t.host}
            <input type="text" value={host} onChange={e => setHost(e.target.value)} required
              autoComplete="off" spellCheck={false} placeholder="192.0.2.10" maxLength={253} />
          </label>
          <label className="uu-connect-field">{t.port}
            <input type="text" inputMode="numeric" maxLength={5} value={port} onChange={e => setPort(e.target.value)} required />
          </label>
          <button type="submit" disabled={busy}>{t.launch}</button>
        </div>
        {key && (
          <div className="actions">
            <label className="uu-device-sub">
              <input type="checkbox" checked={remember} disabled={busy}
                onChange={e => setRemember(e.target.checked)} /> {t.remember}
            </label>
            {saved && <button type="button" disabled={busy} onClick={() => {
              try {
                localStorage.removeItem(key);
                setSaved(null);
                setHost("");
                setPort("3389");
                setRemember(false);
                setResult(undefined);
                setStorageError(false);
              } catch { setStorageError(true); }
            }}>{t.forget}</button>}
          </div>
        )}
        {storageError && <span role="alert">{t.storageError}</span>}
        {result && <span role={result === "launched" ? "status" : "alert"}>{t[result]}</span>}
      </form>
    </details>
  );
}

export function SystemLoginSettings({ bridge, locale, windows }: Props & { windows: boolean }) {
  const t = labels[locale];
  const [status, setStatus] = useState<LoginStatus | "checking">("checking");
  const [failure, setFailure] = useState(false);
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    let current = true;
    void bridge.systemLoginStatus().catch(() => "unavailable" as const).then(s => {
      if (current) setStatus(s);
    });
    return () => { current = false; };
  }, [bridge, revision]);
  return (
    <section className="uu-tiered-card" aria-labelledby="system-login-title">
      <div className="uu-tiered-head">
        <h2 id="system-login-title">{t.title}</h2>
        <span className="uu-pill" role="status">{t[status]}</span>
      </div>
      <div className="uu-tiered-body">
        <span>{windows ? t.windows : t.linux}</span>
        <span className="uu-device-sub">{t.separate}</span>
        <div className="actions">
          <button onClick={() => {
            setFailure(false);
            void bridge.systemLoginSettings().catch(() => setFailure(true));
          }}>{t.open}</button>
          <button disabled={status === "checking"} onClick={() => {
            setStatus("checking");
            setRevision(v => v + 1);
          }}>{t.refresh}</button>
        </div>
        {failure && <span role="alert">{t.failed}</span>}
      </div>
    </section>
  );
}
