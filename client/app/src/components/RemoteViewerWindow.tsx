import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ChevronDown,
  Copy,
  Keyboard,
  Maximize,
  Minus,
  PanelsTopLeft,
  Signal,
  SlidersHorizontal,
  Square,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ClientBridge } from "../api/clientBridge";
import appIcon from "../assets/novadesk-icon.png";
import { MESSAGES, type Locale } from "../i18n";
import type { ClientSnapshot } from "../types/session";
import { VK_CODES } from "../utils/keyMap";
import { displayRegion, type Geometry } from "./displayRegion";
import { phoneLabels } from "./MobileDevices";
import { RemoteCanvas, type RemoteCanvasHandle } from "./RemoteCanvas";
import { SessionAudio } from "./SessionAudio";
import { useViewerStatsStore } from "./useViewerStats";
import { ViewerControlCenter } from "./viewer/ViewerControlCenter";
import { ViewerDisplayIndicator, ViewerElapsedTime, ViewerHud } from "./viewer/ViewerHud";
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
          <button
            onClick={props.onMinimizePopup ?? (() => void props.bridge.closeRemoteWindow())}
          >
            {t.closeWindow}
          </button>
        )}
      </div>
    );
  }
  return <ConnectedViewer key={session.session_id} {...props} session={session} />;
}

type ActiveSession = Extract<ClientSnapshot["session"], { kind: "active" }>;
const EMPTY_DISPLAYS: Geometry[] = [];

