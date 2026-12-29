import { useCallback, useEffect, useRef, useState } from "react";
import type { ClientBridge } from "../api/clientBridge";
import {
  detectInitialLocale,
  LOCALE_STORAGE_KEY,
  MESSAGES,
  persistLocale,
  type Locale,
} from "../i18n";
import type {
  ClientSnapshot,
  SavedDevice,
  SessionScope,
} from "../types/session";

function sameRecord(
  a: Record<string, string>,
  b: Record<string, string>,
): boolean {
  if (a === b) return true;
  const aKeys = Object.keys(a);
  const bKeys = Object.keys(b);
  if (aKeys.length !== bKeys.length) return false;
  for (let i = 0; i < aKeys.length; i++) {
    const k = aKeys[i];
    if (a[k] !== b[k]) return false;
  }
  return true;
}

function sameDevices(a: SavedDevice[], b: SavedDevice[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (
      a[i].id !== b[i].id ||
      a[i].alias !== b[i].alias ||
      a[i].last_connected_ms !== b[i].last_connected_ms
    ) {
      return false;
    }
  }
  return true;
}

function sameDisplays(
  a: ClientSnapshot["displays"],
  b: ClientSnapshot["displays"],
): boolean {
  if (a === b) return true;
  if (!a || !b || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (
      a[i].id !== b[i].id ||
      a[i].x !== b[i].x ||
      a[i].y !== b[i].y ||
      a[i].width !== b[i].width ||
      a[i].height !== b[i].height ||
      a[i].primary !== b[i].primary ||
      a[i].scale_factor !== b[i].scale_factor
    ) {
      return false;
    }
  }
  return true;
}

