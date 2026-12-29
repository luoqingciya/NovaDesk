import { LoaderCircle, MonitorSmartphone } from "lucide-react";
import { memo, type ReactNode } from "react";
import type { ClientBridge } from "../../api/clientBridge";
import { isValidDeviceId } from "../../api/validators";
import { DesktopWait } from "../../DesktopWait";
import type { OutboundCallRecord } from "../../hooks/useClientSnapshot";
import type { Locale, Messages } from "../../i18n";
import type { ClientSnapshot, SessionScope } from "../../types/session";
import { SessionShare } from "../SessionShare";
import { SystemLogin } from "../SystemLogin";

interface SessionViewProps {
  bridge: ClientBridge;
  snapshot: ClientSnapshot;
  locale: Locale;
  t: Messages;
  isDesktop: boolean;
  isIdle: boolean;
  calling: boolean;
  lastOutbound: OutboundCallRecord | null;
  controllerCard: ReactNode;
  onGoConnect: (focusId: string) => void;
  onEditOutbound: (peerId: string, scope: SessionScope, focusId: string) => void;
  onRetryOutbound: (peerId: string, scope: SessionScope, passwordless?: boolean) => void;
  onRunAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
  onEndSession: () => void;
}

export const SessionView = memo(function SessionView({
  bridge,
  snapshot,
  locale,
  t,
  isDesktop,
  isIdle,
  calling,
  lastOutbound,
  controllerCard,
  onGoConnect,
  onEditOutbound,
  onRetryOutbound,
  onRunAction,
  onEndSession,
}: SessionViewProps) {
  const { session } = snapshot;
  const needsDesktop =
    snapshot.last_reject_reason === "desktop_not_ready" ||
    snapshot.last_reject_reason === "desktop_unavailable";
  const canWait =
    needsDesktop ||
    snapshot.last_reject_reason === "device_offline" ||
    snapshot.last_reject_reason === "device_busy_or_controller_only";
  const passwordRejected =
    snapshot.last_reject_reason === "invalid_password" ||
    snapshot.last_reject_reason === "password_required";

  return (
    <section className="card" aria-labelledby="session-heading">
      <h2 id="session-heading">{t.sessionHeading}</h2>
      {isDesktop &&
        session.kind === "active" &&
        session.granted_scope === "control" &&
        session.input_enabled && (
          <SessionShare
            key={session.session_id}
            sessionId={session.session_id}
            zh={locale === "zh-CN"}
            bridge={bridge}
          />
        )}
      {session.kind === "idle" && (
        <div className="uu-stage">
          <div className="uu-stage-canvas">
            <div className="stage-message">
              <MonitorSmartphone size={36} />
              {t.idleStageText}
              <button className="primary" onClick={() => onGoConnect("peer-id-input")}>
                {t.startSession}
              </button>
            </div>
          </div>
        </div>
      )}
      {session.kind === "calling" && (
        <div className="uu-stage">
          <div className="uu-stage-canvas">
            <div className="uu-host-sharing-box">
              <LoaderCircle className="spinner" size={36} />
              <p role="status">{t.callingText(session.peer_id, session.requested_scope)}</p>
              <p className="uu-device-sub" aria-live="polite">
                {snapshot.connection.path === "disconnected"
                  ? t.callingSubtext
                  : t.pathBadge(snapshot.connection.path, snapshot.connection.endpoint)}
              </p>
              <div className="actions" style={{ justifyContent: "center" }}>
                <button type="button" className="danger" onClick={onEndSession}>
                  {t.cancelCallBtn}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
      {session.kind === "incoming" && (
        <div className="uu-stage">
          <div className="uu-stage-canvas">{t.incomingStageText(session.peer_id)}</div>
        </div>
      )}
      {session.kind === "active" && session.role === "host" && (
        <div className="uu-stage">
          <div className="uu-controlling-strip is-host">
            <div className="uu-controlling-info">
              <span className="uu-controlling-badge">
                <span>{t.beingControlledBannerBadge}</span>
              </span>
              <span className="uu-controlling-desc">{t.beingControlledBannerDesc}</span>
            </div>
            <button type="button" onClick={onEndSession}>
              {t.disconnectAllBtn}
            </button>
          </div>
          <div className="uu-stage-bar">
            <div className="uu-stage-metrics tabular">
              <span className="uu-stage-chip">{t.metricSession(session.session_id)}</span>
              <span className="uu-stage-chip">{t.metricPeer(session.peer_id)}</span>
              <span className="uu-stage-chip">{t.metricRole(session.role)}</span>
              <span className="uu-stage-chip">{t.metricScope(session.granted_scope)}</span>
              <span className="uu-stage-chip">{t.metricInput(session.input_enabled)}</span>
              <span className="uu-stage-chip">
                {t.metricResolution(
                  snapshot.video_stats.width,
                  snapshot.video_stats.height,
                  snapshot.video_stats.fps,
                )}
              </span>
              {snapshot.connection.short_auth_code && (
                <span className="uu-stage-chip">
                  {t.metricSas(snapshot.connection.short_auth_code)}
                </span>
              )}
              {snapshot.connection.rtt_ms !== null && (
                <span className="uu-stage-chip">{t.metricRtt(snapshot.connection.rtt_ms)}</span>
              )}
            </div>
          </div>
          {snapshot.connection.fallback_reason && (
            <div className="uu-stage-notice" role="status">
              {t.fallbackReasonBanner(snapshot.connection.fallback_reason)}
            </div>
          )}
          <div className="uu-stage-canvas">
            <div className="uu-host-sharing-box">
              <h3>{t.hostSharingHeading(session.peer_id)}</h3>
              <p>{t.hostSharingDesc(session.input_enabled)}</p>
              <div className="actions" style={{ justifyContent: "center" }}>
                {snapshot.host_auth.known_peers[session.peer_id] &&
                  (() => {
                    const pin = snapshot.host_auth.known_peers[session.peer_id];
                    const isTrusted =
                      snapshot.host_auth.unattended.trusted[session.peer_id] === pin;
                    return (
                      <button
                        type="button"
                        onClick={() =>
                          void onRunAction(() => bridge.trustPeer(session.peer_id, !isTrusted))
                        }
                      >
                        {isTrusted ? t.untrustThisDeviceBtn : t.trustThisDeviceBtn}
                      </button>
                    );
                  })()}
                {session.granted_scope === "control" && (
                  <button
                    type="button"
                    onClick={() => void onRunAction(() => bridge.revokeControl())}
                  >
                    {t.revokeControlBtn}
                  </button>
                )}
                <button type="button" className="danger" onClick={onEndSession}>
                  {t.endSessionBtn}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
      {session.kind === "active" && session.role === "controller" && controllerCard}
      {session.kind === "ended" && (
        <>
          {snapshot.last_reject_reason &&
            !(
              canWait &&
              snapshot.online &&
              !calling &&
              lastOutbound?.sessionId === session.session_id
            ) && (
              <div className="error-banner" role="alert">
                <span className="uu-banner-text">
                  {t.rejectReasonText(snapshot.last_reject_reason)}
                </span>
              </div>
            )}
          {canWait &&
            snapshot.online &&
            !calling &&
            lastOutbound?.sessionId === session.session_id && (
              <DesktopWait
                initial={t.rejectReasonText(snapshot.last_reject_reason ?? "")}
                key={session.session_id}
                sessionId={session.session_id}
                bridge={bridge}
                zh={locale === "zh-CN"}
                onReady={() => onRetryOutbound(lastOutbound.id, lastOutbound.scope, true)}
              />
            )}
          {isDesktop &&
            lastOutbound?.sessionId === session.session_id &&
            needsDesktop &&
            (() => {
              const peer =
                isValidDeviceId(session.peer_id) && session.peer_id !== snapshot.local_device_id
                  ? session.peer_id
                  : "";
              return (
                <SystemLogin
                  key={JSON.stringify([snapshot.signal_url, peer])}
                  bridge={bridge}
                  locale={locale}
                  peer={peer}
                  server={snapshot.signal_url}
                  fingerprint={snapshot.device_fingerprint}
                />
              );
            })()}
          <div className="uu-stage">
            <div className="uu-stage-canvas">
              {t.endedStageText(session.session_id, session.reason)}
            </div>
          </div>
          <div className="actions">
            <button
              type="button"
              className="primary"
              onClick={() => void onRunAction(() => bridge.resetSession())}
            >
              {t.returnIdleBtn}
            </button>
            {lastOutbound?.sessionId === session.session_id && (
              <>
                <button
                  onClick={() =>
                    onEditOutbound(
                      lastOutbound.id,
                      lastOutbound.scope,
                      passwordRejected ? "peer-password-input" : "peer-id-input",
                    )
                  }
                >
                  {passwordRejected ? t.editRetry : t.editConnection}
                </button>
                {(!snapshot.last_reject_reason || canWait) && (
                  <button
                    disabled={!snapshot.online || !isIdle}
                    onClick={() => onRetryOutbound(lastOutbound.id, lastOutbound.scope)}
                  >
                    {t.retry}
                  </button>
                )}
              </>
            )}
          </div>
        </>
      )}
    </section>
  );
});