function ConnectedViewer({
  bridge,
  snapshot,
  session,
  locale,
  isPopupOverlay,
  onMinimizePopup,
  initialTool,
  onPreview,
  onRunAction,
  onSendComboKey,
  onEndSession,
  actionError,
  onDismissError,
}: RemoteViewerWindowProps & { session: ActiveSession }) {
  const t = MESSAGES[locale];
  const { connection, mobile } = snapshot;
  const phone = snapshot.capabilities.platform === "android";
  const native = !phone && !!bridge.isNativeDesktopWindow && !isPopupOverlay;
  const peer =
    snapshot.saved_devices.find((d) => d.id === session.peer_id)?.alias || session.peer_id;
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
  const [typing, setTyping] = useState(
    phone && initialTool === "keyboard" && session.input_enabled,
  );
  const [displayId, setDisplayId] = useState(snapshot.active_display_id ?? 1);
  const displays = snapshot.displays ?? EMPTY_DISPLAYS;
  const prevRegionRef = useRef<Geometry | undefined>(undefined);
  const region = useMemo(() => {
    const next = displayRegion(displays, displayId);
    const prev = prevRegionRef.current;
    if (
      prev &&
      next &&
      prev.id === next.id &&
      prev.x === next.x &&
      prev.y === next.y &&
      prev.width === next.width &&
      prev.height === next.height
    ) {
      return prev;
    }
    prevRegionRef.current = next;
    return next;
  }, [displays, displayId]);

  const zh = locale === "zh-CN";
  const screenName = useCallback(
    (id: number) => (id === 1 ? t.allScreens : t.screenNumber(id - 1)),
    [t],
  );
  const [reset, setReset] = useState(0);
  const [softKeyText, setSoftKeyText] = useState("");
  const [maximized, setMaximized] = useState(false);
  const [full, setFull] = useState(false);
  const [windowError, setWindowError] = useState(false);
  const statsStore = useViewerStatsStore(snapshot.controller_elapsed_ms);

  const showToast = useCallback((msg: string) => {
    if (toastTimer.current) clearTimeout(toastTimer.current);
    setViewerToast(msg);
    toastTimer.current = setTimeout(() => setViewerToast(""), 2600);
  }, []);
  useEffect(
    () => () => {
      if (toastTimer.current) clearTimeout(toastTimer.current);
    },
    [],
  );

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

  const minimize = useCallback(() => {
    if (phone && onPreview) {
      void canvasHandle.current?.captureBlob("image/jpeg", 0.75).then((blob) => {
        if (blob) onPreview(blob);
      });
    }
    onMinimizePopup?.();
  }, [phone, onPreview, onMinimizePopup]);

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
    showToast(t.screenshotSavedToast);
  }, [session.peer_id, showToast, t.screenshotSavedToast]);

  const path = t.pathBadge(connection.path, connection.endpoint);
  const rtt = connection.rtt_ms;
  const quality = rtt === null ? "unknown" : rtt > 200 ? "poor" : rtt > 100 ? "fair" : "good";

  const selectDisplay = useCallback(
    (nextId: number) => {
      void bridge.releaseAllInputs().catch(() => setWindowError(true));
      void bridge.setActiveDisplay?.(nextId).catch(() => {});
      setDisplayId(nextId);
      setReset((r) => r + 1);
    },
    [bridge],
  );

  const cycleDisplay = useCallback(() => {
    if (displays.length <= 1) return;
    const activeId = region?.id ?? 1;
    const valid = displays.filter((m) => m.id === 1 || !!displayRegion(displays, m.id));
    if (valid.length <= 1) return;
    const idx = valid.findIndex((m) => m.id === activeId);
    const next = valid[(idx + 1) % valid.length];
    selectDisplay(next.id);
  }, [displays, region?.id, selectDisplay]);

  useEffect(() => {
    const sync = () => {
      if (!native) {
        setFull(document.fullscreenElement === root.current);
        return;
      }
      const win = getCurrentWindow();
      void Promise.all([win.isMaximized(), win.isFullscreen()])
        .then(([max, fs]) => {
          setMaximized(max);
          setFull(fs);
        })
        .catch(() => setWindowError(true));
    };
    sync();
    window.addEventListener("resize", sync);
    document.addEventListener("fullscreenchange", sync);
    return () => {
      window.removeEventListener("resize", sync);
      document.removeEventListener("fullscreenchange", sync);
    };
  }, [native]);

  const closePanel = useCallback(
    (focusCanvas = true) => {
      skipNextCanvasFocus.current = !focusCanvas;
      setConfirmEnd(false);
      setPanel(false);
      if (focusCanvas && !phone && session.input_enabled) {
        canvasHandle.current?.focus();
      } else {
        centerButton.current?.focus();
      }
    },
    [phone, session.input_enabled],
  );

  const windowAction = useCallback(
    async (action: "drag" | "min" | "max" | "full") => {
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
            showToast(t.fullscreenTipToast);
          }
          closePanel(false);
        } else if (native) {
          const win = getCurrentWindow();
          await win.toggleMaximize();
          setMaximized(await win.isMaximized());
        } else {
          setMaximized((v) => !v);
        }
      } catch {
        setWindowError(true);
      }
    },
    [bridge, closePanel, full, isPopupOverlay, native, onMinimizePopup, phone, showToast, t.fullscreenTipToast],
  );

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

  // Ref-backed listener registration so global capture-phase `keydown` and Android `popstate`
  // bind once per session instead of tearing down and re-binding on every render.
  const shortcutRef = useRef({
    confirmEnd,
    panel,
    typing,
    focusMode,
    full,
    inputEnabled: session.input_enabled,
    closePanel,
    minimize,
    windowAction,
    saveScreenshot,
  });
  shortcutRef.current = {
    confirmEnd,
    panel,
    typing,
    focusMode,
    full,
    inputEnabled: session.input_enabled,
    closePanel,
    minimize,
    windowAction,
    saveScreenshot,
  };

  useEffect(() => {
    const back = () => {
      const s = shortcutRef.current;
      if (s.confirmEnd) setConfirmEnd(false);
      else if (s.panel) s.closePanel();
      else if (s.typing) setTyping(false);
      else if (s.focusMode) setFocusMode(false);
      else {
        s.minimize();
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
      const s = shortcutRef.current;
      if (!phone && e.ctrlKey && e.altKey && !e.shiftKey && !e.metaKey) {
        if (e.code === "KeyF") {
          e.preventDefault();
          e.stopPropagation();
          void s.windowAction("full");
          return;
        }
        if (e.code === "KeyO") {
          e.preventDefault();
          e.stopPropagation();
          setStats((v) => !v);
          return;
        }
        if (e.code === "KeyS") {
          e.preventDefault();
          e.stopPropagation();
          void s.saveScreenshot();
          return;
        }
      }
      // Never intercept modified Escape (e.g. Ctrl+Shift+Esc Task Manager or Alt+Esc).
      if (e.key !== "Escape" || e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
      if (!phone && !s.panel && !s.full) return;
      // In desktop fullscreen while actively controlling the remote canvas, forward Escape to the host.
      if (!phone && !s.panel && s.full && s.inputEnabled && e.target instanceof HTMLCanvasElement) {
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      if (phone) back();
      else if (s.panel) s.closePanel();
      else void s.windowAction("full");
    };
    document.addEventListener("keydown", handleShortcuts, true);
    return () => {
      window.removeEventListener("popstate", pop);
      document.removeEventListener("keydown", handleShortcuts, true);
    };
  }, [phone, session.session_id]);

  const changeZoom = useCallback(
    (zoom: number) =>
      onRunAction(() => bridge.setViewportTransform(mobile.orientation, zoom)),
    [bridge, mobile.orientation, onRunAction],
  );
  const adjustZoom = useCallback(
    (delta: number) => {
      if (!delta) setReset((n) => n + 1);
      void changeZoom(Math.min(5, Math.max(1, delta ? mobile.zoom + delta : 1)));
    },
    [changeZoom, mobile.zoom],
  );
  const togglePin = useCallback(() => setPinned((v) => !v), []);
  const toggleStats = useCallback(() => setStats((v) => !v), []);
  const enterFocusMode = useCallback(() => {
    closePanel();
    setFocusMode(true);
  }, [closePanel]);
  const toggleFullscreen = useCallback(() => {
    void windowAction("full");
  }, [windowAction]);
  const triggerSaveScreenshot = useCallback(() => {
    void saveScreenshot();
  }, [saveScreenshot]);
  const handleWindowError = useCallback(() => setWindowError(true), []);

  const keyboardForm = (
    <form
      className="center-row"
      aria-label={t.softKeyboardAria}
      onSubmit={(e) => {
        e.preventDefault();
        if (composing.current || !softKeyText || !session.input_enabled) return;
        void onRunAction(() => bridge.sendSoftKeyboardText(softKeyText));
        setSoftKeyText("");
      }}
    >
      <input
        autoFocus={phone}
        autoComplete="off"
        aria-label={t.softKeyboardInputAria}
        type="text"
        value={softKeyText}
        onCompositionStart={() => {
          composing.current = true;
        }}
        onCompositionEnd={() => {
          composing.current = false;
        }}
        onBlur={() => {
          composing.current = false;
        }}
        disabled={!session.input_enabled}
        placeholder={t.softKeyboardPlaceholder}
        onChange={(e) => setSoftKeyText(e.target.value)}
      />
      <button disabled={!session.input_enabled || !softKeyText}>{t.sendSoftKeyboardBtn}</button>
      {phone && (
        <button type="button" aria-label={t.closePanel} onClick={() => setTyping(false)}>
          <X size={18} />
        </button>
      )}
    </form>
  );

  return (
    <div
      ref={root}
      className={`viewer-shell ${phone ? "mobile-viewer" : isPopupOverlay ? "popup" : ""} ${maximized ? "maximized" : ""}`}
      role={isPopupOverlay ? "dialog" : "region"}
      aria-modal={isPopupOverlay || undefined}
      aria-label={t.remoteWindowTitle(session.peer_id)}
    >
      <div
        className={`viewer${phone && focusMode ? " immersive" : ""}${!phone && full ? " is-fullscreen" : ""}${panel ? " panel-open" : ""}`}
      >
        {phone ? (
          !focusMode && (
            <header className="phone-bar" inert={panel}>
              <button aria-label={t.minimizeRemoteWindowBtn} onClick={minimize}>
                <ChevronDown aria-hidden="true" />
              </button>
              <strong>{peer}</strong>
              {!session.input_enabled && (
                <span className="phone-readonly">{t.requestViewOnlyBtn}</span>
              )}
              <button aria-label={t.performance} aria-pressed={stats} onClick={toggleStats}>
                <Signal size={17} className={quality} aria-hidden="true" />
                <ViewerElapsedTime store={statsStore} label={t.elapsed} />
              </button>
              <button
                ref={centerButton}
                aria-label={t.controlCenter}
                aria-expanded={panel}
                onClick={() => {
                  setTyping(false);
                  setPanel(true);
                }}
              >
                <SlidersHorizontal size={20} aria-hidden="true" />
              </button>
            </header>
          )
        ) : (
          <header
            className="viewer-bar"
            onMouseDown={(e) => {
              if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
              if (e.detail === 2) void windowAction("max");
              else void windowAction("drag");
            }}
          >
            <div className="viewer-peer" title={t.metricPeer(session.peer_id)}>
              <img src={appIcon} alt="" draggable={false} />
              <span>{peer}</span>
            </div>
            <ViewerDisplayIndicator
              store={statsStore}
              switchable={displays.length > 1}
              displayLabel={screenName(region?.id ?? 1)}
              t={t}
              onCycle={cycleDisplay}
            />
            <SessionAudio
              bridge={bridge}
              sid={session.session_id}
              status={snapshot.audio_state}
              zh={zh}
            />
            <button
              className="viewer-signal"
              title={rtt === null ? path : `${path} · ${t.metricRtt(rtt)}`}
              aria-label={t.performance}
              aria-pressed={stats}
              onClick={toggleStats}
            >
              <Signal size={17} className={quality} aria-hidden="true" />
              {rtt !== null && <span className="viewer-rtt">{rtt}ms</span>}
              <ViewerElapsedTime store={statsStore} label={t.elapsed} />
            </button>
            {!session.input_enabled && (
              <span className="viewer-readonly">{t.requestViewOnlyBtn}</span>
            )}
            <div className="viewer-drag" />
            <button
              ref={centerButton}
              className="center-trigger"
              aria-label={t.controlCenter}
              aria-expanded={panel}
              onClick={() => setPanel((v) => !v)}
            >
              <SlidersHorizontal size={16} aria-hidden="true" />
              <span>{t.controlCenter}</span>
            </button>
            {(native || onMinimizePopup) && (
              <button
                className="window-btn"
                aria-label={t.minimizeRemoteWindowBtn}
                title={t.minimizeRemoteWindowBtn}
                onClick={() => void windowAction("min")}
              >
                <Minus size={15} aria-hidden="true" />
              </button>
            )}
            <button
              className="window-btn"
              aria-label={full || maximized ? t.restore : t.maximize}
              title={full || maximized ? t.restore : t.maximize}
              onClick={() => void windowAction("max")}
            >
              {full || maximized ? (
                <Copy size={13} aria-hidden="true" />
              ) : (
                <Square size={12} aria-hidden="true" />
              )}
            </button>
            <button
              className="window-btn end"
              aria-label={native || onMinimizePopup ? t.closeWindow : t.endSessionBtn}
              title={native || onMinimizePopup ? t.closeWindow : t.endSessionBtn}
              onClick={() => {
                if (native) void bridge.closeRemoteWindow().catch(() => setWindowError(true));
                else if (onMinimizePopup) onMinimizePopup();
                else onEndSession();
              }}
            >
              <X size={16} aria-hidden="true" />
            </button>
          </header>
        )}

        <div className="viewer-screen" inert={phone && panel}>
          {phone && focusMode && (
            <button
              className="restore-tools"
              aria-label={t.exitFocus}
              onClick={() => setFocusMode(false)}
            >
              <SlidersHorizontal size={20} aria-hidden="true" />
            </button>
          )}
          <RemoteCanvas
            region={region}
            embedded
            handleRef={canvasHandle}
            onTouchZoom={phone ? changeZoom : undefined}
            resetView={reset}
            bridge={bridge}
            inputEnabled={session.input_enabled}
            scaleMode={snapshot.scale_mode}
            zoom={mobile.zoom}
            onDecodedFrame={statsStore.onFrame}
            waitingText={t.canvasWaitingFrame}
            stalledText={t.streamStalledText}
            readOnlyHint={t.canvasReadOnlyHint}
            controlHint={t.canvasControlHint}
            fullscreenBtnLabel={t.fullscreenBtn}
            exitFullscreenBtnLabel={t.exitFullscreenBtn}
          />
          {viewerToast && (
            <div className="viewer-toast" role="status">
              {viewerToast}
            </div>
          )}
          {stats && (
            <ViewerHud store={statsStore} panelOpen={panel} path={path} rtt={rtt} t={t} />
          )}
          {windowError && (
            <button className="viewer-error" onClick={() => setWindowError(false)}>
              {t.windowFailed} ×
            </button>
          )}
          {!panel && actionError && (
            <button className="viewer-error" onClick={onDismissError}>
              {actionError} ×
            </button>
          )}
          {!phone && panel && !pinned && (
            <div className="viewer-dismiss" onPointerDown={() => closePanel()} />
          )}
        </div>

        {phone && !focusMode && !typing && (
          <nav className="landscape-tools" inert={panel} aria-label={t.showControls}>
            <button aria-label={t.controlCenter} onClick={() => setPanel(true)}>
              <SlidersHorizontal />
              {phoneLabels[locale].actions}
            </button>
            <button disabled={!session.input_enabled} onClick={() => setTyping(true)}>
              <Keyboard />
              {t.keyboard}
            </button>
            <button
              disabled={!session.input_enabled}
              onClick={() => void onSendComboKey([VK_CODES.ALT], VK_CODES.TAB)}
            >
              <PanelsTopLeft />
              {phoneLabels[locale].windows}
            </button>
          </nav>
        )}
        {phone && !focusMode && (
          <footer className="phone-tools" inert={panel}>
            {typing && session.input_enabled ? (
              keyboardForm
            ) : (
              <>
                <small>{session.input_enabled ? t.touchHelp : t.readonlyHelp}</small>
                <div role="group" aria-label={t.showControls}>
                  <button
                    disabled={!session.input_enabled}
                    aria-label={t.keyboard}
                    onClick={() => setTyping(true)}
                  >
                    <Keyboard />
                  </button>
                  <button
                    disabled={mobile.zoom <= 1}
                    aria-label={t.zoomOutBtn}
                    onClick={() => adjustZoom(-0.5)}
                  >
                    <ZoomOut />
                  </button>
                  <button aria-label={t.resetZoomBtn} onClick={() => adjustZoom(0)}>
                    {mobile.zoom.toFixed(1)}×
                  </button>
                  <button
                    disabled={mobile.zoom >= 5}
                    aria-label={t.zoomInBtn}
                    onClick={() => adjustZoom(0.5)}
                  >
                    <ZoomIn />
                  </button>
                  <button aria-label={t.focusMode} onClick={() => setFocusMode(true)}>
                    <Maximize size={20} />
                  </button>
                </div>
              </>
            )}
          </footer>
        )}
        {phone && panel && <div className="viewer-dismiss" onClick={() => closePanel()} />}
        {panel && (
          <ViewerControlCenter
            bridge={bridge}
            snapshot={snapshot}
            session={session}
            locale={locale}
            t={t}
            phone={phone}
            pinned={pinned}
            full={full}
            stats={stats}
            confirmEnd={confirmEnd}
            actionError={actionError}
            path={path}
            displays={displays}
            activeDisplayId={region?.id ?? 1}
            screenName={screenName}
            statsStore={statsStore}
            keyboardForm={keyboardForm}
            onTogglePin={togglePin}
            onClosePanel={() => closePanel()}
            onConfirmEndChange={setConfirmEnd}
            onDismissError={onDismissError}
            onMinimize={minimize}
            onEnterFocusMode={enterFocusMode}
            onToggleFullscreen={toggleFullscreen}
            onToggleStats={toggleStats}
            onSaveScreenshot={triggerSaveScreenshot}
            onSelectDisplay={selectDisplay}
            onAdjustZoom={adjustZoom}
            onRunAction={onRunAction}
            onSendComboKey={onSendComboKey}
            onEndSession={onEndSession}
            onWindowError={handleWindowError}
          />
        )}
      </div>
    </div>
  );
}
