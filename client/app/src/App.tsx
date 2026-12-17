import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { flushSync } from "react-dom";
import appIcon from "./assets/novadesk-icon.png";
import { createClientBridge, type ClientBridge } from "./api/clientBridge";
import { IncomingCallModal } from "./components/IncomingCallModal";
import { RemoteCanvas } from "./components/RemoteCanvas";
import {
  detectInitialLocale,
  formatLogEntry,
  MESSAGES,
  persistLocale,
  type Locale,
} from "./i18n";
import type { ClientSnapshot, SessionScope } from "./types/session";
import { VK_CODES } from "./utils/keyMap";

type WorkspaceTab = "devices" | "session" | "settings" | "logs";
type LogLevel = "error" | "warn" | "success" | "info";

const TAB_ORDER: WorkspaceTab[] = ["devices", "session", "settings", "logs"];

function classifyLogEntry(entry: string): LogLevel {
  const lower = entry.toLowerCase();
  if (
    lower.includes("failed") ||
    lower.includes("rejected") ||
    lower.includes("error")
  ) {
    return "error";
  }
  if (
    lower.includes("disconnected") ||
    lower.includes("ended") ||
    lower.includes("revoked") ||
    lower.includes("fallback") ||
    lower.includes("timed out")
  ) {
    return "warn";
  }
  if (
    lower.includes("connected") ||
    lower.includes("accepted") ||
    lower.includes("auto-accepted") ||
    lower.includes("ready") ||
    lower.includes("saved") ||
    lower.includes("updated")
  ) {
    return "success";
  }
  return "info";
}

interface AppProps {
  bridge?: ClientBridge;
  initialLocale?: Locale;
}

function formatGroupedDeviceId(id: string): string {
  if (/^\d{9}$/.test(id)) {
    return `${id.slice(0, 3)} ${id.slice(3, 6)} ${id.slice(6, 9)}`;
  }
  return id;
}

