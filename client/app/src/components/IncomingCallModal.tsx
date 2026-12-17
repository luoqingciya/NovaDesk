import { useEffect, useRef, useState } from "react";
import { MESSAGES, type Locale } from "../i18n";
import type { SessionScope } from "../types/session";

interface IncomingCallModalProps {
  open: boolean;
  locale: Locale;
  sessionId: string;
  callerId: string;
  requestedScope: SessionScope;
  busy?: boolean;
  onAccept: (sessionId: string, scope: SessionScope) => void | Promise<unknown>;
  onReject: (sessionId: string) => void | Promise<unknown>;
}

export function IncomingCallModal({
  open,
  locale,
  sessionId,
  callerId,
  requestedScope,
  busy = false,
  onAccept,
  onReject,
}: IncomingCallModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const isBusy = busy || submitting;
  const t = MESSAGES[locale];
  const body = t.incomingDialogBody(requestedScope);

  useEffect(() => {
    setSubmitting(false);
  }, [open, sessionId]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) {
      return;
    }
    if (open && !dialog.open) {
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open]);

  const triggerAction = (action: () => void | Promise<unknown>) => {
    if (isBusy) {
      return;
    }
    setSubmitting(true);
    Promise.resolve(action()).finally(() => {
      setSubmitting(false);
    });
  };

  const handleClose = () => {
    const dialog = dialogRef.current;
    if (!dialog) {
      return;
    }
    const rv = dialog.returnValue;
    dialog.returnValue = "";
    if (open && !isBusy && (rv === "" || rv === "reject")) {
      triggerAction(() => onReject(sessionId));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby="incoming-call-title"
      onClose={handleClose}
    >
      <h1 id="incoming-call-title">{t.incomingDialogTitle}</h1>
      <p>
        {body.prefix}
        <strong>{callerId}</strong>
        {body.middle}
        <strong>{body.scopeLabel}</strong>
        {body.suffix}
        <code>{sessionId}</code>
        {body.closing}
      </p>
      {submitting && (
        <p className="uu-device-sub" role="status">
          {t.authorizingShareText}
        </p>
      )}
      <div className="actions">
        <button
          type="button"
          className="danger"
          autoFocus
          disabled={isBusy}
          onClick={() => triggerAction(() => onReject(sessionId))}
        >
          {t.rejectBtn}
        </button>
        <button
          type="button"
          disabled={isBusy}
          onClick={() => triggerAction(() => onAccept(sessionId, "view_only"))}
        >
          {t.acceptViewOnlyBtn}
        </button>
        <button
          type="button"
          className="primary"
          disabled={isBusy || requestedScope !== "control"}
          onClick={() => triggerAction(() => onAccept(sessionId, "control"))}
        >
          {t.allowControlBtn}
        </button>
      </div>
    </dialog>
  );
}
