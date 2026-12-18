import {
  ArrowRight, Check, Copy, Eye, EyeOff, History, Laptop, Monitor,
  MonitorSmartphone, MousePointer2, PanelLeftClose, PanelLeftOpen, RefreshCw, Settings, ShieldCheck,
  LoaderCircle, Sun,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { flushSync } from "react-dom";
import appIcon from "./assets/novadesk-icon.png";
import { createClientBridge, isValidDeviceId, type ClientBridge } from "./api/clientBridge";
import { DeviceLibrary, formatGroupedDeviceId } from "./components/DeviceLibrary";
import { useAppearance } from "./components/useAppearance";
import { IncomingCallModal } from "./components/IncomingCallModal";
import { RemoteCanvas } from "./components/RemoteCanvas";
import { RemoteViewerWindow } from "./components/RemoteViewerWindow";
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

function formatSignalHost(signalUrl: string): string {
  const withoutScheme = signalUrl.replace(/^wss?:\/\//, "");
  const slashIdx = withoutScheme.indexOf("/");
  return slashIdx >= 0 ? withoutScheme.slice(0, slashIdx) : withoutScheme;
}

function detectRemoteViewerMode(): boolean {
  if (typeof window === "undefined") {
    return false;
  }
  try {
    return new URLSearchParams(window.location.search).get("view") === "remote";
  } catch {
    return false;
  }
}

export function App({
  bridge: providedBridge,
  initialLocale,
}: {
  bridge?: ClientBridge;
  initialLocale?: Locale;
}) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  const [snapshot, setSnapshot] = useState<ClientSnapshot | null>(null);
  const [locale, setLocale] = useState<Locale>(() => detectInitialLocale(initialLocale));
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
  const [transitionDir, setTransitionDir] = useState<"forward" | "backward">("forward");
  const [showPopupOverlay, setShowPopupOverlay] = useState(false);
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
  const [scope, setScope] = useState<SessionScope>("control");
  const [confirmClear, setConfirmClear] = useState(false);
  const [logQuery, setLogQuery] = useState("");
  const [issuesOnly, setIssuesOnly] = useState(false);
  const [notice, setNotice] = useState("");
  const [saving, setSaving] = useState(false);
  const { theme, compact, changeTheme, toggleCompact } = useAppearance();
  const [lastOutbound, setLastOutbound] = useState<{ sessionId: string; id: string; scope: SessionScope } | null>(null);
  const focusOnReturn = useRef("");
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const notify = (message: string) => {
    if (timer.current) clearTimeout(timer.current);
    setNotice(message);
    timer.current = setTimeout(() => setNotice(""), 2400);
  };
  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);
  const [serverUrlInput, setServerUrlInput] = useState("");
  const [localIdInput, setLocalIdInput] = useState("");
  const [softKeyText, setSoftKeyText] = useState("");
  const [copiedId, setCopiedId] = useState(false);
  const [refreshed, setRefreshed] = useState(false);
  const [calling, setCalling] = useState(false);
  const [settingsSubTab, setSettingsTab] = useState<
    "all" | "general" | "security" | "network"
  >("all");
  const setSettingsSubTab = (tab: typeof settingsSubTab) => {
    setShowPermanentPwInput(false);
    setConfirmClear(false);
    setSettingsTab(tab);
  };
  const [error, setError] = useState<string | null>(null);

  const isRemoteWindow = detectRemoteViewerMode();
  const activeTabRef = useRef<WorkspaceTab>("devices");
  activeTabRef.current = activeTab;
  const t = MESSAGES[locale];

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
      setShowHostOtp(false);
      setShowPeerPassword(false);
      setShowPermanentPwInput(false);
      setConfirmClear(false);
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
    if (activeTab === "devices" && focusOnReturn.current) {
      document.getElementById(focusOnReturn.current)?.focus();
      focusOnReturn.current = "";
    }
  }, [activeTab]);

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

  const sessionKind = snapshot?.session.kind ?? null;
  const sessionRole =
    snapshot?.session.kind === "active" ? snapshot.session.role : null;
  const platformKind = snapshot?.capabilities.platform ?? null;

  useEffect(() => {
    if (!sessionKind || !platformKind) {
      return;
    }
    const isDesktopClient = platformKind !== "android";
    if (sessionKind === "active") {
      setError(null);
      navigateTab("session");
      if (isDesktopClient && sessionRole === "controller") {
        if (!bridge.isNativeDesktopWindow && !isRemoteWindow) {
          setShowPopupOverlay(true);
        }
      } else {
        setShowPopupOverlay(false);
      }
    } else if (sessionKind === "calling") {
      setShowPopupOverlay(false);
      navigateTab("session");
    } else {
      setShowPopupOverlay(false);
    }
  }, [
    sessionKind,
    sessionRole,
    platformKind,
    bridge.isNativeDesktopWindow,
    isRemoteWindow,
    navigateTab,
  ]);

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

  const copyText = async (text: string, setCopied: (value: boolean) => void) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      notify(t.copiedIdBtn);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      setError(t.copyError);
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
  const isIdle = !calling && (session.kind === "idle" || session.kind === "ended");
  const isIncoming = session.kind === "incoming";
  const isDesktop = capabilities.platform !== "android";

  const handleShowRemoteWindow = () => {
    if (bridge.isNativeDesktopWindow) {
      void bridge.openRemoteWindow().catch(() => {});
    } else {
      setShowPopupOverlay(true);
    }
  };

  const handleMinimizePopup = () => {
    setShowPopupOverlay(false);
    void bridge.releaseAllInputs().catch(() => {});
    if (bridge.isNativeDesktopWindow) {
      void bridge.closeRemoteWindow().catch(() => {});
    }
  };

  const handleEndSession = () => {
    setShowPopupOverlay(false);
    void runAction(() => bridge.endSession("user_ended"));
  };

  if (isRemoteWindow) {
    return (
      <RemoteViewerWindow
        bridge={bridge}
        snapshot={snapshot}
        locale={locale}
        isPopupOverlay={false}
        onRunAction={runAction}
        onSendComboKey={sendComboKey}
        onEndSession={handleEndSession}
      />
    );
  }

  const passwordRejected = snapshot.last_reject_reason === "invalid_password" ||
    snapshot.last_reject_reason === "password_required";
  const networkDirty = serverUrlInput !== snapshot.signal_url || localIdInput !== snapshot.local_device_id;
  const securityDirty = otpEnabledDraft !== snapshot.host_auth.one_time_password_enabled ||
    requirePwDraft !== snapshot.host_auth.require_password || !!permanentPwInput;
  const logs = activeTab === "logs" ? snapshot.activity_log.map(entry => ({
    level: classifyLogEntry(entry), text: formatLogEntry(entry, locale),
  })).filter(item => (!issuesOnly || item.level === "warn" || item.level === "error") &&
    item.text.toLowerCase().includes(logQuery.trim().toLowerCase())) : [];
  const currentId = peerIdInput.replace(/\s/g, "");
  const changePeer = (id: string) => {
    if (id.replace(/\s/g, "") !== currentId) {
      setPeerPasswordInput("");
      setShowPeerPassword(false);
    }
    if (error === t.invalidId || error === t.selfCall) setError(null);
    setPeerIdInput(id);
  };

  const startOutboundCall = (id: string, scope: SessionScope) => {
    const target = id.replace(/\s/g, "");
    if (!isIdle || !snapshot.online) return;
    if (!isValidDeviceId(target) || target === snapshot.local_device_id) {
      setError(target === snapshot.local_device_id ? t.selfCall : t.invalidId);
      document.getElementById("peer-id-input")?.focus();
      return;
    }
    setCalling(true);
    changePeer(target);
    void runAction(async () => {
      const next = await bridge.startCall(target, scope, target === currentId ? peerPasswordInput : "");
      if (next.session.kind === "calling") {
        setLastOutbound({ sessionId: next.session.session_id, id: target, scope });
      }
      setPeerPasswordInput("");
      setShowPeerPassword(false);
      return next;
    }).finally(() => setCalling(false));
  };

  const handleCallSubmit = (e: FormEvent) => {
    e.preventDefault();
    startOutboundCall(peerIdInput, scope);
  };

  const saveSettings = (fn: () => Promise<ClientSnapshot>) => {
    if (saving) return;
    setSaving(true);
    void runAction(async () => {
      const next = await fn();
      notify(t.savedNotice);
      return next;
    }).finally(() => setSaving(false));
  };

  const handleHostAuthSaveSubmit = (e: FormEvent) => {
    e.preventDefault();
    saveSettings(async () => {
      const next = await bridge.updateHostAuthConfig({
        oneTimePasswordEnabled: otpEnabledDraft,
        requirePassword: requirePwDraft,
        permanentPassword: permanentPwInput,
        clearPermanentPassword: false,
      });
      setOtpEnabledDraft(next.host_auth.one_time_password_enabled);
      setRequirePwDraft(next.host_auth.require_password);
      setPermanentPwInput("");
      setShowPermanentPwInput(false);
      setConfirmClear(false);
      return next;
    });
  };

  const handleServerSaveSubmit = (e: FormEvent) => {
    e.preventDefault();
    saveSettings(async () => {
      const next = await bridge.updateServerConfig(serverUrlInput, localIdInput);
      setServerUrlInput(next.signal_url);
      setLocalIdInput(next.local_device_id);
      return next;
    });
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

  const activePeerDisplay =
    session.kind === "active"
      ? snapshot.saved_devices.find((d) => d.id === session.peer_id)?.alias || session.peer_id
      : "";

  const renderDesktopActiveControllerCard = () => {
    if (session.kind !== "active" || session.role !== "controller") {
      return null;
    }
    const qualityLabel =
      snapshot.video_quality === "smooth"
        ? t.qualitySmoothBtn
        : snapshot.video_quality === "balanced"
          ? t.qualityBalancedBtn
          : t.qualitySharpBtn;
    const scaleLabel =
      snapshot.scale_mode === "fit"
        ? t.scaleFitBtn
        : snapshot.scale_mode === "actual"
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
              {!showPopupOverlay && (
                <span className={pathPillClass}>
                  {t.pathBadge(snapshot.connection.path, snapshot.connection.endpoint)}
                </span>
              )}
              {snapshot.connection.rtt_ms !== null && (
                <span className="uu-pill">{t.metricRtt(snapshot.connection.rtt_ms)}</span>
              )}
              {snapshot.connection.short_auth_code && (
                <span className="uu-pill">{t.metricSas(snapshot.connection.short_auth_code)}</span>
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
          <button type="button" onClick={handleEndSession}>
            {t.disconnectAllBtn}
          </button>
        </div>

        <div className="uu-preview-card">
          <div className="uu-preview-backdrop" aria-hidden="true" />
          <div className="uu-preview-center">
            <div className="uu-preview-icon" aria-hidden="true">
              <svg width="42" height="42" viewBox="0 0 24 24" fill="none">
                <path d="M8.5 7.5a5 5 0 0 1 7 0M6 5a8.5 8.5 0 0 1 12 0" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
                <rect x="3" y="9" width="18" height="11" rx="2" stroke="currentColor" strokeWidth="1.8" />
                <path d="M9 22h6" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
              </svg>
            </div>
            <p className="uu-preview-status-text">{t.connectionEstablishedText}</p>
            <button
              type="button"
              className="primary uu-show-window-btn"
              onClick={handleShowRemoteWindow}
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
            onClick={() => void runAction(() => bridge.revokeControl())}
          >
            {t.viewOnlyThisDeviceBtn}
          </button>
          <button
            type="button"
            className="uu-toolbar-cell"
            onClick={() =>
              void runAction(() =>
                bridge.setVideoQuality(
                  snapshot.video_quality === "smooth"
                    ? "balanced"
                    : snapshot.video_quality === "balanced"
                      ? "sharp"
                      : "smooth",
                ),
              )
            }
          >
            {`${locale === "zh-CN" ? "画质" : "Quality"} · ${qualityLabel}`}
          </button>
          <button
            type="button"
            className="uu-toolbar-cell"
            onClick={() =>
              void runAction(() =>
                bridge.setScaleMode(
                  snapshot.scale_mode === "fit"
                    ? "actual"
                    : snapshot.scale_mode === "actual"
                      ? "stretch"
                      : "fit",
                ),
              )
            }
          >
            {`${locale === "zh-CN" ? "缩放" : "Scale"} · ${scaleLabel}`}
          </button>
          <button
            type="button"
            className="uu-toolbar-cell is-danger"
            onClick={handleEndSession}
          >
            {t.disconnectAllBtn}
          </button>
        </div>
      </article>
    );
  };

  return (
    <div className={compact ? "uu-shell compact" : "uu-shell"}>
      {notice && <div className="toast" role="status"><Check size={17} />{notice}</div>}
      <header inert={showPopupOverlay} className="uu-mobile-topbar">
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

      <aside inert={showPopupOverlay} className="uu-sidebar" aria-label={t.sidebarAria}>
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
          <div className="uu-brand-title">NovaDesk</div>
        </div>

        <nav className="uu-nav">
          {([
            ["devices", MonitorSmartphone, t.navDevices],
            ["session", Monitor, t.navSession],
            ["logs", History, t.navLogs],
            ["settings", Settings, t.navSettings],
          ] as const).map(([tab, Icon, label]) => (
            <button key={tab} type="button" className="uu-nav-item" aria-label={label} title={label}
              aria-current={activeTab === tab ? "page" : undefined}
              onClick={() => navigateTab(tab)}>
              <Icon size={19} />
              <span>{label}</span>
              {tab === "session" && hasLiveSession && <span className="uu-nav-live-dot" />}
            </button>
          ))}
        </nav>
        <div className="uu-sidebar-footer">
          <button className="collapse-nav icon-action" title={compact ? t.wideNav : t.narrowNav}
            onClick={toggleCompact}>{compact ? <PanelLeftOpen size={17} /> : <PanelLeftClose size={17} />}</button>
          <details className="device-details">
            <summary><Laptop size={18} />{t.platformBadge(capabilities.platform)}</summary>
            <div>{t.localDevice(snapshot.local_device_id)}</div>
            <div>{t.keyFingerprint} <code>{snapshot.device_fingerprint}</code></div>
            <div>{t.controllerState(capabilities.can_control)}</div>
            <div>{t.hostState(capabilities.can_host)}</div>
            {isDesktop && <div>{snapshot.host_auth.require_password ? t.requirePwChip : t.allowPromptChip}</div>}
          </details>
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
        </div>
      </aside>

      <main inert={showPopupOverlay} className="uu-main">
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
              {!showPopupOverlay && snapshot.connection.path !== "disconnected" && (
                <span className={pathPillClass}>
                  {t.pathBadge(snapshot.connection.path, snapshot.connection.endpoint)}
                </span>
              )}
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
                {isDesktop && renderDesktopActiveControllerCard()}

                <section className="uu-assist-stack" aria-label={t.navDevices}>
                  <article className="access-card" aria-labelledby="this-device-heading">
                    <div className="access-heading">
                      <h2 id="this-device-heading"><Monitor />{t.thisDeviceHeading}</h2>
                      {isDesktop && (
                        <button type="button" className="icon-action" title={t.configureAuthBtn}
                          onClick={() => {
                            setSettingsSubTab("security");
                            navigateTab("settings");
                          }}>
                          <ShieldCheck />
                        </button>
                      )}
                    </div>
                    <div>
                      <span className="field-label">{t.localIdEditLabel}</span>
                      <div className="credential">
                        <strong className="tabular">{formatGroupedDeviceId(snapshot.local_device_id)}</strong>
                        <button className="icon-action" title={copiedId ? t.copiedIdBtn : t.copyIdBtn}
                          onClick={() => void copyText(snapshot.local_device_id, setCopiedId)}>
                          {copiedId ? <Check /> : <Copy />}
                        </button>
                      </div>
                    </div>
                    {isDesktop && (
                      <>
                        <div>
                          <span className="field-label">{t.otpLabel}</span>
                          <div className="credential">
                            {snapshot.host_auth.one_time_password_enabled ? (
                              <>
                                <code>{showHostOtp ? snapshot.host_auth.one_time_password : "••••••"}</code>
                                <button className="icon-action" aria-pressed={showHostOtp}
                                  title={`${showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn} ${t.otpLabel}`}
                                  onClick={() => setShowHostOtp(v => !v)}>
                                  {showHostOtp ? <EyeOff /> : <Eye />}
                                </button>
                                <button className="icon-action" title={copiedOtp ? t.copiedPasswordBtn : t.copyPasswordBtn}
                                  onClick={() => void copyText(snapshot.host_auth.one_time_password, setCopiedOtp)}>
                                  {copiedOtp ? <Check /> : <Copy />}
                                </button>
                                <button className="icon-action" title={t.refreshOtpBtn}
                                  onClick={() => void runAction(async () => {
                                    const next = await bridge.refreshOneTimePassword();
                                    setCopiedOtp(false);
                                    setCopiedBundle(false);
                                    setRefreshed(true);
                                    setTimeout(() => setRefreshed(false), 1500);
                                    return next;
                                  })}>
                                  {refreshed ? <Check /> : <RefreshCw />}
                                </button>
                              </>
                            ) : t.otpDisabledLabel}
                          </div>
                        </div>
                        {snapshot.host_auth.one_time_password_enabled && (
                          <button className="bundle" onClick={() => void copyText(
                            `${formatGroupedDeviceId(snapshot.local_device_id)} (${snapshot.host_auth.one_time_password})`, setCopiedBundle
                          )}>
                            {copiedBundle ? <Check /> : <Copy />}
                            {copiedBundle ? t.copiedCredentialsBtn : t.copyCredentialsBtn}
                          </button>
                        )}
                      </>
                    )}
                  </article>

                  <article className="uu-tiered-card uu-connect-card" aria-labelledby="connect-heading">
                    <div className="uu-tiered-head">
                      <h2 id="connect-heading"><MousePointer2 />{t.connectHeading}</h2>
                    </div>
                    <div className="uu-tiered-body">
                      <form
                        className="uu-connect-form"
                        aria-labelledby="connect-heading"
                        onSubmit={handleCallSubmit}
                      >
                        <div className="uu-connect-inline-grid">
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
                              enterKeyHint="go"
                              autoComplete="off"
                              value={peerIdInput}
                              onChange={(e) => changePeer(e.target.value)}
                              placeholder={t.pasteHint}
                              onPaste={e => {
                                const text = e.clipboardData.getData("text/plain").trim();
                                const match = /^([A-Za-z0-9_ -]+)\s+\(([A-Za-z0-9]{6})\)$/.exec(text);
                                if (!match) return;
                                const id = match[1].replace(/\s/g, "");
                                if (!isValidDeviceId(id)) return;
                                e.preventDefault();
                                changePeer(id);
                                setShowPeerPassword(false);
                                setPeerPasswordInput(match[2]);
                                notify(t.pasted);
                              }}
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
                                {showPeerPassword ? <EyeOff /> : <Eye />}
                              </button>
                            </div>
                          </div>
                        </div>
                        <div className="actions uu-connect-actions">
                          <select aria-label={t.mode} value={scope} disabled={!isIdle}
                            onChange={e => setScope(e.target.value as SessionScope)}>
                            <option value="control">{t.controlMode}</option>
                            <option value="view_only">{t.requestViewOnlyBtn}</option>
                          </select>
                          <button type="submit" className="primary" disabled={!isIdle || !snapshot.online}>
                            {calling ? t.waiting : scope === "control" ? t.requestControlBtn : t.requestViewOnlyBtn}
                            {calling ? <LoaderCircle className="spinner" /> : <ArrowRight />}
                          </button>
                        </div>
                      </form>
                    </div>
                  </article>
                </section>

                <DeviceLibrary snapshot={snapshot} locale={locale} bridge={bridge} idle={isIdle}
                  currentId={currentId} runAction={runAction} scope={scope}
                  select={id => {
                    changePeer(id);
                    document.getElementById("peer-password-input")?.focus();
                  }}
                  connect={id => startOutboundCall(id, scope)} />
              </>
            )}

            {activeTab === "session" && (
              <section className="card" aria-labelledby="session-heading">
                <h2 id="session-heading">{t.sessionHeading}</h2>
                {session.kind === "idle" && (
                  <div className="uu-stage">
                    <div className="uu-stage-canvas">
                      <div className="stage-message">
                        <MonitorSmartphone size={36} />
                        {t.idleStageText}
                        <button className="primary" onClick={() => {
                          focusOnReturn.current = "peer-id-input";
                          navigateTab("devices");
                        }}>{t.startSession}</button>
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
                          <button
                            type="button"
                            className="danger"
                            onClick={handleEndSession}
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
                    <div className="uu-controlling-strip is-host">
                      <div className="uu-controlling-info">
                        <span className="uu-controlling-badge">
                          <span>{t.beingControlledBannerBadge}</span>
                        </span>
                        <span className="uu-controlling-desc">{t.beingControlledBannerDesc}</span>
                      </div>
                      <button type="button" onClick={handleEndSession}>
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
                            onClick={handleEndSession}
                          >
                            {t.endSessionBtn}
                          </button>
                        </div>
                      </div>
                    </div>
                  </div>
                )}
                {session.kind === "active" && session.role === "controller" && (
                  isDesktop ? (
                    renderDesktopActiveControllerCard()
                  ) : (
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
                          <span className="uu-stage-chip">{t.metricOrientation(snapshot.mobile.orientation)}</span>
                          <span className="uu-stage-chip">{t.metricZoom(snapshot.mobile.zoom)}</span>
                          <span className="uu-stage-chip">{t.metricLifecycle(snapshot.mobile.lifecycle)}</span>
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
                            onClick={handleEndSession}
                          >
                            {t.endSessionBtn}
                          </button>
                        </div>
                      </div>
                    </div>
                  )
                )}
                {session.kind === "ended" && (
                  <>
                    {snapshot.last_reject_reason && (
                      <div className="error-banner" role="alert">
                        <span className="uu-banner-text">
                          {t.rejectReasonText(snapshot.last_reject_reason)}
                        </span>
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
                      {lastOutbound?.sessionId === session.session_id && (
                        <>
                          <button onClick={() => {
                            changePeer(lastOutbound.id);
                            setScope(lastOutbound.scope);
                            setPeerPasswordInput("");
                            focusOnReturn.current = passwordRejected ? "peer-password-input" : "peer-id-input";
                            navigateTab("devices");
                          }}>{passwordRejected ? t.editRetry : t.editConnection}</button>
                          {!snapshot.last_reject_reason && (
                            <button disabled={!snapshot.online || !isIdle}
                              onClick={() => startOutboundCall(lastOutbound.id, lastOutbound.scope)}>{t.retry}</button>
                          )}
                        </>
                      )}
                    </div>
                  </>
                )}
              </section>
            )}

            {activeTab === "settings" && (
              <div className="uu-settings-shell">
                <div className="uu-underline-tabs" role="tablist" aria-label={t.navSettings}>
                  <button
                    type="button"
                    role="tab"
                    className={`uu-underline-tab${settingsSubTab === "all" ? " is-active" : ""}`}
                    aria-selected={settingsSubTab === "all"}
                    onClick={() => setSettingsSubTab("all")}
                  >
                    {t.settingsTabAll}
                  </button>
                  <button
                    type="button"
                    role="tab"
                    className={`uu-underline-tab${settingsSubTab === "general" ? " is-active" : ""}`}
                    aria-selected={settingsSubTab === "general"}
                    onClick={() => setSettingsSubTab("general")}
                  >
                    {t.settingsTabGeneral}
                  </button>
                  {isDesktop && (
                    <button
                      type="button"
                      role="tab"
                      className={`uu-underline-tab${settingsSubTab === "security" ? " is-active" : ""}`}
                      aria-selected={settingsSubTab === "security"}
                      onClick={() => setSettingsSubTab("security")}
                    >
                      {t.settingsTabSecurity}{securityDirty && <span className="unsaved-dot" title={t.unsaved} />}
                    </button>
                  )}
                  <button
                    type="button"
                    role="tab"
                    className={`uu-underline-tab${settingsSubTab === "network" ? " is-active" : ""}`}
                    aria-selected={settingsSubTab === "network"}
                    onClick={() => setSettingsSubTab("network")}
                  >
                    {t.settingsTabNetwork}{networkDirty && <span className="unsaved-dot" title={t.unsaved} />}
                  </button>
                </div>

                <div className="uu-settings-stack">
                  {(settingsSubTab === "all" || settingsSubTab === "general") && (
                    <section className="uu-tiered-card" aria-labelledby="general-settings-heading">
                      <div className="uu-tiered-head">
                        <h2 id="general-settings-heading">{t.generalAppInfoTitle}</h2>
                        <span className="uu-pill tabular">{t.brandSubtitle}</span>
                      </div>
                      <div className="uu-setting-list">
                        <div className="uu-setting-row">
                          <div className="uu-setting-row-main">
                            <span className="uu-setting-row-icon"><Sun size={18} /></span>
                            <span className="uu-setting-title">{t.theme}</span>
                          </div>
                          <div className="uu-segmented" role="group" aria-label={t.theme}>
                            {(["system", "light", "dark"] as const).map(value => (
                              <button key={value} aria-pressed={theme === value}
                                className={theme === value ? "primary" : undefined}
                                onClick={() => changeTheme(value)}>{t[value]}</button>
                            ))}
                          </div>
                        </div>
                        {isDesktop && (
                          <>
                            <div className="uu-setting-row">
                              <div className="uu-setting-row-main">
                                <span className="uu-setting-row-icon" aria-hidden="true">
                                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                                    <rect x="3" y="5" width="18" height="14" rx="2" stroke="currentColor" strokeWidth="1.8" />
                                    <path d="M3 15h18" stroke="currentColor" strokeWidth="1.8" />
                                    <path d="M12 8v4m0 0-2-2m2 2 2-2" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                                  </svg>
                                </span>
                                <div className="uu-setting-row-label">
                                  <label htmlFor="close-to-tray-switch" className="uu-setting-title">
                                    {t.trayCloseToggle}
                                  </label>
                                </div>
                              </div>
                              <div className="uu-setting-control">
                                <span className="uu-switch-state" aria-hidden="true">
                                  {snapshot.close_to_tray ? t.switchOnText : t.switchOffText}
                                </span>
                                <input
                                  id="close-to-tray-switch"
                                  type="checkbox"
                                  className="uu-switch"
                                  checked={snapshot.close_to_tray}
                                  onChange={(e) =>
                                    void runAction(() => bridge.setCloseToTray(e.target.checked))
                                  }
                                />
                              </div>
                            </div>

                            <div className="uu-setting-row">
                              <div className="uu-setting-row-main">
                                <span className="uu-setting-row-icon" aria-hidden="true">
                                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                                    <rect x="4" y="6" width="16" height="12" rx="2" stroke="currentColor" strokeWidth="1.8" />
                                    <path d="M9 14h6" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
                                  </svg>
                                </span>
                                <div className="uu-setting-row-label">
                                  <div className="uu-setting-title">{t.trayTitle}</div>
                                </div>
                              </div>
                              <div className="uu-setting-control">
                                <button
                                  type="button"
                                  onClick={() => void bridge.hideToTray()}
                                >
                                  {t.trayHideBtn}
                                </button>
                              </div>
                            </div>
                          </>
                        )}

                        <div className="uu-setting-row">
                          <div className="uu-setting-row-main">
                            <span className="uu-setting-row-icon" aria-hidden="true">
                              <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                                <rect x="3" y="4" width="18" height="13" rx="2" stroke="currentColor" strokeWidth="1.8" />
                                <path d="M8 20h8" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
                              </svg>
                            </span>
                            <div className="uu-setting-row-label">
                              <div className="uu-setting-title">{t.platformBadge(capabilities.platform)}</div>
                              <div className="uu-device-sub">
                                {t.controllerState(capabilities.can_control)} · {t.hostState(capabilities.can_host)}
                              </div>
                            </div>
                          </div>
                        </div>
                      </div>
                    </section>
                  )}

                  {isDesktop && (settingsSubTab === "all" || settingsSubTab === "security") && (
                    <section className="uu-tiered-card" aria-labelledby="host-auth-heading">
                      <div className="uu-tiered-head">
                        <div>
                          <h2 id="host-auth-heading">{t.hostAuthHeading}</h2>
                          <p className="uu-device-sub">{t.hostAuthDesc}</p>
                        </div>
                        <span className="uu-pill">
                          {snapshot.host_auth.has_permanent_password
                            ? t.permanentPwSetChip
                            : t.permanentPwUnsetChip}
                        </span>
                      </div>

                      <form
                        className="uu-setting-list"
                        aria-labelledby="host-auth-heading"
                        onSubmit={handleHostAuthSaveSubmit}
                      >
                        <div className="uu-setting-row">
                          <div className="uu-setting-row-main">
                            <span className="uu-setting-row-icon" aria-hidden="true">
                              <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                                <rect x="4" y="10" width="16" height="10" rx="2" stroke="currentColor" strokeWidth="1.8" />
                                <path d="M8 10V7a4 4 0 1 1 8 0v3" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
                              </svg>
                            </span>
                            <div className="uu-setting-row-label">
                              <label htmlFor="otp-switch" className="uu-setting-title">
                                {t.enableOtpLabel}
                              </label>
                            </div>
                          </div>
                          <div className="uu-setting-control">
                            <span className="uu-switch-state" aria-hidden="true">
                              {otpEnabledDraft ? t.switchOnText : t.switchOffText}
                            </span>
                            <input
                              id="otp-switch" disabled={saving}
                              type="checkbox"
                              className="uu-switch"
                              checked={otpEnabledDraft}
                              onChange={(e) => setOtpEnabledDraft(e.target.checked)}
                            />
                          </div>
                        </div>

                        <div className="uu-setting-row">
                          <div className="uu-setting-row-main">
                            <span className="uu-setting-row-icon" aria-hidden="true">
                              <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                                <path d="M12 3l7 3v5c0 4.5-3 8.2-7 9.5C8 19.2 5 15.5 5 11V6l7-3Z" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
                                <path d="M9.5 12.2 11.3 14l3.5-3.8" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                              </svg>
                            </span>
                            <div className="uu-setting-row-label">
                              <label htmlFor="require-pw-switch" className="uu-setting-title">
                                {t.requirePwLabel}
                              </label>
                            </div>
                          </div>
                          <div className="uu-setting-control">
                            <span className="uu-switch-state" aria-hidden="true">
                              {requirePwDraft ? t.switchOnText : t.switchOffText}
                            </span>
                            <input
                              id="require-pw-switch" disabled={saving}
                              type="checkbox"
                              className="uu-switch"
                              checked={requirePwDraft}
                              onChange={(e) => setRequirePwDraft(e.target.checked)}
                            />
                          </div>
                        </div>

                        <div className="uu-setting-row uu-setting-row-stackable">
                          <div className="uu-setting-row-main">
                            <span className="uu-setting-row-icon" aria-hidden="true">
                              <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                                <circle cx="8" cy="14" r="4" stroke="currentColor" strokeWidth="1.8" />
                                <path d="M11.5 11.5 20 3M17 6l2.5 2.5" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
                              </svg>
                            </span>
                            <div className="uu-setting-row-label">
                              <label htmlFor="permanent-pw-input" className="uu-setting-title">
                                {t.permanentPwInputLabel}
                              </label>
                            </div>
                          </div>
                          <div className="uu-setting-action-input">
                            <div className="uu-password-row">
                              <input
                                id="permanent-pw-input"
                                name="permanent_password"
                                type={showPermanentPwInput ? "text" : "password"}
                                autoComplete="new-password"
                                autoCorrect="off"
                                autoCapitalize="none"
                                spellCheck={false}
                                value={permanentPwInput} disabled={saving}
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
                            <div className="actions">
                              {securityDirty && (
                                <>
                                  <span className="draft">{t.unsaved}</span>
                                  <button type="button" disabled={saving} onClick={() => {
                                    setPermanentPwInput("");
                                    setShowPermanentPwInput(false);
                                    setOtpEnabledDraft(snapshot.host_auth.one_time_password_enabled);
                                    setRequirePwDraft(snapshot.host_auth.require_password);
                                  }}>{t.discard}</button>
                                </>
                              )}
                              <button type="submit" className="primary" disabled={saving}>
                                {t.saveAuthConfigBtn}
                              </button>
                              {snapshot.host_auth.has_permanent_password && (
                                confirmClear ? (
                                  <>
                                    <button type="button" onClick={() => setConfirmClear(false)}>{t.cancel}</button>
                                    <button type="button" className="danger" disabled={saving}
                                      onClick={() => {
                                        setConfirmClear(false);
                                        saveSettings(() => bridge.updateHostAuthConfig({
                                          oneTimePasswordEnabled: snapshot.host_auth.one_time_password_enabled,
                                          requirePassword: snapshot.host_auth.require_password,
                                          clearPermanentPassword: true,
                                        }));
                                      }}>{t.removePassword}</button>
                                  </>
                                ) : (
                                  <button type="button" className="danger" disabled={saving}
                                    onClick={() => setConfirmClear(true)}>{t.clearPermanentPwBtn}</button>
                                )
                              )}
                            </div>
                          </div>
                        </div>
                      </form>
                    </section>
                  )}

                  {(settingsSubTab === "all" || settingsSubTab === "network") && (
                    <>
                      <section className="uu-tiered-card" aria-labelledby="server-settings-heading">
                        <div className="uu-tiered-head">
                          <div>
                            <h2 id="server-settings-heading">{t.serverHeading}</h2>
                            <p className="uu-device-sub">{t.serverGuideText}</p>
                          </div>
                        </div>
                        <div className="uu-tiered-body">
                          <form
                            className="uu-settings-form"
                            aria-labelledby="server-settings-heading"
                            onSubmit={handleServerSaveSubmit}
                          >
                            <div className="uu-connect-field">
                              <label htmlFor="signal-url-input">{t.serverUrlLabel}</label>
                              <input
                                id="signal-url-input" disabled={saving}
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
                                id="local-id-input" disabled={saving}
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
                              {networkDirty && (
                                <>
                                  <span className="draft">{t.unsaved}</span>
                                  <button type="button" disabled={saving} onClick={() => {
                                    setServerUrlInput(snapshot.signal_url);
                                    setLocalIdInput(snapshot.local_device_id);
                                  }}>{t.discard}</button>
                                </>
                              )}
                              <button type="submit" className="primary" disabled={saving}>
                                {t.saveReconnectBtn}
                              </button>
                              <button
                                type="button"
                                disabled={saving || networkDirty}
                                onClick={() => void runAction(() => bridge.reconnectSignal())}
                              >
                                {t.reconnectBtn}
                              </button>
                            </div>
                          </form>
                        </div>
                      </section>

                      <section className="uu-tiered-card" aria-labelledby="network-overview-heading">
                        <div className="uu-tiered-head">
                          <h2 id="network-overview-heading">{t.networkOverviewHeading}</h2>
                        </div>
                        <div className="uu-tiered-body">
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
                        </div>
                      </section>
                    </>
                  )}
                </div>
              </div>
            )}

            {activeTab === "logs" && (
              <section className="card" aria-labelledby="logs-heading">
                <h2 id="logs-heading">{t.logsHeading}</h2>
                <div className="log-filters">
                  <input type="search" value={logQuery} onChange={e => setLogQuery(e.target.value)}
                    placeholder={t.logSearch} aria-label={t.logSearch} />
                  <button aria-pressed={issuesOnly} className={issuesOnly ? "primary" : undefined}
                    onClick={() => setIssuesOnly(v => !v)}>{t.errorsOnly}</button>
                </div>
                {logs.length === 0 ? (
                  <p className="uu-device-sub">{snapshot.activity_log.length ? t.nothingFound : t.emptyLogsText}</p>
                ) : (
                  <ul className="log-list tabular" aria-label={t.activityLogAria}>
                    {logs.map((entry, idx) => (
                      <li key={`${idx}-${entry.text}`} data-level={entry.level}>
                        {entry.text}
                      </li>
                    ))}
                  </ul>
                )}
              </section>
            )}
          </div>
        </div>
      </main>

      <nav inert={showPopupOverlay} className="uu-bottom-nav" aria-label={t.mobileNavAria}>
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

      {isDesktop && showPopupOverlay && !bridge.isNativeDesktopWindow && (
        <RemoteViewerWindow
          bridge={bridge}
          snapshot={snapshot}
          locale={locale}
          isPopupOverlay={true}
          onMinimizePopup={handleMinimizePopup}
          onRunAction={runAction}
          onSendComboKey={sendComboKey}
          onEndSession={handleEndSession}
        />
      )}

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
