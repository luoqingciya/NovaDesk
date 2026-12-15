import { useEffect, useState, type FormEvent } from "react";
import { createClientBridge, type ClientBridge } from "./api/clientBridge";
import { IncomingCallModal } from "./components/IncomingCallModal";
import type { ClientSnapshot, SessionScope } from "./types/session";

interface AppProps {
  bridge?: ClientBridge;
}

export function App({ bridge: providedBridge }: AppProps) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  const [snapshot, setSnapshot] = useState<ClientSnapshot | null>(null);
  const [peerIdInput, setPeerIdInput] = useState("win-host-01");
  const [simCallerInput, setSimCallerInput] = useState("android-ctrl-02");
  const [simScope, setSimScope] = useState<SessionScope>("control");
  const [softKeyText, setSoftKeyText] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let mounted = true;
    let unsubscribe: (() => void) | undefined;

    bridge
      .getSnapshot()
      .then((snap) => {
        if (mounted) {
          setSnapshot(snap);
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
          setSnapshot(snap);
        }
      })
      .then((unsub) => {
        unsubscribe = unsub;
      })
      .catch(() => {});

    return () => {
      mounted = false;
      unsubscribe?.();
    };
  }, [bridge]);

  const runAction = async (fn: () => Promise<ClientSnapshot>) => {
    setError(null);
    try {
      const next = await fn();
      setSnapshot(next);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  if (!snapshot) {
    return (
      <main className="app-shell">
        <p>Loading NovaDesk client...</p>
      </main>
    );
  }

  const { session, capabilities } = snapshot;
  const isIdle = session.kind === "idle";
  const isIncoming = session.kind === "incoming";

  const handleCallSubmit = (e: FormEvent, scope: SessionScope) => {
    e.preventDefault();
    void runAction(() => bridge.startCall(peerIdInput, scope));
  };

  return (
    <main className="app-shell">
      <header className="topbar">
        <div>
          <h1>NovaDesk M1 Client</h1>
          <small>
            Local Device: {snapshot.local_device_id} · Key:{" "}
            <code>{snapshot.device_fingerprint}</code>
          </small>
        </div>
        <div className="badge-row" aria-label="Device capabilities">
          <span className="badge">Platform: {capabilities.platform}</span>
          <span className="badge">
            {snapshot.online ? "Status: Online" : "Status: Offline"}
          </span>
          <span className="badge">Path: {snapshot.connection.path}</span>
          <span className="badge">
            {capabilities.can_control ? "Controller: Enabled" : "Controller: Disabled"}
          </span>
          <span className="badge">
            {capabilities.can_host ? "Host: Enabled" : "Host: Controller-Only"}
          </span>
        </div>
      </header>

      {error && (
        <div className="error-banner" role="alert">
          {error}
        </div>
      )}

      <div className="grid-two">
        <section className="card" aria-labelledby="connect-heading">
          <h2 id="connect-heading">Connect to Remote Device</h2>
          <form
            className="field"
            onSubmit={(e) => handleCallSubmit(e, "view_only")}
          >
            <label htmlFor="peer-id-input">Remote Device ID</label>
            <input
              id="peer-id-input"
              type="text"
              value={peerIdInput}
              onChange={(e) => setPeerIdInput(e.target.value)}
              placeholder="e.g. win-host-01"
              disabled={!isIdle}
            />
            <div className="actions">
              <button type="submit" disabled={!isIdle}>
                Request View-Only
              </button>
              <button
                type="button"
                className="primary"
                disabled={!isIdle}
                onClick={() => void runAction(() => bridge.startCall(peerIdInput, "control"))}
              >
                Request Control
              </button>
            </div>
          </form>
        </section>

        <section className="card" aria-labelledby="session-heading">
          <h2 id="session-heading">Session Status</h2>
          {session.kind === "idle" && (
            <div className="viewport-placeholder">
              Idle — ready to initiate or receive a 1:1 session.
            </div>
          )}
          {session.kind === "calling" && (
            <>
              <p>
                Calling <strong>{session.peer_id}</strong> ({session.requested_scope})...
              </p>
              <div className="actions">
                <button
                  type="button"
                  onClick={() => void runAction(() => bridge.simulateRemoteAccept("view_only"))}
                >
                  Simulate Peer Accept (View)
                </button>
                <button
                  type="button"
                  disabled={session.requested_scope !== "control"}
                  onClick={() => void runAction(() => bridge.simulateRemoteAccept("control"))}
                >
                  Simulate Peer Accept (Control)
                </button>
                <button
                  type="button"
                  className="danger"
                  onClick={() => void runAction(() => bridge.simulateRemoteReject())}
                >
                  Simulate Peer Reject
                </button>
                <button
                  type="button"
                  onClick={() => void runAction(() => bridge.endSession("user_ended"))}
                >
                  Cancel Call
                </button>
              </div>
            </>
          )}
          {session.kind === "incoming" && (
            <div className="viewport-placeholder">
              Incoming request from {session.peer_id} awaiting decision...
            </div>
          )}
          {session.kind === "active" && (
            <>
              <div className="badge-row">
                <span className="badge">Session: {session.session_id}</span>
                <span className="badge">Peer: {session.peer_id}</span>
                <span className="badge">Role: {session.role}</span>
                <span className="badge">Scope: {session.granted_scope}</span>
                <span className="badge">
                  Input: {session.input_enabled ? "Authorized" : "Blocked"}
                </span>
                <span className="badge">Scale: {snapshot.scale_mode}</span>
                <span className="badge">
                  Orientation: {snapshot.mobile.orientation}
                </span>
                <span className="badge">
                  Zoom: {snapshot.mobile.zoom.toFixed(1)}x
                </span>
                <span className="badge">
                  Lifecycle: {snapshot.mobile.lifecycle}
                </span>
                {snapshot.connection.endpoint && (
                  <span className="badge">
                    Endpoint: {snapshot.connection.endpoint}
                  </span>
                )}
                {snapshot.connection.short_auth_code && (
                  <span className="badge">
                    SAS: {snapshot.connection.short_auth_code}
                  </span>
                )}
                {snapshot.connection.rtt_ms !== null && (
                  <span className="badge">RTT: {snapshot.connection.rtt_ms}ms</span>
                )}
              </div>
              {snapshot.connection.fallback_reason && (
                <div className="error-banner" role="status">
                  Fallback Reason: {snapshot.connection.fallback_reason}
                </div>
              )}
              <div className="actions" aria-label="Connection path">
                <button
                  type="button"
                  className={snapshot.connection.path === "direct" ? "primary" : undefined}
                  onClick={() => void runAction(() => bridge.switchConnectionPath("direct"))}
                >
                  Use Direct (LAN)
                </button>
                <button
                  type="button"
                  className={snapshot.connection.path === "relay" ? "primary" : undefined}
                  onClick={() =>
                    void runAction(() =>
                      bridge.switchConnectionPath("relay", "direct_timeout"),
                    )
                  }
                >
                  Simulate Relay Fallback
                </button>
                <button
                  type="button"
                  className="danger"
                  onClick={() =>
                    void runAction(() =>
                      bridge.simulateTransportFailure("direct_and_relay_failed"),
                    )
                  }
                >
                  Simulate Transport Failure
                </button>
              </div>
              <div className="actions" aria-label="Scale mode">
                <button
                  type="button"
                  className={snapshot.scale_mode === "fit" ? "primary" : undefined}
                  onClick={() => void runAction(() => bridge.setScaleMode("fit"))}
                >
                  Scale: Fit
                </button>
                <button
                  type="button"
                  className={snapshot.scale_mode === "actual" ? "primary" : undefined}
                  onClick={() => void runAction(() => bridge.setScaleMode("actual"))}
                >
                  Scale: 100% Actual
                </button>
                <button
                  type="button"
                  className={snapshot.scale_mode === "stretch" ? "primary" : undefined}
                  onClick={() => void runAction(() => bridge.setScaleMode("stretch"))}
                >
                  Scale: Stretch
                </button>
              </div>
              <div className="viewport-placeholder">
                {session.input_enabled
                  ? `Active Control Viewport (${snapshot.scale_mode})`
                  : `Read-Only Viewport (${snapshot.scale_mode}) — remote input blocked`}
              </div>
              <div className="actions" aria-label="Soft keyboard controls">
                <input
                  aria-label="Soft keyboard input"
                  type="text"
                  value={softKeyText}
                  disabled={!session.input_enabled}
                  placeholder="Type text for soft keyboard"
                  onChange={(e) => setSoftKeyText(e.target.value)}
                />
                <button
                  type="button"
                  disabled={!session.input_enabled}
                  onClick={() => {
                    const textToSend = softKeyText;
                    setSoftKeyText("");
                    void runAction(() => bridge.sendSoftKeyboardText(textToSend));
                  }}
                >
                  Send Soft Keyboard
                </button>
              </div>
              <div className="actions">
                <button
                  type="button"
                  disabled={!session.input_enabled}
                  onClick={() => void runAction(() => bridge.sendMockInput(640, 360))}
                >
                  Send Test Pointer Input
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void runAction(() =>
                      bridge.setViewportTransform(
                        snapshot.mobile.orientation === "portrait"
                          ? "landscape"
                          : "portrait",
                        snapshot.mobile.zoom,
                      ),
                    )
                  }
                >
                  Toggle Orientation
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void runAction(() =>
                      bridge.setViewportTransform(
                        snapshot.mobile.orientation,
                        Math.min(5.0, snapshot.mobile.zoom + 0.5),
                      ),
                    )
                  }
                >
                  Zoom +
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void runAction(() =>
                      bridge.setViewportTransform(
                        snapshot.mobile.orientation,
                        Math.max(1.0, snapshot.mobile.zoom - 0.5),
                      ),
                    )
                  }
                >
                  Zoom -
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void runAction(() =>
                      bridge.setViewportTransform(snapshot.mobile.orientation, 1.0),
                    )
                  }
                >
                  Reset Zoom
                </button>
                <button
                  type="button"
                  onClick={() => void runAction(() => bridge.triggerAppBackground())}
                >
                  Background (Release Keys)
                </button>
                <button
                  type="button"
                  onClick={() => void runAction(() => bridge.triggerAppResume())}
                >
                  Resume Foreground
                </button>
                {session.granted_scope === "control" && (
                  <button
                    type="button"
                    onClick={() => void runAction(() => bridge.revokeControl())}
                  >
                    Revoke Control
                  </button>
                )}
                <button
                  type="button"
                  className="danger"
                  onClick={() => void runAction(() => bridge.endSession("user_ended"))}
                >
                  End Session
                </button>
              </div>
            </>
          )}
          {session.kind === "ended" && (
            <>
              <div className="viewport-placeholder">
                Session {session.session_id} ended ({session.reason}). Fresh approval
                required to reconnect.
              </div>
              <div className="actions">
                <button
                  type="button"
                  className="primary"
                  onClick={() => void runAction(() => bridge.resetSession())}
                >
                  Return to Idle
                </button>
              </div>
            </>
          )}
        </section>
      </div>

      <section className="card" aria-labelledby="sim-heading">
        <h2 id="sim-heading">
          {capabilities.can_host
            ? "M0 Incoming Request Simulator & Activity Log"
            : "Controller Activity Log"}
        </h2>
        {capabilities.can_host && (
          <div className="actions">
            <input
              aria-label="Simulated caller ID"
              type="text"
              value={simCallerInput}
              onChange={(e) => setSimCallerInput(e.target.value)}
              disabled={!isIdle}
            />
            <button
              type="button"
              disabled={!isIdle}
              onClick={() => {
                setSimScope("view_only");
                void runAction(() =>
                  bridge.simulateIncomingCall(simCallerInput, "view_only"),
                );
              }}
            >
              Simulate Incoming (View-Only)
            </button>
            <button
              type="button"
              disabled={!isIdle}
              onClick={() => {
                setSimScope("control");
                void runAction(() =>
                  bridge.simulateIncomingCall(simCallerInput, "control"),
                );
              }}
            >
              Simulate Incoming (Control)
            </button>
          </div>
        )}
        <ul className="log-list" aria-label="Activity log">
          {snapshot.activity_log.map((entry, idx) => (
            <li key={`${idx}-${entry}`}>{entry}</li>
          ))}
        </ul>
      </section>

      <IncomingCallModal
        open={isIncoming}
        sessionId={isIncoming ? session.session_id : ""}
        callerId={isIncoming ? session.peer_id : ""}
        requestedScope={isIncoming ? session.requested_scope : simScope}
        onAccept={(sid, scope) => void runAction(() => bridge.acceptCall(sid, scope))}
        onReject={(sid) => void runAction(() => bridge.rejectCall(sid))}
      />
    </main>
  );
}

export default App;
