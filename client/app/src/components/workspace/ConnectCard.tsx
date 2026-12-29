import { ArrowRight, Eye, EyeOff, LoaderCircle, MousePointer2 } from "lucide-react";
import { memo, useState, type FormEvent } from "react";
import { parseSharedCredentials } from "../../api/validators";
import type { Locale, Messages } from "../../i18n";
import type { SessionScope } from "../../types/session";
import { phoneLabels } from "../MobileDevices";

interface ConnectCardProps {
  isDesktop: boolean;
  isIdle: boolean;
  online: boolean;
  calling: boolean;
  locale: Locale;
  t: Messages;
  peerIdInput: string;
  currentId: string;
  peerPasswordInput: string;
  scope: SessionScope;
  onChangePeer: (id: string) => void;
  onChangePassword: (pw: string) => void;
  onChangeScope: (scope: SessionScope) => void;
  onSubmit: (e: FormEvent) => void;
  onNotify: (msg: string) => void;
  onOpenLibrary: (recent?: boolean) => void;
}

export const ConnectCard = memo(function ConnectCard({
  isDesktop,
  isIdle,
  online,
  calling,
  locale,
  t,
  peerIdInput,
  currentId,
  peerPasswordInput,
  scope,
  onChangePeer,
  onChangePassword,
  onChangeScope,
  onSubmit,
  onNotify,
  onOpenLibrary,
}: ConnectCardProps) {
  const [showPeerPassword, setShowPeerPassword] = useState(false);
  const phone = phoneLabels[locale];

  return (
    <article className="uu-tiered-card uu-connect-card" aria-labelledby="connect-heading">
      <div className="uu-tiered-head">
        <h2 id="connect-heading">
          {isDesktop ? (
            <>
              <MousePointer2 />
              {t.connectHeading}
            </>
          ) : (
            phone.partner
          )}
        </h2>
        {!isDesktop && <p>{phone.help}</p>}
      </div>
      <div className="uu-tiered-body">
        <form className="uu-connect-form" aria-labelledby="connect-heading" onSubmit={onSubmit}>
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
                onChange={(e) => {
                  const nextVal = e.target.value;
                  if (nextVal.replace(/\s/g, "") !== currentId) {
                    setShowPeerPassword(false);
                  }
                  onChangePeer(nextVal);
                }}
                placeholder={isDesktop ? t.pasteHint : phone.placeholder}
                onPaste={(e) => {
                  const parsed = parseSharedCredentials(e.clipboardData.getData("text/plain"));
                  if (!parsed) return;
                  e.preventDefault();
                  onChangePeer(parsed.id);
                  setShowPeerPassword(false);
                  onChangePassword(parsed.password);
                  onNotify(t.pasted);
                }}
                disabled={!isIdle}
              />
            </div>
            {(isDesktop || currentId || peerPasswordInput) && (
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
                    onChange={(e) => onChangePassword(e.target.value)}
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
            )}
          </div>
          <div className="actions uu-connect-actions">
            {(isDesktop || currentId) && (
              <select
                aria-label={t.mode}
                value={scope}
                disabled={!isIdle}
                onChange={(e) => onChangeScope(e.target.value as SessionScope)}
              >
                <option value="control">{t.controlMode}</option>
                <option value="view_only">{t.requestViewOnlyBtn}</option>
              </select>
            )}
            <button
              type="submit"
              className="primary"
              disabled={!isIdle || !online || (!isDesktop && !currentId)}
            >
              {calling
                ? t.waiting
                : scope === "control"
                  ? isDesktop
                    ? t.requestControlBtn
                    : phone.start
                  : isDesktop
                    ? t.requestViewOnlyBtn
                    : phone.watch}
              {calling ? <LoaderCircle className="spinner" /> : isDesktop && <ArrowRight />}
            </button>
          </div>
        </form>
        {!isDesktop && (
          <div className="assist-links">
            <button onClick={() => onOpenLibrary(true)}>{t.recent}</button>
            <button onClick={() => onOpenLibrary(false)}>{phone.saved}</button>
          </div>
        )}
      </div>
    </article>
  );
});
