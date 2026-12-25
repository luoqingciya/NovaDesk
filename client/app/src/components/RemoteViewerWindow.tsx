import { SessionAudio } from "./SessionAudio";
import { displayRegion } from "./displayRegion";
import { SessionShare } from "./SessionShare";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Camera, PanelsTopLeft, ChevronDown, ZoomIn, ZoomOut, Activity, Copy, Gauge, Keyboard, Maximize, Minimize, Minus, Monitor,
  Pin, PinOff, RefreshCw, Signal, SlidersHorizontal, Square, X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ClientBridge } from "../api/clientBridge";
import appIcon from "../assets/novadesk-icon.png";
import { MESSAGES, type Locale } from "../i18n";
import type { ClientSnapshot } from "../types/session";
import { VK_CODES } from "../utils/keyMap";
import { phoneLabels } from "./MobileDevices";
import { RemoteCanvas, type RemoteCanvasHandle } from "./RemoteCanvas";
import { useViewerStats } from "./useViewerStats";
import "../styles/viewer.css";

interface RemoteViewerWindowProps {
  bridge: ClientBridge;
  snapshot: ClientSnapshot;
  locale: Locale;
  isPopupOverlay: boolean;
  actionError?: string | null;
  onDismissError?: () => void;
  initialTool?: "panel" | "keyboard";
  onPreview?: (blob: Blob) => void;
  onMinimizePopup?: () => void;
  onRunAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
  onSendComboKey: (modifiers: number[], key: number) => Promise<void>;
  onEndSession: () => void;
}

export function RemoteViewerWindow(props: RemoteViewerWindowProps) {
  const { session } = props.snapshot;
  const t = MESSAGES[props.locale];
  if (session.kind !== "active" || session.role !== "controller") {
    return (
      <div className="viewer-idle">
        {t.idleStageText}
        {(props.onMinimizePopup || props.bridge.isNativeDesktopWindow) && (
          <button onClick={props.onMinimizePopup ?? (() => void props.bridge.closeRemoteWindow())}>
            {t.closeWindow}
          </button>
        )}
      </div>
    );
  }
  return <ConnectedViewer key={session.session_id} {...props} session={session} />;
}

type ActiveSession = Extract<ClientSnapshot["session"], { kind: "active" }>;

