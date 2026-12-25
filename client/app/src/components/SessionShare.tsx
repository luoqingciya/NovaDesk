import { useEffect, useRef, useState } from "react";
import { Paperclip, Clipboard, Send } from "lucide-react";
import type { ClientBridge, ShareAction, ShareStatus } from "../api/clientBridge";

const messages = {
  connecting: ["等待对端支持传输，请确认双方均已升级。", "Waiting for transfer support. Check that both peers are up to date."],
  idle: ["", ""],
  offered: ["等待对方确认", "Waiting for approval"],
  incoming: ["对方请求发送", "Incoming request"],
  receiving: ["正在接收", "Receiving"],
  sending: ["正在发送", "Sending"],
  received: ["已接收，尚未保存或复制", "Received. Save or copy below."],
  sent: ["对方已收到", "Delivered"],
  stopped: ["传输已取消或被拒绝", "Cancelled or declined"],
  expired: ["两分钟无操作，传输已清除", "Cleared after two minutes of inactivity"],
  waiting_save: ["等待对方保存或清除，再发送下一项", "Waiting for the recipient to save or clear this file"],
  failed: ["读写或完整性校验失败，传输已停止", "Transfer stopped. Read, write or integrity check failed."],
  saved: ["文件已保存", "File saved"],
};

const errors: Record<string, string[]> = {
  batch: ["每批最多 16 个文件，合计不超过 1 GiB。", "Choose up to 16 files totaling at most 1 GiB."],
  size: ["内容为空或超过大小限制。", "Empty or too large."],
  name: ["文件名不受支持，请重命名。", "Unsupported file name. Rename it first."],
  exists: ["文件已存在，请另选文件名。", "File already exists. Choose another name."],
  busy: ["已有传输正在进行。", "A transfer is already in progress."],
  clipboard: ["无法访问剪贴板，请手动粘贴或复制。", "Clipboard unavailable. Paste or copy manually."],
  io: ["无法读写文件，请检查位置和权限。", "Cannot read or write the file. Check the location and permissions."],
  stale: ["传输状态已变化，请重试。", "Transfer state changed. Try again."],
};

function formatBytes(bytes: number) {
  if (bytes < 1024) return bytes + " B";
  if (bytes < 1048576) return (bytes / 1024).toFixed(1) + " KiB";
  return (bytes / 1048576).toFixed(2) + " MiB";
}

