import { useEffect, useState, type FormEvent } from "react";
import appIcon from "./assets/novadesk-icon.png";
import { createClientBridge, type ClientBridge } from "./api/clientBridge";
import { IncomingCallModal } from "./components/IncomingCallModal";
import { RemoteCanvas } from "./components/RemoteCanvas";
import {
  detectInitialLocale,
  MESSAGES,
  persistLocale,
  type Locale,
} from "./i18n";
import type { ClientSnapshot, SessionScope } from "./types/session";
import { VK_CODES } from "./utils/keyMap";

type WorkspaceTab = "devices" | "session" | "settings" | "logs";

interface AppProps {
  bridge?: ClientBridge;
  initialLocale?: Locale;
}

export function App({ bridge: providedBridge, initialLocale }: AppProps) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  const [snapshot, setSnapshot] = useState<ClientSnapshot | null>(null);
  const [locale, setLocale] = useState<Locale>(() => detectInitialLocale(initialLocale));
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
  const [peerIdInput, setPeerIdInput] = useState("");
  const [newDeviceId, setNewDeviceId] = useState("");
  const [newDeviceAlias, setNewDeviceAlias] = useState("");
  const [serverUrlInput, setServerUrlInput] = useState("");
  const [localIdInput, setLocalIdInput] = useState("");
  const [softKeyText, setSoftKeyText] = useState("");
  const [copiedId, setCopiedId] = useState(false);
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
          setServerUrlInput(snap.signal_url);
          setLocalIdInput(snap.local_device_id);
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

  useEffect(() => {
    if (!snapshot) {
      return;
    }
    if (snapshot.session.kind === "active" || snapshot.session.kind === "calling") {
      setActiveTab("session");
    }
  }, [snapshot?.session.kind]);

  const runAction = async (fn: () => Promise<ClientSnapshot>) => {
    setError(null);
    try {
      const next = await fn();
      setSnapshot(next);
      setServerUrlInput(next.signal_url);
      setLocalIdInput(next.local_device_id);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleLocaleChange = (nextLocale: Locale) => {
    setLocale(nextLocale);
    persistLocale(nextLocale);
    void runAction(() => bridge.setLocale(nextLocale));
  };

  const handleCopyLocalId = async (id: string) => {
    try {
      await navigator.clipboard?.writeText(id);
      setCopiedId(true);
      setTimeout(() => setCopiedId(false), 1800);
    } catch {
      // Clipboard unavailable in restricted contexts
    }
  };

  const sendComboKey = async (modifiers: number[], key: number) => {
    try {
      for (const m of modifiers) {
        await bridge.sendRemoteInput({ kind: "key", code: m, pressed: true });
      }
      await bridge.sendRemoteInput({ kind: "key", code: key, pressed: true });
      await bridge.sendRemoteInput({ kind: "key", code: key, pressed: false });
      for (const m of [...modifiers].reverse()) {
        await bridge.sendRemoteInput({ kind: "key", code: m, pressed: false });
      }
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  if (!snapshot) {
    return (
      <main className="uu-main">
        <p>{t.loading}</p>
      </main>
    );
  }

  const { session, capabilities } = snapshot;
  const isIdle = session.kind === "idle" || session.kind === "ended";
  const isIncoming = session.kind === "incoming";
  const isDesktop = capabilities.platform !== "android";

  const handleCallSubmit = (e: FormEvent, scope: SessionScope) => {
    e.preventDefault();
    void runAction(() => bridge.startCall(peerIdInput, scope));
  };

  const handleSaveDeviceSubmit = (e: FormEvent) => {
    e.preventDefault();
    const id = newDeviceId.trim();
    const alias = newDeviceAlias.trim();
    if (!id) {
      return;
    }
    void runAction(async () => {
      const next = await bridge.saveDevice(id, alias);
      setNewDeviceId("");
      setNewDeviceAlias("");
      return next;
    });
  };

  const handleServerSaveSubmit = (e: FormEvent) => {
    e.preventDefault();
    void runAction(() =>
      bridge.updateServerConfig(serverUrlInput, localIdInput),
    );
  };

  const viewTitle =
    activeTab === "devices"
      ? t.titleDevices
      : activeTab === "session"
        ? t.titleSession
        : activeTab === "settings"
          ? t.titleSettings
          : t.titleLogs;

  const dotClass =
    snapshot.signal_state.kind === "connected"
      ? "uu-dot is-online"
      : snapshot.signal_state.kind === "connecting"
        ? "uu-dot is-connecting"
        : "uu-dot is-offline";

  return (
    <div className="uu-shell">
      <aside className="uu-sidebar" aria-label={t.sidebarAria}>
        <div className="uu-brand">
          <div className="uu-brand-mark" aria-hidden="true">
            <img
              src={appIcon}
              alt=""
              width={34}
              height={34}
              className="uu-brand-logo"
            />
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
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "settings" ? "page" : undefined}
            onClick={() => setActiveTab("settings")}
          >
            {t.navSettings}
          </button>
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
              <span className={dotClass} aria-hidden="true" />
              <span className="tabular">{t.localDevice(snapshot.local_device_id)}</span>
            </div>
            <div className="uu-local-meta tabular">
              {t.keyFingerprint} <code>{snapshot.device_fingerprint}</code>
            </div>
            <div className="uu-local-meta">
              <span>{t.controllerState(capabilities.can_control)}</span>
              <span> · </span>
              <span>{t.hostState(capabilities.can_host)}</span>
            </div>
            <div className="actions">
              <button
                type="button"
                onClick={() => void handleCopyLocalId(snapshot.local_device_id)}
              >
                {copiedId ? t.copiedIdBtn : t.copyIdBtn}
              </button>
            </div>
          </section>
        </div>
      </aside>

      <main className="uu-main">
        <header className="uu-header">
          <h1>{viewTitle}</h1>
          <div className="uu-status-strip" aria-label={t.statusStripAria}>
            <span className="uu-status-item">{t.platformBadge(capabilities.platform)}</span>
            <span className="uu-status-item">{t.signalStatusBadge(snapshot.signal_state)}</span>
            <span className="uu-status-item">{t.pathBadge(snapshot.connection.path)}</span>
          </div>
        </header>

        {error && (
          <div className="error-banner" role="alert">
            {error}
          </div>
        )}

        {!snapshot.online && (
          <div className="warn-banner" role="status">
            <span>{t.offlineHintBanner}</span>
            {activeTab !== "settings" && (
              <button
                type="button"
                onClick={() => setActiveTab("settings")}
              >
                {t.navSettings}
              </button>
            )}
          </div>
        )}

        {activeTab === "devices" && (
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
                    disabled={!isIdle || !snapshot.online}
                    onClick={() =>
                      void runAction(() => bridge.startCall(peerIdInput, "control"))
                    }
                  >
                    {t.requestControlBtn}
                  </button>
                  <button type="submit" disabled={!isIdle || !snapshot.online}>
                    {t.requestViewOnlyBtn}
                  </button>
                </div>
              </form>
            </section>

            <section className="uu-device-container" aria-labelledby="device-cards-heading">
              <div className="card">
                <h2 id="device-cards-heading">{t.savedDevicesHeading}</h2>
                {snapshot.saved_devices.length === 0 ? (
                  <p className="uu-device-sub">{t.emptySavedDevices}</p>
                ) : (
                  <div className="uu-device-grid">
                    {snapshot.saved_devices.map((dev) => {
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
                              <div className="uu-device-name">{dev.alias}</div>
                              <div className="uu-device-sub tabular">{dev.id}</div>
                            </div>
                          </div>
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
                              disabled={!isIdle || !snapshot.online}
                              onClick={() => {
                                setPeerIdInput(dev.id);
                                void runAction(() => bridge.startCall(dev.id, "control"));
                              }}
                            >
                              {t.quickConnectBtn}
                            </button>
                            <button
                              type="button"
                              onClick={() =>
                                void runAction(() => bridge.removeDevice(dev.id))
                              }
                            >
                              {t.removeDeviceBtn}
                            </button>
                          </div>
                        </article>
                      );
                    })}
                  </div>
                )}

                <form className="uu-connect-bar" onSubmit={handleSaveDeviceSubmit}>
                  <div className="uu-connect-field">
                    <label htmlFor="add-device-id">{t.addDeviceIdLabel}</label>
                    <input
                      id="add-device-id"
                      type="text"
                      value={newDeviceId}
                      onChange={(e) => setNewDeviceId(e.target.value)}
                      placeholder={t.addDeviceIdPlaceholder}
                    />
                  </div>
                  <div className="uu-connect-field">
                    <label htmlFor="add-device-alias">{t.addDeviceAliasLabel}</label>
                    <input
                      id="add-device-alias"
                      type="text"
                      value={newDeviceAlias}
                      onChange={(e) => setNewDeviceAlias(e.target.value)}
                      placeholder={t.addDeviceAliasPlaceholder}
                    />
                  </div>
                  <div className="actions">
                    <button type="submit">{t.saveDeviceBtn}</button>
                  </div>
                </form>
              </div>
            </section>
          </>
        )}

        {activeTab === "session" && (
          <section className="card" aria-labelledby="session-heading">
            <h2 id="session-heading">{t.sessionHeading}</h2>
            {session.kind === "idle" && (
              <div className="uu-stage">
                <div className="uu-stage-canvas">{t.idleStageText}</div>
              </div>
            )}
            {session.kind === "calling" && (
              <div className="uu-stage">
                <div className="uu-stage-canvas">
                  <div>
                    <p>{t.callingText(session.peer_id, session.requested_scope)}</p>
                    <p className="uu-device-sub">{t.callingSubtext}</p>
                    <div className="actions" style={{ justifyContent: "center" }}>
                      <button
                        type="button"
                        className="danger"
                        onClick={() => void runAction(() => bridge.endSession("user_ended"))}
                      >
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
                <div className="uu-stage-bar">
                  <div className="uu-stage-metrics tabular">
                    <span>{t.metricSession(session.session_id)}</span>
                    <span>{t.metricPeer(session.peer_id)}</span>
                    <span>{t.metricRole(session.role)}</span>
                    <span>{t.metricScope(session.granted_scope)}</span>
                    <span>{t.metricInput(session.input_enabled)}</span>
                    <span>
                      {t.metricResolution(
                        snapshot.video_stats.width,
                        snapshot.video_stats.height,
                        snapshot.video_stats.fps,
                      )}
                    </span>
                    {snapshot.connection.short_auth_code && (
                      <span>{t.metricSas(snapshot.connection.short_auth_code)}</span>
                    )}
                    {snapshot.connection.rtt_ms !== null && (
                      <span>{t.metricRtt(snapshot.connection.rtt_ms)}</span>
                    )}
                  </div>
                </div>
                {snapshot.connection.fallback_reason && (
                  <div className="error-banner" role="status">
                    {t.fallbackReasonBanner(snapshot.connection.fallback_reason)}
                  </div>
                )}
                <div className="uu-stage-canvas">
                  <div className="uu-host-sharing-box">
                    <h3>{t.hostSharingHeading(session.peer_id)}</h3>
                    <p>{t.hostSharingDesc(session.input_enabled)}</p>
                    <div className="actions" style={{ justifyContent: "center" }}>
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
                        onClick={() => void runAction(() => bridge.endSession("user_ended"))}
                      >
                        {t.endSessionBtn}
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            )}
            {session.kind === "active" && session.role === "controller" && (
              <div className="uu-stage">
                <div className="uu-stage-bar">
                  <div className="uu-stage-metrics tabular">
                    <span>{t.metricSession(session.session_id)}</span>
                    <span>{t.metricPeer(session.peer_id)}</span>
                    <span>{t.metricRole(session.role)}</span>
                    <span>{t.metricScope(session.granted_scope)}</span>
                    <span>{t.metricInput(session.input_enabled)}</span>
                    <span>
                      {t.metricResolution(
                        snapshot.video_stats.width,
                        snapshot.video_stats.height,
                        snapshot.video_stats.fps,
                      )}
                    </span>
                    <span>{t.metricScale(snapshot.scale_mode)}</span>
                    {!isDesktop && (
                      <>
                        <span>{t.metricOrientation(snapshot.mobile.orientation)}</span>
                        <span>{t.metricZoom(snapshot.mobile.zoom)}</span>
                        <span>{t.metricLifecycle(snapshot.mobile.lifecycle)}</span>
                      </>
                    )}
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

                  <div className="actions">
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

                    <div className="uu-segmented" role="group" aria-label={t.qualityGroupAria}>
                      <button
                        type="button"
                        className={snapshot.video_quality === "smooth" ? "primary" : undefined}
                        onClick={() => void runAction(() => bridge.setVideoQuality("smooth"))}
                      >
                        {t.qualitySmoothBtn}
                      </button>
                      <button
                        type="button"
                        className={snapshot.video_quality === "balanced" ? "primary" : undefined}
                        onClick={() => void runAction(() => bridge.setVideoQuality("balanced"))}
                      >
                        {t.qualityBalancedBtn}
                      </button>
                      <button
                        type="button"
                        className={snapshot.video_quality === "sharp" ? "primary" : undefined}
                        onClick={() => void runAction(() => bridge.setVideoQuality("sharp"))}
                      >
                        {t.qualitySharpBtn}
                      </button>
                    </div>
                  </div>
                </div>

                {snapshot.connection.fallback_reason && (
                  <div className="error-banner" role="status">
                    {t.fallbackReasonBanner(snapshot.connection.fallback_reason)}
                  </div>
                )}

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

                <div className="uu-stage-controls">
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

                  <div className="actions" aria-label={t.quickKeysAria}>
                    <button
                      type="button"
                      disabled={!session.input_enabled}
                      onClick={() => void sendComboKey([], VK_CODES.ESCAPE)}
                    >
                      Esc
                    </button>
                    <button
                      type="button"
                      disabled={!session.input_enabled}
                      onClick={() => void sendComboKey([], VK_CODES.TAB)}
                    >
                      Tab
                    </button>
                    <button
                      type="button"
                      disabled={!session.input_enabled}
                      onClick={() => void sendComboKey([VK_CODES.CONTROL], VK_CODES.KEY_C)}
                    >
                      Ctrl+C
                    </button>
                    <button
                      type="button"
                      disabled={!session.input_enabled}
                      onClick={() => void sendComboKey([VK_CODES.CONTROL], VK_CODES.KEY_V)}
                    >
                      Ctrl+V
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

        {activeTab === "settings" && (
          <section className="card" aria-labelledby="server-settings-heading">
            <h2 id="server-settings-heading">{t.serverHeading}</h2>
            <p className="uu-device-sub">{t.serverGuideText}</p>
            <form className="uu-settings-form" onSubmit={handleServerSaveSubmit}>
              <div className="uu-connect-field">
                <label htmlFor="signal-url-input">{t.serverUrlLabel}</label>
                <input
                  id="signal-url-input"
                  type="text"
                  value={serverUrlInput}
                  onChange={(e) => setServerUrlInput(e.target.value)}
                  placeholder={t.serverUrlPlaceholder}
                />
              </div>
              <div className="uu-connect-field">
                <label htmlFor="local-id-input">{t.localIdEditLabel}</label>
                <input
                  id="local-id-input"
                  type="text"
                  value={localIdInput}
                  onChange={(e) => setLocalIdInput(e.target.value)}
                />
              </div>
              <div className="actions">
                <button type="submit" className="primary">
                  {t.saveReconnectBtn}
                </button>
                <button
                  type="button"
                  onClick={() => void runAction(() => bridge.reconnectSignal())}
                >
                  {t.reconnectBtn}
                </button>
              </div>
            </form>
          </section>
        )}

        {activeTab === "logs" && (
          <section className="card" aria-labelledby="logs-heading">
            <h2 id="logs-heading">{t.logsHeading}</h2>
            <ul className="log-list" aria-label={t.activityLogAria}>
              {snapshot.activity_log.map((entry, idx) => (
                <li key={`${idx}-${entry}`}>{entry}</li>
              ))}
            </ul>
          </section>
        )}
      </main>

      <IncomingCallModal
        open={isIncoming}
        locale={locale}
        sessionId={isIncoming ? session.session_id : ""}
        callerId={isIncoming ? session.peer_id : ""}
        requestedScope={isIncoming ? session.requested_scope : "view_only"}
        onAccept={(sid, scope) => void runAction(() => bridge.acceptCall(sid, scope))}
        onReject={(sid) => void runAction(() => bridge.rejectCall(sid))}
      />
    </div>
  );
}

export default App;
