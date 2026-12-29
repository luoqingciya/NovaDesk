import { History, Sun } from "lucide-react";
import { memo, useEffect, useState, type FormEvent } from "react";
import type {
  ClientBridge,
  PresenceServiceStatus,
  WaylandPortalStatus,
} from "../../api/clientBridge";
import { useTemporaryFlag } from "../../hooks/useNotice";
import type { Locale, Messages } from "../../i18n";
import type { ClientSnapshot, Unattended } from "../../types/session";
import { formatGroupedDeviceId } from "../DeviceLibrary";
import { SystemLoginSettings } from "../SystemLogin";
import type { Theme } from "../useAppearance";

export type SettingsSubTab = "all" | "general" | "security" | "network";

interface SettingsViewProps {
  bridge: ClientBridge;
  snapshot: ClientSnapshot;
  locale: Locale;
  t: Messages;
  isDesktop: boolean;
  theme: Theme;
  subTab: SettingsSubTab;
  onChangeSubTab: (tab: SettingsSubTab) => void;
  onChangeTheme: (next: Theme) => void;
  onLocaleChange: (next: Locale) => void;
  onOpenLogs: () => void;
  onCopy: (text: string, onSuccess: () => void) => Promise<void>;
  onNotify: (msg: string) => void;
  onError: (msg: string) => void;
  onRunAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
}

