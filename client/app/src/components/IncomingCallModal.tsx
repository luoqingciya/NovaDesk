import { useEffect, useRef } from "react";
import { MESSAGES, type Locale } from "../i18n";
import type { SessionScope } from "../types/session";

interface IncomingCallModalProps {
  open: boolean;
  locale: Locale;
  sessionId: string;
  callerId: string;
  requestedScope: SessionScope;
  onAccept: (sessionId: string, scope: SessionScope) => void;
  onReject: (sessionId: string) => void;
}

export function IncomingCallModal({
  open,
  locale,
  sessionId,
  callerId,
  requestedScope,
  onAccept,
  onReject,
}: IncomingCallModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const t = MESSAGES[locale];
  const body = t.incomingDialogBody(requestedScope);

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

  const handleClose = () => {
    const dialog = dialogRef.current;
    if (!dialog) {
      return;
    }
    const rv = dialog.returnValue;
    dialog.returnValue = "";
    if (open && (rv === "" || rv === "reject")) {
      onReject(sessionId);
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
      <div className="actions">
        <button
          type="button"
          className="danger"
          autoFocus
          onClick={() => onReject(sessionId)}
        >
          {t.rejectBtn}
        </button>
        <button
          type="button"
          onClick={() => onAccept(sessionId, "view_only")}
        >
          {t.acceptViewOnlyBtn}
        </button>
        <button
          type="button"
          className="primary"
          disabled={requestedScope !== "control"}
          onClick={() => onAccept(sessionId, "control")}
        >
          {t.allowControlBtn}
        </button>
      </div>
    </dialog>
  );
}
