import { SessionAudio } from "./components/SessionAudio";
import { SessionShare } from "./components/SessionShare";
import { DesktopWait } from "./DesktopWait";
import {
  ArrowRight, Check, Copy, Eye, EyeOff, History, Laptop, Monitor,
  MonitorSmartphone, MousePointer2, PanelLeftClose, PanelLeftOpen, RefreshCw, Settings, ShieldCheck,
  LoaderCircle, Sun, UserRound, PanelsTopLeft, ChevronLeft,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { flushSync } from "react-dom";
import appIcon from "./assets/novadesk-icon.png";
import { createClientBridge, isValidDeviceId, type ClientBridge, type PresenceServiceStatus, type WaylandPortalStatus } from "./api/clientBridge";
import { MobileDevices, phoneLabels } from "./components/MobileDevices";
import { DeviceLibrary, formatGroupedDeviceId } from "./components/DeviceLibrary";
import { useAppearance } from "./components/useAppearance";
import { SystemLogin, SystemLoginSettings } from "./components/SystemLogin";
import { IncomingCallModal } from "./components/IncomingCallModal";
import { RemoteViewerWindow } from "./components/RemoteViewerWindow";
import {
  detectInitialLocale,
  formatLogEntry,
  LOCALE_STORAGE_KEY,
  MESSAGES,
  persistLocale,
  type Locale,
} from "./i18n";
import type { ClientSnapshot, SessionScope, Unattended } from "./types/session";

type WorkspaceTab = "assist" | "library" | "devices" | "session" | "settings" | "logs";
type LogLevel = "error" | "warn" | "success" | "info";

const TAB_ORDER: WorkspaceTab[] = ["devices", "assist", "library", "session", "settings", "logs"];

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
  const phone = phoneLabels[locale];
  const [recentList, setRecentList] = useState(false);
  const [viewerTool, setViewerTool] = useState<"panel" | "keyboard">();
  const [preview, setPreview] = useState("");
  const liveId = snapshot?.session.kind === "active" ? snapshot.session.session_id : null;
  useEffect(() => { setPreview(""); setViewerTool(undefined); }, [liveId]);
  useEffect(() => () => { if (preview) URL.revokeObjectURL(preview); }, [preview]);
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
  const [transitionDir, setTransitionDir] = useState<"forward" | "backward">("forward");
  const [showPopupOverlay, setShowPopupOverlay] = useState(false);
  const [peerIdInput, setPeerIdInput] = useState("");
  const [peerPasswordInput, setPeerPasswordInput] = useState("");
  const [showPeerPassword, setShowPeerPassword] = useState(false);
  const [showHostOtp, setShowHostOtp] = useState(false);
  const [copiedOtp, setCopiedOtp] = useState(false);
  const [copiedBundle, setCopiedBundle] = useState(false);
  const [startup, setStartup] = useState<boolean | null>(null);
  const [presenceStatus, setPresenceStatus] = useState<PresenceServiceStatus>("unavailable");
  const [waylandStatus, setWaylandStatus] = useState<WaylandPortalStatus | null>(null);
  const [policyDraft, setPolicyDraft] = useState<Unattended | null>(null);
  const [otpEnabledDraft, setOtpEnabledDraft] = useState<boolean | null>(null);
  const [requirePwDraft, setRequirePwDraft] = useState<boolean | null>(null);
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

  const platformKind = snapshot?.capabilities.platform ?? null;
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
      if (platformKind === "android") document.scrollingElement?.scrollTo?.(0, 0);
    };
    if (
      platformKind !== "android" &&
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
  }, [platformKind]);

  useEffect(() => {
    if ((activeTab === "devices" || activeTab === "assist") && focusOnReturn.current) {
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
      return;
    }
    const onStorage = (e: StorageEvent) => {
      if (e.key === LOCALE_STORAGE_KEY && (e.newValue === "zh-CN" || e.newValue === "en-US")) {
        setLocale(e.newValue);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [bridge, initialLocale]);

  const [loadAttempt, setLoadAttempt] = useState(0);

  useEffect(() => {
    let mounted = true;
    let receivedPush = false;
    let unsubscribe: (() => void) | undefined;

    const applySnapshotLocale = (snap: ClientSnapshot) => {
      if (!initialLocale && (snap.locale === "zh-CN" || snap.locale === "en-US")) {
        setLocale(snap.locale);
      }
    };

    bridge
      .getSnapshot()
      .then((snap) => {
        if (mounted) {
          if (!receivedPush) {
            setSnapshot(snap);
            applySnapshotLocale(snap);
          }
          if (snap.capabilities.can_host) {
            void bridge.loginStartup().then(setStartup).catch((err) => setError(String(err)));
            void bridge.presenceServiceStatus().then(setPresenceStatus).catch(() => setPresenceStatus("unavailable"));
            void bridge.waylandPortalStatus().then(setWaylandStatus).catch(() => setWaylandStatus(null));
          }
          setServerUrlInput((prev) => prev || snap.signal_url);
          setLocalIdInput((prev) => prev || snap.local_device_id);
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
          receivedPush = true;
          setSnapshot(snap);
          applySnapshotLocale(snap);
          const active = snap.session;
          if (active.kind === "active" && active.role === "controller" && active.granted_scope === "view_only") {
            setLastOutbound(prev => prev?.sessionId === active.session_id && prev.scope === "control"
              ? { ...prev, scope: "view_only" } : prev);
          }
        }
      })
      .then((unsub) => {
        if (mounted) {
          unsubscribe = unsub;
        } else {
          unsub();
        }
      })
      .catch(() => {});

    return () => {
      mounted = false;
      unsubscribe?.();
    };
  }, [bridge, initialLocale, loadAttempt]);

  const sessionKind = snapshot?.session.kind ?? null;
  const sessionRole =
    snapshot?.session.kind === "active" ? snapshot.session.role : null;
  const onlineRef = useRef(false);
  onlineRef.current = snapshot?.online ?? false;

  useEffect(() => {
    const onBrowserOnline = () => {
      if (!onlineRef.current) {
        void bridge.reconnectSignal().catch(() => {});
      }
    };
    window.addEventListener("online", onBrowserOnline);
    return () => window.removeEventListener("online", onBrowserOnline);
  }, [bridge]);

  useEffect(() => {
    if (!sessionKind || !platformKind) {
      return;
    }
    if (sessionKind === "active") {
      setError(null);
      navigateTab("session");
      setShowPopupOverlay(
        sessionRole === "controller" && !isRemoteWindow &&
        (platformKind === "android" || !bridge.isNativeDesktopWindow)
      );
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

  useEffect(() => {
    if (platformKind !== "android" || sessionRole !== "controller") return;
    const updateLifecycle = () => {
      const action = document.hidden ? bridge.triggerAppBackground() : bridge.triggerAppResume();
      void action.catch(() => {});
    };
    document.addEventListener("visibilitychange", updateLifecycle);
    return () => document.removeEventListener("visibilitychange", updateLifecycle);
  }, [bridge, platformKind, sessionRole]);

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
        {error ? (
          <div className="uu-error-boundary" role="alert">
            <p>{error}</p>
            <button
              type="button"
              className="primary"
              onClick={() => {
                setError(null);
                setLoadAttempt((n) => n + 1);
              }}
            >
              {t.retry}
            </button>
          </div>
        ) : (
          <p>{t.loading}</p>
        )}
      </main>
    );
  }

  const { session, capabilities } = snapshot;
  const isIdle = !calling && (session.kind === "idle" || session.kind === "ended");
  const isIncoming = session.kind === "incoming";
  const isDesktop = capabilities.platform !== "android";

  const handleShowRemoteWindow = () => {
    if (isDesktop && bridge.isNativeDesktopWindow) {
      void bridge.openRemoteWindow().catch(() => {});
    } else {
      setShowPopupOverlay(true);
    }
  };

  const handleMinimizePopup = () => {
    setViewerTool(undefined);
    setShowPopupOverlay(false);
    if (!isDesktop) navigateTab("devices");
    void bridge.releaseAllInputs().catch(() => {});
    if (isDesktop && bridge.isNativeDesktopWindow) {
      void bridge.closeRemoteWindow().catch(() => {});
    }
  };

  const handleEndSession = () => {
    void runAction(() => bridge.endSession("user_ended"));
  };

  if (isRemoteWindow) {
    return (
      <RemoteViewerWindow
        bridge={bridge}
        snapshot={snapshot}
        locale={locale}
        isPopupOverlay={false}
        actionError={error}
        onDismissError={() => setError(null)}
        onRunAction={runAction}
        onSendComboKey={sendComboKey}
        onEndSession={handleEndSession}
      />
    );
  }

  const needsDesktop = snapshot.last_reject_reason === "desktop_not_ready" || snapshot.last_reject_reason === "desktop_unavailable";
  const canWait = needsDesktop || snapshot.last_reject_reason === "device_offline" || snapshot.last_reject_reason === "device_busy_or_controller_only";
  const passwordRejected = snapshot.last_reject_reason === "invalid_password" ||
    snapshot.last_reject_reason === "password_required";
  const networkDirty = serverUrlInput !== snapshot.signal_url || localIdInput !== snapshot.local_device_id;
  const policy = policyDraft ?? snapshot.host_auth.unattended;
  const effectiveOtpEnabled = otpEnabledDraft ?? snapshot.host_auth.one_time_password_enabled;
  const effectiveRequirePw = requirePwDraft ?? snapshot.host_auth.require_password;
  const securityDirty = policyDraft !== null ||
    effectiveOtpEnabled !== snapshot.host_auth.one_time_password_enabled ||
    effectiveRequirePw !== snapshot.host_auth.require_password || !!permanentPwInput;
  const logs = activeTab === "logs" ? snapshot.activity_log.map(entry => ({
    level: classifyLogEntry(entry), text: formatLogEntry(entry, locale),
  })).filter(item => (!issuesOnly || item.level === "warn" || item.level === "error") &&
    item.text.toLowerCase().includes(logQuery.trim().toLowerCase())) : [];
  const currentId = peerIdInput.replace(/\s/g, "");
  const systemLogin = (id: string) => {
    const peer = isValidDeviceId(id) && id !== snapshot.local_device_id ? id : "";
    return <SystemLogin key={JSON.stringify([snapshot.signal_url, peer])} bridge={bridge} locale={locale}
      peer={peer} server={snapshot.signal_url} fingerprint={snapshot.device_fingerprint} />;
  };
  const changePeer = (id: string) => {
    if (id.replace(/\s/g, "") !== currentId) {
      setPeerPasswordInput("");
      setShowPeerPassword(false);
    }
    if (error === t.invalidId || error === t.selfCall) setError(null);
    setPeerIdInput(id);
  };

  const startOutboundCall = (id: string, scope: SessionScope, passwordless = false) => {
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
      const next = await bridge.startCall(target, scope, !passwordless && target === currentId ? peerPasswordInput : "");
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
        oneTimePasswordEnabled: effectiveOtpEnabled,
        unattended: policy,
        requirePassword: effectiveRequirePw,
        permanentPassword: permanentPwInput,
        clearPermanentPassword: false,
      });
      setPolicyDraft(null);
      setOtpEnabledDraft(null);
      setRequirePwDraft(null);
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

  const openLibrary = (recent = false) => {
    setRecentList(recent);
    navigateTab("library");
  };
  const openAssist = (id: string, mode: SessionScope) => {
    changePeer(id);
    setScope(mode);
    navigateTab("assist");
  };
  const viewTitle =
    activeTab === "assist" ? phone.assist :
    activeTab === "library" ? phone.manage :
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

  const renderControllerCard = () => {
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
          <p><span className="uu-dot is-online" />{t.sessionActive}</p>
          <button className="primary" onClick={handleShowRemoteWindow}>
            {t.resumeViewer}<ArrowRight size={18} />
          </button>
        </article>
      );
    }
    const qualityLabel =
      snapshot.video_quality === "smooth"
        ? t.qualitySmoothBtn
        : snapshot.video_quality === "balanced"
          ? t.qualityBalancedBtn
          : snapshot.video_quality === "low_latency" ? t.lowLatency : t.qualitySharpBtn;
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
                      : snapshot.video_quality === "sharp" ? "low_latency" : "smooth",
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
    <div className={compact ? "uu-shell compact" : "uu-shell"} data-platform={capabilities.platform} data-page={activeTab}>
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

      <aside aria-hidden={!isDesktop} inert={showPopupOverlay} className="uu-sidebar" aria-label={t.sidebarAria}>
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
          <button className="collapse-nav icon-action" aria-label={compact ? t.wideNav : t.narrowNav} title={compact ? t.wideNav : t.narrowNav}
            onClick={toggleCompact}>{compact ? <PanelLeftOpen size={17} aria-hidden="true" /> : <PanelLeftClose size={17} aria-hidden="true" />}</button>
          <details className="device-details">
            <summary><Laptop size={18} />{t.platformBadge(capabilities.platform)}</summary>
            <div>{t.localDevice(snapshot.local_device_id)}</div>
            <div>{t.keyFingerprint} <code>{snapshot.device_fingerprint}</code></div>
            <div>{t.controllerState(capabilities.can_control)}</div>
            <div>{t.hostState(capabilities.can_host)}</div>
            {isDesktop && snapshot.host_auth.unattended.enabled && <div>{t.unattended} · {snapshot.host_auth.unattended.allow_control ? t.controlMode : t.viewOnlyThisDeviceBtn}</div>}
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
          {(isDesktop || activeTab !== "devices") && <header className="uu-header">
            {!isDesktop && (activeTab === "library" || activeTab === "logs") && (
              <button aria-label={phone.back} onClick={() => navigateTab(activeTab === "logs" ? "settings" : "devices")}><ChevronLeft /></button>
            )}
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
          </header>}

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

          {isDesktop && session.kind === "active" && session.role === "host" &&
            <SessionAudio key={session.session_id} host bridge={bridge} sid={session.session_id}
              status={snapshot.audio_state} zh={locale === "zh-CN"} />}
          <div
            key={activeTab}
            className="uu-tab-panel"
            data-tab={activeTab}
            data-dir={transitionDir}
          >
            {!isDesktop && activeTab === "devices" && (
              <MobileDevices snapshot={snapshot} locale={locale} preview={preview} busy={!isIdle}
                assist={openAssist} manage={() => openLibrary()} historyList={() => openLibrary(true)}
                copy={id => void copyText(id, setCopiedId)}
                save={id => void runAction(() => bridge.saveDevice(id, id))}
                resume={tool => { setViewerTool(tool); handleShowRemoteWindow(); }} />
            )}
            {(isDesktop ? activeTab === "devices" : activeTab === "assist") && (
              <>
                {renderControllerCard()}

                {(isDesktop || isIdle || calling) && (
                <section className="uu-assist-stack" aria-label={t.navDevices}>
                  {isDesktop && (
                  <article className="access-card" aria-labelledby="this-device-heading">
                    <div className="access-heading">
                      <h2 id="this-device-heading"><Monitor />{t.thisDeviceHeading}</h2>
                      {isDesktop && (
                        <button type="button" className="icon-action" aria-label={t.configureAuthBtn} title={t.configureAuthBtn}
                          onClick={() => {
                            setSettingsSubTab("security");
                            navigateTab("settings");
                          }}>
                          <ShieldCheck aria-hidden="true" />
                        </button>
                      )}
                    </div>
                    <div>
                      <span className="field-label">{t.localIdEditLabel}</span>
                      <div className="credential">
                        <strong className="tabular">{formatGroupedDeviceId(snapshot.local_device_id)}</strong>
                        <button className="icon-action" aria-label={copiedId ? t.copiedIdBtn : t.copyIdBtn} title={copiedId ? t.copiedIdBtn : t.copyIdBtn}
                          onClick={() => void copyText(snapshot.local_device_id, setCopiedId)}>
                          {copiedId ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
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
                                  aria-label={`${showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn} ${t.otpLabel}`}
                                  title={`${showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn} ${t.otpLabel}`}
                                  onClick={() => setShowHostOtp(v => !v)}>
                                  {showHostOtp ? <EyeOff aria-hidden="true" /> : <Eye aria-hidden="true" />}
                                </button>
                                <button className="icon-action" aria-label={copiedOtp ? t.copiedPasswordBtn : t.copyPasswordBtn} title={copiedOtp ? t.copiedPasswordBtn : t.copyPasswordBtn}
                                  onClick={() => void copyText(snapshot.host_auth.one_time_password, setCopiedOtp)}>
                                  {copiedOtp ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
                                </button>
                                <button className="icon-action" aria-label={t.refreshOtpBtn} title={t.refreshOtpBtn}
                                  onClick={() => void runAction(async () => {
                                    const next = await bridge.refreshOneTimePassword();
                                    setCopiedOtp(false);
                                    setCopiedBundle(false);
                                    setRefreshed(true);
                                    setTimeout(() => setRefreshed(false), 1500);
                                    return next;
                                  })}>
                                  {refreshed ? <Check aria-hidden="true" /> : <RefreshCw aria-hidden="true" />}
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
                  )}

                  <article className="uu-tiered-card uu-connect-card" aria-labelledby="connect-heading">
                    <div className="uu-tiered-head">
                      <h2 id="connect-heading">{isDesktop ? <><MousePointer2 />{t.connectHeading}</> : phone.partner}</h2>
                      {!isDesktop && <p>{phone.help}</p>}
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
                              placeholder={isDesktop ? t.pasteHint : phone.placeholder}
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
                          {(isDesktop || currentId || peerPasswordInput) && <div className="uu-connect-field">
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
                          </div>}
                        </div>
                        <div className="actions uu-connect-actions">
                          {(isDesktop || currentId) && <select aria-label={t.mode} value={scope} disabled={!isIdle}
                            onChange={e => setScope(e.target.value as SessionScope)}>
                            <option value="control">{t.controlMode}</option>
                            <option value="view_only">{t.requestViewOnlyBtn}</option>
                          </select>}
                          <button type="submit" className="primary" disabled={!isIdle || !snapshot.online || (!isDesktop && !currentId)}>
                            {calling ? t.waiting : scope === "control" ? (isDesktop ? t.requestControlBtn : phone.start) : (isDesktop ? t.requestViewOnlyBtn : phone.watch)}
                            {calling ? <LoaderCircle className="spinner" /> : isDesktop && <ArrowRight />}
                          </button>
                        </div>
                      </form>
                      {!isDesktop && <div className="assist-links">
                        <button onClick={() => openLibrary(true)}>{t.recent}</button>
                        <button onClick={() => openLibrary()}>{phone.saved}</button>
                      </div>}
                    </div>
                  </article>
                </section>
                )}
                {isDesktop && systemLogin(currentId)}
                {!isDesktop && session.kind === "calling" && (
                  <button className="primary" onClick={() => navigateTab("session")}>
                    {t.callingText(session.peer_id, session.requested_scope)}
                  </button>
                )}

              </>
            )}
            {(isDesktop ? activeTab === "devices" : activeTab === "library") && (
                <DeviceLibrary initialRecent={recentList} snapshot={snapshot} locale={locale} bridge={bridge} idle={isIdle}
                  currentId={currentId} runAction={runAction} scope={scope}
                  select={id => {
                    if (!isDesktop) {
                      focusOnReturn.current = "peer-password-input";
                      openAssist(id, scope);
                      return;
                    }
                    changePeer(id);
                    document.getElementById("peer-password-input")?.focus();
                  }}
                  connect={id => startOutboundCall(id, scope)} />
            )}

            {activeTab === "session" && (
              <section className="card" aria-labelledby="session-heading">
                <h2 id="session-heading">{t.sessionHeading}</h2>
                {isDesktop && session.kind === "active" && session.granted_scope === "control" && session.input_enabled && (
                  <SessionShare key={session.session_id} sessionId={session.session_id} zh={locale === "zh-CN"} bridge={bridge} />
                )}
                {session.kind === "idle" && (
                  <div className="uu-stage">
                    <div className="uu-stage-canvas">
                      <div className="stage-message">
                        <MonitorSmartphone size={36} />
                        {t.idleStageText}
                        <button className="primary" onClick={() => {
                          focusOnReturn.current = "peer-id-input";
                          navigateTab(isDesktop ? "devices" : "assist");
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
                          {snapshot.host_auth.known_peers[session.peer_id] && (() => {
                            const pin = snapshot.host_auth.known_peers[session.peer_id];
                            const isTrusted = snapshot.host_auth.unattended.trusted[session.peer_id] === pin;
                            return (
                              <button
                                type="button"
                                onClick={() => void runAction(() => bridge.trustPeer(session.peer_id, !isTrusted))}
                              >
                                {isTrusted ? t.untrustThisDeviceBtn : t.trustThisDeviceBtn}
                              </button>
                            );
                          })()}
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
                {session.kind === "active" && session.role === "controller" && renderControllerCard()}
                {session.kind === "ended" && (
                  <>
                    {snapshot.last_reject_reason && !(canWait && snapshot.online && !calling && lastOutbound?.sessionId === session.session_id) && (
                      <div className="error-banner" role="alert">
                        <span className="uu-banner-text">
                          {t.rejectReasonText(snapshot.last_reject_reason)}
                        </span>
                      </div>
                    )}
                    {canWait && snapshot.online && !calling && lastOutbound?.sessionId === session.session_id && (
                      <DesktopWait initial={t.rejectReasonText(snapshot.last_reject_reason ?? "")} key={session.session_id} sessionId={session.session_id} bridge={bridge}
                        zh={locale === "zh-CN"} onReady={() => startOutboundCall(lastOutbound.id, lastOutbound.scope, true)} />
                    )}
                    {isDesktop && lastOutbound?.sessionId === session.session_id &&
                      needsDesktop &&
                      systemLogin(session.peer_id)}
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
                            navigateTab(isDesktop ? "devices" : "assist");
                          }}>{passwordRejected ? t.editRetry : t.editConnection}</button>
                          {(!snapshot.last_reject_reason || canWait) && (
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
                {!isDesktop && <div className="phone-account">
                  <button onClick={() => navigateTab("logs")}><History size={17} />{t.navLogs}</button>
                  <button onClick={() => handleLocaleChange(locale === "zh-CN" ? "en-US" : "zh-CN")}>
                    {locale === "zh-CN" ? t.langEn : t.langZh}
                  </button>
                </div>}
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
                            <label className="uu-setting-row">
                              <span className="uu-setting-title">{t.loginStartup}</span>
                              <input type="checkbox" className="uu-switch" checked={startup ?? false}
                                disabled={saving || startup === null}
                                onChange={(e) => {
                                  setSaving(true);
                                  void bridge.loginStartup(e.target.checked).then(setStartup)
                                    .catch((err) => setError(String(err))).finally(() => setSaving(false));
                                }} />
                            </label>
                            <label className="uu-setting-row">
                              <span className="uu-setting-title">{t.startMinimized}</span>
                              <input type="checkbox" className="uu-switch" checked={snapshot.start_minimized ?? false}
                                disabled={saving}
                                onChange={(e) => void runAction(() => bridge.setStartMinimized(e.target.checked))} />
                            </label>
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
                              {!isDesktop && <div className="uu-device-sub">{t.localDevice(snapshot.local_device_id)}</div>}
                              <div className="uu-device-sub">
                                {t.controllerState(capabilities.can_control)} · {t.hostState(capabilities.can_host)}
                              </div>
                            </div>
                          </div>
                          {!isDesktop && (
                            <button onClick={() => void copyText(snapshot.local_device_id, setCopiedId)}>
                              {copiedId ? t.copiedIdBtn : t.copyIdBtn}
                            </button>
                          )}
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
                          <div className="uu-setting-row-label">
                            <label htmlFor="unattended" className="uu-setting-title">{t.unattended}</label>
                            <span className="uu-device-sub">{t.unattendedHelp}</span>
                          </div>
                          <input id="unattended" type="checkbox" className="uu-switch" disabled={saving}
                            checked={policy.enabled}
                            onChange={(e) => setPolicyDraft({ ...policy, enabled: e.target.checked })} />
                        </div>
                        {policy.enabled && (
                          <>
                            <label className="uu-setting-row">
                              <span className="uu-setting-title">{t.autoControl}</span>
                              <input type="checkbox" className="uu-switch" disabled={saving}
                                checked={policy.allow_control}
                                onChange={(e) => setPolicyDraft({ ...policy, allow_control: e.target.checked })} />
                            </label>
                            <div className="uu-setting-row uu-setting-row-stackable">
                              <div className="uu-setting-row-label">
                                <strong className="uu-setting-title">{t.unattendedReadinessTitle}</strong>
                                <span className="uu-device-sub">
                                  {t.presenceServiceLabel} · <strong>{t.presenceStatusText(presenceStatus)}</strong>
                                </span>
                                {presenceStatus === "not_installed" && (
                                  <span className="uu-device-sub">{t.presenceInstallHint}</span>
                                )}
                                {effectiveRequirePw && !snapshot.host_auth.has_permanent_password && !permanentPwInput.trim() && (
                                  <span className="uu-device-sub" role="alert">{t.unattendedRequirePwNoPermWarn}</span>
                                )}
                                {!effectiveRequirePw && !snapshot.host_auth.has_permanent_password && !permanentPwInput.trim() && Object.keys(policy.trusted).length === 0 && (
                                  <span className="uu-device-sub" role="alert">{t.unattendedNoCredentialWarn}</span>
                                )}
                              </div>
                              <div className="actions">
                                <button type="button" onClick={() => {
                                  void bridge.presenceServiceStatus().then(setPresenceStatus).catch(() => setPresenceStatus("unavailable"));
                                  void bridge.waylandPortalStatus().then(setWaylandStatus).catch(() => setWaylandStatus(null));
                                }}>{t.presenceRefreshBtn}</button>
                              </div>
                            </div>
                            {waylandStatus?.is_wayland && (
                              <div className="uu-setting-row uu-setting-row-stackable">
                                <div className="uu-setting-row-label">
                                  <strong className="uu-setting-title">{t.waylandPortalTitle}</strong>
                                  <span className="uu-device-sub">
                                    {t.controlMode}: {waylandStatus.control_token_saved ? t.waylandTokenReady : t.waylandTokenMissing}
                                    {" · "}
                                    {t.requestViewOnlyBtn}: {waylandStatus.view_token_saved ? t.waylandTokenReady : t.waylandTokenMissing}
                                  </span>
                                </div>
                                <div className="actions">
                                  <button type="button" disabled={saving} onClick={() => {
                                    setSaving(true);
                                    void bridge.preauthorizeWayland("control").then(setWaylandStatus)
                                      .catch((err) => setError(String(err))).finally(() => setSaving(false));
                                  }}>{t.waylandPreauthControlBtn}</button>
                                  <button type="button" disabled={saving} onClick={() => {
                                    setSaving(true);
                                    void bridge.preauthorizeWayland("view_only").then(setWaylandStatus)
                                      .catch((err) => setError(String(err))).finally(() => setSaving(false));
                                  }}>{t.waylandPreauthViewBtn}</button>
                                  {(waylandStatus.control_token_saved || waylandStatus.view_token_saved) && (
                                    <button type="button" disabled={saving} onClick={() => {
                                      setSaving(true);
                                      void bridge.clearWaylandTokens().then(setWaylandStatus)
                                        .catch((err) => setError(String(err))).finally(() => setSaving(false));
                                    }}>{t.waylandClearTokensBtn}</button>
                                  )}
                                </div>
                              </div>
                            )}
                          </>
                        )}
                        {(policy.enabled || Object.keys(policy.trusted).length > 0) && (
                          <div className="uu-setting-row">
                            <div className="uu-setting-row-label">
                              <strong className="uu-setting-title">{t.trustedPeers}</strong>
                              <span className="uu-device-sub">{effectiveRequirePw ? t.trustDisabled : t.trustedHelp}</span>
                              {Object.entries({ ...snapshot.host_auth.known_peers, ...policy.trusted }).map(([id, pin]) => {
                                const alias = snapshot.saved_devices.find((d) => d.id === id)?.alias;
                                return (
                                  <label key={id} title={pin}>
                                    <input type="checkbox" checked={policy.trusted[id] === pin}
                                      disabled={saving || ((!policy.enabled || effectiveRequirePw) && !policy.trusted[id])}
                                      onChange={(e) => {
                                        const trusted = { ...policy.trusted };
                                        if (e.target.checked) trusted[id] = pin;
                                        else delete trusted[id];
                                        setPolicyDraft({ ...policy, trusted });
                                      }} />
                                    {alias && alias !== id ? `${alias} · ` : ""}
                                    {formatGroupedDeviceId(id)} · <code>{pin.slice(0, 16).toUpperCase().match(/.{4}/g)?.join("-")}</code>
                                  </label>
                                );
                              })}
                            </div>
                          </div>
                        )}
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
                              {effectiveOtpEnabled ? t.switchOnText : t.switchOffText}
                            </span>
                            <input
                              id="otp-switch" disabled={saving}
                              type="checkbox"
                              className="uu-switch"
                              checked={effectiveOtpEnabled}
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
                              {effectiveRequirePw ? t.switchOnText : t.switchOffText}
                            </span>
                            <input
                              id="require-pw-switch" disabled={saving}
                              type="checkbox"
                              className="uu-switch"
                              checked={effectiveRequirePw}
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
                                    setPolicyDraft(null);
                                    setOtpEnabledDraft(null);
                                    setRequirePwDraft(null);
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

                  {isDesktop && (settingsSubTab === "all" || settingsSubTab === "security") && (
                    <SystemLoginSettings bridge={bridge} locale={locale} windows={capabilities.platform === "windows"} />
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

      {!isDesktop ? (
        <nav inert={showPopupOverlay} className="phone-nav" aria-label={t.mobileNavAria}>
          <button aria-current={activeTab === "devices" || activeTab === "library" ? "page" : undefined}
            onClick={() => navigateTab("devices")}><MonitorSmartphone />{t.navDevices}</button>
          <button aria-current={activeTab === "assist" || activeTab === "session" ? "page" : undefined}
            onClick={() => session.kind === "active" ? handleShowRemoteWindow() : navigateTab(hasLiveSession ? "session" : "assist")}>
            <PanelsTopLeft />{session.kind === "active" ? t.resumeViewer : phone.assist}
          </button>
          <button aria-current={activeTab === "settings" || activeTab === "logs" ? "page" : undefined}
            onClick={() => navigateTab("settings")}><UserRound />{phone.mine}</button>
        </nav>
      ) : <nav inert={showPopupOverlay} className="uu-bottom-nav" aria-label={t.mobileNavAria}>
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
      </nav>}

      {showPopupOverlay && session.kind === "active" && (
        <RemoteViewerWindow
          bridge={bridge}
          snapshot={snapshot}
          locale={locale}
          isPopupOverlay={true}
          initialTool={viewerTool}
          onPreview={blob => setPreview(URL.createObjectURL(blob))}
          onMinimizePopup={handleMinimizePopup}
          actionError={error}
          onDismissError={() => setError(null)}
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
