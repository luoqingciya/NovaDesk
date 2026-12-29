import {
  Activity,
  Camera,
  ChevronDown,
  Copy,
  Gauge,
  Keyboard,
  Maximize,
  Minimize,
  Monitor,
  Pin,
  PinOff,
  RefreshCw,
  X,
} from "lucide-react";
import { memo, type ReactNode } from "react";
import type { ClientBridge } from "../../api/clientBridge";
import type { Locale, Messages } from "../../i18n";
import type { ClientSnapshot } from "../../types/session";
import { VK_CODES } from "../../utils/keyMap";
import { displayRegion, type Geometry } from "../displayRegion";
import { SessionShare } from "../SessionShare";
import { useViewerSample, type ViewerStatsStore } from "../useViewerStats";

type ActiveSession = Extract<ClientSnapshot["session"], { kind: "active" }>;

const QUICK_KEYS = [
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
] as const;

interface ViewerControlCenterProps {
  bridge: ClientBridge;
  snapshot: ClientSnapshot;
  session: ActiveSession;
  locale: Locale;
  t: Messages;
  phone: boolean;
  pinned: boolean;
  full: boolean;
  stats: boolean;
  confirmEnd: boolean;
  actionError?: string | null;
  path: string;
  displays: Geometry[];
  activeDisplayId: number;
  screenName: (id: number) => string;
  statsStore: ViewerStatsStore;
  keyboardForm: ReactNode;
  onTogglePin: () => void;
  onClosePanel: () => void;
  onConfirmEndChange: (v: boolean) => void;
  onDismissError?: () => void;
  onMinimize: () => void;
  onEnterFocusMode: () => void;
  onToggleFullscreen: () => void;
  onToggleStats: () => void;
  onSaveScreenshot: () => void;
  onSelectDisplay: (id: number) => void;
  onAdjustZoom: (delta: number) => void;
  onRunAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
  onSendComboKey: (modifiers: number[], key: number) => Promise<void>;
  onEndSession: () => void;
  onWindowError: () => void;
}

