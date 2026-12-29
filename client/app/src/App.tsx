import { Check } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { flushSync } from "react-dom";
import {
  createClientBridge,
  isValidDeviceId,
  type ClientBridge,
} from "./api/clientBridge";
import { DeviceLibrary } from "./components/DeviceLibrary";
import { IncomingCallModal } from "./components/IncomingCallModal";
import { MobileDevices } from "./components/MobileDevices";
import { RemoteViewerWindow } from "./components/RemoteViewerWindow";
import { SessionAudio } from "./components/SessionAudio";
import { SystemLogin } from "./components/SystemLogin";
import { useAppearance } from "./components/useAppearance";
import { ActiveControllerCard } from "./components/workspace/ActiveControllerCard";
import { ConnectCard } from "./components/workspace/ConnectCard";
import { LogsView } from "./components/workspace/LogsView";
import { SessionView } from "./components/workspace/SessionView";
import { SettingsView, type SettingsSubTab } from "./components/workspace/SettingsView";
import { ThisDeviceCard } from "./components/workspace/ThisDeviceCard";
import {
  TAB_ORDER,
  WorkspaceBottomNav,
  WorkspaceHeader,
  WorkspaceMobileTopbar,
  WorkspaceSidebar,
  type WorkspaceTab,
} from "./components/workspace/WorkspaceNav";
import { useClientSnapshot } from "./hooks/useClientSnapshot";
import { useNotice } from "./hooks/useNotice";
import type { Locale } from "./i18n";
import type { SessionScope } from "./types/session";
import { sendComboKeyToBridge } from "./utils/inputCombos";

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

function LoadingShell({
  error,
  loadingText,
  retryText,
  onRetry,
}: {
  error: string | null;
  loadingText: string;
  retryText: string;
  onRetry: () => void;
}) {
  return (
    <main className="uu-main">
      {error ? (
        <div className="uu-error-boundary" role="alert">
          <p>{error}</p>
          <button type="button" className="primary" onClick={onRetry}>
            {retryText}
          </button>
        </div>
      ) : (
        <p>{loadingText}</p>
      )}
    </main>
  );
}

/**
 * Dedicated full-bleed viewer window (`?view=remote`). Runs theme sync and
 * snapshot subscription without mounting workspace tabs or probing host services.
 */
function RemoteViewerApp({
  bridge,
  initialLocale,
}: {
  bridge: ClientBridge;
  initialLocale?: Locale;
}) {
  useAppearance();
  const { snapshot, locale, t, error, setError, runAction, retryLoad } = useClientSnapshot(
    bridge,
    initialLocale,
    { trackBrowserOnline: false },
  );

  const sendComboKey = useCallback(
    async (modifiers: number[], key: number) => {
      try {
        await sendComboKeyToBridge(bridge, modifiers, key);
      } catch (err: unknown) {
        setError(err instanceof Error ? err.message : String(err));
      }
    },
    [bridge, setError],
  );

  const handleEndSession = useCallback(() => {
    void runAction(() => bridge.endSession("user_ended"));
  }, [bridge, runAction]);

  const dismissError = useCallback(() => setError(null), [setError]);

  if (!snapshot) {
    return (
      <LoadingShell
        error={error}
        loadingText={t.loading}
        retryText={t.retry}
        onRetry={retryLoad}
      />
    );
  }

  return (
    <RemoteViewerWindow
      bridge={bridge}
      snapshot={snapshot}
      locale={locale}
      isPopupOverlay={false}
      actionError={error}
      onDismissError={dismissError}
      onRunAction={runAction}
      onSendComboKey={sendComboKey}
      onEndSession={handleEndSession}
    />
  );
}

