import {
  ChevronLeft,
  History,
  Laptop,
  Monitor,
  MonitorSmartphone,
  PanelLeftClose,
  PanelLeftOpen,
  PanelsTopLeft,
  Settings,
  UserRound,
} from "lucide-react";
import { memo } from "react";
import appIcon from "../../assets/novadesk-icon.png";
import type { Locale, Messages } from "../../i18n";
import type {
  ConnectionStatus,
  DeviceCapabilities,
  HostAuthState,
  SessionState,
  SignalConnectionState,
} from "../../types/session";
import { phoneLabels } from "../MobileDevices";

export type WorkspaceTab = "assist" | "library" | "devices" | "session" | "settings" | "logs";

export const TAB_ORDER: WorkspaceTab[] = [
  "devices",
  "assist",
  "library",
  "session",
  "settings",
  "logs",
];

function formatSignalHost(signalUrl: string): string {
  const withoutScheme = signalUrl.replace(/^wss?:\/\//, "");
  const slashIdx = withoutScheme.indexOf("/");
  return slashIdx >= 0 ? withoutScheme.slice(0, slashIdx) : withoutScheme;
}

export function signalDotClass(state: SignalConnectionState): string {
  return state.kind === "connected"
    ? "uu-dot is-online"
    : state.kind === "connecting"
      ? "uu-dot is-connecting"
      : "uu-dot is-offline";
}

export function connectionPathPillClass(path: ConnectionStatus["path"]): string {
  return path === "direct"
    ? "uu-pill is-direct"
    : path === "relay"
      ? "uu-pill is-relay"
      : "uu-pill";
}

export const WorkspaceMobileTopbar = memo(function WorkspaceMobileTopbar({
  inert,
  locale,
  t,
  signalState,
  onLocaleChange,
}: {
  inert: boolean;
  locale: Locale;
  t: Messages;
  signalState: SignalConnectionState;
  onLocaleChange: (next: Locale) => void;
}) {
  return (
    <header inert={inert} className="uu-mobile-topbar">
      <div className="uu-mobile-brand">
        <div className="uu-brand-mark uu-mobile-mark" aria-hidden="true">
          <img src={appIcon} alt="" width={28} height={28} className="uu-brand-logo" />
        </div>
        <div>
          <div className="uu-mobile-title">NovaDesk</div>
          <div className="uu-mobile-sub">
            <span className={signalDotClass(signalState)} aria-hidden="true" />
            <span>{t.signalStatusBadge(signalState)}</span>
          </div>
        </div>
      </div>
      <div className="uu-lang-switch uu-mobile-lang" role="group" aria-label={t.langGroupAria}>
        <button
          type="button"
          className={locale === "zh-CN" ? "primary" : undefined}
          aria-pressed={locale === "zh-CN"}
          onClick={() => onLocaleChange("zh-CN")}
        >
          中
        </button>
        <button
          type="button"
          className={locale === "en-US" ? "primary" : undefined}
          aria-pressed={locale === "en-US"}
          onClick={() => onLocaleChange("en-US")}
        >
          EN
        </button>
      </div>
    </header>
  );
});

export const WorkspaceSidebar = memo(function WorkspaceSidebar({
  isDesktop,
  inert,
  compact,
  activeTab,
  hasLiveSession,
  locale,
  t,
  capabilities,
  localDeviceId,
  deviceFingerprint,
  hostAuth,
  onNavigateTab,
  onToggleCompact,
  onLocaleChange,
}: {
  isDesktop: boolean;
  inert: boolean;
  compact: boolean;
  activeTab: WorkspaceTab;
  hasLiveSession: boolean;
  locale: Locale;
  t: Messages;
  capabilities: DeviceCapabilities;
  localDeviceId: string;
  deviceFingerprint: string;
  hostAuth: HostAuthState;
  onNavigateTab: (tab: WorkspaceTab) => void;
  onToggleCompact: () => void;
  onLocaleChange: (next: Locale) => void;
}) {
  return (
    <aside aria-hidden={!isDesktop} inert={inert} className="uu-sidebar" aria-label={t.sidebarAria}>
      <div className="uu-brand">
        <div className="uu-brand-mark" aria-hidden="true">
          <img src={appIcon} alt="" width={34} height={34} className="uu-brand-logo" />
        </div>
        <div className="uu-brand-title">NovaDesk</div>
      </div>

      <nav className="uu-nav">
        {(
          [
            ["devices", MonitorSmartphone, t.navDevices],
            ["session", Monitor, t.navSession],
            ["logs", History, t.navLogs],
            ["settings", Settings, t.navSettings],
          ] as const
        ).map(([tab, Icon, label]) => (
          <button
            key={tab}
            type="button"
            className="uu-nav-item"
            aria-label={label}
            title={label}
            aria-current={activeTab === tab ? "page" : undefined}
            onClick={() => onNavigateTab(tab)}
          >
            <Icon size={19} />
            <span>{label}</span>
            {tab === "session" && hasLiveSession && <span className="uu-nav-live-dot" />}
          </button>
        ))}
      </nav>
      <div className="uu-sidebar-footer">
        <button
          className="collapse-nav icon-action"
          aria-label={compact ? t.wideNav : t.narrowNav}
          title={compact ? t.wideNav : t.narrowNav}
          onClick={onToggleCompact}
        >
          {compact ? (
            <PanelLeftOpen size={17} aria-hidden="true" />
          ) : (
            <PanelLeftClose size={17} aria-hidden="true" />
          )}
        </button>
        <details className="device-details">
          <summary>
            <Laptop size={18} />
            {t.platformBadge(capabilities.platform)}
          </summary>
          <div>{t.localDevice(localDeviceId)}</div>
          <div>
            {t.keyFingerprint} <code>{deviceFingerprint}</code>
          </div>
          <div>{t.controllerState(capabilities.can_control)}</div>
          <div>{t.hostState(capabilities.can_host)}</div>
          {isDesktop && hostAuth.unattended.enabled && (
            <div>
              {t.unattended} ·{" "}
              {hostAuth.unattended.allow_control ? t.controlMode : t.viewOnlyThisDeviceBtn}
            </div>
          )}
          {isDesktop && (
            <div>{hostAuth.require_password ? t.requirePwChip : t.allowPromptChip}</div>
          )}
        </details>
        <div className="uu-lang-switch" role="group" aria-label={t.langGroupAria}>
          <button
            type="button"
            className={locale === "zh-CN" ? "primary" : undefined}
            aria-pressed={locale === "zh-CN"}
            onClick={() => onLocaleChange("zh-CN")}
          >
            {t.langZh}
          </button>
          <button
            type="button"
            className={locale === "en-US" ? "primary" : undefined}
            aria-pressed={locale === "en-US"}
            onClick={() => onLocaleChange("en-US")}
          >
            {t.langEn}
          </button>
        </div>
      </div>
    </aside>
  );
});

export const WorkspaceHeader = memo(function WorkspaceHeader({
  isDesktop,
  activeTab,
  locale,
  t,
  signalState,
  signalUrl,
  connection,
  showPopupOverlay,
  onNavigateTab,
}: {
  isDesktop: boolean;
  activeTab: WorkspaceTab;
  locale: Locale;
  t: Messages;
  signalState: SignalConnectionState;
  signalUrl: string;
  connection: ConnectionStatus;
  showPopupOverlay: boolean;
  onNavigateTab: (tab: WorkspaceTab) => void;
}) {
  if (!isDesktop && activeTab === "devices") {
    return null;
  }
  const phone = phoneLabels[locale];
  const viewTitle =
    activeTab === "assist"
      ? phone.assist
      : activeTab === "library"
        ? phone.manage
        : activeTab === "devices"
          ? t.titleDevices
          : activeTab === "session"
            ? t.titleSession
            : activeTab === "settings"
              ? t.titleSettings
              : t.titleLogs;

  return (
    <header className="uu-header">
      {!isDesktop && (activeTab === "library" || activeTab === "logs") && (
        <button
          aria-label={phone.back}
          onClick={() => onNavigateTab(activeTab === "logs" ? "settings" : "devices")}
        >
          <ChevronLeft />
        </button>
      )}
      <div className="uu-header-title">
        <h1>{viewTitle}</h1>
      </div>
      <div className="uu-status-strip" aria-label={t.statusStripAria}>
        <span className="uu-pill uu-pill-desktop-only">
          <span className={signalDotClass(signalState)} aria-hidden="true" />
          <span>{t.signalStatusBadge(signalState)}</span>
        </span>
        <span className="uu-pill uu-pill-desktop-only tabular" title={signalUrl}>
          {formatSignalHost(signalUrl)}
        </span>
        {!showPopupOverlay && connection.path !== "disconnected" && (
          <span className={connectionPathPillClass(connection.path)}>
            {t.pathBadge(connection.path, connection.endpoint)}
          </span>
        )}
      </div>
    </header>
  );
});

export const WorkspaceBottomNav = memo(function WorkspaceBottomNav({
  isDesktop,
  inert,
  activeTab,
  hasLiveSession,
  session,
  locale,
  t,
  onNavigateTab,
  onShowRemoteWindow,
}: {
  isDesktop: boolean;
  inert: boolean;
  activeTab: WorkspaceTab;
  hasLiveSession: boolean;
  session: SessionState;
  locale: Locale;
  t: Messages;
  onNavigateTab: (tab: WorkspaceTab) => void;
  onShowRemoteWindow: () => void;
}) {
  const phone = phoneLabels[locale];
  if (!isDesktop) {
    return (
      <nav inert={inert} className="phone-nav" aria-label={t.mobileNavAria}>
        <button
          aria-current={activeTab === "devices" || activeTab === "library" ? "page" : undefined}
          onClick={() => onNavigateTab("devices")}
        >
          <MonitorSmartphone />
          {t.navDevices}
        </button>
        <button
          aria-current={activeTab === "assist" || activeTab === "session" ? "page" : undefined}
          onClick={() =>
            session.kind === "active"
              ? onShowRemoteWindow()
              : onNavigateTab(hasLiveSession ? "session" : "assist")
          }
        >
          <PanelsTopLeft />
          {session.kind === "active" ? t.resumeViewer : phone.assist}
        </button>
        <button
          aria-current={activeTab === "settings" || activeTab === "logs" ? "page" : undefined}
          onClick={() => onNavigateTab("settings")}
        >
          <UserRound />
          {phone.mine}
        </button>
      </nav>
    );
  }
  return (
    <nav inert={inert} className="uu-bottom-nav" aria-label={t.mobileNavAria}>
      <button
        type="button"
        className="uu-bottom-tab"
        aria-current={activeTab === "devices" ? "page" : undefined}
        onClick={() => onNavigateTab("devices")}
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
        onClick={() => onNavigateTab("session")}
      >
        <span className="uu-bottom-icon-pill">
          <span className="uu-bottom-icon-wrap" aria-hidden="true">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none">
              <path
                d="M5 12h14M13 6l6 6-6 6"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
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
        onClick={() => onNavigateTab("settings")}
      >
        <span className="uu-bottom-icon-pill">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <circle cx="12" cy="12" r="3" stroke="currentColor" strokeWidth="2" />
            <path
              d="M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1l2.1-2.1M17 7l2.1-2.1"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
            />
          </svg>
        </span>
        <span>{t.tabSettings}</span>
      </button>
      <button
        type="button"
        className="uu-bottom-tab"
        aria-current={activeTab === "logs" ? "page" : undefined}
        onClick={() => onNavigateTab("logs")}
      >
        <span className="uu-bottom-icon-pill">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path
              d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
            />
          </svg>
        </span>
        <span>{t.tabLogs}</span>
      </button>
    </nav>
  );
});