function ConnectedViewer({
  bridge, snapshot, session, locale, isPopupOverlay, onMinimizePopup, initialTool, onPreview,
  onRunAction, onSendComboKey, onEndSession, actionError, onDismissError,
}: RemoteViewerWindowProps & { session: ActiveSession }) {
  const t = MESSAGES[locale];
  const { connection, mobile } = snapshot;
  const phone = snapshot.capabilities.platform === "android";
  const native = !phone && !!bridge.isNativeDesktopWindow && !isPopupOverlay;
  const peer = snapshot.saved_devices.find(d => d.id === session.peer_id)?.alias || session.peer_id;
  const root = useRef<HTMLDivElement>(null);
  const centerButton = useRef<HTMLButtonElement>(null);
  const canvasHandle = useRef<RemoteCanvasHandle | null>(null);
  const skipNextCanvasFocus = useRef(false);
  const [panel, setPanel] = useState(phone && initialTool === "panel");
  const [pinned, setPinned] = useState(false);
  const [stats, setStats] = useState(!phone);
  const [focusMode, setFocusMode] = useState(false);
  const [confirmEnd, setConfirmEnd] = useState(false);
  const [viewerToast, setViewerToast] = useState("");
  const toastTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const composing = useRef(false);
  const [typing, setTyping] = useState(phone && initialTool === "keyboard" && session.input_enabled);
  const [displayId, setDisplayId] = useState(snapshot.active_display_id ?? 1);
  const displays = snapshot.displays ?? [];
  const region = displayRegion(displays, displayId);
  const zh = locale === "zh-CN";
  const screenName = (id: number) => id === 1 ? (zh ? "全部屏幕" : "All screens")
    : (zh ? "屏幕 " : "Screen ") + (id - 1);
  const [reset, setReset] = useState(0);
  const [softKeyText, setSoftKeyText] = useState("");
  const [maximized, setMaximized] = useState(false);
  const [full, setFull] = useState(false);
  const [windowError, setWindowError] = useState(false);
  const { sample, onFrame } = useViewerStats(snapshot.controller_elapsed_ms);

  const showToast = useCallback((msg: string) => {
    if (toastTimer.current) clearTimeout(toastTimer.current);
    setViewerToast(msg);
    toastTimer.current = setTimeout(() => setViewerToast(""), 2600);
  }, []);
  useEffect(() => () => { if (toastTimer.current) clearTimeout(toastTimer.current); }, []);

  useEffect(() => {
    if (typeof snapshot.active_display_id === "number" && snapshot.active_display_id >= 1) {
      setDisplayId(snapshot.active_display_id);
    }
  }, [snapshot.active_display_id]);

  useEffect(() => {
    if (!phone && session.input_enabled && !panel) {
      if (skipNextCanvasFocus.current) {
        skipNextCanvasFocus.current = false;
        return;
      }
      canvasHandle.current?.focus();
    }
  }, [phone, session.input_enabled, panel]);

  const recordFrame = useCallback((frame: Parameters<typeof onFrame>[0], ms: number, render: number) => {
    onFrame(frame, ms, render);
  }, [onFrame]);

  const minimize = () => {
    if (phone && onPreview) {
      void canvasHandle.current?.captureBlob("image/jpeg", 0.75).then((blob) => {
        if (blob) onPreview(blob);
      });
    }
    onMinimizePopup?.();
  };

  const saveScreenshot = useCallback(async () => {
    const blob = await canvasHandle.current?.captureBlob("image/png");
    if (!blob) return;
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    a.href = url;
    a.download = `novadesk-${session.peer_id}-${stamp}.png`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    showToast(zh ? "已保存远程桌面截图" : "Saved remote desktop screenshot");
  }, [session.peer_id, showToast, zh]);
  const path = t.pathBadge(connection.path, connection.endpoint);
  const resolution = sample.width ? `${sample.width} × ${sample.height}` : "";
  const rtt = connection.rtt_ms;
  const quality = rtt === null ? "unknown" : rtt > 200 ? "poor" : rtt > 100 ? "fair" : "good";
  const selectDisplay = (nextId: number) => {
    void bridge.releaseAllInputs().catch(() => setWindowError(true));
    void bridge.setActiveDisplay?.(nextId).catch(() => {});
    setDisplayId(nextId);
    setReset(r => r + 1);
  };
  const cycleDisplay = () => {
    if (displays.length <= 1) return;
    const activeId = region?.id ?? 1;
    const valid = displays.filter(m => m.id === 1 || !!displayRegion(displays, m.id));
    if (valid.length <= 1) return;
    const idx = valid.findIndex(m => m.id === activeId);
    const next = valid[(idx + 1) % valid.length];
    selectDisplay(next.id);
  };

  useEffect(() => {
    const sync = () => {
      if (!native) {
        setFull(document.fullscreenElement === root.current);
        return;
      }
      const win = getCurrentWindow();
      void Promise.all([win.isMaximized(), win.isFullscreen()]).then(([max, fs]) => {
        setMaximized(max);
        setFull(fs);
      }).catch(() => setWindowError(true));
    };
    sync();
    window.addEventListener("resize", sync);
    document.addEventListener("fullscreenchange", sync);
    return () => {
      window.removeEventListener("resize", sync);
      document.removeEventListener("fullscreenchange", sync);
    };
  }, [native]);

  const windowAction = async (action: "drag" | "min" | "max" | "full") => {
    setWindowError(false);
    try {
      if (action === "min") {
        if (native) {
          await bridge.releaseAllInputs().catch(() => {});
          await getCurrentWindow().minimize();
        } else onMinimizePopup?.();
      } else if (action === "drag") {
        if (native && !full) await getCurrentWindow().startDragging();
      } else if (action === "full" || full || (!native && !isPopupOverlay)) {
        const entering = !full;
        if (native) {
          await getCurrentWindow().setFullscreen(entering);
          setFull(entering);
        } else if (document.fullscreenElement) {
          await document.exitFullscreen();
        } else {
          await root.current?.requestFullscreen();
        }
        if (entering && !phone) {
          showToast(zh ? "全屏模式 · 移至顶部显示工具栏 · Ctrl+Alt+F 退出" : "Fullscreen · Hover top for toolbar · Ctrl+Alt+F to exit");
        }
        closePanel(false);
      } else if (native) {
        const win = getCurrentWindow();
        await win.toggleMaximize();
        setMaximized(await win.isMaximized());
      } else {
        setMaximized(v => !v);
      }
    } catch {
      setWindowError(true);
    }
  };

  const closePanel = (focusCanvas = true) => {
    skipNextCanvasFocus.current = !focusCanvas;
    setConfirmEnd(false);
    setPanel(false);
    if (focusCanvas && !phone && session.input_enabled) {
      canvasHandle.current?.focus();
    } else {
      centerButton.current?.focus();
    }
  };
  useEffect(() => {
    if (!phone) return;
    const element = root.current!;
    const viewport = window.visualViewport;
    const resize = () => {
      element.style.height = (viewport?.height ?? window.innerHeight) + "px";
      element.style.top = (viewport?.offsetTop ?? 0) + "px";
    };
    resize();
    viewport?.addEventListener("resize", resize);
    viewport?.addEventListener("scroll", resize);
    // Defer installation so a StrictMode probe never queues a history traversal.
    let disposed = false;
    queueMicrotask(() => {
      if (!disposed) history.pushState({ viewer: session.session_id }, "");
    });
    return () => {
      disposed = true;
      viewport?.removeEventListener("resize", resize);
      viewport?.removeEventListener("scroll", resize);
      if (history.state?.viewer === session.session_id) history.back();
    };
  }, [phone, session.session_id]);

  useEffect(() => {
    if (!session.input_enabled) setTyping(false);
    if (!session.input_enabled || (phone && !typing)) setSoftKeyText("");
  }, [session.input_enabled, typing, phone]);

  useEffect(() => {
    const back = () => {
      if (confirmEnd) setConfirmEnd(false);
      else if (panel) closePanel();
      else if (typing) setTyping(false);
      else if (focusMode) setFocusMode(false);
      else {
        minimize();
        return false;
      }
      return true;
    };
    const pop = () => {
      if (back()) history.pushState({ viewer: session.session_id }, "");
    };
    if (phone) window.addEventListener("popstate", pop);
    // Title-bar actions may leave focus on the document body after a popup closes.
    const handleShortcuts = (e: KeyboardEvent) => {
      if (!phone && e.ctrlKey && e.altKey && !e.shiftKey && !e.metaKey) {
        if (e.code === "KeyF") {
          e.preventDefault();
          e.stopPropagation();
          void windowAction("full");
          return;
        }
        if (e.code === "KeyO") {
          e.preventDefault();
          e.stopPropagation();
          setStats(v => !v);
          return;
        }
        if (e.code === "KeyS") {
          e.preventDefault();
          e.stopPropagation();
          void saveScreenshot();
          return;
        }
      }
      // Never intercept modified Escape (e.g. Ctrl+Shift+Esc Task Manager or Alt+Esc).
      if (e.key !== "Escape" || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
      if (!phone && !panel && !full) return;
      // In desktop fullscreen while actively controlling the remote canvas, forward Escape to the host.
      if (!phone && !panel && full && session.input_enabled && e.target instanceof HTMLCanvasElement) {
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      if (phone) back();
      else if (panel) closePanel();
      else void windowAction("full");
    };
    document.addEventListener("keydown", handleShortcuts, true);
    return () => {
      window.removeEventListener("popstate", pop);
      document.removeEventListener("keydown", handleShortcuts, true);
    };
  });

  const changeZoom = (zoom: number) => onRunAction(() =>
    bridge.setViewportTransform(mobile.orientation, zoom)
  );
  const adjustZoom = (delta: number) => {
    if (!delta) setReset(n => n + 1);
    void changeZoom(Math.min(5, Math.max(1, delta ? mobile.zoom + delta : 1)));
  };
  const keyboardForm = (
    <form className="center-row" aria-label={t.softKeyboardAria} onSubmit={e => {
      e.preventDefault();
      if (composing.current || !softKeyText || !session.input_enabled) return;
      void onRunAction(() => bridge.sendSoftKeyboardText(softKeyText));
      setSoftKeyText("");
    }}>
      <input autoFocus={phone} autoComplete="off" aria-label={t.softKeyboardInputAria} type="text" value={softKeyText}
        onCompositionStart={() => { composing.current = true; }}
        onCompositionEnd={() => { composing.current = false; }}
        onBlur={() => { composing.current = false; }}
        disabled={!session.input_enabled} placeholder={t.softKeyboardPlaceholder}
        onChange={e => setSoftKeyText(e.target.value)} />
      <button disabled={!session.input_enabled || !softKeyText}>{t.sendSoftKeyboardBtn}</button>
      {phone && <button type="button" aria-label={t.closePanel} onClick={() => setTyping(false)}><X size={18} /></button>}
    </form>
  );

  return (
    <div ref={root} className={`viewer-shell ${phone ? "mobile-viewer" : isPopupOverlay ? "popup" : ""} ${maximized ? "maximized" : ""}`}
      role={isPopupOverlay ? "dialog" : "region"} aria-modal={isPopupOverlay || undefined}
      aria-label={t.remoteWindowTitle(session.peer_id)}>
      <div className={`viewer${phone && focusMode ? " immersive" : ""}${!phone && full ? " is-fullscreen" : ""}${panel ? " panel-open" : ""}`}>
        {phone ? !focusMode && (
          <header className="phone-bar" inert={panel}>
            <button aria-label={t.minimizeRemoteWindowBtn} onClick={minimize}><ChevronDown aria-hidden="true" /></button>
            <strong>{peer}</strong>
            {!session.input_enabled && <span className="phone-readonly">{t.requestViewOnlyBtn}</span>}
            <button aria-label={t.performance} aria-pressed={stats} onClick={() => setStats(v => !v)}>
              <Signal size={17} className={quality} aria-hidden="true" /><time aria-label={t.elapsed}>{sample.time}</time>
            </button>
            <button ref={centerButton} aria-label={t.controlCenter} aria-expanded={panel}
              onClick={() => { setTyping(false); setPanel(true); }}><SlidersHorizontal size={20} aria-hidden="true" /></button>
          </header>
        ) : (
        <header className="viewer-bar" onMouseDown={e => {
          if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
          if (e.detail === 2) void windowAction("max");
          else void windowAction("drag");
        }}>
          <div className="viewer-peer" title={t.metricPeer(session.peer_id)}>
            <img src={appIcon} alt="" draggable={false} /><span>{peer}</span>
          </div>
          {displays.length > 1 ? (
            <button
              type="button"
              className="viewer-display is-switchable"
              aria-label={`${screenName(region?.id ?? 1)} · ${zh ? "切换显示器" : "Switch display"}`}
              title={`${zh ? "点击切换显示器" : "Click to switch display"}${resolution ? ` · ${resolution}` : ""}`}
              onClick={cycleDisplay}
            >
              <Monitor size={16} aria-hidden="true" /><span>{screenName(region?.id ?? 1)}</span>
            </button>
          ) : (
            <div className="viewer-display" title={resolution || t.primaryDisplay}>
              <Monitor size={16} aria-hidden="true" /><span>{t.primaryDisplay}</span>
            </div>
          )}
          {!phone && <SessionAudio bridge={bridge} sid={session.session_id} status={snapshot.audio_state} zh={zh} />}
          <button className="viewer-signal" title={rtt === null ? path : `${path} · ${t.metricRtt(rtt)}`}
            aria-label={t.performance} aria-pressed={stats} onClick={() => setStats(v => !v)}>
            <Signal size={17} className={quality} aria-hidden="true" />
            {rtt !== null && <span className="viewer-rtt">{rtt}ms</span>}
            <time aria-label={t.elapsed}>{sample.time}</time>
          </button>
          {!session.input_enabled && <span className="viewer-readonly">{t.requestViewOnlyBtn}</span>}
          <div className="viewer-drag" />
          <button ref={centerButton} className="center-trigger" aria-label={t.controlCenter}
            aria-expanded={panel} onClick={() => setPanel(v => !v)}>
            <SlidersHorizontal size={16} aria-hidden="true" /><span>{t.controlCenter}</span>
          </button>
          {(native || onMinimizePopup) && (
            <button className="window-btn" aria-label={t.minimizeRemoteWindowBtn} title={t.minimizeRemoteWindowBtn}
              onClick={() => void windowAction("min")}><Minus size={15} aria-hidden="true" /></button>
          )}
          <button className="window-btn" aria-label={full || maximized ? t.restore : t.maximize} title={full || maximized ? t.restore : t.maximize}
            onClick={() => void windowAction("max")}>
            {full || maximized ? <Copy size={13} aria-hidden="true" /> : <Square size={12} aria-hidden="true" />}
          </button>
          <button className="window-btn end" aria-label={native || onMinimizePopup ? t.closeWindow : t.endSessionBtn} title={native || onMinimizePopup ? t.closeWindow : t.endSessionBtn} onClick={() => {
            if (native) void bridge.closeRemoteWindow().catch(() => setWindowError(true));
            else if (onMinimizePopup) onMinimizePopup();
            else onEndSession();
          }}><X size={16} aria-hidden="true" /></button>
        </header>
        )}

        <div className="viewer-screen" inert={phone && panel}>
          {phone && focusMode && <button className="restore-tools" aria-label={t.exitFocus}
            onClick={() => setFocusMode(false)}><SlidersHorizontal size={20} aria-hidden="true" /></button>}
          <RemoteCanvas region={region} embedded handleRef={canvasHandle} onTouchZoom={phone ? changeZoom : undefined} resetView={reset} bridge={bridge} inputEnabled={session.input_enabled}
            scaleMode={snapshot.scale_mode} zoom={mobile.zoom} onDecodedFrame={recordFrame}
            waitingText={t.canvasWaitingFrame}
            stalledText={zh ? "画面暂未更新 · 点击刷新" : "Stream paused · Click to refresh"}
            readOnlyHint={t.canvasReadOnlyHint}
            controlHint={t.canvasControlHint} fullscreenBtnLabel={t.fullscreenBtn}
            exitFullscreenBtnLabel={t.exitFullscreenBtn} />
          {viewerToast && (
            <div className="viewer-toast" role="status">{viewerToast}</div>
          )}
          {stats && (
            <div className={panel ? "viewer-hud shifted" : "viewer-hud"} aria-label={t.performance}>
              <span>{sample.time}</span>
              <span>{path}</span>
              {sample.width > 0 && <>
                <span>{sample.codec} · {sample.fps}{sample.target ? ` / ${sample.target}` : ""} FPS</span>
                {sample.tier > 0 && <span>{t.adaptive} −{sample.tier}</span>}
                <span>{sample.kbps} Kbps</span>
                {sample.hasTiming && <div className={sample.stale ? "viewer-hud-timing is-stale" : "viewer-hud-timing"}>
                  {sample.target > 0 && <span>{t.capture} {sample.capture} · {t.encode} {sample.encode} ms</span>}
                  {sample.delivery !== null && <span>{t.delivery} ≈ {sample.delivery} ms</span>}
                  <span>{t.frameTime} {sample.decode} · {t.render} {sample.render} ms</span>
                  {sample.total !== null && <span>{t.total} ≈ {sample.total} ms</span>}
                </div>}
              </>}
              {rtt !== null && <span>{t.metricRtt(rtt)}</span>}
              {resolution && <span>{resolution}</span>}
              {(sample.tier >= 2 || (rtt !== null && rtt > 220)) && (
                <span className="viewer-hud-warn">
                  {zh ? "网络波动 · 已自动降档保流畅" : "High jitter · adaptive smoothing active"}
                </span>
              )}
            </div>
          )}
          {windowError && <button className="viewer-error" onClick={() => setWindowError(false)}>{t.windowFailed} ×</button>}
          {!panel && actionError && <button className="viewer-error" onClick={onDismissError}>{actionError} ×</button>}
          {!phone && panel && !pinned && <div className="viewer-dismiss" onPointerDown={() => closePanel()} />}
        </div>

        {phone && !focusMode && !typing && (
          <nav className="landscape-tools" inert={panel} aria-label={t.showControls}>
            <button aria-label={t.controlCenter} onClick={() => setPanel(true)}><SlidersHorizontal />{phoneLabels[locale].actions}</button>
            <button disabled={!session.input_enabled} onClick={() => setTyping(true)}><Keyboard />{t.keyboard}</button>
            <button disabled={!session.input_enabled} onClick={() => void onSendComboKey([VK_CODES.ALT], VK_CODES.TAB)}>
              <PanelsTopLeft />{phoneLabels[locale].windows}
            </button>
          </nav>
        )}
        {phone && !focusMode && (
          <footer className="phone-tools" inert={panel}>
            {typing && session.input_enabled ? keyboardForm : <>
              <small>{session.input_enabled ? t.touchHelp : t.readonlyHelp}</small>
              <div role="group" aria-label={t.showControls}>
                <button disabled={!session.input_enabled} aria-label={t.keyboard} onClick={() => setTyping(true)}><Keyboard /></button>
                <button disabled={mobile.zoom <= 1} aria-label={t.zoomOutBtn} onClick={() => adjustZoom(-0.5)}><ZoomOut /></button>
                <button aria-label={t.resetZoomBtn} onClick={() => adjustZoom(0)}>{mobile.zoom.toFixed(1)}×</button>
                <button disabled={mobile.zoom >= 5} aria-label={t.zoomInBtn} onClick={() => adjustZoom(0.5)}><ZoomIn /></button>
                <button aria-label={t.focusMode} onClick={() => setFocusMode(true)}><Maximize size={20} /></button>
              </div>
            </>}
          </footer>
        )}
        {phone && panel && <div className="viewer-dismiss" onClick={() => closePanel()} />}
        {panel && (
          <aside className="viewer-center" aria-label={t.controlCenter}>
            {actionError && <button className="viewer-error" onClick={onDismissError}>{actionError} ×</button>}
            <div className="center-title">
              <strong>{t.controlCenter}</strong>
              {!phone && <button aria-label={pinned ? t.viewerUnpin : t.viewerPin} title={pinned ? t.viewerUnpin : t.viewerPin} aria-pressed={pinned}
                onClick={() => setPinned(v => !v)}>{pinned ? <PinOff size={16} aria-hidden="true" /> : <Pin size={16} aria-hidden="true" />}</button>}
              <button autoFocus={phone} aria-label={t.closePanel} title={t.closePanel} onClick={() => closePanel()}><X size={17} aria-hidden="true" /></button>
            </div>
            {confirmEnd ? (
              <div className="center-content">
                <strong role="alert">{t.confirmEnd}</strong>
                <div className="center-row">
                  <button autoFocus onClick={() => setConfirmEnd(false)}>{t.cancel}</button>
                  <button className="disconnect" onClick={onEndSession}>{t.endSessionBtn}</button>
                </div>
              </div>
            ) : (
            <div className="center-content">
              <div className="center-status">
                <strong>{t.metricPeer(session.peer_id)}</strong>
                {phone && <button onClick={minimize}><ChevronDown size={16} />{t.minimizeRemoteWindowBtn}</button>}
                {phone && <span>{path}</span>}
                <span>{t.metricScope(session.granted_scope)}</span>
                <span>{t.metricInput(session.input_enabled)}</span>
                {connection.short_auth_code && <span>{t.metricSas(connection.short_auth_code)}</span>}
                {connection.fallback_reason && <span>{t.fallbackReasonBanner(connection.fallback_reason)}</span>}
              </div>
              <div className="center-row" style={{ flexWrap: "wrap" }}>
                {phone ? <button onClick={() => { closePanel(); setFocusMode(true); }}>
                  <Maximize size={16} aria-hidden="true" />{t.focusMode}
                </button> : <button onClick={() => void windowAction("full")}>
                  {full ? <Minimize size={16} aria-hidden="true" /> : <Maximize size={16} aria-hidden="true" />}
                  {full ? t.exitFullscreenBtn : t.fullscreenBtn}
                </button>}
                <button aria-pressed={stats} onClick={() => setStats(v => !v)}>
                  <Activity size={16} aria-hidden="true" />{t.performance}
                </button>
                {bridge.requestKeyframe && (
                  <button
                    type="button"
                    title={zh ? "立即请求完整关键帧刷新画面" : "Request a fresh full keyframe"}
                    onClick={() => void bridge.requestKeyframe?.().catch(() => {})}
                  >
                    <RefreshCw size={15} aria-hidden="true" />{zh ? "刷新画面" : "Refresh"}
                  </button>
                )}
                {!phone && (
                  <button
                    type="button"
                    title={zh ? "保存当前画面截图 (Ctrl+Alt+S)" : "Save screenshot (Ctrl+Alt+S)"}
                    onClick={() => void saveScreenshot()}
                  >
                    <Camera size={15} aria-hidden="true" />{zh ? "截图" : "Screenshot"}
                  </button>
                )}
              </div>
              {displays.length > 1 && <>
                <h3><Monitor size={16} />{zh ? "显示器" : "Displays"}</h3>
                <div className="center-row" style={{ flexWrap: "wrap" }}>
                  {displays.map(m => <button key={m.id} aria-pressed={m.id === (region?.id ?? 1)}
                    disabled={m.id !== 1 && !displayRegion(displays, m.id)}
                    onClick={() => selectDisplay(m.id)}>{screenName(m.id)} · {m.width}×{m.height}</button>)}
                </div>
              </>}
              <h3><Gauge size={16} />{t.qualityGroupAria}</h3>
              <div className="center-row" role="group" aria-label={t.qualityGroupAria}>
                {(["smooth", "balanced", "sharp", "low_latency"] as const).map((value, i) => (
                  <button key={value} aria-pressed={snapshot.video_quality === value}
                    onClick={() => void onRunAction(() => bridge.setVideoQuality(value))}>
                    {[t.qualitySmoothBtn, t.qualityBalancedBtn, t.qualitySharpBtn, t.lowLatency][i]}
                  </button>
                ))}
              </div>
              {snapshot.video_quality === "low_latency" &&
                <small>{t.lowLatencyHint} {sample.width > 0 && (sample.target ? `${sample.codec} · ${sample.target} FPS` : t.legacyStream)}</small>}
              <h3><Monitor size={16} />{t.metricScale(snapshot.scale_mode)}</h3>
              <div className="center-row" role="group" aria-label={t.scaleGroupAria}>
                {(["fit", "actual", "stretch"] as const).map((value, i) => (
                  <button key={value} aria-pressed={snapshot.scale_mode === value}
                    onClick={() => void onRunAction(() => bridge.setScaleMode(value))}>
                    {[t.scaleFitBtn, t.scaleActualBtn, t.scaleStretchBtn][i]}
                  </button>
                ))}
              </div>
              <div className="center-row">
                <button onClick={() => adjustZoom(-0.5)} disabled={mobile.zoom <= 1}>{t.zoomOutBtn}</button>
                <button title={t.resetZoomBtn} onClick={() => adjustZoom(0)}>{mobile.zoom.toFixed(1)}×</button>
                <button onClick={() => adjustZoom(0.5)} disabled={mobile.zoom >= 5}>{t.zoomInBtn}</button>
              </div>
              <h3><Keyboard size={16} />{t.quickKeysAria}</h3>
              <div className="center-row" style={{ flexWrap: "wrap" }}>
                {([
                  ["Esc", [], VK_CODES.ESCAPE],
                  ["Tab", [], VK_CODES.TAB],
                  ["Alt+Tab", [VK_CODES.ALT], VK_CODES.TAB],
                  ["Win", [], VK_CODES.META],
                  ["Win+D", [VK_CODES.META], VK_CODES.KEY_D],
                  ["Ctrl+Shift+Esc", [VK_CODES.CONTROL, VK_CODES.SHIFT], VK_CODES.ESCAPE],
                  ["Ctrl+Alt+Del", [VK_CODES.CONTROL, VK_CODES.ALT], VK_CODES.DELETE],
                  ["PrtSc", [], VK_CODES.SNAPSHOT],
                  ["Ctrl+C", [VK_CODES.CONTROL], VK_CODES.KEY_C],
                  ["Ctrl+V", [VK_CODES.CONTROL], VK_CODES.KEY_V],
                  ["Ctrl+A", [VK_CODES.CONTROL], VK_CODES.KEY_A],
                  ["Ctrl+Z", [VK_CODES.CONTROL], VK_CODES.KEY_Z],
                ] as const).map(([label, mods, key]) => (
                  <button key={label} disabled={!session.input_enabled}
                    onClick={() => void onSendComboKey([...mods], key)}>
                    {label}
                  </button>
                ))}
              </div>
              {!phone && session.input_enabled && session.granted_scope === "control" && bridge.setClipboardSync && (
                <div className="center-row">
                  <button
                    aria-pressed={Boolean(snapshot.clipboard_sync)}
                    onClick={() => void onRunAction(() => bridge.setClipboardSync!(!snapshot.clipboard_sync))}
                  >
                    <Copy size={15} />
                    {zh
                      ? `剪贴板自动同步：${snapshot.clipboard_sync ? "开" : "关"}`
                      : `Clipboard auto-sync: ${snapshot.clipboard_sync ? "On" : "Off"}`}
                  </button>
                </div>
              )}
              {!phone && keyboardForm}
              {!phone && session.input_enabled && session.granted_scope === "control" &&
                <SessionShare bridge={bridge} sessionId={session.session_id} zh={locale === "zh-CN"} />}
              <div className="center-row">
                <button onClick={() => void bridge.releaseAllInputs().catch(() => setWindowError(true))}>{t.backgroundBtn}</button>
                {session.granted_scope === "control" && (
                  <button onClick={() => void onRunAction(() => bridge.revokeControl())}>{t.revokeControlBtn}</button>
                )}
              </div>
              <button className="disconnect" onClick={phone ? () => setConfirmEnd(true) : onEndSession}>{t.endSessionBtn}</button>
              <details>
                <summary>{t.details}</summary>
                <span>{t.metricSession(session.session_id)}</span>
                <span>{t.metricRole(session.role)}</span>
                {!phone && !stats && <span>{path}</span>}
                {connection.endpoint && <span>{t.metricEndpoint(connection.endpoint)}</span>}
                {resolution && <span>{resolution} · {sample.fps} FPS</span>}
                {rtt !== null && <span>{t.metricRtt(rtt)}</span>}
              </details>
            </div>
            )}
          </aside>
        )}
      </div>
    </div>
  );
}
