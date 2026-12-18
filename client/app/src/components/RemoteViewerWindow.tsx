import { useState } from "react";
import type { ClientBridge } from "../api/clientBridge";
import { MESSAGES, type Locale } from "../i18n";
import type { ClientSnapshot } from "../types/session";
import { VK_CODES } from "../utils/keyMap";
import { RemoteCanvas } from "./RemoteCanvas";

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

export function RemoteViewerWindow({
  bridge,
  snapshot,
  locale,
  isPopupOverlay,
  onMinimizePopup,
  onRunAction,
  onSendComboKey,
  onEndSession,
}: RemoteViewerWindowProps) {
  const [softKeyText, setSoftKeyText] = useState("");
  const t = MESSAGES[locale];
  const { session, capabilities } = snapshot;
  const isDesktop = capabilities.platform !== "android";

  if (session.kind !== "active" || session.role !== "controller") {
    return (
      <div className="uu-viewer-window uu-viewer-standalone">
        <div className="uu-stage-canvas">
          <div className="uu-host-sharing-box">
            <p>{t.idleStageText}</p>
            {onMinimizePopup && (
              <div className="actions" style={{ justifyContent: "center" }}>
                <button type="button" onClick={onMinimizePopup}>
                  {t.minimizeRemoteWindowBtn}
                </button>
              </div>
            )}
          </div>
        </div>
      </div>
    );
  }

  const pathBadgeClass =
    snapshot.connection.path === "direct"
      ? "uu-viewer-badge is-direct"
      : snapshot.connection.path === "relay"
        ? "uu-viewer-badge is-relay"
        : "uu-viewer-badge";

  const content = (
    <section
      className="uu-viewer-window"
      aria-label={t.remoteWindowTitle(session.peer_id)}
    >
      <header className="uu-viewer-header">
        <div className="uu-viewer-metrics tabular">
          <span className="uu-viewer-peer">
            <span className="uu-dot is-online" aria-hidden="true" />
            <strong>{session.peer_id}</strong>
          </span>
          <span className={pathBadgeClass}>
            {t.pathBadge(snapshot.connection.path, snapshot.connection.endpoint)}
          </span>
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
          <span className="uu-stage-chip">{t.metricScale(snapshot.scale_mode)}</span>
          {!isDesktop && (
            <>
              <span className="uu-stage-chip">{t.metricOrientation(snapshot.mobile.orientation)}</span>
              <span className="uu-stage-chip">{t.metricZoom(snapshot.mobile.zoom)}</span>
              <span className="uu-stage-chip">{t.metricLifecycle(snapshot.mobile.lifecycle)}</span>
            </>
          )}
          {snapshot.connection.endpoint && (
            <span className="uu-stage-chip">{t.metricEndpoint(snapshot.connection.endpoint)}</span>
          )}
          {snapshot.connection.short_auth_code && (
            <span className="uu-stage-chip">{t.metricSas(snapshot.connection.short_auth_code)}</span>
          )}
          {snapshot.connection.rtt_ms !== null && (
            <span className="uu-stage-chip">{t.metricRtt(snapshot.connection.rtt_ms)}</span>
          )}
        </div>

        <div className="actions uu-viewer-toolbar-actions">
          <div className="uu-segmented" role="group" aria-label={t.scaleGroupAria}>
            <button
              type="button"
              className={snapshot.scale_mode === "fit" ? "primary" : undefined}
              onClick={() => void onRunAction(() => bridge.setScaleMode("fit"))}
            >
              {t.scaleFitBtn}
            </button>
            <button
              type="button"
              className={snapshot.scale_mode === "actual" ? "primary" : undefined}
              onClick={() => void onRunAction(() => bridge.setScaleMode("actual"))}
            >
              {t.scaleActualBtn}
            </button>
            <button
              type="button"
              className={snapshot.scale_mode === "stretch" ? "primary" : undefined}
              onClick={() => void onRunAction(() => bridge.setScaleMode("stretch"))}
            >
              {t.scaleStretchBtn}
            </button>
          </div>

          <div className="uu-segmented" role="group" aria-label={t.qualityGroupAria}>
            <button
              type="button"
              className={snapshot.video_quality === "smooth" ? "primary" : undefined}
              onClick={() => void onRunAction(() => bridge.setVideoQuality("smooth"))}
            >
              {t.qualitySmoothBtn}
            </button>
            <button
              type="button"
              className={snapshot.video_quality === "balanced" ? "primary" : undefined}
              onClick={() => void onRunAction(() => bridge.setVideoQuality("balanced"))}
            >
              {t.qualityBalancedBtn}
            </button>
            <button
              type="button"
              className={snapshot.video_quality === "sharp" ? "primary" : undefined}
              onClick={() => void onRunAction(() => bridge.setVideoQuality("sharp"))}
            >
              {t.qualitySharpBtn}
            </button>
          </div>

          {session.granted_scope === "control" && (
            <button
              type="button"
              onClick={() => void onRunAction(() => bridge.revokeControl())}
            >
              {t.revokeControlBtn}
            </button>
          )}
          {onMinimizePopup && (
            <button type="button" onClick={onMinimizePopup}>
              {t.minimizeRemoteWindowBtn}
            </button>
          )}
          <button type="button" className="danger" onClick={onEndSession}>
            {t.endSessionBtn}
          </button>
        </div>
      </header>

      {snapshot.connection.fallback_reason && (
        <div className="uu-stage-notice" role="status">
          {t.fallbackReasonBanner(snapshot.connection.fallback_reason)}
        </div>
      )}

      <div className="uu-viewer-canvas-area">
        <RemoteCanvas
          bridge={bridge}
          inputEnabled={session.input_enabled}
          scaleMode={snapshot.scale_mode}
          zoom={snapshot.mobile.zoom}
          waitingText={t.canvasWaitingFrame}
          readOnlyHint={t.canvasReadOnlyHint}
          controlHint={t.canvasControlHint}
          fullscreenBtnLabel={t.fullscreenBtn}
          exitFullscreenBtnLabel={t.exitFullscreenBtn}
        />
      </div>

      <footer className="uu-stage-controls uu-viewer-controls">
        <div className="actions uu-soft-kbd-row" aria-label={t.softKeyboardAria}>
          <input
            aria-label={t.softKeyboardInputAria}
            type="text"
            value={softKeyText}
            disabled={!session.input_enabled}
            placeholder={t.softKeyboardPlaceholder}
            onChange={(e) => setSoftKeyText(e.target.value)}
          />
          <button
            type="button"
            disabled={!session.input_enabled}
            onClick={() => {
              const textToSend = softKeyText;
              setSoftKeyText("");
              void onRunAction(() => bridge.sendSoftKeyboardText(textToSend));
            }}
          >
            {t.sendSoftKeyboardBtn}
          </button>
        </div>

        <div className="uu-viewer-dock-rows">
          <div className="actions uu-quick-keys-row" aria-label={t.quickKeysAria}>
            <button
              type="button"
              disabled={!session.input_enabled}
              onClick={() => void onSendComboKey([], VK_CODES.ESCAPE)}
            >
              Esc
            </button>
            <button
              type="button"
              disabled={!session.input_enabled}
              onClick={() => void onSendComboKey([], VK_CODES.TAB)}
            >
              Tab
            </button>
            <button
              type="button"
              disabled={!session.input_enabled}
              onClick={() => void onSendComboKey([VK_CODES.CONTROL], VK_CODES.KEY_C)}
            >
              Ctrl+C
            </button>
            <button
              type="button"
              disabled={!session.input_enabled}
              onClick={() => void onSendComboKey([VK_CODES.CONTROL], VK_CODES.KEY_V)}
            >
              Ctrl+V
            </button>
          </div>

          <div className="actions uu-session-tools-row">
            <button
              type="button"
              onClick={() =>
                void onRunAction(() =>
                  bridge.setViewportTransform(
                    snapshot.mobile.orientation === "portrait"
                      ? "landscape"
                      : "portrait",
                    snapshot.mobile.zoom,
                  ),
                )
              }
            >
              {t.toggleOrientationBtn}
            </button>
            <button
              type="button"
              onClick={() =>
                void onRunAction(() =>
                  bridge.setViewportTransform(
                    snapshot.mobile.orientation,
                    Math.min(5.0, snapshot.mobile.zoom + 0.5),
                  ),
                )
              }
            >
              {t.zoomInBtn}
            </button>
            <button
              type="button"
              onClick={() =>
                void onRunAction(() =>
                  bridge.setViewportTransform(
                    snapshot.mobile.orientation,
                    Math.max(1.0, snapshot.mobile.zoom - 0.5),
                  ),
                )
              }
            >
              {t.zoomOutBtn}
            </button>
            <button
              type="button"
              onClick={() =>
                void onRunAction(() =>
                  bridge.setViewportTransform(snapshot.mobile.orientation, 1.0),
                )
              }
            >
              {t.resetZoomBtn}
            </button>
            <button
              type="button"
              onClick={() => void onRunAction(() => bridge.triggerAppBackground())}
            >
              {t.backgroundBtn}
            </button>
          </div>
        </div>
      </footer>
    </section>
  );

  if (isPopupOverlay) {
    return (
      <div className="uu-remote-popup-overlay" role="dialog" aria-modal="false" aria-label={t.remoteWindowTitle(session.peer_id)}>
        <div className="uu-remote-popup-frame">{content}</div>
      </div>
    );
  }

  return <div className="uu-viewer-standalone">{content}</div>;
}
