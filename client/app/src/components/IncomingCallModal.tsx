import { memo, useEffect, useRef, useState, type SyntheticEvent } from "react";
import { MESSAGES, type Locale } from "../i18n";
import type { SessionScope } from "../types/session";

let cachedDisplayTransitionSupport: boolean | undefined;

function canTransitionDisplay(): boolean {
  if (cachedDisplayTransitionSupport !== undefined) {
    return cachedDisplayTransitionSupport;
  }
  if (
    typeof window === "undefined" ||
    typeof document === "undefined" ||
    !window.CSS?.supports?.("transition-behavior", "allow-discrete") ||
    !document.body
  ) {
    return false;
  }
  const probe = document.createElement("div");
  probe.style.cssText =
    "transition: display 1s allow-discrete !important; display: block;";
  document.body.appendChild(probe);
  void getComputedStyle(probe).display;
  probe.style.display = "none";
  cachedDisplayTransitionSupport = getComputedStyle(probe).display === "block";
  probe.remove();
  return cachedDisplayTransitionSupport;
}

function supportsTopLayerExit(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean(window.CSS?.supports?.("overlay", "auto")) &&
    canTransitionDisplay()
  );
}

async function closeTopLayerDialog(dialog: HTMLDialogElement): Promise<void> {
  if (!dialog.open) {
    dialog.removeAttribute("data-closing");
    return;
  }
  if (!supportsTopLayerExit() && typeof dialog.getAnimations === "function") {
    dialog.setAttribute("data-closing", "");
    const animations = dialog.getAnimations({ subtree: true });
    if (animations.length > 0) {
      await Promise.race([
        Promise.allSettled(animations.map((a) => a.finished)),
        new Promise<void>((resolve) => setTimeout(resolve, 260)),
      ]);
    }
    if (!dialog.hasAttribute("data-closing")) {
      return;
    }
    dialog.removeAttribute("data-closing");
  }
  if (dialog.open) {
    dialog.close();
  }
}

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

export const IncomingCallModal = memo(function IncomingCallModal({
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
  const [submittingAction, setSubmittingAction] = useState<"accept" | "reject" | null>(null);
  const isBusy = busy || submittingAction !== null;
  const t = MESSAGES[locale];
  const body = t.incomingDialogBody(requestedScope);

  useEffect(() => {
    setSubmittingAction(null);
  }, [open, sessionId]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) {
      return;
    }
    if (open) {
      dialog.removeAttribute("data-closing");
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      void closeTopLayerDialog(dialog);
    }
  }, [open]);

  const triggerAction = (kind: "accept" | "reject", action: () => void | Promise<unknown>) => {
    if (isBusy) {
      return;
    }
    setSubmittingAction(kind);
    Promise.resolve(action()).finally(() => {
      setSubmittingAction(null);
    });
  };

  const handleClose = () => {
    const dialog = dialogRef.current;
    if (!dialog) {
      return;
    }
    const rv = dialog.returnValue;
    dialog.returnValue = "";
    dialog.removeAttribute("data-closing");
    if (open && !isBusy && (rv === "" || rv === "reject")) {
      triggerAction("reject", () => onReject(sessionId));
    }
  };

  const handleCancel = (e: SyntheticEvent<HTMLDialogElement>) => {
    e.preventDefault();
    if (!isBusy) {
      triggerAction("reject", () => onReject(sessionId));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      className="uu-incoming-dialog"
      aria-labelledby="incoming-call-title"
      onClose={handleClose}
      onCancel={handleCancel}
    >
      <div className="uu-dialog-head">
        <span className="uu-dialog-badge" aria-hidden="true">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none">
            <rect
              x="2"
              y="4"
              width="20"
              height="13"
              rx="2"
              stroke="currentColor"
              strokeWidth="2"
            />
            <path
              d="M8 21h8M12 8v5M9.5 10.5 12 8l2.5 2.5"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </span>
        <h1 id="incoming-call-title">{t.incomingDialogTitle}</h1>
      </div>
      <p>
        {body.prefix}
        <strong>{callerId}</strong>
        {body.middle}
        <strong>{body.scopeLabel}</strong>
        {body.suffix}
        <code>{sessionId}</code>
        {body.closing}
      </p>
      {submittingAction === "accept" && (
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
          onClick={() => triggerAction("reject", () => onReject(sessionId))}
        >
          {t.rejectBtn}
        </button>
        <button
          type="button"
          disabled={isBusy}
          onClick={() => triggerAction("accept", () => onAccept(sessionId, "view_only"))}
        >
          {t.acceptViewOnlyBtn}
        </button>
        <button
          type="button"
          className="primary"
          disabled={isBusy || requestedScope !== "control"}
          onClick={() => triggerAction("accept", () => onAccept(sessionId, "control"))}
        >
          {t.allowControlBtn}
        </button>
      </div>
    </dialog>
  );
});