function WorkspaceApp({
  bridge,
  initialLocale,
}: {
  bridge: ClientBridge;
  initialLocale?: Locale;
}) {
  const { theme, compact, changeTheme, toggleCompact } = useAppearance();
  const { notice, notify } = useNotice(2400);
  const {
    snapshot,
    locale,
    t,
    error,
    setError,
    lastOutbound,
    setLastOutbound,
    runAction,
    handleLocaleChange,
    retryLoad,
  } = useClientSnapshot(bridge, initialLocale, { trackBrowserOnline: true });

  const [recentList, setRecentList] = useState(false);
  const [viewerTool, setViewerTool] = useState<"panel" | "keyboard">();
  const [preview, setPreview] = useState("");
  const liveId = snapshot?.session.kind === "active" ? snapshot.session.session_id : null;
  useEffect(() => {
    setPreview("");
    setViewerTool(undefined);
  }, [liveId]);
  useEffect(
    () => () => {
      if (preview) URL.revokeObjectURL(preview);
    },
    [preview],
  );

  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
  const [transitionDir, setTransitionDir] = useState<"forward" | "backward">("forward");
  const [showPopupOverlay, setShowPopupOverlay] = useState(false);
  const [peerIdInput, setPeerIdInput] = useState("");
  const [peerPasswordInput, setPeerPasswordInput] = useState("");
  const [scope, setScope] = useState<SessionScope>("control");
  const [calling, setCalling] = useState(false);
  const [settingsSubTab, setSettingsSubTab] = useState<SettingsSubTab>("all");
  const focusOnReturn = useRef("");
  const activeTabRef = useRef<WorkspaceTab>("devices");
  activeTabRef.current = activeTab;

  const platformKind = snapshot?.capabilities.platform ?? null;
  const sessionKind = snapshot?.session.kind ?? null;
  const sessionRole = snapshot?.session.kind === "active" ? snapshot.session.role : null;

  const navigateTab = useCallback(
    (nextTab: WorkspaceTab) => {
      const prevTab = activeTabRef.current;
      if (nextTab === prevTab) {
        return;
      }
      const dir =
        TAB_ORDER.indexOf(nextTab) >= TAB_ORDER.indexOf(prevTab) ? "forward" : "backward";
      const reducedMotion =
        typeof window !== "undefined" &&
        window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches;
      const apply = () => {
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
    },
    [platformKind],
  );

  useEffect(() => {
    if ((activeTab === "devices" || activeTab === "assist") && focusOnReturn.current) {
      document.getElementById(focusOnReturn.current)?.focus();
      focusOnReturn.current = "";
    }
  }, [activeTab]);

  useEffect(() => {
    if (!sessionKind || !platformKind) {
      return;
    }
    if (sessionKind === "active") {
      setError(null);
      navigateTab("session");
      setShowPopupOverlay(
        sessionRole === "controller" &&
          (platformKind === "android" || !bridge.isNativeDesktopWindow),
      );
    } else if (sessionKind === "calling") {
      setShowPopupOverlay(false);
      navigateTab("session");
    } else {
      setShowPopupOverlay(false);
    }
  }, [sessionKind, sessionRole, platformKind, bridge.isNativeDesktopWindow, navigateTab, setError]);

  useEffect(() => {
    if (platformKind !== "android" || sessionRole !== "controller") return;
    const updateLifecycle = () => {
      const action = document.hidden ? bridge.triggerAppBackground() : bridge.triggerAppResume();
      void action.catch(() => {});
    };
    document.addEventListener("visibilitychange", updateLifecycle);
    return () => document.removeEventListener("visibilitychange", updateLifecycle);
  }, [bridge, platformKind, sessionRole]);

  const copyText = useCallback(
    async (text: string, onSuccess?: () => void) => {
      try {
        await navigator.clipboard.writeText(text);
        onSuccess?.();
        notify(t.copiedIdBtn);
      } catch {
        setError(t.copyError);
      }
    },
    [notify, setError, t.copiedIdBtn, t.copyError],
  );

  const sendComboKey = useCallback(
    async (modifiers: number[], key: number) => {
      try {
        await sendComboKeyToBridge(bridge, modifiers, key);
      } catch (err: unknown) {
        setError(err instanceof Error ? err.message : String(err));
      }
    },
    [bridge, setError],
  );

  const isDesktop = platformKind !== "android";

  const handleShowRemoteWindow = useCallback(() => {
    if (isDesktop && bridge.isNativeDesktopWindow) {
      void bridge.openRemoteWindow().catch(() => {});
    } else {
      setShowPopupOverlay(true);
    }
  }, [bridge, isDesktop]);

  const handleMinimizePopup = useCallback(() => {
    setViewerTool(undefined);
    setShowPopupOverlay(false);
    if (!isDesktop) navigateTab("devices");
    void bridge.releaseAllInputs().catch(() => {});
    if (isDesktop && bridge.isNativeDesktopWindow) {
      void bridge.closeRemoteWindow().catch(() => {});
    }
  }, [bridge, isDesktop, navigateTab]);

  const handleEndSession = useCallback(() => {
    void runAction(() => bridge.endSession("user_ended"));
  }, [bridge, runAction]);

  const dismissError = useCallback(() => setError(null), [setError]);

  const openLibrary = useCallback(
    (recent = false) => {
      setRecentList(recent);
      navigateTab("library");
    },
    [navigateTab],
  );

  const currentId = peerIdInput.replace(/\s/g, "");

  const changePeer = useCallback(
    (id: string) => {
      if (id.replace(/\s/g, "") !== currentId) {
        setPeerPasswordInput("");
      }
      if (error === t.invalidId || error === t.selfCall) setError(null);
      setPeerIdInput(id);
    },
    [currentId, error, setError, t.invalidId, t.selfCall],
  );

  const openAssist = useCallback(
    (id: string, mode: SessionScope) => {
      changePeer(id);
      setScope(mode);
      navigateTab("assist");
    },
    [changePeer, navigateTab],
  );

  const handleOpenSecuritySettings = useCallback(() => {
    setSettingsSubTab("security");
    navigateTab("settings");
  }, [navigateTab]);

  const handleOpenLogs = useCallback(() => navigateTab("logs"), [navigateTab]);

  const handleAcceptCall = useCallback(
    (sid: string, granted: SessionScope) => runAction(() => bridge.acceptCall(sid, granted)),
    [bridge, runAction],
  );

  const handleRejectCall = useCallback(
    (sid: string) => runAction(() => bridge.rejectCall(sid)),
    [bridge, runAction],
  );

  const handlePreview = useCallback((blob: Blob) => {
    setPreview(URL.createObjectURL(blob));
  }, []);

  if (!snapshot) {
    return (
      <LoadingShell
        error={error}
        loadingText={t.loading}
        retryText={t.retry}
        onRetry={retryLoad}
      />
    );
  }

  const { session, capabilities } = snapshot;
  const isIdle = !calling && (session.kind === "idle" || session.kind === "ended");
  const isIncoming = session.kind === "incoming";
  const hasLiveSession =
    session.kind === "active" || session.kind === "calling" || session.kind === "incoming";

  const activePeerDisplay =
    session.kind === "active"
      ? snapshot.saved_devices.find((d) => d.id === session.peer_id)?.alias || session.peer_id
      : "";

  const startOutboundCall = (id: string, callScope: SessionScope, passwordless = false) => {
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
      const next = await bridge.startCall(
        target,
        callScope,
        !passwordless && target === currentId ? peerPasswordInput : "",
      );
      if (next.session.kind === "calling") {
        setLastOutbound({ sessionId: next.session.session_id, id: target, scope: callScope });
      }
      setPeerPasswordInput("");
      return next;
    }).finally(() => setCalling(false));
  };

  const handleCallSubmit = (e: FormEvent) => {
    e.preventDefault();
    startOutboundCall(peerIdInput, scope);
  };

  const controllerCard = (
    <ActiveControllerCard
      bridge={bridge}
      session={session}
      connection={snapshot.connection}
      videoQuality={snapshot.video_quality}
      scaleMode={snapshot.scale_mode}
      activePeerDisplay={activePeerDisplay}
      isDesktop={isDesktop}
      showPopupOverlay={showPopupOverlay}
      t={t}
      onShowRemoteWindow={handleShowRemoteWindow}
      onRunAction={runAction}
      onEndSession={handleEndSession}
    />
  );

  const validSystemLoginPeer =
    isValidDeviceId(currentId) && currentId !== snapshot.local_device_id ? currentId : "";

  return (
    <div
      className={compact ? "uu-shell compact" : "uu-shell"}
      data-platform={capabilities.platform}
      data-page={activeTab}
    >
      {notice && (
        <div className="toast" role="status">
          <Check size={17} />
          {notice}
        </div>
      )}

      <WorkspaceMobileTopbar
        inert={showPopupOverlay}
        locale={locale}
        t={t}
        signalState={snapshot.signal_state}
        onLocaleChange={handleLocaleChange}
      />

      <WorkspaceSidebar
        isDesktop={isDesktop}
        inert={showPopupOverlay}
        compact={compact}
        activeTab={activeTab}
        hasLiveSession={hasLiveSession}
        locale={locale}
        t={t}
        capabilities={capabilities}
        localDeviceId={snapshot.local_device_id}
        deviceFingerprint={snapshot.device_fingerprint}
        hostAuth={snapshot.host_auth}
        onNavigateTab={navigateTab}
        onToggleCompact={toggleCompact}
        onLocaleChange={handleLocaleChange}
      />

      <main inert={showPopupOverlay} className="uu-main">
        <div className="uu-main-inner">
          <WorkspaceHeader
            isDesktop={isDesktop}
            activeTab={activeTab}
            locale={locale}
            t={t}
            signalState={snapshot.signal_state}
            signalUrl={snapshot.signal_url}
            connection={snapshot.connection}
            showPopupOverlay={showPopupOverlay}
            onNavigateTab={navigateTab}
          />

          {error && (
            <div className="error-banner" role="alert">
              <span className="uu-banner-text">{error}</span>
              <button
                type="button"
                className="uu-banner-dismiss"
                aria-label={t.dismissErrorAria}
                onClick={dismissError}
              >
                ×
              </button>
            </div>
          )}

          {!snapshot.online && (
            <div className="warn-banner" role="status">
              <span>{t.offlineHintBanner}</span>
              {activeTab !== "settings" && (
                <button type="button" onClick={() => navigateTab("settings")}>
                  {t.navSettings}
                </button>
              )}
            </div>
          )}

          {isDesktop && session.kind === "active" && session.role === "host" && (
            <SessionAudio
              key={session.session_id}
              host
              bridge={bridge}
              sid={session.session_id}
              status={snapshot.audio_state}
              zh={locale === "zh-CN"}
            />
          )}

          <div
            key={activeTab}
            className="uu-tab-panel"
            data-tab={activeTab}
            data-dir={transitionDir}
          >
            {!isDesktop && activeTab === "devices" && (
              <MobileDevices
                snapshot={snapshot}
                locale={locale}
                preview={preview}
                busy={!isIdle}
                assist={openAssist}
                manage={() => openLibrary(false)}
                historyList={() => openLibrary(true)}
                copy={(id) => void copyText(id)}
                save={(id) => void runAction(() => bridge.saveDevice(id, id))}
                resume={(tool) => {
                  setViewerTool(tool);
                  handleShowRemoteWindow();
                }}
              />
            )}

            {(isDesktop ? activeTab === "devices" : activeTab === "assist") && (
              <>
                {controllerCard}

                {(isDesktop || isIdle || calling) && (
                  <section className="uu-assist-stack" aria-label={t.navDevices}>
                    {isDesktop && (
                      <ThisDeviceCard
                        bridge={bridge}
                        localDeviceId={snapshot.local_device_id}
                        hostAuth={snapshot.host_auth}
                        t={t}
                        onCopy={copyText}
                        onOpenSecuritySettings={handleOpenSecuritySettings}
                        onRunAction={runAction}
                      />
                    )}

                    <ConnectCard
                      isDesktop={isDesktop}
                      isIdle={isIdle}
                      online={snapshot.online}
                      calling={calling}
                      locale={locale}
                      t={t}
                      peerIdInput={peerIdInput}
                      currentId={currentId}
                      peerPasswordInput={peerPasswordInput}
                      scope={scope}
                      onChangePeer={changePeer}
                      onChangePassword={setPeerPasswordInput}
                      onChangeScope={setScope}
                      onSubmit={handleCallSubmit}
                      onNotify={notify}
                      onOpenLibrary={openLibrary}
                    />
                  </section>
                )}

                {isDesktop && (
                  <SystemLogin
                    key={JSON.stringify([snapshot.signal_url, validSystemLoginPeer])}
                    bridge={bridge}
                    locale={locale}
                    peer={validSystemLoginPeer}
                    server={snapshot.signal_url}
                    fingerprint={snapshot.device_fingerprint}
                  />
                )}

                {!isDesktop && session.kind === "calling" && (
                  <button className="primary" onClick={() => navigateTab("session")}>
                    {t.callingText(session.peer_id, session.requested_scope)}
                  </button>
                )}
              </>
            )}

            {(isDesktop ? activeTab === "devices" : activeTab === "library") && (
              <DeviceLibrary
                initialRecent={recentList}
                snapshot={snapshot}
                locale={locale}
                bridge={bridge}
                idle={isIdle}
                currentId={currentId}
                runAction={runAction}
                scope={scope}
                select={(id) => {
                  if (!isDesktop) {
                    focusOnReturn.current = "peer-password-input";
                    openAssist(id, scope);
                    return;
                  }
                  changePeer(id);
                  document.getElementById("peer-password-input")?.focus();
                }}
                connect={(id) => startOutboundCall(id, scope)}
              />
            )}

            {activeTab === "session" && (
              <SessionView
                bridge={bridge}
                snapshot={snapshot}
                locale={locale}
                t={t}
                isDesktop={isDesktop}
                isIdle={isIdle}
                calling={calling}
                lastOutbound={lastOutbound}
                controllerCard={controllerCard}
                onGoConnect={(focusId) => {
                  focusOnReturn.current = focusId;
                  navigateTab(isDesktop ? "devices" : "assist");
                }}
                onEditOutbound={(peerId, nextScope, focusId) => {
                  changePeer(peerId);
                  setScope(nextScope);
                  setPeerPasswordInput("");
                  focusOnReturn.current = focusId;
                  navigateTab(isDesktop ? "devices" : "assist");
                }}
                onRetryOutbound={(peerId, nextScope, passwordless) =>
                  startOutboundCall(peerId, nextScope, passwordless)
                }
                onRunAction={runAction}
                onEndSession={handleEndSession}
              />
            )}

            {activeTab === "settings" && (
              <SettingsView
                bridge={bridge}
                snapshot={snapshot}
                locale={locale}
                t={t}
                isDesktop={isDesktop}
                theme={theme}
                subTab={settingsSubTab}
                onChangeSubTab={setSettingsSubTab}
                onChangeTheme={changeTheme}
                onLocaleChange={handleLocaleChange}
                onOpenLogs={handleOpenLogs}
                onCopy={copyText}
                onNotify={notify}
                onError={setError}
                onRunAction={runAction}
              />
            )}

            {activeTab === "logs" && (
              <LogsView activityLog={snapshot.activity_log} locale={locale} t={t} />
            )}
          </div>
        </div>
      </main>

      <WorkspaceBottomNav
        isDesktop={isDesktop}
        inert={showPopupOverlay}
        activeTab={activeTab}
        hasLiveSession={hasLiveSession}
        session={session}
        locale={locale}
        t={t}
        onNavigateTab={navigateTab}
        onShowRemoteWindow={handleShowRemoteWindow}
      />

      {showPopupOverlay && session.kind === "active" && (
        <RemoteViewerWindow
          bridge={bridge}
          snapshot={snapshot}
          locale={locale}
          isPopupOverlay={true}
          initialTool={viewerTool}
          onPreview={handlePreview}
          onMinimizePopup={handleMinimizePopup}
          actionError={error}
          onDismissError={dismissError}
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
        onAccept={handleAcceptCall}
        onReject={handleRejectCall}
      />
    </div>
  );
}

export function App({
  bridge: providedBridge,
  initialLocale,
}: {
  bridge?: ClientBridge;
  initialLocale?: Locale;
}) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  if (detectRemoteViewerMode()) {
    return <RemoteViewerApp bridge={bridge} initialLocale={initialLocale} />;
  }
  return <WorkspaceApp bridge={bridge} initialLocale={initialLocale} />;
}

export default App;
