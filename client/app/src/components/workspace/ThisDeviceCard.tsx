import { Check, Copy, Eye, EyeOff, Monitor, RefreshCw, ShieldCheck } from "lucide-react";
import { memo, useState } from "react";
import type { ClientBridge } from "../../api/clientBridge";
import { useTemporaryFlag } from "../../hooks/useNotice";
import type { Messages } from "../../i18n";
import type { ClientSnapshot, HostAuthState } from "../../types/session";
import { formatGroupedDeviceId } from "../DeviceLibrary";

interface ThisDeviceCardProps {
  bridge: ClientBridge;
  localDeviceId: string;
  hostAuth: HostAuthState;
  t: Messages;
  onCopy: (text: string, onSuccess: () => void) => Promise<void>;
  onOpenSecuritySettings: () => void;
  onRunAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
}

export const ThisDeviceCard = memo(function ThisDeviceCard({
  bridge,
  localDeviceId,
  hostAuth,
  t,
  onCopy,
  onOpenSecuritySettings,
  onRunAction,
}: ThisDeviceCardProps) {
  const [showHostOtp, setShowHostOtp] = useState(false);
  const copiedId = useTemporaryFlag(1800);
  const copiedOtp = useTemporaryFlag(1800);
  const copiedBundle = useTemporaryFlag(1800);
  const refreshed = useTemporaryFlag(1500);

  return (
    <article className="access-card" aria-labelledby="this-device-heading">
      <div className="access-heading">
        <h2 id="this-device-heading">
          <Monitor />
          {t.thisDeviceHeading}
        </h2>
        <button
          type="button"
          className="icon-action"
          aria-label={t.configureAuthBtn}
          title={t.configureAuthBtn}
          onClick={onOpenSecuritySettings}
        >
          <ShieldCheck aria-hidden="true" />
        </button>
      </div>
      <div>
        <span className="field-label">{t.localIdEditLabel}</span>
        <div className="credential">
          <strong className="tabular">{formatGroupedDeviceId(localDeviceId)}</strong>
          <button
            className="icon-action"
            aria-label={copiedId.active ? t.copiedIdBtn : t.copyIdBtn}
            title={copiedId.active ? t.copiedIdBtn : t.copyIdBtn}
            onClick={() => void onCopy(localDeviceId, copiedId.trigger)}
          >
            {copiedId.active ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
          </button>
        </div>
      </div>
      <div>
        <span className="field-label">{t.otpLabel}</span>
        <div className="credential">
          {hostAuth.one_time_password_enabled ? (
            <>
              <code>{showHostOtp ? hostAuth.one_time_password : "••••••"}</code>
              <button
                className="icon-action"
                aria-pressed={showHostOtp}
                aria-label={`${showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn} ${t.otpLabel}`}
                title={`${showHostOtp ? t.hidePasswordBtn : t.showPasswordBtn} ${t.otpLabel}`}
                onClick={() => setShowHostOtp((v) => !v)}
              >
                {showHostOtp ? <EyeOff aria-hidden="true" /> : <Eye aria-hidden="true" />}
              </button>
              <button
                className="icon-action"
                aria-label={copiedOtp.active ? t.copiedPasswordBtn : t.copyPasswordBtn}
                title={copiedOtp.active ? t.copiedPasswordBtn : t.copyPasswordBtn}
                onClick={() => void onCopy(hostAuth.one_time_password, copiedOtp.trigger)}
              >
                {copiedOtp.active ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
              </button>
              <button
                className="icon-action"
                aria-label={t.refreshOtpBtn}
                title={t.refreshOtpBtn}
                onClick={() =>
                  void onRunAction(async () => {
                    const next = await bridge.refreshOneTimePassword();
                    copiedOtp.reset();
                    copiedBundle.reset();
                    refreshed.trigger();
                    return next;
                  })
                }
              >
                {refreshed.active ? <Check aria-hidden="true" /> : <RefreshCw aria-hidden="true" />}
              </button>
            </>
          ) : (
            t.otpDisabledLabel
          )}
        </div>
      </div>
      {hostAuth.one_time_password_enabled && (
        <button
          className="bundle"
          onClick={() =>
            void onCopy(
              `${formatGroupedDeviceId(localDeviceId)} (${hostAuth.one_time_password})`,
              copiedBundle.trigger,
            )
          }
        >
          {copiedBundle.active ? <Check /> : <Copy />}
          {copiedBundle.active ? t.copiedCredentialsBtn : t.copyCredentialsBtn}
        </button>
      )}
    </article>
  );
});
