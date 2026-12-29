import { ArrowRight, Monitor } from "lucide-react";
import { memo } from "react";
import type { ClientBridge } from "../../api/clientBridge";
import type { Messages } from "../../i18n";
import type {
  ClientSnapshot,
  ConnectionStatus,
  ScaleMode,
  SessionState,
  VideoQuality,
} from "../../types/session";
import { connectionPathPillClass } from "./WorkspaceNav";

interface ActiveControllerCardProps {
  bridge: ClientBridge;
  session: SessionState;
  connection: ConnectionStatus;
  videoQuality: VideoQuality;
  scaleMode: ScaleMode;
  activePeerDisplay: string;
  isDesktop: boolean;
  showPopupOverlay: boolean;
  t: Messages;
  onShowRemoteWindow: () => void;
  onRunAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
  onEndSession: () => void;
}

export const ActiveControllerCard = memo(function ActiveControllerCard({
  bridge,
  session,
  connection,
  videoQuality,
  scaleMode,
  activePeerDisplay,
  isDesktop,
  showPopupOverlay,
  t,
  onShowRemoteWindow,
  onRunAction,
  onEndSession,
}: ActiveControllerCardProps) {
  if (session.kind !== "active" || session.role !== "controller") {
    return null;
  }
  if (!isDesktop) {
    return (
      <article className="mobile-session">
        <div className="mobile-session-peer">
          <Monitor size={22} />
          <strong>{activePeerDisplay}</strong>
          <span>{t.metricScope(session.granted_scope)}</span>
        </div>
        <p>
          <span className="uu-dot is-online" />
          {t.sessionActive}
        </p>
        <button className="primary" onClick={onShowRemoteWindow}>
          {t.resumeViewer}
          <ArrowRight size={18} />
        </button>
      </article>
    );
  }
  const qualityLabel =
    videoQuality === "smooth"
      ? t.qualitySmoothBtn
      : videoQuality === "balanced"
        ? t.qualityBalancedBtn
        : videoQuality === "low_latency"
          ? t.lowLatency
          : t.qualitySharpBtn;
  const scaleLabel =
    scaleMode === "fit"
      ? t.scaleFitBtn
      : scaleMode === "actual"
        ? t.scaleActualBtn
        : t.scaleStretchBtn;

  return (
    <article className="card uu-active-control-card" aria-label={activePeerDisplay}>
      <div className="uu-active-card-head">
        <div className="uu-active-peer-title">
          <span className="uu-online-capsule">
            <span className="uu-dot is-online" aria-hidden="true" />
            <span>{t.deviceOnlineBadge}</span>
          </span>
          <h2>{activePeerDisplay}</h2>
        </div>
        {!showPopupOverlay && (
          <div className="uu-stage-metrics tabular">
            <span className={connectionPathPillClass(connection.path)}>
              {t.pathBadge(connection.path, connection.endpoint)}
            </span>
            {connection.rtt_ms !== null && (
              <span className="uu-pill">{t.metricRtt(connection.rtt_ms)}</span>
            )}
            {connection.short_auth_code && (
              <span className="uu-pill">{t.metricSas(connection.short_auth_code)}</span>
            )}
          </div>
        )}
      </div>

      <div className="uu-controlling-strip">
        <div className="uu-controlling-info">
          <span className="uu-controlling-badge">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <rect x="2" y="4" width="20" height="14" rx="2" stroke="currentColor" strokeWidth="2" />
              <path d="M8 21h8" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
            <span>{t.controllingBannerBadge}</span>
          </span>
          <span className="uu-controlling-desc">{t.controllingBannerDesc}</span>
        </div>
      </div>

      <div className="uu-preview-card">
        <div className="uu-preview-backdrop" aria-hidden="true" />
        <div className="uu-preview-center">
          <div className="uu-preview-icon" aria-hidden="true">
            <svg width="42" height="42" viewBox="0 0 24 24" fill="none">
              <path
                d="M8.5 7.5a5 5 0 0 1 7 0M6 5a8.5 8.5 0 0 1 12 0"
                stroke="currentColor"
                strokeWidth="1.8"
                strokeLinecap="round"
              />
              <rect x="3" y="9" width="18" height="11" rx="2" stroke="currentColor" strokeWidth="1.8" />
              <path d="M9 22h6" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
            </svg>
          </div>
          <p className="uu-preview-status-text">{t.connectionEstablishedText}</p>
          <button
            type="button"
            className="primary uu-show-window-btn"
            onClick={onShowRemoteWindow}
          >
            {t.showRemoteWindowBtn}
          </button>
        </div>
      </div>

      <div className="uu-preview-toolbar">
        <button
          type="button"
          className="uu-toolbar-cell"
          disabled={session.granted_scope !== "control"}
          onClick={() => void onRunAction(() => bridge.revokeControl())}
        >
          {t.viewOnlyThisDeviceBtn}
        </button>
        <button
          type="button"
          className="uu-toolbar-cell"
          onClick={() =>
            void onRunAction(() =>
              bridge.setVideoQuality(
                videoQuality === "smooth"
                  ? "balanced"
                  : videoQuality === "balanced"
                    ? "sharp"
                    : videoQuality === "sharp"
                      ? "low_latency"
                      : "smooth",
              ),
            )
          }
        >
          {t.qualityChip(qualityLabel)}
        </button>
        <button
          type="button"
          className="uu-toolbar-cell"
          onClick={() =>
            void onRunAction(() =>
              bridge.setScaleMode(
                scaleMode === "fit"
                  ? "actual"
                  : scaleMode === "actual"
                    ? "stretch"
                    : "fit",
              ),
            )
          }
        >
          {t.scaleChip(scaleLabel)}
        </button>
        <button type="button" className="uu-toolbar-cell is-danger" onClick={onEndSession}>
          {t.disconnectAllBtn}
        </button>
      </div>
    </article>
  );
});
