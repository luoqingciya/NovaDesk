import { useEffect, useState, type FormEvent } from "react";
import { createClientBridge, type ClientBridge } from "./api/clientBridge";
import { IncomingCallModal } from "./components/IncomingCallModal";
import type { ClientSnapshot, PlatformKind, SessionScope } from "./types/session";

type WorkspaceTab = "devices" | "session" | "host" | "logs";

interface QuickDevicePreset {
  id: string;
  label: string;
  platform: PlatformKind;
  hint: string;
}

const SAVED_DEVICES: QuickDevicePreset[] = [
  {
    id: "win-host-01",
    label: "Windows Desktop",
    platform: "windows",
    hint: "Direct LAN / Relay · Dual 1080p",
  },
  {
    id: "linux-desk-02",
    label: "Linux Workstation",
    platform: "linux",
    hint: "X11 / Wayland Portal",
  },
];

interface AppProps {
  bridge?: ClientBridge;
}

export function App({ bridge: providedBridge }: AppProps) {
  const [bridge] = useState<ClientBridge>(() => providedBridge ?? createClientBridge());
  const [snapshot, setSnapshot] = useState<ClientSnapshot | null>(null);
  const [activeTab, setActiveTab] = useState<WorkspaceTab>("devices");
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
      <main className="uu-main">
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

  const viewTitle =
    activeTab === "devices"
      ? "我的设备与快速连接"
      : activeTab === "session"
        ? "远程桌面控制台"
        : activeTab === "host"
          ? "本机被控与共享管理"
          : "运行与安全审计日志";

  const showDevicesSection = activeTab === "devices";
  const showSessionStage =
    activeTab === "session" || (activeTab === "devices" && session.kind !== "idle");
  const showHostSection =
    capabilities.can_host && (activeTab === "host" || activeTab === "devices");
  const showLogsSection = activeTab === "logs" || activeTab === "devices";

  return (
    <div className="uu-shell">
      <aside className="uu-sidebar" aria-label="Primary navigation">
        <div className="uu-brand">
          <div className="uu-brand-mark" aria-hidden="true">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none">
              <rect
                x="3"
                y="4"
                width="18"
                height="13"
                rx="2.5"
                stroke="currentColor"
                strokeWidth="2"
              />
              <path
                d="M8 20h8M12 17v3"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
              />
            </svg>
          </div>
          <div>
            <div className="uu-brand-title">NovaDesk</div>
            <div className="uu-brand-ver tabular">v0.1.0-Alpha.1</div>
          </div>
        </div>

        <nav className="uu-nav">
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "devices" ? "page" : undefined}
            onClick={() => setActiveTab("devices")}
          >
            我的设备
          </button>
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "session" ? "page" : undefined}
            onClick={() => setActiveTab("session")}
          >
            远程桌面
          </button>
          {capabilities.can_host && (
            <button
              type="button"
              className="uu-nav-item"
              aria-current={activeTab === "host" ? "page" : undefined}
              onClick={() => setActiveTab("host")}
            >
              本机共享
            </button>
          )}
          <button
            type="button"
            className="uu-nav-item"
            aria-current={activeTab === "logs" ? "page" : undefined}
            onClick={() => setActiveTab("logs")}
          >
            运行日志
          </button>
        </nav>

        <section className="uu-local-card" aria-label="Local device identity">
          <div className="uu-local-title">
            <span className="uu-dot" aria-hidden="true" />
            <span>Local Device: {snapshot.local_device_id}</span>
          </div>
          <div className="uu-local-meta tabular">
            Key: <code>{snapshot.device_fingerprint}</code>
          </div>
          <div className="uu-local-meta">
            <span>
              {capabilities.can_control ? "Controller: Enabled" : "Controller: Disabled"}
            </span>
            <span> · </span>
            <span>
              {capabilities.can_host ? "Host: Enabled" : "Host: Controller-Only"}
            </span>
          </div>
        </section>
      </aside>

      <main className="uu-main">
        <header className="uu-header">
          <h1>{viewTitle}</h1>
          <div className="uu-status-strip" aria-label="Device capabilities">
            <span className="uu-status-item">Platform: {capabilities.platform}</span>
            <span className="uu-status-item">
              {snapshot.online ? "Status: Online" : "Status: Offline"}
            </span>
            <span className="uu-status-item">Path: {snapshot.connection.path}</span>
          </div>
        </header>

        {error && (
          <div className="error-banner" role="alert">
            {error}
          </div>
        )}

        {showDevicesSection && (
          <>
            <section className="card" aria-labelledby="connect-heading">
              <h2 id="connect-heading">Connect to Remote Device</h2>
              <form
                className="uu-connect-bar"
                onSubmit={(e) => handleCallSubmit(e, "view_only")}
              >
                <div className="uu-connect-field">
                  <label htmlFor="peer-id-input">Remote Device ID</label>
                  <input
                    id="peer-id-input"
                    type="text"
                    value={peerIdInput}
                    onChange={(e) => setPeerIdInput(e.target.value)}
                    placeholder="e.g. win-host-01"
                    disabled={!isIdle}
                  />
                </div>
                <div className="actions">
                  <button
                    type="button"
                    className="primary"
                    disabled={!isIdle}
                    onClick={() =>
                      void runAction(() => bridge.startCall(peerIdInput, "control"))
                    }
                  >
                    Request Control
                  </button>
                  <button type="submit" disabled={!isIdle}>
                    Request View-Only
                  </button>
                </div>
              </form>
            </section>

            <section className="uu-device-container" aria-labelledby="device-cards-heading">
              <div className="card">
                <h2 id="device-cards-heading">常用远程设备</h2>
                <div className="uu-device-grid">
                  {SAVED_DEVICES.map((dev) => {
                    const selected = peerIdInput === dev.id;
                    return (
                      <article
                        key={dev.id}
                        className={`uu-device-tile${selected ? " is-selected" : ""}`}
                      >
                        <div className="uu-device-head">
                          <div className="uu-device-icon" aria-hidden="true">
                            <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                              <rect
                                x="2"
                                y="4"
                                width="20"
                                height="14"
                                rx="2"
                                stroke="currentColor"
                                strokeWidth="2"
                              />
                              <path
                                d="M8 21h8"
                                stroke="currentColor"
                                strokeWidth="2"
                                strokeLinecap="round"
                              />
                            </svg>
                          </div>
                          <div>
                            <div className="uu-device-name">{dev.label}</div>
                            <div className="uu-device-sub tabular">{dev.id}</div>
                          </div>
                        </div>
                        <div className="uu-device-sub">{dev.hint}</div>
                        <div className="actions">
                          <button
                            type="button"
                            disabled={!isIdle}
                            onClick={() => setPeerIdInput(dev.id)}
                          >
                            Select {dev.id}
                          </button>
                          <button
                            type="button"
                            className="primary"
                            disabled={!isIdle}
                            onClick={() => {
                              setPeerIdInput(dev.id);
                              void runAction(() => bridge.startCall(dev.id, "control"));
                            }}
                          >
                            Quick Connect
                          </button>
                        </div>
                      </article>
                    );
                  })}
                </div>
              </div>
            </section>
          </>
        )}

        {showSessionStage && (
          <section className="card" aria-labelledby="session-heading">
            <h2 id="session-heading">Session Status</h2>
            {session.kind === "idle" && (
              <div className="uu-stage">
                <div className="uu-stage-canvas">
                  Idle — ready to initiate or receive a 1:1 session.
                </div>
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
                    onClick={() =>
                      void runAction(() => bridge.simulateRemoteAccept("view_only"))
                    }
                  >
                    Simulate Peer Accept (View)
                  </button>
                  <button
                    type="button"
                    disabled={session.requested_scope !== "control"}
                    onClick={() =>
                      void runAction(() => bridge.simulateRemoteAccept("control"))
                    }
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
              <div className="uu-stage">
                <div className="uu-stage-canvas">
                  Incoming request from {session.peer_id} awaiting decision...
                </div>
              </div>
            )}
            {session.kind === "active" && (
              <div className="uu-stage">
                <div className="uu-stage-bar">
                  <div className="uu-stage-metrics tabular">
                    <span>Session: {session.session_id}</span>
                    <span>Peer: {session.peer_id}</span>
                    <span>Role: {session.role}</span>
                    <span>Scope: {session.granted_scope}</span>
                    <span>
                      Input: {session.input_enabled ? "Authorized" : "Blocked"}
                    </span>
                    <span>Scale: {snapshot.scale_mode}</span>
                    <span>Orientation: {snapshot.mobile.orientation}</span>
                    <span>Zoom: {snapshot.mobile.zoom.toFixed(1)}x</span>
                    <span>Lifecycle: {snapshot.mobile.lifecycle}</span>
                    {snapshot.connection.endpoint && (
                      <span>Endpoint: {snapshot.connection.endpoint}</span>
                    )}
                    {snapshot.connection.short_auth_code && (
                      <span>SAS: {snapshot.connection.short_auth_code}</span>
                    )}
                    {snapshot.connection.rtt_ms !== null && (
                      <span>RTT: {snapshot.connection.rtt_ms}ms</span>
                    )}
                  </div>
                  <div className="uu-segmented" role="group" aria-label="Scale mode">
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
                </div>

                {snapshot.connection.fallback_reason && (
                  <div className="error-banner" role="status">
                    Fallback Reason: {snapshot.connection.fallback_reason}
                  </div>
                )}

                <div className="uu-stage-canvas">
                  {session.input_enabled
                    ? `Active Control Viewport (${snapshot.scale_mode})`
                    : `Read-Only Viewport (${snapshot.scale_mode}) — remote input blocked`}
                </div>

                <div className="uu-stage-controls">
                  <div className="actions" aria-label="Connection path">
                    <button
                      type="button"
                      className={
                        snapshot.connection.path === "direct" ? "primary" : undefined
                      }
                      onClick={() =>
                        void runAction(() => bridge.switchConnectionPath("direct"))
                      }
                    >
                      Use Direct (LAN)
                    </button>
                    <button
                      type="button"
                      className={
                        snapshot.connection.path === "relay" ? "primary" : undefined
                      }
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
                      onClick={() =>
                        void runAction(() => bridge.endSession("user_ended"))
                      }
                    >
                      End Session
                    </button>
                  </div>
                </div>
              </div>
            )}
            {session.kind === "ended" && (
              <>
                <div className="uu-stage">
                  <div className="uu-stage-canvas">
                    Session {session.session_id} ended ({session.reason}). Fresh
                    approval required to reconnect.
                  </div>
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
        )}

        {(showHostSection || showLogsSection) && (
          <section className="card" aria-labelledby="sim-heading">
            <h2 id="sim-heading">
              {showHostSection
                ? "Incoming Request Simulator & Activity Log"
                : "Controller Activity Log"}
            </h2>
            {showHostSection && (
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
            {showLogsSection && (
              <ul className="log-list" aria-label="Activity log">
                {snapshot.activity_log.map((entry, idx) => (
                  <li key={`${idx}-${entry}`}>{entry}</li>
                ))}
              </ul>
            )}
          </section>
        )}
      </main>

      <IncomingCallModal
        open={isIncoming}
        sessionId={isIncoming ? session.session_id : ""}
        callerId={isIncoming ? session.peer_id : ""}
        requestedScope={isIncoming ? session.requested_scope : simScope}
        onAccept={(sid, scope) => void runAction(() => bridge.acceptCall(sid, scope))}
        onReject={(sid) => void runAction(() => bridge.rejectCall(sid))}
      />
    </div>
  );
}

export default App;