function formatSignalHost(signalUrl: string): string {
  const withoutScheme = signalUrl.replace(/^wss?:\/\//, "");
  const slashIdx = withoutScheme.indexOf("/");
  return slashIdx >= 0 ? withoutScheme.slice(0, slashIdx) : withoutScheme;
}

export function App({ bridge: providedBridge, initialLocale }: AppProps) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  const [snapshot, setSnapshot] = useState<ClientSnapshot | null>(null);
  const [locale, setLocale] = useState<Locale>(() => detectInitialLocale(initialLocale));
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
  const [transitionDir, setTransitionDir] = useState<"forward" | "backward">("forward");
  const activeTabRef = useRef<WorkspaceTab>("devices");
  activeTabRef.current = activeTab;
  const [peerIdInput, setPeerIdInput] = useState("");
  const [peerPasswordInput, setPeerPasswordInput] = useState("");
  const [showPeerPassword, setShowPeerPassword] = useState(false);
  const [showHostOtp, setShowHostOtp] = useState(false);
  const [copiedOtp, setCopiedOtp] = useState(false);
  const [copiedBundle, setCopiedBundle] = useState(false);
  const [otpEnabledDraft, setOtpEnabledDraft] = useState(true);
  const [requirePwDraft, setRequirePwDraft] = useState(false);
  const [permanentPwInput, setPermanentPwInput] = useState("");
  const [showPermanentPwInput, setShowPermanentPwInput] = useState(false);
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
          setOtpEnabledDraft(snap.host_auth.one_time_password_enabled);
          setRequirePwDraft(snap.host_auth.require_password);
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

  const navigateTab = useCallback((nextTab: WorkspaceTab) => {
    const prevTab = activeTabRef.current;
    if (nextTab === prevTab) {
      return;
    }
    const dir =
      TAB_ORDER.indexOf(nextTab) >= TAB_ORDER.indexOf(prevTab)
        ? "forward"
        : "backward";
    const reducedMotion =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches;
    const apply = () => {
      setTransitionDir(dir);
      setActiveTab(nextTab);
    };
    if (
      typeof document !== "undefined" &&
      typeof document.startViewTransition === "function" &&
      !reducedMotion
    ) {
      document.startViewTransition(() => {
        flushSync(apply);
      });
    } else {
      apply();
    }
  }, []);

  useEffect(() => {
    if (!snapshot) {
      return;
    }
    if (snapshot.session.kind === "active") {
      setError(null);
      navigateTab("session");
    } else if (snapshot.session.kind === "calling") {
      navigateTab("session");
    }
  }, [snapshot?.session.kind, navigateTab]);

  const runAction = async (fn: () => Promise<ClientSnapshot>) => {
    setError(null);
    try {
      const next = await fn();
      setSnapshot(next);
      setServerUrlInput(next.signal_url);
      setLocalIdInput(next.local_device_id);
      setOtpEnabledDraft(next.host_auth.one_time_password_enabled);
      setRequirePwDraft(next.host_auth.require_password);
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

  const handleCopyOtp = async (otp: string) => {
    if (!otp) {
      return;
    }
    try {
      await navigator.clipboard?.writeText(otp);
      setCopiedOtp(true);
      setTimeout(() => setCopiedOtp(false), 1800);
    } catch {
      // Clipboard unavailable in restricted contexts
    }
  };

  const handleCopyCredentials = async (id: string, otp: string) => {
    try {
      const text = otp ? `${formatGroupedDeviceId(id)} (${otp})` : id;
      await navigator.clipboard?.writeText(text);
      setCopiedBundle(true);
      setTimeout(() => setCopiedBundle(false), 1800);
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

  const startOutboundCall = (targetId: string, scope: SessionScope) => {
    const pw = peerPasswordInput;
    void runAction(async () => {
      const next = await bridge.startCall(targetId, scope, pw);
      setPeerPasswordInput("");
      return next;
    });
  };

  const handleCallSubmit = (e: FormEvent, scope: SessionScope) => {
    e.preventDefault();
    startOutboundCall(peerIdInput, scope);
  };

  const handleHostAuthSaveSubmit = (e: FormEvent) => {
    e.preventDefault();
    void runAction(async () => {
      const next = await bridge.updateHostAuthConfig({
        oneTimePasswordEnabled: otpEnabledDraft,
        requirePassword: requirePwDraft,
        permanentPassword: permanentPwInput,
        clearPermanentPassword: false,
      });
      setPermanentPwInput("");
      return next;
    });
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

  const pathPillClass =
    snapshot.connection.path === "direct"
      ? "uu-pill is-direct"
      : snapshot.connection.path === "relay"
        ? "uu-pill is-relay"
        : "uu-pill";

  const signalHostLabel = formatSignalHost(snapshot.signal_url);
  const hasLiveSession =
    session.kind === "active" || session.kind === "calling" || session.kind === "incoming";

  return (
    <div className="uu-shell">
      <header className="uu-mobile-topbar">
        <div className="uu-mobile-brand">
          <div className="uu-brand-mark uu-mobile-mark" aria-hidden="true">
            <img
              src={appIcon}
              alt=""
              width={28}
              height={28}
              className="uu-brand-logo"
            />
          </div>
          <div>
            <div className="uu-mobile-title">NovaDesk</div>
            <div className="uu-mobile-sub">
              <span className={dotClass} aria-hidden="true" />
              <span>{t.signalStatusBadge(snapshot.signal_state)}</span>
            </div>
          </div>
        </div>
        <div className="uu-lang-switch uu-mobile-lang" role="group" aria-label={t.langGroupAria}>
          <button
            type="button"
            className={locale === "zh-CN" ? "primary" : undefined}
            aria-pressed={locale === "zh-CN"}
            onClick={() => handleLocaleChange("zh-CN")}
          >
            中
          </button>
          <button
            type="button"
            className={locale === "en-US" ? "primary" : undefined}
            aria-pressed={locale === "en-US"}
            onClick={() => handleLocaleChange("en-US")}
          >
            EN
          </button>
        </div>
      </header>

      <aside className="uu-sidebar" aria-label={t.sidebarAria}>
        <div className="uu-brand">
          <div className="uu-brand-mark" aria-hidden="true">
            <img
              src={appIcon}
              alt=""
              width={36}
              height={36}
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
            onClick={() => navigateTab("devices")}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <rect x="2" y="4" width="20" height="13" rx="2" stroke="currentColor" strokeWidth="2" />
              <path d="M8 21h8" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
            <span>{t.navDevices}</span>
          </button>
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "session" ? "page" : undefined}
            onClick={() => navigateTab("session")}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path d="M5 12h14M13 6l6 6-6 6" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
            <span>{t.navSession}</span>
          </button>
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "settings" ? "page" : undefined}
            onClick={() => navigateTab("settings")}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <circle cx="12" cy="12" r="3" stroke="currentColor" strokeWidth="2" />
              <path d="M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1l2.1-2.1M17 7l2.1-2.1" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
            <span>{t.navSettings}</span>
          </button>
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "logs" ? "page" : undefined}
            onClick={() => navigateTab("logs")}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
            <span>{t.navLogs}</span>
          </button>
        </nav>

        <div className="uu-sidebar-footer">
          {isDesktop && (
            <section className="uu-tray-card" aria-label={t.trayTitle}>
              <label className="uu-tray-toggle">
                <input
                  type="checkbox"
                  className="uu-switch"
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
        <div className="uu-main-inner">
        <header className="uu-header">
          <div className="uu-header-title">
            <h1>{viewTitle}</h1>
          </div>
          <div className="uu-status-strip" aria-label={t.statusStripAria}>
            <span className="uu-pill uu-pill-desktop-only">
              <span className={dotClass} aria-hidden="true" />
              <span>{t.signalStatusBadge(snapshot.signal_state)}</span>
            </span>
            <span className="uu-pill uu-pill-desktop-only tabular" title={snapshot.signal_url}>
              {signalHostLabel}
            </span>
            <span className="uu-pill uu-pill-desktop-only">{t.platformBadge(capabilities.platform)}</span>
            <span className={pathPillClass}>
              {t.pathBadge(snapshot.connection.path, snapshot.connection.endpoint)}
            </span>
          </div>
        </header>

        {error && (
          <div className="error-banner" role="alert">
            <span className="uu-banner-text">{error}</span>
            <button
              type="button"
              className="uu-banner-dismiss"
              aria-label={t.dismissErrorAria}
              onClick={() => setError(null)}
            >
              ×
            </button>
          </div>
        )}

        {!snapshot.online && (
          <div className="warn-banner" role="status">
            <span>{t.offlineHintBanner}</span>
            {activeTab !== "settings" && (
              <button
                type="button"
                onClick={() => navigateTab("settings")}
              >
                {t.navSettings}
              </button>
            )}
          </div>
        )}

        <div
          key={activeTab}
          className="uu-tab-panel"
          data-tab={activeTab}
          data-dir={transitionDir}
        >
        {activeTab === "devices" && (
          <>
            <section className="uu-hero-grid" aria-label={t.navDevices}>
              <article className="card uu-identity-hero" aria-labelledby="this-device-heading">
                <div className="uu-card-header-row">
                  <h2 id="this-device-heading">{t.thisDeviceHeading}</h2>
                  <span className="uu-pill">
                    <span className={dotClass} aria-hidden="true" />
                    <span>{t.signalStatusBadge(snapshot.signal_state)}</span>
                  </span>
                </div>

                <div className="uu-device-code-row">
                  <div className="uu-device-code tabular" aria-hidden="true">
                    {formatGroupedDeviceId(snapshot.local_device_id)}
                  </div>
                  <button
                    type="button"
                    onClick={() => void handleCopyLocalId(snapshot.local_device_id)}
                  >
                    {copiedId ? t.copiedIdBtn : t.copyIdBtn}
                  </button>
                </div>

                {isDesktop && (
                  <div className="uu-otp-box">
                    <div className="uu-otp-head">
                      <span className="field-label">{t.otpLabel}</span>
                      <div className="uu-otp-actions">
                        {snapshot.host_auth.one_time_password_enabled && (
                          <>
                            <button
                              type="button"
                              aria-pressed={showHostOtp}
                              aria-label={`${showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn} ${t.otpLabel}`}
                              onClick={() => setShowHostOtp((v) => !v)}
                            >
                              {showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn}
                            </button>
                            <button
                              type="button"
                              onClick={() =>
                                void handleCopyOtp(snapshot.host_auth.one_time_password)
                              }
                            >
                              {copiedOtp ? t.copiedPasswordBtn : t.copyPasswordBtn}
                            </button>
                            <button
                              type="button"
                              onClick={() =>
                                void runAction(() => bridge.refreshOneTimePassword())
                              }
                            >
                              {t.refreshOtpBtn}
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                    <div className="uu-otp-code-row">
                      <code className="uu-otp-code tabular">
                        {snapshot.host_auth.one_time_password_enabled
                          ? showHostOtp
                            ? snapshot.host_auth.one_time_password
                            : "••••••"
                          : t.otpDisabledLabel}
                      </code>
                      {snapshot.host_auth.one_time_password_enabled && (
                        <button
                          type="button"
                          onClick={() =>
                            void handleCopyCredentials(
                              snapshot.local_device_id,
                              snapshot.host_auth.one_time_password,
                            )
                          }
                        >
                          {copiedBundle ? t.copiedCredentialsBtn : t.copyCredentialsBtn}
                        </button>
                      )}
                    </div>
                    <div className="uu-chip-row">
                      <span className="uu-chip">
                        {snapshot.host_auth.has_permanent_password
                          ? t.permanentPwSetChip
                          : t.permanentPwUnsetChip}
                      </span>
                      <span className="uu-chip">
                        {snapshot.host_auth.require_password
                          ? t.requirePwChip
                          : t.allowPromptChip}
                      </span>
                      <button
                        type="button"
                        className="uu-link-btn"
                        onClick={() => navigateTab("settings")}
                      >
                        {t.configureAuthBtn}
                      </button>
                    </div>
                  </div>
                )}

                <div className="uu-chip-row tabular">
                  <span className="uu-chip">
                    {t.keyFingerprint} <code>{snapshot.device_fingerprint}</code>
                  </span>
                  <span className="uu-chip" title={snapshot.signal_url}>
                    {signalHostLabel}
                  </span>
                </div>
              </article>

              <article className="card uu-connect-card" aria-labelledby="connect-heading">
                <h2 id="connect-heading">{t.connectHeading}</h2>
                <form
                  className="uu-connect-form"
                  aria-labelledby="connect-heading"
                  onSubmit={(e) => handleCallSubmit(e, "view_only")}
                >
                  <div className="uu-connect-field">
                    <label htmlFor="peer-id-input">{t.remoteIdLabel}</label>
                    <input
                      id="peer-id-input"
                      name="peer_id"
                      type="text"
                      inputMode="text"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      enterKeyHint="next"
                      value={peerIdInput}
                      onChange={(e) => setPeerIdInput(e.target.value)}
                      placeholder={t.remoteIdPlaceholder}
                      disabled={!isIdle}
                    />
                  </div>
                  <div className="uu-connect-field">
                    <label htmlFor="peer-password-input">{t.peerPasswordLabel}</label>
                    <div className="uu-password-row">
                      <input
                        id="peer-password-input"
                        name="access_password"
                        type={showPeerPassword ? "text" : "password"}
                        autoComplete="current-password"
                        autoCorrect="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        enterKeyHint="go"
                        value={peerPasswordInput}
                        onChange={(e) => setPeerPasswordInput(e.target.value)}
                        placeholder={t.peerPasswordPlaceholder}
                        disabled={!isIdle}
                      />
                      <button
                        type="button"
                        aria-pressed={showPeerPassword}
                        aria-label={`${showPeerPassword ? t.hidePasswordBtn : t.showPasswordBtn} ${t.peerPasswordLabel}`}
                        onClick={() => setShowPeerPassword((v) => !v)}
                        disabled={!isIdle}
                      >
                        {showPeerPassword ? t.hidePasswordBtn : t.showPasswordBtn}
                      </button>
                    </div>
                  </div>
                  <div className="actions uu-connect-actions">
                    <button
                      type="button"
                      className="primary"
                      disabled={!isIdle || !snapshot.online}
                      onClick={() => startOutboundCall(peerIdInput, "control")}
                    >
                      {t.requestControlBtn}
                    </button>
                    <button type="submit" disabled={!isIdle || !snapshot.online}>
                      {t.requestViewOnlyBtn}
                    </button>
                  </div>
                </form>
              </article>
            </section>

            <section className="uu-device-container" aria-labelledby="device-cards-heading">
              <div className="card">
                <div className="uu-card-header-row">
                  <h2 id="device-cards-heading">{t.savedDevicesHeading}</h2>
                  <span className="uu-pill tabular">{snapshot.saved_devices.length}</span>
                </div>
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
                            <div className="uu-device-meta">
                              <div className="uu-device-name">{dev.alias}</div>
                              <div className="uu-device-sub tabular">{dev.id}</div>
                            </div>
                          </div>
                          <div className="actions uu-device-actions">
                            <button
                              type="button"
                              className="primary"
                              disabled={!isIdle || !snapshot.online}
                              onClick={() => {
                                setPeerIdInput(dev.id);
                                startOutboundCall(dev.id, "control");
                              }}
                            >
                              {t.quickConnectBtn}
                            </button>
                            <button
                              type="button"
                              disabled={!isIdle}
                              onClick={() => setPeerIdInput(dev.id)}
                            >
                              {t.selectDeviceBtn(dev.id)}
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
              </div>
            </section>

            <section className="card" aria-labelledby="add-device-heading">
              <h2 id="add-device-heading">{t.addDeviceHeading}</h2>
              <form
                className="uu-connect-bar"
                aria-labelledby="add-device-heading"
                onSubmit={handleSaveDeviceSubmit}
              >
                <div className="uu-connect-field">
                  <label htmlFor="add-device-id">{t.addDeviceIdLabel}</label>
                  <input
                    id="add-device-id"
                    name="new_device_id"
                    type="text"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    value={newDeviceId}
                    onChange={(e) => setNewDeviceId(e.target.value)}
                    placeholder={t.addDeviceIdPlaceholder}
                  />
                </div>
                <div className="uu-connect-field">
                  <label htmlFor="add-device-alias">{t.addDeviceAliasLabel}</label>
                  <input
                    id="add-device-alias"
                    name="new_device_alias"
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
                  <div className="uu-host-sharing-box">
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
                      <span className="uu-stage-chip">{t.metricSas(snapshot.connection.short_auth_code)}</span>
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
                  <div className="uu-stage-notice" role="status">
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
                        void runAction(() => bridge.sendSoftKeyboardText(textToSend));
                      }}
                    >
                      {t.sendSoftKeyboardBtn}
                    </button>
                  </div>

                  <div className="actions uu-quick-keys-row" aria-label={t.quickKeysAria}>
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
                  </div>

                  <div className="actions uu-session-tools-row">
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
                {snapshot.last_reject_reason && (
                  <div className="error-banner" role="alert">
                    {t.rejectReasonText(snapshot.last_reject_reason)}
                  </div>
                )}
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
          <div className="uu-settings-grid">
            <section className="card" aria-labelledby="server-settings-heading">
              <h2 id="server-settings-heading">{t.serverHeading}</h2>
              <p className="uu-device-sub">{t.serverGuideText}</p>
              <form
                className="uu-settings-form"
                aria-labelledby="server-settings-heading"
                onSubmit={handleServerSaveSubmit}
              >
                <div className="uu-connect-field">
                  <label htmlFor="signal-url-input">{t.serverUrlLabel}</label>
                  <input
                    id="signal-url-input"
                    name="signal_url"
                    type="text"
                    inputMode="url"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    aria-describedby="signal-url-hint"
                    value={serverUrlInput}
                    onChange={(e) => setServerUrlInput(e.target.value)}
                    placeholder={t.serverUrlPlaceholder}
                  />
                  <span id="signal-url-hint" className="uu-field-hint">
                    {t.serverUrlHint}
                  </span>
                </div>
                <div className="uu-connect-field">
                  <label htmlFor="local-id-input">{t.localIdEditLabel}</label>
                  <input
                    id="local-id-input"
                    name="local_device_id"
                    type="text"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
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

            {isDesktop && (
              <section className="card" aria-labelledby="host-auth-heading">
                <div className="uu-card-header-row">
                  <h2 id="host-auth-heading">{t.hostAuthHeading}</h2>
                  <span className="uu-pill">
                    {snapshot.host_auth.has_permanent_password
                      ? t.permanentPwSetChip
                      : t.permanentPwUnsetChip}
                  </span>
                </div>
                <p className="uu-device-sub">{t.hostAuthDesc}</p>
                <form
                  className="uu-settings-form"
                  aria-labelledby="host-auth-heading"
                  onSubmit={handleHostAuthSaveSubmit}
                >
                  <label className="uu-tray-toggle">
                    <input
                      type="checkbox"
                      className="uu-switch"
                      checked={otpEnabledDraft}
                      onChange={(e) => setOtpEnabledDraft(e.target.checked)}
                    />
                    <span>{t.enableOtpLabel}</span>
                  </label>
                  <label className="uu-tray-toggle">
                    <input
                      type="checkbox"
                      className="uu-switch"
                      checked={requirePwDraft}
                      onChange={(e) => setRequirePwDraft(e.target.checked)}
                    />
                    <span>{t.requirePwLabel}</span>
                  </label>
                  <div className="uu-connect-field">
                    <label htmlFor="permanent-pw-input">{t.permanentPwInputLabel}</label>
                    <div className="uu-password-row">
                      <input
                        id="permanent-pw-input"
                        name="permanent_password"
                        type={showPermanentPwInput ? "text" : "password"}
                        autoComplete="new-password"
                        autoCorrect="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        value={permanentPwInput}
                        onChange={(e) => setPermanentPwInput(e.target.value)}
                        placeholder={t.permanentPwPlaceholder}
                      />
                      <button
                        type="button"
                        aria-pressed={showPermanentPwInput}
                        aria-label={`${showPermanentPwInput ? t.hidePasswordBtn : t.showPasswordBtn} ${t.permanentPwInputLabel}`}
                        onClick={() => setShowPermanentPwInput((v) => !v)}
                      >
                        {showPermanentPwInput ? t.hidePasswordBtn : t.showPasswordBtn}
                      </button>
                    </div>
                  </div>
                  <div className="actions">
                    <button type="submit" className="primary">
                      {t.saveAuthConfigBtn}
                    </button>
                    {snapshot.host_auth.has_permanent_password && (
                      <button
                        type="button"
                        className="danger"
                        onClick={() =>
                          void runAction(() =>
                            bridge.updateHostAuthConfig({
                              oneTimePasswordEnabled: otpEnabledDraft,
                              requirePassword: requirePwDraft,
                              clearPermanentPassword: true,
                            }),
                          )
                        }
                      >
                        {t.clearPermanentPwBtn}
                      </button>
                    )}
                  </div>
                </form>
              </section>
            )}

            <section className="card" aria-labelledby="network-overview-heading">
              <h2 id="network-overview-heading">{t.networkOverviewHeading}</h2>
              <div className="uu-meta-list tabular">
                <div className="uu-meta-row">
                  <span className="uu-device-sub">{t.currentEndpointLabel}</span>
                  <code>{snapshot.signal_url}</code>
                </div>
                <div className="uu-meta-row">
                  <span className="uu-device-sub">{t.keyFingerprint}</span>
                  <code>{snapshot.device_fingerprint}</code>
                </div>
              </div>
              <p className="uu-device-sub">{t.p2pCapabilitiesText}</p>
            </section>
          </div>
        )}

        {activeTab === "logs" && (
          <section className="card" aria-labelledby="logs-heading">
            <h2 id="logs-heading">{t.logsHeading}</h2>
            {snapshot.activity_log.length === 0 ? (
              <p className="uu-device-sub">{t.emptyLogsText}</p>
            ) : (
              <ul className="log-list tabular" aria-label={t.activityLogAria}>
                {snapshot.activity_log.map((entry, idx) => (
                  <li key={`${idx}-${entry}`} data-level={classifyLogEntry(entry)}>
                    {formatLogEntry(entry, locale)}
                  </li>
                ))}
              </ul>
            )}
          </section>
        )}
        </div>
        </div>
      </main>

      <nav className="uu-bottom-nav" aria-label={t.mobileNavAria}>
        <button
          type="button"
          className="uu-bottom-tab"
          aria-current={activeTab === "devices" ? "page" : undefined}
          onClick={() => navigateTab("devices")}
        >
          <span className="uu-bottom-icon-pill">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <rect x="2" y="4" width="20" height="13" rx="2" stroke="currentColor" strokeWidth="2" />
              <path d="M8 21h8" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
          </span>
          <span>{t.tabDevices}</span>
        </button>
        <button
          type="button"
          className="uu-bottom-tab"
          aria-current={activeTab === "session" ? "page" : undefined}
          onClick={() => navigateTab("session")}
        >
          <span className="uu-bottom-icon-pill">
            <span className="uu-bottom-icon-wrap" aria-hidden="true">
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none">
                <path d="M5 12h14M13 6l6 6-6 6" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
              {hasLiveSession && <span className="uu-tab-badge" />}
            </span>
          </span>
          <span>{t.tabSession}</span>
        </button>
        <button
          type="button"
          className="uu-bottom-tab"
          aria-current={activeTab === "settings" ? "page" : undefined}
          onClick={() => navigateTab("settings")}
        >
          <span className="uu-bottom-icon-pill">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <circle cx="12" cy="12" r="3" stroke="currentColor" strokeWidth="2" />
              <path d="M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1l2.1-2.1M17 7l2.1-2.1" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
          </span>
          <span>{t.tabSettings}</span>
        </button>
        <button
          type="button"
          className="uu-bottom-tab"
          aria-current={activeTab === "logs" ? "page" : undefined}
          onClick={() => navigateTab("logs")}
        >
          <span className="uu-bottom-icon-pill">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
          </span>
          <span>{t.tabLogs}</span>
        </button>
      </nav>

      <IncomingCallModal
        open={isIncoming}
        locale={locale}
        sessionId={isIncoming ? session.session_id : ""}
        callerId={isIncoming ? session.peer_id : ""}
        requestedScope={isIncoming ? session.requested_scope : "view_only"}
        onAccept={(sid, scope) => runAction(() => bridge.acceptCall(sid, scope))}
        onReject={(sid) => runAction(() => bridge.rejectCall(sid))}
      />
    </div>
  );
}

export default App;