export const ViewerControlCenter = memo(function ViewerControlCenter({
  bridge,
  snapshot,
  session,
  locale,
  t,
  phone,
  pinned,
  full,
  stats,
  confirmEnd,
  actionError,
  path,
  displays,
  activeDisplayId,
  screenName,
  statsStore,
  keyboardForm,
  onTogglePin,
  onClosePanel,
  onConfirmEndChange,
  onDismissError,
  onMinimize,
  onEnterFocusMode,
  onToggleFullscreen,
  onToggleStats,
  onSaveScreenshot,
  onSelectDisplay,
  onAdjustZoom,
  onRunAction,
  onSendComboKey,
  onEndSession,
  onWindowError,
}: ViewerControlCenterProps) {
  const sample = useViewerSample(statsStore);
  const { connection, mobile } = snapshot;
  const rtt = connection.rtt_ms;
  const resolution = sample.width ? `${sample.width} × ${sample.height}` : "";

  return (
    <aside className="viewer-center" aria-label={t.controlCenter}>
      {actionError && (
        <button className="viewer-error" onClick={onDismissError}>
          {actionError} ×
        </button>
      )}
      <div className="center-title">
        <strong>{t.controlCenter}</strong>
        {!phone && (
          <button
            aria-label={pinned ? t.viewerUnpin : t.viewerPin}
            title={pinned ? t.viewerUnpin : t.viewerPin}
            aria-pressed={pinned}
            onClick={onTogglePin}
          >
            {pinned ? <PinOff size={16} aria-hidden="true" /> : <Pin size={16} aria-hidden="true" />}
          </button>
        )}
        <button
          autoFocus={phone}
          aria-label={t.closePanel}
          title={t.closePanel}
          onClick={onClosePanel}
        >
          <X size={17} aria-hidden="true" />
        </button>
      </div>
      {confirmEnd ? (
        <div className="center-content">
          <strong role="alert">{t.confirmEnd}</strong>
          <div className="center-row">
            <button autoFocus onClick={() => onConfirmEndChange(false)}>
              {t.cancel}
            </button>
            <button className="disconnect" onClick={onEndSession}>
              {t.endSessionBtn}
            </button>
          </div>
        </div>
      ) : (
        <div className="center-content">
          <div className="center-status">
            <strong>{t.metricPeer(session.peer_id)}</strong>
            {phone && (
              <button onClick={onMinimize}>
                <ChevronDown size={16} />
                {t.minimizeRemoteWindowBtn}
              </button>
            )}
            {phone && <span>{path}</span>}
            <span>{t.metricScope(session.granted_scope)}</span>
            <span>{t.metricInput(session.input_enabled)}</span>
            {connection.short_auth_code && <span>{t.metricSas(connection.short_auth_code)}</span>}
            {connection.fallback_reason && (
              <span>{t.fallbackReasonBanner(connection.fallback_reason)}</span>
            )}
          </div>
          <div className="center-row" style={{ flexWrap: "wrap" }}>
            {phone ? (
              <button onClick={onEnterFocusMode}>
                <Maximize size={16} aria-hidden="true" />
                {t.focusMode}
              </button>
            ) : (
              <button onClick={onToggleFullscreen}>
                {full ? (
                  <Minimize size={16} aria-hidden="true" />
                ) : (
                  <Maximize size={16} aria-hidden="true" />
                )}
                {full ? t.exitFullscreenBtn : t.fullscreenBtn}
              </button>
            )}
            <button aria-pressed={stats} onClick={onToggleStats}>
              <Activity size={16} aria-hidden="true" />
              {t.performance}
            </button>
            {bridge.requestKeyframe && (
              <button
                type="button"
                title={t.refreshFrameTitle}
                onClick={() => void bridge.requestKeyframe?.().catch(() => {})}
              >
                <RefreshCw size={15} aria-hidden="true" />
                {t.refreshFrameBtn}
              </button>
            )}
            {!phone && (
              <button type="button" title={t.screenshotTitle} onClick={onSaveScreenshot}>
                <Camera size={15} aria-hidden="true" />
                {t.screenshotBtn}
              </button>
            )}
          </div>
          {displays.length > 1 && (
            <>
              <h3>
                <Monitor size={16} />
                {t.displaysHeading}
              </h3>
              <div className="center-row" style={{ flexWrap: "wrap" }}>
                {displays.map((m) => (
                  <button
                    key={m.id}
                    aria-pressed={m.id === activeDisplayId}
                    disabled={m.id !== 1 && !displayRegion(displays, m.id)}
                    onClick={() => onSelectDisplay(m.id)}
                  >
                    {screenName(m.id)} · {m.width}×{m.height}
                  </button>
                ))}
              </div>
            </>
          )}
          <h3>
            <Gauge size={16} />
            {t.qualityGroupAria}
          </h3>
          <div className="center-row" role="group" aria-label={t.qualityGroupAria}>
            {(["smooth", "balanced", "sharp", "low_latency"] as const).map((value, i) => (
              <button
                key={value}
                aria-pressed={snapshot.video_quality === value}
                onClick={() => void onRunAction(() => bridge.setVideoQuality(value))}
              >
                {[t.qualitySmoothBtn, t.qualityBalancedBtn, t.qualitySharpBtn, t.lowLatency][i]}
              </button>
            ))}
          </div>
          {snapshot.video_quality === "low_latency" && (
            <small>
              {t.lowLatencyHint}{" "}
              {sample.width > 0 &&
                (sample.target ? `${sample.codec} · ${sample.target} FPS` : t.legacyStream)}
            </small>
          )}
          <h3>
            <Monitor size={16} />
            {t.metricScale(snapshot.scale_mode)}
          </h3>
          <div className="center-row" role="group" aria-label={t.scaleGroupAria}>
            {(["fit", "actual", "stretch"] as const).map((value, i) => (
              <button
                key={value}
                aria-pressed={snapshot.scale_mode === value}
                onClick={() => void onRunAction(() => bridge.setScaleMode(value))}
              >
                {[t.scaleFitBtn, t.scaleActualBtn, t.scaleStretchBtn][i]}
              </button>
            ))}
          </div>
          <div className="center-row">
            <button onClick={() => onAdjustZoom(-0.5)} disabled={mobile.zoom <= 1}>
              {t.zoomOutBtn}
            </button>
            <button title={t.resetZoomBtn} onClick={() => onAdjustZoom(0)}>
              {mobile.zoom.toFixed(1)}×
            </button>
            <button onClick={() => onAdjustZoom(0.5)} disabled={mobile.zoom >= 5}>
              {t.zoomInBtn}
            </button>
          </div>
          <h3>
            <Keyboard size={16} />
            {t.quickKeysAria}
          </h3>
          <div className="center-row" style={{ flexWrap: "wrap" }}>
            {QUICK_KEYS.map(([label, mods, key]) => (
              <button
                key={label}
                disabled={!session.input_enabled}
                onClick={() => void onSendComboKey([...mods], key)}
              >
                {label}
              </button>
            ))}
          </div>
          {!phone &&
            session.input_enabled &&
            session.granted_scope === "control" &&
            bridge.setClipboardSync && (
              <div className="center-row">
                <button
                  aria-pressed={Boolean(snapshot.clipboard_sync)}
                  onClick={() =>
                    void onRunAction(() => bridge.setClipboardSync!(!snapshot.clipboard_sync))
                  }
                >
                  <Copy size={15} />
                  {t.clipboardAutoSync(Boolean(snapshot.clipboard_sync))}
                </button>
              </div>
            )}
          {!phone && keyboardForm}
          {!phone && session.input_enabled && session.granted_scope === "control" && (
            <SessionShare bridge={bridge} sessionId={session.session_id} zh={locale === "zh-CN"} />
          )}
          <div className="center-row">
            <button onClick={() => void bridge.releaseAllInputs().catch(onWindowError)}>
              {t.backgroundBtn}
            </button>
            {session.granted_scope === "control" && (
              <button onClick={() => void onRunAction(() => bridge.revokeControl())}>
                {t.revokeControlBtn}
              </button>
            )}
          </div>
          <button
            className="disconnect"
            onClick={phone ? () => onConfirmEndChange(true) : onEndSession}
          >
            {t.endSessionBtn}
          </button>
          <details>
            <summary>{t.details}</summary>
            <span>{t.metricSession(session.session_id)}</span>
            <span>{t.metricRole(session.role)}</span>
            {!phone && !stats && <span>{path}</span>}
            {connection.endpoint && <span>{t.metricEndpoint(connection.endpoint)}</span>}
            {resolution && (
              <span>
                {resolution} · {sample.fps} FPS
              </span>
            )}
            {rtt !== null && <span>{t.metricRtt(rtt)}</span>}
          </details>
        </div>
      )}
    </aside>
  );
});
