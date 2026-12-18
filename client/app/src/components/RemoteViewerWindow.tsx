import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Activity, Copy, Gauge, Keyboard, Maximize, Minimize, Minus, Monitor,
  Pin, PinOff, Signal, SlidersHorizontal, Square, X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { ClientBridge } from "../api/clientBridge";
import appIcon from "../assets/novadesk-icon.png";
import { MESSAGES, type Locale } from "../i18n";
import type { ClientSnapshot } from "../types/session";
import { VK_CODES } from "../utils/keyMap";
import { RemoteCanvas } from "./RemoteCanvas";
import { useViewerStats } from "./useViewerStats";
import "../styles/viewer.css";

interface RemoteViewerWindowProps {
  bridge: ClientBridge;
  snapshot: ClientSnapshot;
  locale: Locale;
  isPopupOverlay: boolean;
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
  bridge, snapshot, session, locale, isPopupOverlay, onMinimizePopup,
  onRunAction, onSendComboKey, onEndSession,
}: RemoteViewerWindowProps & { session: ActiveSession }) {
  const t = MESSAGES[locale];
  const { connection, mobile } = snapshot;
  const native = !!bridge.isNativeDesktopWindow && !isPopupOverlay;
  const peer = snapshot.saved_devices.find(d => d.id === session.peer_id)?.alias || session.peer_id;
  const root = useRef<HTMLDivElement>(null);
  const centerButton = useRef<HTMLButtonElement>(null);
  const [panel, setPanel] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [stats, setStats] = useState(true);
  const [softKeyText, setSoftKeyText] = useState("");
  const [maximized, setMaximized] = useState(false);
  const [full, setFull] = useState(false);
  const [windowError, setWindowError] = useState(false);
  const { sample, onFrame } = useViewerStats(snapshot.controller_elapsed_ms);
  const path = t.pathBadge(connection.path, connection.endpoint);
  const resolution = sample.width ? `${sample.width} × ${sample.height}` : "";
  const rtt = connection.rtt_ms;
  const quality = rtt === null ? "unknown" : rtt > 200 ? "poor" : rtt > 100 ? "fair" : "good";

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
        if (native) {
          await getCurrentWindow().setFullscreen(!full);
          setFull(!full);
        } else if (document.fullscreenElement) {
          await document.exitFullscreen();
        } else {
          await root.current?.requestFullscreen();
        }
        closePanel();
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

  const closePanel = () => {
    setPanel(false);
    centerButton.current?.focus();
  };
  useEffect(() => {
    // Title-bar actions may leave focus on the document body after a popup closes.
    const handleEscape = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || (!panel && !full)) return;
      e.preventDefault();
      e.stopPropagation();
      if (panel) closePanel();
      else void windowAction("full");
    };
    document.addEventListener("keydown", handleEscape, true);
    return () => document.removeEventListener("keydown", handleEscape, true);
  });

  const adjustZoom = (delta: number) => void onRunAction(() =>
    bridge.setViewportTransform(mobile.orientation, delta ? Math.min(5, Math.max(1, mobile.zoom + delta)) : 1)
  );

  return (
    <div ref={root} className={`viewer-shell ${isPopupOverlay ? "popup" : ""} ${maximized ? "maximized" : ""}`}
      role={isPopupOverlay ? "dialog" : "region"} aria-modal={isPopupOverlay || undefined}
      aria-label={t.remoteWindowTitle(session.peer_id)}>
      <div className="viewer">
        <header className="viewer-bar" onMouseDown={e => {
          if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
          if (e.detail === 2) void windowAction("max");
          else void windowAction("drag");
        }}>
          <div className="viewer-peer" title={t.metricPeer(session.peer_id)}>
            <img src={appIcon} alt="" draggable={false} /><span>{peer}</span>
          </div>
          <div className="viewer-display" title={resolution || t.primaryDisplay}>
            <Monitor size={16} /><span>{t.primaryDisplay}</span>
          </div>
          <button className="viewer-signal" title={rtt === null ? path : t.metricRtt(rtt)}
            aria-label={t.performance} aria-pressed={stats} onClick={() => setStats(v => !v)}>
            <Signal size={17} className={quality} />
            <time aria-label={t.elapsed}>{sample.time}</time>
          </button>
          {!session.input_enabled && <span className="viewer-readonly">{t.requestViewOnlyBtn}</span>}
          <div className="viewer-drag" />
          <button ref={centerButton} className="center-trigger" aria-label={t.controlCenter}
            aria-expanded={panel} onClick={() => setPanel(v => !v)}>
            <SlidersHorizontal size={16} /><span>{t.controlCenter}</span>
          </button>
          {(native || onMinimizePopup) && (
            <button className="window-btn" title={t.minimizeRemoteWindowBtn}
              onClick={() => void windowAction("min")}><Minus size={15} /></button>
          )}
          <button className="window-btn" title={full || maximized ? t.restore : t.maximize}
            onClick={() => void windowAction("max")}>
            {full || maximized ? <Copy size={13} /> : <Square size={12} />}
          </button>
          <button className="window-btn end" title={native || onMinimizePopup ? t.closeWindow : t.endSessionBtn} onClick={() => {
            if (native) void bridge.closeRemoteWindow().catch(() => setWindowError(true));
            else if (onMinimizePopup) onMinimizePopup();
            else onEndSession();
          }}><X size={16} /></button>
        </header>

        <div className="viewer-screen">
          <RemoteCanvas embedded bridge={bridge} inputEnabled={session.input_enabled}
            scaleMode={snapshot.scale_mode} zoom={mobile.zoom} onDecodedFrame={onFrame}
            waitingText={t.canvasWaitingFrame} readOnlyHint={t.canvasReadOnlyHint}
            controlHint={t.canvasControlHint} fullscreenBtnLabel={t.fullscreenBtn}
            exitFullscreenBtnLabel={t.exitFullscreenBtn} />
          {stats && (
            <div className={panel ? "viewer-hud shifted" : "viewer-hud"} aria-label={t.performance}>
              <span>{sample.time}</span>
              <span>{path}</span>
              {sample.width > 0 && <>
                <span>{sample.fps} FPS</span>
                <span>{sample.kbps} Kbps</span>
                {sample.fps > 0 && <span>{t.frameTime} {sample.decode} ms</span>}
              </>}
              {rtt !== null && <span>{t.metricRtt(rtt)}</span>}
              {resolution && <span>{resolution}</span>}
            </div>
          )}
          {windowError && <button className="viewer-error" onClick={() => setWindowError(false)}>{t.windowFailed} ×</button>}
          {panel && !pinned && <div className="viewer-dismiss" onPointerDown={closePanel} />}
        </div>

        {panel && (
          <aside className="viewer-center" aria-label={t.controlCenter}>
            <div className="center-title">
              <strong>{t.controlCenter}</strong>
              <button title={pinned ? t.viewerUnpin : t.viewerPin} aria-pressed={pinned}
                onClick={() => setPinned(v => !v)}>{pinned ? <PinOff size={16} /> : <Pin size={16} />}</button>
              <button title={t.closePanel} onClick={closePanel}><X size={17} /></button>
            </div>
            <div className="center-content">
              <div className="center-status">
                <strong>{t.metricPeer(session.peer_id)}</strong>
                <span>{t.metricScope(session.granted_scope)}</span>
                <span>{t.metricInput(session.input_enabled)}</span>
                {connection.short_auth_code && <span>{t.metricSas(connection.short_auth_code)}</span>}
                {connection.fallback_reason && <span>{t.fallbackReasonBanner(connection.fallback_reason)}</span>}
              </div>
              <div className="center-row">
                <button onClick={() => void windowAction("full")}>
                  {full ? <Minimize size={16} /> : <Maximize size={16} />}
                  {full ? t.exitFullscreenBtn : t.fullscreenBtn}
                </button>
                <button aria-pressed={stats} onClick={() => setStats(v => !v)}>
                  <Activity size={16} />{t.performance}
                </button>
              </div>
              <h3><Gauge size={16} />{t.qualityGroupAria}</h3>
              <div className="center-row" role="group" aria-label={t.qualityGroupAria}>
                {(["smooth", "balanced", "sharp"] as const).map((value, i) => (
                  <button key={value} aria-pressed={snapshot.video_quality === value}
                    onClick={() => void onRunAction(() => bridge.setVideoQuality(value))}>
                    {[t.qualitySmoothBtn, t.qualityBalancedBtn, t.qualitySharpBtn][i]}
                  </button>
                ))}
              </div>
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
              <div className="center-row">
                {([["Esc", VK_CODES.ESCAPE], ["Tab", VK_CODES.TAB], ["Ctrl+C", VK_CODES.KEY_C],
                  ["Ctrl+V", VK_CODES.KEY_V]] as const).map(([label, key]) => (
                  <button key={label} disabled={!session.input_enabled}
                    onClick={() => void onSendComboKey(label.startsWith("Ctrl") ? [VK_CODES.CONTROL] : [], key)}>
                    {label}
                  </button>
                ))}
              </div>
              <form className="center-row" aria-label={t.softKeyboardAria} onSubmit={e => {
                e.preventDefault();
                if (!softKeyText || !session.input_enabled) return;
                void onRunAction(() => bridge.sendSoftKeyboardText(softKeyText));
                setSoftKeyText("");
              }}>
                <input aria-label={t.softKeyboardInputAria} type="text" value={softKeyText}
                  disabled={!session.input_enabled} placeholder={t.softKeyboardPlaceholder}
                  onChange={e => setSoftKeyText(e.target.value)} />
                <button disabled={!session.input_enabled || !softKeyText}>{t.sendSoftKeyboardBtn}</button>
              </form>
              <div className="center-row">
                <button onClick={() => void bridge.releaseAllInputs().catch(() => setWindowError(true))}>{t.backgroundBtn}</button>
                {session.granted_scope === "control" && (
                  <button onClick={() => void onRunAction(() => bridge.revokeControl())}>{t.revokeControlBtn}</button>
                )}
              </div>
              <button className="disconnect" onClick={onEndSession}>{t.endSessionBtn}</button>
              <details>
                <summary>{t.details}</summary>
                <span>{t.metricSession(session.session_id)}</span>
                <span>{t.metricRole(session.role)}</span>
                {!stats && <span>{path}</span>}
                {connection.endpoint && <span>{t.metricEndpoint(connection.endpoint)}</span>}
                {resolution && <span>{resolution} · {sample.fps} FPS</span>}
                {rtt !== null && <span>{t.metricRtt(rtt)}</span>}
              </details>
            </div>
          </aside>
        )}
      </div>
    </div>
  );
}
