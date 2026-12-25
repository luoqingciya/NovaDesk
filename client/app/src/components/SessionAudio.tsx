import { useEffect, useRef, useState } from "react";
import { Volume2, VolumeX } from "lucide-react";
import type { ClientBridge } from "../api/clientBridge";
import type { ClientSnapshot } from "../types/session";
import { playback, type PlaybackHandler } from "./pcm";

export function SessionAudio({ bridge, sid, status = "off", host, zh }: {
  bridge: ClientBridge; sid: string; status: ClientSnapshot["audio_state"]; host?: boolean; zh: boolean;
}) {
  const context = useRef<AudioContext | null>(null);
  const player = useRef<PlaybackHandler | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const pending = status === "requested";
  const active = pending || status === "live";
  function close() {
    player.current?.dispose();
    player.current = null;
    void context.current?.close().catch(() => {});
    context.current = null;
  }
  useEffect(() => () => {
    if (!host && context.current) {
      close();
      void bridge.setAudio(sid, false).catch(() => {});
    }
  }, [bridge, sid, host]);
  useEffect(() => {
    if (!active) close();
  }, [active]);
  async function change(enabled: boolean) {
    setBusy(true);
    setError(false);
    try {
      if (!host && enabled) {
        close();
        const ctx = new AudioContext();
        context.current = ctx;
        await ctx.resume();
        if (context.current === ctx) {
          const handler = playback(ctx);
          player.current = handler;
          await bridge.setAudio(sid, true, handler);
        }
      } else {
        await bridge.setAudio(sid, enabled);
        close();
      }
    } catch {
      close();
      setError(true);
    } finally {
      setBusy(false);
    }
  }
  const failed = error || status === "failed";
  if (host) {
    if (!active && !failed) return null;
    return <div className="warn-banner" role="status">
      <span>{failed ? (zh ? "系统声音共享失败" : "Audio sharing failed") :
        pending ? (zh ? "对方请求收听所有系统声音，远程输入已暂停（30 秒内确认）" : "Peer requests all system audio. Input paused for up to 30s.") :
          (zh ? "正在共享系统声音" : "Sharing system audio")}</span>
      {pending && <button disabled={busy} onClick={() => void change(true)}>{zh ? "允许共享" : "Allow"}</button>}
      <button disabled={busy} onClick={() => void change(false)}>
        {pending ? (zh ? "拒绝" : "Decline") : (zh ? "关闭" : "Stop")}
      </button>
    </div>;
  }
  const label = pending ? (zh ? "等待同意，远程输入已暂停，点击取消" : "Input paused pending approval, click to cancel") :
    active ? (zh ? "停止收听" : "Stop listening") :
      failed ? (zh ? "声音不可用，重试" : "Audio unavailable, retry") :
        (zh ? "请求收听系统声音" : "Request system audio");
  return <button disabled={busy} aria-label={label} title={label} aria-pressed={active}
    onClick={() => void change(!active)}>
    {active ? <Volume2 size={16} /> : <VolumeX size={16} />}
    {pending ? (zh ? "等待同意" : "Pending") : failed ? "!" : null}
  </button>;
}