export function SessionShare({ sessionId, bridge, zh }: {
  sessionId: string; bridge: ClientBridge; zh: boolean;
}) {
  const [status, setStatus] = useState<ShareStatus>();
  const [draft, setDraft] = useState("");
  const [expanded, setExpanded] = useState(false);
  const [pending, setPending] = useState<ShareAction | null>(null);
  const busy = pending !== null;
  const [error, setError] = useState("");
  const [copied, setCopied] = useState("");
  const request = useRef(0);
  const i = zh ? 0 : 1;

  useEffect(() => {
    if (busy) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    let consecutiveFailures = 0;
    async function poll() {
      const token = request.current;
      try {
        const next = await bridge.shareAction(sessionId, "status");
        consecutiveFailures = 0;
        if (!stopped && token === request.current) {
          setStatus(prev => prev?.phase === next.phase && prev.id === next.id && prev.done === next.done &&
            prev.extended === next.extended && prev.queue?.length === next.queue?.length &&
            prev.history?.length === next.history?.length && prev.history?.[0]?.at === next.history?.[0]?.at ? prev : next);
        }
      } catch {
        consecutiveFailures += 1;
        if (!stopped && token === request.current && consecutiveFailures >= 3) {
          setStatus(undefined);
        }
      }
      if (!stopped) timer = setTimeout(poll, 750);
    }
    void poll();
    return () => { stopped = true; clearTimeout(timer); };
  }, [bridge, sessionId, busy]);

  async function act(action: ShareAction) {
    if (busy || !status) return;
    request.current++;
    setPending(action);
    setError("");
    try {
      const next = await bridge.shareAction(sessionId, action, status.id, action === "text" ? draft : undefined);
      if (action === "text") setDraft("");
      setStatus(next);
    } catch (e) {
      setError(String(e));
    } finally {
      setPending(null);
    }
  }

  async function clipboard(text?: string) {
    setError("");
    try {
      if (text === undefined) setDraft(await navigator.clipboard.readText());
      else {
        await navigator.clipboard.writeText(text);
        setCopied(status?.id ?? "");
      }
    } catch { setError("clipboard"); }
  }

  if (!status) return null;
  const phase = status.phase;
  const active = !!status.id;
  const queue = status.queue ?? [];
  const history = status.history ?? [];
  const resume = phase === "incoming" && status.done > 0;
  const bytes = new TextEncoder().encode(draft).length;
  return <section className="session-share" aria-label={zh ? "会话传输" : "Session transfers"}>
    <button type="button" aria-expanded={active || expanded} disabled={active}
      onClick={() => setExpanded(!expanded)}>
      <Paperclip size={16} />{zh ? "剪贴板与文件" : "Clipboard & files"}
    </button>
    {pending === "file" && <span role="status">{zh ? "正在选择或准备文件…" : "Selecting or preparing files…"}</span>}
    {pending === "save" && <span role="status">{zh ? "正在选择位置或保存文件…" : "Choosing a location or saving…"}</span>}
    {!busy && phase !== "idle" && <span role="status">{phase === "received" && copied === status.id
      ? (zh ? "已复制" : "Copied") : (messages[phase]?.[i] ?? "")}</span>}
    {active && <div className="share-content">
      <bdi>{status.name ?? (zh ? "纯文本" : "Plain text")}</bdi>
      <small>{status.done > 0 && phase !== "received" ? formatBytes(status.done) + " / " : ""}{formatBytes(status.size)}</small>
      {resume && <small>{zh ? "找到已接收的部分，确认后从断点继续。" : "Partial file found. Approve to continue."}</small>}
      {(phase === "receiving" || phase === "sending") && <progress value={status.done} max={status.size} />}
      {phase === "incoming" && <button type="button" className="primary" disabled={busy}
        onClick={() => void act("accept")}>{resume ? (zh ? "继续接收" : "Resume transfer") : (zh ? "接收" : "Accept transfer")}</button>}
      {phase === "received" && (status.name
        ? <button type="button" disabled={busy} onClick={() => void act("save")}>{zh ? "另存为…" : "Save as…"}</button>
        : <>
          <textarea aria-label={zh ? "收到的文本" : "Received text"} readOnly value={status.text ?? ""} />
          <button type="button" onClick={() => void clipboard(status.text ?? "")}>{zh ? "复制到剪贴板" : "Copy to clipboard"}</button>
        </>)}
      {phase !== "waiting_save" && <button type="button" disabled={busy} onClick={() => void act(phase === "received" ? "dismiss" : "cancel")}>
        {phase === "received" ? (zh ? "清除" : "Clear transfer") :
          phase === "incoming" ? (zh ? "拒收" : "Decline transfer") : (zh ? "取消传输" : "Cancel transfer")}
      </button>}
    </div>}
    {queue.length > 0 && <div className="share-content">
      <details><summary>{zh ? "排队中" : "Queued"} · {queue.length}</summary>
        <ol>{queue.map((name, key) => <li key={key}><bdi>{name}</bdi></li>)}</ol>
      </details>
      <button type="button" disabled={busy} onClick={() => void act("clear_queue")}>
        {zh ? "清空待发送队列" : "Clear queued files"}</button>
    </div>}
    {expanded && !active && phase !== "connecting" && <div className="share-content">
      <small>{zh ? "仅发送手动选择的内容。对方确认后传输，2 分钟无操作自动清除。" :
        "Only selected content is sent after approval. Transfers expire after 2 minutes of inactivity."}</small>
      <textarea rows={2} aria-label={zh ? "待发送文本" : "Text to send"} value={draft}
        disabled={busy} maxLength={65536} placeholder={zh ? "粘贴或输入文本" : "Paste or type text"}
        onChange={e => setDraft(e.target.value)} />
      <small>{bytes.toLocaleString()} / 65,536 B</small>
      <button type="button" disabled={busy} onClick={() => void clipboard()}>
        <Clipboard size={15} />{zh ? "粘贴" : "Paste"}</button>
      <button type="button" disabled={busy || !bytes || bytes > 65536} onClick={() => void act("text")}>
        <Send size={15} />{zh ? "发送文本" : "Send text"}</button>
      <button type="button" disabled={busy} onClick={() => void act("file")}>
        <Paperclip size={15} />{zh ? "选择并发送文件" : "Choose & send files"} ≤ {status.extended ? 512 : 8} MiB</button>
      {status.extended && <small>{zh
        ? "每批最多 16 个文件，合计 ≤ 1 GiB，逐个确认。断线后 10 分钟内重新连接并选择原文件可续传。"
        : "Up to 16 files, 1 GiB total. Approve each file. Reconnect and reselect the same file within 10 minutes to resume."}</small>}
    </div>}
    {history.length > 0 && <details className="share-history">
      <summary>{zh ? "本次会话传输记录" : "Session transfer history"} · {history.length}</summary>
      <ol>{history.map((entry, key) => <li key={key}>
        <time>{new Date(entry.at).toLocaleTimeString(zh ? "zh-CN" : "en-US")}</time>
        <span>{entry.outgoing ? (zh ? "发送" : "Sent") : (zh ? "接收" : "Incoming")}</span>
        <bdi>{entry.name ?? (zh ? "纯文本" : "Plain text")}</bdi>
        <small>{formatBytes(entry.size)}</small>
        <span>{entry.result === "received" ? (zh ? "已接收" : "Received") : (messages[entry.result]?.[i] ?? "")}</span>
      </li>)}</ol>
      <button type="button" disabled={busy} onClick={() => void act("clear_history")}>
        {zh ? "清空记录" : "Clear history"}</button>
    </details>}
    {error && <span role="alert">{(errors[error] ?? errors.stale)[i]}</span>}
  </section>;
}
