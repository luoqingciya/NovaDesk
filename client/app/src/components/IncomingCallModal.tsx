import { useEffect, useRef } from "react";
import type { SessionScope } from "../types/session";

interface IncomingCallModalProps {
  open: boolean;
  sessionId: string;
  callerId: string;
  requestedScope: SessionScope;
  onAccept: (sessionId: string, scope: SessionScope) => void;
  onReject: (sessionId: string) => void;
}

export function IncomingCallModal({
  open,
  sessionId,
  callerId,
  requestedScope,
  onAccept,
  onReject,
}: IncomingCallModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);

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
      <h1 id="incoming-call-title">Incoming Remote Session Request</h1>
      <p>
        Peer <strong>{callerId}</strong> is requesting{" "}
        <strong>{requestedScope === "control" ? "Control" : "View-Only"}</strong>{" "}
        access (session <code>{sessionId}</code>).
      </p>
      <div className="actions">
        <button
          type="button"
          className="danger"
          autoFocus
          onClick={() => onReject(sessionId)}
        >
          Reject
        </button>
        <button
          type="button"
          onClick={() => onAccept(sessionId, "view_only")}
        >
          Accept View-Only
        </button>
        <button
          type="button"
          className="primary"
          disabled={requestedScope !== "control"}
          onClick={() => onAccept(sessionId, "control")}
        >
          Allow Control
        </button>
      </div>
    </dialog>
  );
}