function sameStrings(a: string[], b: string[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function sameSignalState(
  a: ClientSnapshot["signal_state"],
  b: ClientSnapshot["signal_state"],
): boolean {
  if (a === b) return true;
  if (a.kind !== b.kind) return false;
  if (a.kind === "error" && b.kind === "error") {
    return a.message === b.message;
  }
  return true;
}

function sameSession(
  a: ClientSnapshot["session"],
  b: ClientSnapshot["session"],
): boolean {
  if (a === b) return true;
  if (a.kind !== b.kind) return false;
  switch (a.kind) {
    case "idle":
      return true;
    case "calling":
      return (
        b.kind === "calling" &&
        a.session_id === b.session_id &&
        a.peer_id === b.peer_id &&
        a.requested_scope === b.requested_scope
      );
    case "incoming":
      return (
        b.kind === "incoming" &&
        a.session_id === b.session_id &&
        a.peer_id === b.peer_id &&
        a.requested_scope === b.requested_scope
      );
    case "active":
      return (
        b.kind === "active" &&
        a.session_id === b.session_id &&
        a.peer_id === b.peer_id &&
        a.role === b.role &&
        a.granted_scope === b.granted_scope &&
        a.input_enabled === b.input_enabled
      );
    case "ended":
      return (
        b.kind === "ended" &&
        a.session_id === b.session_id &&
        a.peer_id === b.peer_id &&
        a.reason === b.reason
      );
  }
}

/**
 * Structural sharing for periodic `ClientSnapshot` pushes from the Rust engine.
 * Preserves object identities of unchanged slices (`displays`, `saved_devices`,
 * `recent_devices`, `host_auth`, `activity_log`, `session`, etc.) so `React.memo`
 * views skip re-rendering during 1 Hz RTT/video telemetry ticks.
 */
export function stabilizeSnapshot(
  prev: ClientSnapshot | null,
  next: ClientSnapshot,
): ClientSnapshot {
  if (!prev) return next;

  const signal_state = sameSignalState(prev.signal_state, next.signal_state)
    ? prev.signal_state
    : next.signal_state;

  const video_stats =
    prev.video_stats.width === next.video_stats.width &&
    prev.video_stats.height === next.video_stats.height &&
    prev.video_stats.fps === next.video_stats.fps
      ? prev.video_stats
      : next.video_stats;

  const connection =
    prev.connection.path === next.connection.path &&
    prev.connection.endpoint === next.connection.endpoint &&
    prev.connection.fallback_reason === next.connection.fallback_reason &&
    prev.connection.rtt_ms === next.connection.rtt_ms &&
    prev.connection.short_auth_code === next.connection.short_auth_code
      ? prev.connection
      : next.connection;

  const mobile =
    prev.mobile.orientation === next.mobile.orientation &&
    prev.mobile.zoom === next.mobile.zoom &&
    prev.mobile.lifecycle === next.mobile.lifecycle &&
    prev.mobile.sticky_ctrl === next.mobile.sticky_ctrl &&
    prev.mobile.sticky_alt === next.mobile.sticky_alt
      ? prev.mobile
      : next.mobile;

  const capabilities =
    prev.capabilities.can_control === next.capabilities.can_control &&
    prev.capabilities.can_host === next.capabilities.can_host &&
    prev.capabilities.platform === next.capabilities.platform
      ? prev.capabilities
      : next.capabilities;

  const session = sameSession(prev.session, next.session)
    ? prev.session
    : next.session;

  const saved_devices = sameDevices(prev.saved_devices, next.saved_devices)
    ? prev.saved_devices
    : next.saved_devices;

  const recent_devices = sameDevices(prev.recent_devices, next.recent_devices)
    ? prev.recent_devices
    : next.recent_devices;

  const displays = sameDisplays(prev.displays, next.displays)
    ? prev.displays
    : next.displays;

  const activity_log = sameStrings(prev.activity_log, next.activity_log)
    ? prev.activity_log
    : next.activity_log;

  const prevAuth = prev.host_auth;
  const nextAuth = next.host_auth;
  const unattended =
    prevAuth.unattended.enabled === nextAuth.unattended.enabled &&
    prevAuth.unattended.allow_control === nextAuth.unattended.allow_control &&
    sameRecord(prevAuth.unattended.trusted, nextAuth.unattended.trusted)
      ? prevAuth.unattended
      : nextAuth.unattended;
  const known_peers = sameRecord(prevAuth.known_peers, nextAuth.known_peers)
    ? prevAuth.known_peers
    : nextAuth.known_peers;
  const host_auth =
    unattended === prevAuth.unattended &&
    known_peers === prevAuth.known_peers &&
    prevAuth.one_time_password === nextAuth.one_time_password &&
    prevAuth.one_time_password_enabled === nextAuth.one_time_password_enabled &&
    prevAuth.has_permanent_password === nextAuth.has_permanent_password &&
    prevAuth.require_password === nextAuth.require_password
      ? prevAuth
      : { ...nextAuth, unattended, known_peers };

  if (
    prev.local_device_id === next.local_device_id &&
    prev.device_fingerprint === next.device_fingerprint &&
    prev.signal_url === next.signal_url &&
    prev.online === next.online &&
    prev.scale_mode === next.scale_mode &&
    prev.video_quality === next.video_quality &&
    prev.controller_elapsed_ms === next.controller_elapsed_ms &&
    prev.active_display_id === next.active_display_id &&
    prev.audio_state === next.audio_state &&
    prev.close_to_tray === next.close_to_tray &&
    prev.start_minimized === next.start_minimized &&
    prev.clipboard_sync === next.clipboard_sync &&
    prev.locale === next.locale &&
    prev.last_reject_reason === next.last_reject_reason &&
    signal_state === prev.signal_state &&
    video_stats === prev.video_stats &&
    connection === prev.connection &&
    mobile === prev.mobile &&
    capabilities === prev.capabilities &&
    session === prev.session &&
    saved_devices === prev.saved_devices &&
    recent_devices === prev.recent_devices &&
    displays === prev.displays &&
    activity_log === prev.activity_log &&
    host_auth === prev.host_auth
  ) {
    return prev;
  }

  return {
    ...next,
    signal_state,
    video_stats,
    connection,
    mobile,
    capabilities,
    session,
    saved_devices,
    recent_devices,
    displays,
    activity_log,
    host_auth,
  };
}

export interface OutboundCallRecord {
  sessionId: string;
  id: string;
  scope: SessionScope;
}

export function useClientSnapshot(
  bridge: ClientBridge,
  initialLocale?: Locale,
  options?: { trackBrowserOnline?: boolean },
) {
  const [snapshot, setSnapshotRaw] = useState<ClientSnapshot | null>(null);
  const [locale, setLocale] = useState<Locale>(() => detectInitialLocale(initialLocale));
  const [error, setError] = useState<string | null>(null);
  const [loadAttempt, setLoadAttempt] = useState(0);
  const [lastOutbound, setLastOutbound] = useState<OutboundCallRecord | null>(null);

  const commitSnapshot = useCallback((next: ClientSnapshot) => {
    setSnapshotRaw((prev) => stabilizeSnapshot(prev, next));
  }, []);

  const t = MESSAGES[locale];

  useEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.lang = t.htmlLang;
      document.title = t.appTitle;
    }
  }, [t]);

  useEffect(() => {
    if (initialLocale) {
      void bridge.setLocale(initialLocale).catch(() => {});
      return;
    }
    const onStorage = (e: StorageEvent) => {
      if (e.key === LOCALE_STORAGE_KEY && (e.newValue === "zh-CN" || e.newValue === "en-US")) {
        setLocale(e.newValue);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [bridge, initialLocale]);

  useEffect(() => {
    let mounted = true;
    let receivedPush = false;
    let unsubscribe: (() => void) | undefined;

    const applySnapshotLocale = (snap: ClientSnapshot) => {
      if (!initialLocale && (snap.locale === "zh-CN" || snap.locale === "en-US")) {
        setLocale(snap.locale);
      }
    };

    bridge
      .getSnapshot()
      .then((snap) => {
        if (mounted && !receivedPush) {
          commitSnapshot(snap);
          applySnapshotLocale(snap);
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
          receivedPush = true;
          commitSnapshot(snap);
          applySnapshotLocale(snap);
          const active = snap.session;
          if (
            active.kind === "active" &&
            active.role === "controller" &&
            active.granted_scope === "view_only"
          ) {
            setLastOutbound((prev) =>
              prev?.sessionId === active.session_id && prev.scope === "control"
                ? { ...prev, scope: "view_only" }
                : prev,
            );
          }
        }
      })
      .then((unsub) => {
        if (mounted) {
          unsubscribe = unsub;
        } else {
          unsub();
        }
      })
      .catch(() => {});

    return () => {
      mounted = false;
      unsubscribe?.();
    };
  }, [bridge, initialLocale, loadAttempt, commitSnapshot]);

  const onlineRef = useRef(false);
  onlineRef.current = snapshot?.online ?? false;
  const trackOnline = options?.trackBrowserOnline ?? false;

  useEffect(() => {
    if (!trackOnline) return;
    const onBrowserOnline = () => {
      if (!onlineRef.current) {
        void bridge.reconnectSignal().catch(() => {});
      }
    };
    window.addEventListener("online", onBrowserOnline);
    return () => window.removeEventListener("online", onBrowserOnline);
  }, [bridge, trackOnline]);

  const runAction = useCallback(
    async (fn: () => Promise<ClientSnapshot>) => {
      setError(null);
      try {
        const next = await fn();
        commitSnapshot(next);
      } catch (err: unknown) {
        setError(err instanceof Error ? err.message : String(err));
      }
    },
    [commitSnapshot],
  );

  const handleLocaleChange = useCallback(
    (nextLocale: Locale) => {
      setLocale(nextLocale);
      persistLocale(nextLocale);
      void runAction(() => bridge.setLocale(nextLocale));
    },
    [bridge, runAction],
  );

  const retryLoad = useCallback(() => {
    setError(null);
    setLoadAttempt((n) => n + 1);
  }, []);

  return {
    snapshot,
    locale,
    t,
    error,
    setError,
    lastOutbound,
    setLastOutbound,
    runAction,
    handleLocaleChange,
    retryLoad,
  };
}
