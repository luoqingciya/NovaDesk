import { useLayoutEffect, useRef, useState } from "react";
import type { ClientBridge, DesktopStatus } from "./api/clientBridge";

const messages = {
  offline: ["设备仍离线", "Device still offline"],
  waiting: ["等待系统登录和桌面客户端启动", "Waiting for sign-in and desktop startup"],
  locked: ["等待解锁或切回原用户", "Waiting for unlock or user switch"],
  busy: ["等待对端结束当前会话", "Waiting for the host to finish another session"],
  manual: ["无法确认免密访问权限，请手动连接。", "Passwordless access unconfirmed. Connect manually."],
  expired: ["等待已过期，请重新连接。", "Wait expired. Please reconnect."],
  identity_changed: ["设备身份已变化，请先核对公钥。", "Device identity changed. Verify the key first."],
  error: ["状态查询失败，请检查网络及双方版本。", "Status unavailable. Check connectivity and versions."],
  checking: ["正在查询桌面状态", "Checking desktop status"],
};

export function DesktopWait({ initial, sessionId, bridge, zh, onReady }: {
  initial: string; sessionId: string; bridge: ClientBridge; zh: boolean; onReady: () => void;
}) {
  const [status, setStatus] = useState<keyof typeof messages | null>(null);
  const cancel = useRef<(() => void) | null>(null);
  const ready = useRef(onReady);
  useLayoutEffect(() => { ready.current = onReady; }, [onReady]);
  useLayoutEffect(() => () => cancel.current?.(), [bridge, sessionId]);

  function start() {
    if (cancel.current) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const deadline = Date.now() + 300_000;
    const expiry = setTimeout(expire, 300_000);
    function stop() {
      stopped = true;
      clearTimeout(timer);
      clearTimeout(expiry);
      cancel.current = null;
    }
    function expire() {
      stop();
      setStatus("expired");
    }
    async function poll() {
      if (Date.now() >= deadline) return expire();
      let state: DesktopStatus | "error";
      try { state = await bridge.checkDesktop(sessionId); }
      catch { state = "error"; }
      if (stopped) return;
      if (Date.now() >= deadline) return expire();
      if (state === "ready") {
        stop();
        setStatus(null);
        ready.current();
        return;
      }
      const nextStatus: keyof typeof messages = state in messages ? state : "error";
      setStatus(nextStatus);
      if (["waiting", "locked", "busy", "offline"].includes(nextStatus)) {
        timer = setTimeout(poll, 5000);
      } else stop();
    }
    cancel.current = stop;
    setStatus("checking");
    void poll();
  }

  const running = status && ["checking", "waiting", "locked", "busy", "offline"].includes(status);
  return <div className="uu-tiered-card">
    <div className="uu-tiered-body">
      {!status && <p role="alert">{initial}</p>}
      <p>{zh ? "在此页最多等待 5 分钟。可信设备可免密重连一次。" :
        "Stay here for up to 5 minutes. Trusted devices can reconnect once without a password."}</p>
      {status && <p role="status">{messages[status]?.[zh ? 0 : 1] ?? ""}</p>}
      {running
        ? <button type="button" onClick={() => { cancel.current?.(); setStatus(null); }}>
          {zh ? "取消等待" : "Cancel wait"}</button>
        : <button type="button" onClick={start}>{zh ? "等待桌面就绪" : "Wait for desktop"}</button>}
    </div>
  </div>;
}