export const SettingsView = memo(function SettingsView({
  bridge,
  snapshot,
  locale,
  t,
  isDesktop,
  theme,
  subTab,
  onChangeSubTab,
  onChangeTheme,
  onLocaleChange,
  onOpenLogs,
  onCopy,
  onNotify,
  onError,
  onRunAction,
}: SettingsViewProps) {
  const { capabilities } = snapshot;
  const [startup, setStartup] = useState<boolean | null>(null);
  const [presenceStatus, setPresenceStatus] = useState<PresenceServiceStatus>("unavailable");
  const [waylandStatus, setWaylandStatus] = useState<WaylandPortalStatus | null>(null);
  const [policyDraft, setPolicyDraft] = useState<Unattended | null>(null);
  const [otpEnabledDraft, setOtpEnabledDraft] = useState<boolean | null>(null);
  const [requirePwDraft, setRequirePwDraft] = useState<boolean | null>(null);
  const [permanentPwInput, setPermanentPwInput] = useState("");
  const [showPermanentPwInput, setShowPermanentPwInput] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const [saving, setSaving] = useState(false);
  const [serverUrlInput, setServerUrlInput] = useState(snapshot.signal_url);
  const [localIdInput, setLocalIdInput] = useState(snapshot.local_device_id);
  const copiedId = useTemporaryFlag(1800);

  // Lazily probe host system services only when Settings mounts so cold startup
  // and `?view=remote` never spawn PowerShell / systemctl / D-Bus subprocesses.
  useEffect(() => {
    if (!capabilities.can_host) return;
    let active = true;
    void bridge
      .loginStartup()
      .then((val) => {
        if (active) setStartup(val);
      })
      .catch((err) => {
        if (active) onError(String(err));
      });
    void bridge
      .presenceServiceStatus()
      .then((val) => {
        if (active) setPresenceStatus(val);
      })
      .catch(() => {
        if (active) setPresenceStatus("unavailable");
      });
    void bridge
      .waylandPortalStatus()
      .then((val) => {
        if (active) setWaylandStatus(val);
      })
      .catch(() => {
        if (active) setWaylandStatus(null);
      });
    return () => {
      active = false;
    };
  }, [bridge, capabilities.can_host, onError]);

  const setSettingsSubTab = (tab: SettingsSubTab) => {
    setShowPermanentPwInput(false);
    setConfirmClear(false);
    onChangeSubTab(tab);
  };

  const networkDirty =
    serverUrlInput !== snapshot.signal_url || localIdInput !== snapshot.local_device_id;
  const policy = policyDraft ?? snapshot.host_auth.unattended;
  const effectiveOtpEnabled = otpEnabledDraft ?? snapshot.host_auth.one_time_password_enabled;
  const effectiveRequirePw = requirePwDraft ?? snapshot.host_auth.require_password;
  const securityDirty =
    policyDraft !== null ||
    effectiveOtpEnabled !== snapshot.host_auth.one_time_password_enabled ||
    effectiveRequirePw !== snapshot.host_auth.require_password ||
    !!permanentPwInput;

  const saveSettings = (fn: () => Promise<ClientSnapshot>) => {
    if (saving) return;
    setSaving(true);
    void onRunAction(async () => {
      const next = await fn();
      onNotify(t.savedNotice);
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

  return (
    <div className="uu-settings-shell">
      {!isDesktop && (
        <div className="phone-account">
          <button onClick={onOpenLogs}>
            <History size={17} />
            {t.navLogs}
          </button>
          <button onClick={() => onLocaleChange(locale === "zh-CN" ? "en-US" : "zh-CN")}>
            {locale === "zh-CN" ? t.langEn : t.langZh}
          </button>
        </div>
      )}
      <div className="uu-underline-tabs" role="tablist" aria-label={t.navSettings}>
        <button
          type="button"
          role="tab"
          className={`uu-underline-tab${subTab === "all" ? " is-active" : ""}`}
          aria-selected={subTab === "all"}
          onClick={() => setSettingsSubTab("all")}
        >
          {t.settingsTabAll}
        </button>
        <button
          type="button"
          role="tab"
          className={`uu-underline-tab${subTab === "general" ? " is-active" : ""}`}
          aria-selected={subTab === "general"}
          onClick={() => setSettingsSubTab("general")}
        >
          {t.settingsTabGeneral}
        </button>
        {isDesktop && (
          <button
            type="button"
            role="tab"
            className={`uu-underline-tab${subTab === "security" ? " is-active" : ""}`}
            aria-selected={subTab === "security"}
            onClick={() => setSettingsSubTab("security")}
          >
            {t.settingsTabSecurity}
            {securityDirty && <span className="unsaved-dot" title={t.unsaved} />}
          </button>
        )}
        <button
          type="button"
          role="tab"
          className={`uu-underline-tab${subTab === "network" ? " is-active" : ""}`}
          aria-selected={subTab === "network"}
          onClick={() => setSettingsSubTab("network")}
        >
          {t.settingsTabNetwork}
          {networkDirty && <span className="unsaved-dot" title={t.unsaved} />}
        </button>
      </div>

      <div className="uu-settings-stack">
        {(subTab === "all" || subTab === "general") && (
          <section className="uu-tiered-card" aria-labelledby="general-settings-heading">
            <div className="uu-tiered-head">
              <h2 id="general-settings-heading">{t.generalAppInfoTitle}</h2>
              <span className="uu-pill tabular">{t.brandSubtitle}</span>
            </div>
            <div className="uu-setting-list">
              <div className="uu-setting-row">
                <div className="uu-setting-row-main">
                  <span className="uu-setting-row-icon">
                    <Sun size={18} />
                  </span>
                  <span className="uu-setting-title">{t.theme}</span>
                </div>
                <div className="uu-segmented" role="group" aria-label={t.theme}>
                  {(["system", "light", "dark"] as const).map((value) => (
                    <button
                      key={value}
                      aria-pressed={theme === value}
                      className={theme === value ? "primary" : undefined}
                      onClick={() => onChangeTheme(value)}
                    >
                      {t[value]}
                    </button>
                  ))}
                </div>
              </div>
              {isDesktop && (
                <>
                  <label className="uu-setting-row">
                    <span className="uu-setting-title">{t.loginStartup}</span>
                    <input
                      type="checkbox"
                      className="uu-switch"
                      checked={startup ?? false}
                      disabled={saving || startup === null}
                      onChange={(e) => {
                        setSaving(true);
                        void bridge
                          .loginStartup(e.target.checked)
                          .then(setStartup)
                          .catch((err) => onError(String(err)))
                          .finally(() => setSaving(false));
                      }}
                    />
                  </label>
                  <label className="uu-setting-row">
                    <span className="uu-setting-title">{t.startMinimized}</span>
                    <input
                      type="checkbox"
                      className="uu-switch"
                      checked={snapshot.start_minimized ?? false}
                      disabled={saving}
                      onChange={(e) =>
                        void onRunAction(() => bridge.setStartMinimized(e.target.checked))
                      }
                    />
                  </label>
                  <div className="uu-setting-row">
                    <div className="uu-setting-row-main">
                      <span className="uu-setting-row-icon" aria-hidden="true">
                        <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                          <rect
                            x="3"
                            y="5"
                            width="18"
                            height="14"
                            rx="2"
                            stroke="currentColor"
                            strokeWidth="1.8"
                          />
                          <path d="M3 15h18" stroke="currentColor" strokeWidth="1.8" />
                          <path
                            d="M12 8v4m0 0-2-2m2 2 2-2"
                            stroke="currentColor"
                            strokeWidth="1.8"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          />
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
                          void onRunAction(() => bridge.setCloseToTray(e.target.checked))
                        }
                      />
                    </div>
                  </div>

                  <div className="uu-setting-row">
                    <div className="uu-setting-row-main">
                      <span className="uu-setting-row-icon" aria-hidden="true">
                        <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                          <rect
                            x="4"
                            y="6"
                            width="16"
                            height="12"
                            rx="2"
                            stroke="currentColor"
                            strokeWidth="1.8"
                          />
                          <path
                            d="M9 14h6"
                            stroke="currentColor"
                            strokeWidth="1.8"
                            strokeLinecap="round"
                          />
                        </svg>
                      </span>
                      <div className="uu-setting-row-label">
                        <div className="uu-setting-title">{t.trayTitle}</div>
                      </div>
                    </div>
                    <div className="uu-setting-control">
                      <button type="button" onClick={() => void bridge.hideToTray()}>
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
                      <rect
                        x="3"
                        y="4"
                        width="18"
                        height="13"
                        rx="2"
                        stroke="currentColor"
                        strokeWidth="1.8"
                      />
                      <path
                        d="M8 20h8"
                        stroke="currentColor"
                        strokeWidth="1.8"
                        strokeLinecap="round"
                      />
                    </svg>
                  </span>
                  <div className="uu-setting-row-label">
                    <div className="uu-setting-title">{t.platformBadge(capabilities.platform)}</div>
                    {!isDesktop && (
                      <div className="uu-device-sub">{t.localDevice(snapshot.local_device_id)}</div>
                    )}
                    <div className="uu-device-sub">
                      {t.controllerState(capabilities.can_control)} ·{" "}
                      {t.hostState(capabilities.can_host)}
                    </div>
                  </div>
                </div>
                {!isDesktop && (
                  <button
                    onClick={() => void onCopy(snapshot.local_device_id, copiedId.trigger)}
                  >
                    {copiedId.active ? t.copiedIdBtn : t.copyIdBtn}
                  </button>
                )}
              </div>
            </div>
          </section>
        )}

        {isDesktop && (subTab === "all" || subTab === "security") && (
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
                  <label htmlFor="unattended" className="uu-setting-title">
                    {t.unattended}
                  </label>
                  <span className="uu-device-sub">{t.unattendedHelp}</span>
                </div>
                <input
                  id="unattended"
                  type="checkbox"
                  className="uu-switch"
                  disabled={saving}
                  checked={policy.enabled}
                  onChange={(e) => setPolicyDraft({ ...policy, enabled: e.target.checked })}
                />
              </div>
              {policy.enabled && (
                <>
                  <label className="uu-setting-row">
                    <span className="uu-setting-title">{t.autoControl}</span>
                    <input
                      type="checkbox"
                      className="uu-switch"
                      disabled={saving}
                      checked={policy.allow_control}
                      onChange={(e) =>
                        setPolicyDraft({ ...policy, allow_control: e.target.checked })
                      }
                    />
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
                      {effectiveRequirePw &&
                        !snapshot.host_auth.has_permanent_password &&
                        !permanentPwInput.trim() && (
                          <span className="uu-device-sub" role="alert">
                            {t.unattendedRequirePwNoPermWarn}
                          </span>
                        )}
                      {!effectiveRequirePw &&
                        !snapshot.host_auth.has_permanent_password &&
                        !permanentPwInput.trim() &&
                        Object.keys(policy.trusted).length === 0 && (
                          <span className="uu-device-sub" role="alert">
                            {t.unattendedNoCredentialWarn}
                          </span>
                        )}
                    </div>
                    <div className="actions">
                      <button
                        type="button"
                        onClick={() => {
                          void bridge
                            .presenceServiceStatus()
                            .then(setPresenceStatus)
                            .catch(() => setPresenceStatus("unavailable"));
                          void bridge
                            .waylandPortalStatus()
                            .then(setWaylandStatus)
                            .catch(() => setWaylandStatus(null));
                        }}
                      >
                        {t.presenceRefreshBtn}
                      </button>
                    </div>
                  </div>
                </>
              )}
              {waylandStatus?.is_wayland && (
                <div className="uu-setting-row uu-setting-row-stackable">
                  <div className="uu-setting-row-label">
                    <strong className="uu-setting-title">{t.waylandPortalTitle}</strong>
                    <span className="uu-device-sub">
                      {t.controlMode}:{" "}
                      {waylandStatus.control_token_saved
                        ? t.waylandTokenReady
                        : t.waylandTokenMissing}
                      {" · "}
                      {t.requestViewOnlyBtn}:{" "}
                      {waylandStatus.view_token_saved ? t.waylandTokenReady : t.waylandTokenMissing}
                    </span>
                  </div>
                  <div className="actions">
                    <button
                      type="button"
                      disabled={saving}
                      onClick={() => {
                        setSaving(true);
                        void bridge
                          .preauthorizeWayland("control")
                          .then(setWaylandStatus)
                          .catch((err) => onError(String(err)))
                          .finally(() => setSaving(false));
                      }}
                    >
                      {t.waylandPreauthControlBtn}
                    </button>
                    <button
                      type="button"
                      disabled={saving}
                      onClick={() => {
                        setSaving(true);
                        void bridge
                          .preauthorizeWayland("view_only")
                          .then(setWaylandStatus)
                          .catch((err) => onError(String(err)))
                          .finally(() => setSaving(false));
                      }}
                    >
                      {t.waylandPreauthViewBtn}
                    </button>
                    {(waylandStatus.control_token_saved || waylandStatus.view_token_saved) && (
                      <button
                        type="button"
                        disabled={saving}
                        onClick={() => {
                          setSaving(true);
                          void bridge
                            .clearWaylandTokens()
                            .then(setWaylandStatus)
                            .catch((err) => onError(String(err)))
                            .finally(() => setSaving(false));
                        }}
                      >
                        {t.waylandClearTokensBtn}
                      </button>
                    )}
                  </div>
                </div>
              )}
              {(policy.enabled || Object.keys(policy.trusted).length > 0) && (
                <div className="uu-setting-row">
                  <div className="uu-setting-row-label">
                    <strong className="uu-setting-title">{t.trustedPeers}</strong>
                    <span className="uu-device-sub">
                      {effectiveRequirePw ? t.trustDisabled : t.trustedHelp}
                    </span>
                    {Object.entries({ ...snapshot.host_auth.known_peers, ...policy.trusted }).map(
                      ([id, pin]) => {
                        const alias = snapshot.saved_devices.find((d) => d.id === id)?.alias;
                        return (
                          <label key={id} title={pin}>
                            <input
                              type="checkbox"
                              checked={policy.trusted[id] === pin}
                              disabled={
                                saving ||
                                ((!policy.enabled || effectiveRequirePw) && !policy.trusted[id])
                              }
                              onChange={(e) => {
                                const trusted = { ...policy.trusted };
                                if (e.target.checked) trusted[id] = pin;
                                else delete trusted[id];
                                setPolicyDraft({ ...policy, trusted });
                              }}
                            />
                            {alias && alias !== id ? `${alias} · ` : ""}
                            {formatGroupedDeviceId(id)} ·{" "}
                            <code>
                              {pin.slice(0, 16).toUpperCase().match(/.{4}/g)?.join("-")}
                            </code>
                          </label>
                        );
                      },
                    )}
                  </div>
                </div>
              )}
              <div className="uu-setting-row">
                <div className="uu-setting-row-main">
                  <span className="uu-setting-row-icon" aria-hidden="true">
                    <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                      <rect
                        x="4"
                        y="10"
                        width="16"
                        height="10"
                        rx="2"
                        stroke="currentColor"
                        strokeWidth="1.8"
                      />
                      <path
                        d="M8 10V7a4 4 0 1 1 8 0v3"
                        stroke="currentColor"
                        strokeWidth="1.8"
                        strokeLinecap="round"
                      />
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
                    id="otp-switch"
                    disabled={saving}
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
                      <path
                        d="M12 3l7 3v5c0 4.5-3 8.2-7 9.5C8 19.2 5 15.5 5 11V6l7-3Z"
                        stroke="currentColor"
                        strokeWidth="1.8"
                        strokeLinejoin="round"
                      />
                      <path
                        d="M9.5 12.2 11.3 14l3.5-3.8"
                        stroke="currentColor"
                        strokeWidth="1.8"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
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
                    id="require-pw-switch"
                    disabled={saving}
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
                      <path
                        d="M11.5 11.5 20 3M17 6l2.5 2.5"
                        stroke="currentColor"
                        strokeWidth="1.8"
                        strokeLinecap="round"
                      />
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
                      value={permanentPwInput}
                      disabled={saving}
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
                        <button
                          type="button"
                          disabled={saving}
                          onClick={() => {
                            setPermanentPwInput("");
                            setShowPermanentPwInput(false);
                            setPolicyDraft(null);
                            setOtpEnabledDraft(null);
                            setRequirePwDraft(null);
                          }}
                        >
                          {t.discard}
                        </button>
                      </>
                    )}
                    <button type="submit" className="primary" disabled={saving}>
                      {t.saveAuthConfigBtn}
                    </button>
                    {snapshot.host_auth.has_permanent_password &&
                      (confirmClear ? (
                        <>
                          <button type="button" onClick={() => setConfirmClear(false)}>
                            {t.cancel}
                          </button>
                          <button
                            type="button"
                            className="danger"
                            disabled={saving}
                            onClick={() => {
                              setConfirmClear(false);
                              saveSettings(() =>
                                bridge.updateHostAuthConfig({
                                  oneTimePasswordEnabled:
                                    snapshot.host_auth.one_time_password_enabled,
                                  requirePassword: snapshot.host_auth.require_password,
                                  clearPermanentPassword: true,
                                }),
                              );
                            }}
                          >
                            {t.removePassword}
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="danger"
                          disabled={saving}
                          onClick={() => setConfirmClear(true)}
                        >
                          {t.clearPermanentPwBtn}
                        </button>
                      ))}
                  </div>
                </div>
              </div>
            </form>
          </section>
        )}

        {isDesktop && (subTab === "all" || subTab === "security") && (
          <SystemLoginSettings
            bridge={bridge}
            locale={locale}
            windows={capabilities.platform === "windows"}
          />
        )}

        {(subTab === "all" || subTab === "network") && (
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
                      id="signal-url-input"
                      disabled={saving}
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
                      disabled={saving}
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
                        <button
                          type="button"
                          disabled={saving}
                          onClick={() => {
                            setServerUrlInput(snapshot.signal_url);
                            setLocalIdInput(snapshot.local_device_id);
                          }}
                        >
                          {t.discard}
                        </button>
                      </>
                    )}
                    <button type="submit" className="primary" disabled={saving}>
                      {t.saveReconnectBtn}
                    </button>
                    <button
                      type="button"
                      disabled={saving || networkDirty}
                      onClick={() => void onRunAction(() => bridge.reconnectSignal())}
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
  );
});
