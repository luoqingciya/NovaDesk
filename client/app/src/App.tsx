import { useEffect, useState, type FormEvent } from "react";
import { createClientBridge, type ClientBridge } from "./api/clientBridge";
import { IncomingCallModal } from "./components/IncomingCallModal";
import {
  detectInitialLocale,
  MESSAGES,
  persistLocale,
  type Locale,
} from "./i18n";
import type { ClientSnapshot, SessionScope } from "./types/session";

type WorkspaceTab = "devices" | "session" | "host" | "logs";

interface AppProps {
  bridge?: ClientBridge;
  initialLocale?: Locale;
}

export function App({ bridge: providedBridge, initialLocale }: AppProps) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  const [snapshot, setSnapshot] = useState<ClientSnapshot | null>(null);
  const [locale, setLocale] = useState<Locale>(() => detectInitialLocale(initialLocale));
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
  const [peerIdInput, setPeerIdInput] = useState("win-host-01");
  const [simCallerInput, setSimCallerInput] = useState("android-ctrl-02");
  const [simScope, setSimScope] = useState<SessionScope>("control");
  const [softKeyText, setSoftKeyText] = useState("");
  const [error, setError] = useState<string | null>(null);

  const t = MESSAGES[locale];

  useEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.lang = t.htmlLang;
      document.title = t.appTitle;
    }
  }, [t]);

  useEffect(() => {
    if (initialLocale) {
      void bridge.setLocale(initialLocale).catch(() => {});
    }
  }, [bridge, initialLocale]);

  useEffect(() => {
    let mounted = true;
    let unsubscribe: (() => void) | undefined;

    bridge
      .getSnapshot()
      .then((snap) => {
        if (mounted) {
          setSnapshot(snap);
        }
      })
      .catch((err: unknown) => {
        if (mounted) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });

    bridge
      .subscribe((snap) => {
        if (mounted) {
          setSnapshot(snap);
        }
      })
      .then((unsub) => {
        unsubscribe = unsub;
      })
      .catch(() => {});

    return () => {
      mounted = false;
      unsubscribe?.();
    };
  }, [bridge]);

  const runAction = async (fn: () => Promise<ClientSnapshot>) => {
    setError(null);
    try {
      const next = await fn();
      setSnapshot(next);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleLocaleChange = (nextLocale: Locale) => {
    setLocale(nextLocale);
    persistLocale(nextLocale);
    void runAction(() => bridge.setLocale(nextLocale));
  };

  if (!snapshot) {
    return (
      <main className="uu-main">
        <p>{t.loading}</p>
      </main>
    );
  }

  const { session, capabilities } = snapshot;
  const isIdle = session.kind === "idle";
  const isIncoming = session.kind === "incoming";
  const isDesktop = capabilities.platform !== "android";

  const handleCallSubmit = (e: FormEvent, scope: SessionScope) => {
    e.preventDefault();
    void runAction(() => bridge.startCall(peerIdInput, scope));
  };

  const viewTitle =
    activeTab === "devices"
      ? t.titleDevices
      : activeTab === "session"
        ? t.titleSession
        : activeTab === "host"
          ? t.titleHost
          : t.titleLogs;

  const showDevicesSection = activeTab === "devices";
  const showSessionStage =
    activeTab === "session" || (activeTab === "devices" && session.kind !== "idle");
  const showHostSection =
    capabilities.can_host && (activeTab === "host" || activeTab === "devices");
  const showLogsSection = activeTab === "logs" || activeTab === "devices";

  return (
    <div className="uu-shell">
      <aside className="uu-sidebar" aria-label={t.sidebarAria}>
        <div className="uu-brand">
          <div className="uu-brand-mark" aria-hidden="true">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none">
              <rect
                x="3"
                y="4"
                width="18"
                height="13"
                rx="2.5"
                stroke="currentColor"
                strokeWidth="2"
              />
              <path
                d="M8 20h8M12 17v3"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
              />
            </svg>
          </div>
          <div>
            <div className="uu-brand-title">NovaDesk</div>
            <div className="uu-brand-ver tabular">{t.brandSubtitle}</div>
          </div>
        </div>

        <div className="uu-lang-switch" role="group" aria-label={t.langGroupAria}>
          <button
            type="button"
            className={locale === "zh-CN" ? "primary" : undefined}
            aria-pressed={locale === "zh-CN"}
            onClick={() => handleLocaleChange("zh-CN")}
          >
            {t.langZh}
          </button>
          <button
            type="button"
            className={locale === "en-US" ? "primary" : undefined}
            aria-pressed={locale === "en-US"}
            onClick={() => handleLocaleChange("en-US")}
          >
            {t.langEn}
          </button>
        </div>

        <nav className="uu-nav">
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "devices" ? "page" : undefined}
            onClick={() => setActiveTab("devices")}
          >
            {t.navDevices}
          </button>
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "session" ? "page" : undefined}
            onClick={() => setActiveTab("session")}
          >
            {t.navSession}
          </button>
          {capabilities.can_host && (
            <button
              type="button"
              className="uu-nav-item"
              aria-current={activeTab === "host" ? "page" : undefined}
              onClick={() => setActiveTab("host")}
            >
              {t.navHost}
            </button>
          )}
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "logs" ? "page" : undefined}
            onClick={() => setActiveTab("logs")}
          >
            {t.navLogs}
          </button>
        </nav>

        <div className="uu-sidebar-footer">
          {isDesktop && (
            <section className="uu-tray-card" aria-label={t.trayTitle}>
              <label className="uu-tray-toggle">
                <input
                  type="checkbox"
                  checked={snapshot.close_to_tray}
                  onChange={(e) =>
                    void runAction(() => bridge.setCloseToTray(e.target.checked))
                  }
                />
                <span>{t.trayCloseToggle}</span>
              </label>
              <div className="actions">
                <button
                  type="button"
                  onClick={() => void bridge.hideToTray()}
                >
                  {t.trayHideBtn}
                </button>
              </div>
            </section>
          )}

          <section className="uu-local-card" aria-label={t.localCardAria}>
            <div className="uu-local-title">
              <span className="uu-dot" aria-hidden="true" />
              <span>{t.localDevice(snapshot.local_device_id)}</span>
            </div>
            <div className="uu-local-meta tabular">
              {t.keyFingerprint} <code>{snapshot.device_fingerprint}</code>
            </div>
            <div className="uu-local-meta">
              <span>{t.controllerState(capabilities.can_control)}</span>
              <span> · </span>
              <span>{t.hostState(capabilities.can_host)}</span>
            </div>
          </section>
        </div>
      </aside>

      <main className="uu-main">
        <header className="uu-header">
          <h1>{viewTitle}</h1>
          <div className="uu-status-strip" aria-label={t.statusStripAria}>
            <span className="uu-status-item">{t.platformBadge(capabilities.platform)}</span>
            <span className="uu-status-item">{t.onlineBadge(snapshot.online)}</span>
            <span className="uu-status-item">{t.pathBadge(snapshot.connection.path)}</span>
          </div>
        </header>

        {error && (
          <div className="error-banner" role="alert">
            {error}
          </div>
        )}

        {showDevicesSection && (
          <>
            <section className="card" aria-labelledby="connect-heading">
              <h2 id="connect-heading">{t.connectHeading}</h2>
              <form
                className="uu-connect-bar"
                onSubmit={(e) => handleCallSubmit(e, "view_only")}
              >
                <div className="uu-connect-field">
                  <label htmlFor="peer-id-input">{t.remoteIdLabel}</label>
                  <input
                    id="peer-id-input"
                    type="text"
                    value={peerIdInput}
                    onChange={(e) => setPeerIdInput(e.target.value)}
                    placeholder={t.remoteIdPlaceholder}
                    disabled={!isIdle}
                  />
                </div>
                <div className="actions">
                  <button
                    type="button"
                    className="primary"
                    disabled={!isIdle}
                    onClick={() =>
                      void runAction(() => bridge.startCall(peerIdInput, "control"))
                    }
                  >
                    {t.requestControlBtn}
                  </button>
                  <button type="submit" disabled={!isIdle}>
                    {t.requestViewOnlyBtn}
                  </button>
                </div>
              </form>
            </section>

            <section className="uu-device-container" aria-labelledby="device-cards-heading">
              <div className="card">
                <h2 id="device-cards-heading">{t.deviceCardsHeading}</h2>
                <div className="uu-device-grid">
                  {t.savedDevices.map((dev) => {
                    const selected = peerIdInput === dev.id;
                    return (
                      <article
                        key={dev.id}
                        className={`uu-device-tile${selected ? " is-selected" : ""}`}
                      >
                        <div className="uu-device-head">
                          <div className="uu-device-icon" aria-hidden="true">
                            <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                              <rect
                                x="2"
                                y="4"
                                width="20"
                                height="14"
                                rx="2"
                                stroke="currentColor"
                                strokeWidth="2"
                              />
                              <path
                                d="M8 21h8"
                                stroke="currentColor"
                                strokeWidth="2"
                                strokeLinecap="round"
                              />
                            </svg>
                          </div>
                          <div>
                            <div className="uu-device-name">{dev.label}</div>
                            <div className="uu-device-sub tabular">{dev.id}</div>
                          </div>
                        </div>
                        <div className="uu-device-sub">{dev.hint}</div>
                        <div className="actions">
                          <button
                            type="button"
                            disabled={!isIdle}
                            onClick={() => setPeerIdInput(dev.id)}
                          >
                            {t.selectDeviceBtn(dev.id)}
                          </button>
                          <button
                            type="button"
                            className="primary"
                            disabled={!isIdle}
                            onClick={() => {
                              setPeerIdInput(dev.id);
                              void runAction(() => bridge.startCall(dev.id, "control"));
                            }}
                          >
                            {t.quickConnectBtn}
                          </button>
                        </div>
                      </article>
                    );
                  })}
                </div>
              </div>
            </section>
          </>
        )}

        {showSessionStage && (
          <section className="card" aria-labelledby="session-heading">
            <h2 id="session-heading">{t.sessionHeading}</h2>
            {session.kind === "idle" && (
              <div className="uu-stage">
                <div className="uu-stage-canvas">{t.idleStageText}</div>
              </div>
            )}
            {session.kind === "calling" && (
              <>
                <p>{t.callingText(session.peer_id, session.requested_scope)}</p>
                <div className="actions">
                  <button
                    type="button"
                    onClick={() =>
                      void runAction(() => bridge.simulateRemoteAccept("view_only"))
                    }
                  >
                    {t.simRemoteAcceptViewBtn}
                  </button>
                  <button
                    type="button"
                    disabled={session.requested_scope !== "control"}
                    onClick={() =>
                      void runAction(() => bridge.simulateRemoteAccept("control"))
                    }
                  >
                    {t.simRemoteAcceptControlBtn}
                  </button>
                  <button
                    type="button"
                    className="danger"
                    onClick={() => void runAction(() => bridge.simulateRemoteReject())}
                  >
                    {t.simRemoteRejectBtn}
                  </button>
                  <button
                    type="button"
                    onClick={() => void runAction(() => bridge.endSession("user_ended"))}
                  >
                    {t.cancelCallBtn}
                  </button>
                </div>
              </>
            )}
            {session.kind === "incoming" && (
              <div className="uu-stage">
                <div className="uu-stage-canvas">{t.incomingStageText(session.peer_id)}</div>
              </div>
            )}
            {session.kind === "active" && (
              <div className="uu-stage">
                <div className="uu-stage-bar">
                  <div className="uu-stage-metrics tabular">
                    <span>{t.metricSession(session.session_id)}</span>
                    <span>{t.metricPeer(session.peer_id)}</span>
                    <span>{t.metricRole(session.role)}</span>
                    <span>{t.metricScope(session.granted_scope)}</span>
                    <span>{t.metricInput(session.input_enabled)}</span>
                    <span>{t.metricScale(snapshot.scale_mode)}</span>
                    <span>{t.metricOrientation(snapshot.mobile.orientation)}</span>
                    <span>{t.metricZoom(snapshot.mobile.zoom)}</span>
                    <span>{t.metricLifecycle(snapshot.mobile.lifecycle)}</span>
                    {snapshot.connection.endpoint && (
                      <span>{t.metricEndpoint(snapshot.connection.endpoint)}</span>
                    )}
                    {snapshot.connection.short_auth_code && (
                      <span>{t.metricSas(snapshot.connection.short_auth_code)}</span>
                    )}
                    {snapshot.connection.rtt_ms !== null && (
                      <span>{t.metricRtt(snapshot.connection.rtt_ms)}</span>
                    )}
                  </div>
                  <div className="uu-segmented" role="group" aria-label={t.scaleGroupAria}>
                    <button
                      type="button"
                      className={snapshot.scale_mode === "fit" ? "primary" : undefined}
                      onClick={() => void runAction(() => bridge.setScaleMode("fit"))}
                    >
                      {t.scaleFitBtn}
                    </button>
                    <button
                      type="button"
                      className={snapshot.scale_mode === "actual" ? "primary" : undefined}
                      onClick={() => void runAction(() => bridge.setScaleMode("actual"))}
                    >
                      {t.scaleActualBtn}
                    </button>
                    <button
                      type="button"
                      className={snapshot.scale_mode === "stretch" ? "primary" : undefined}
                      onClick={() => void runAction(() => bridge.setScaleMode("stretch"))}
                    >
                      {t.scaleStretchBtn}
                    </button>
                  </div>
                </div>

                {snapshot.connection.fallback_reason && (
                  <div className="error-banner" role="status">
                    {t.fallbackReasonBanner(snapshot.connection.fallback_reason)}
                  </div>
                )}

                <div className="uu-stage-canvas">
                  {session.input_enabled
                    ? t.activeControlViewport(snapshot.scale_mode)
                    : t.readOnlyViewport(snapshot.scale_mode)}
                </div>

                <div className="uu-stage-controls">
                  <div className="actions" aria-label={t.connectionPathAria}>
                    <button
                      type="button"
                      className={
                        snapshot.connection.path === "direct" ? "primary" : undefined
                      }
                      onClick={() =>
                        void runAction(() => bridge.switchConnectionPath("direct"))
                      }
                    >
                      {t.useDirectBtn}
                    </button>
                    <button
                      type="button"
                      className={
                        snapshot.connection.path === "relay" ? "primary" : undefined
                      }
                      onClick={() =>
                        void runAction(() =>
                          bridge.switchConnectionPath("relay", "direct_timeout"),
                        )
                      }
                    >
                      {t.simRelayBtn}
                    </button>
                    <button
                      type="button"
                      className="danger"
                      onClick={() =>
                        void runAction(() =>
                          bridge.simulateTransportFailure("direct_and_relay_failed"),
                        )
                      }
                    >
                      {t.simFailureBtn}
                    </button>
                  </div>

                  <div className="actions" aria-label={t.softKeyboardAria}>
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
                        void runAction(() => bridge.sendSoftKeyboardText(textToSend));
                      }}
                    >
                      {t.sendSoftKeyboardBtn}
                    </button>
                  </div>

                  <div className="actions">
                    <button
                      type="button"
                      disabled={!session.input_enabled}
                      onClick={() => void runAction(() => bridge.sendMockInput(640, 360))}
                    >
                      {t.sendPointerBtn}
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        void runAction(() =>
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
                        void runAction(() =>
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
                        void runAction(() =>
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
                        void runAction(() =>
                          bridge.setViewportTransform(snapshot.mobile.orientation, 1.0),
                        )
                      }
                    >
                      {t.resetZoomBtn}
                    </button>
                    <button
                      type="button"
                      onClick={() => void runAction(() => bridge.triggerAppBackground())}
                    >
                      {t.backgroundBtn}
                    </button>
                    <button
                      type="button"
                      onClick={() => void runAction(() => bridge.triggerAppResume())}
                    >
                      {t.resumeBtn}
                    </button>
                    {session.granted_scope === "control" && (
                      <button
                        type="button"
                        onClick={() => void runAction(() => bridge.revokeControl())}
                      >
                        {t.revokeControlBtn}
                      </button>
                    )}
                    <button
                      type="button"
                      className="danger"
                      onClick={() =>
                        void runAction(() => bridge.endSession("user_ended"))
                      }
                    >
                      {t.endSessionBtn}
                    </button>
                  </div>
                </div>
              </div>
            )}
            {session.kind === "ended" && (
              <>
                <div className="uu-stage">
                  <div className="uu-stage-canvas">
                    {t.endedStageText(session.session_id, session.reason)}
                  </div>
                </div>
                <div className="actions">
                  <button
                    type="button"
                    className="primary"
                    onClick={() => void runAction(() => bridge.resetSession())}
                  >
                    {t.returnIdleBtn}
                  </button>
                </div>
              </>
            )}
          </section>
        )}

        {(showHostSection || showLogsSection) && (
          <section className="card" aria-labelledby="sim-heading">
            <h2 id="sim-heading">
              {showHostSection ? t.hostSimHeading : t.controllerLogsHeading}
            </h2>
            {showHostSection && (
              <div className="actions">
                <input
                  aria-label={t.simCallerAria}
                  type="text"
                  value={simCallerInput}
                  onChange={(e) => setSimCallerInput(e.target.value)}
                  disabled={!isIdle}
                />
                <button
                  type="button"
                  disabled={!isIdle}
                  onClick={() => {
                    setSimScope("view_only");
                    void runAction(() =>
                      bridge.simulateIncomingCall(simCallerInput, "view_only"),
                    );
                  }}
                >
                  {t.simIncomingViewBtn}
                </button>
                <button
                  type="button"
                  disabled={!isIdle}
                  onClick={() => {
                    setSimScope("control");
                    void runAction(() =>
                      bridge.simulateIncomingCall(simCallerInput, "control"),
                    );
                  }}
                >
                  {t.simIncomingControlBtn}
                </button>
              </div>
            )}
            {showLogsSection && (
              <ul className="log-list" aria-label={t.activityLogAria}>
                {snapshot.activity_log.map((entry, idx) => (
                  <li key={`${idx}-${entry}`}>{entry}</li>
                ))}
              </ul>
            )}
          </section>
        )}
      </main>

      <IncomingCallModal
        open={isIncoming}
        locale={locale}
        sessionId={isIncoming ? session.session_id : ""}
        callerId={isIncoming ? session.peer_id : ""}
        requestedScope={isIncoming ? session.requested_scope : simScope}
        onAccept={(sid, scope) => void runAction(() => bridge.acceptCall(sid, scope))}
        onReject={(sid) => void runAction(() => bridge.rejectCall(sid))}
      />
    </div>
  );
}

export default App;
