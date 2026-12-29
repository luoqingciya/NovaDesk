import { useEffect, useState, useSyncExternalStore } from "react";
import type { VideoFrameMessage } from "../types/session";

export interface ViewerStatsSample {
  capture: number;
  encode: number;
  render: number;
  delivery: number | null;
  total: number | null;
  codec: string;
  target: number;
  tier: number;
  stale: boolean;
  hasTiming: boolean;
  time: string;
  fps: number;
  kbps: number;
  decode: number;
  width: number;
  height: number;
}

export interface ViewerStatsStore {
  subscribe: (listener: () => void) => () => void;
  getSnapshot: () => ViewerStatsSample;
  onFrame: (frame: VideoFrameMessage, decodeMs: number, renderMs: number) => void;
  start: () => void;
  stop: () => void;
}

function clock(seconds: number) {
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map((value) => String(value).padStart(2, "0"))
    .join(":");
}

const counters = () => ({
  frames: 0,
  bytes: 0,
  decode: 0,
  render: 0,
  capture: 0,
  encode: 0,
  timed: 0,
  delivery: 0,
  total: 0,
});

const average = (sum: number, count: number) =>
  count ? Math.round((sum * 10) / count) / 10 : 0;

/**
 * External pub-sub stats store: absorbs 60 Hz frame callbacks completely outside React
 * and publishes 1 Hz snapshots only to tiny subscribed leaf components (`ViewerElapsedTime`,
 * `ViewerHud`, `ViewerControlCenter`), avoiding 1 Hz re-renders of `ConnectedViewer` & `RemoteCanvas`.
 */
export function createViewerStatsStore(elapsedMs: number): ViewerStatsStore {
  const startedAt = Date.now() - elapsedMs;
  const batch = { ...counters(), width: 0, height: 0, codec: "JPEG", target: 0, tier: 0 };
  const listeners = new Set<() => void>();
  let timer: number | null = null;
  let lastTick = 0;
  let sample: ViewerStatsSample = {
    capture: 0,
    encode: 0,
    render: 0,
    delivery: null,
    total: null,
    codec: "JPEG",
    target: 0,
    tier: 0,
    stale: false,
    hasTiming: false,
    time: clock(Math.max(0, Math.floor(elapsedMs / 1000))),
    fps: 0,
    kbps: 0,
    decode: 0,
    width: 0,
    height: 0,
  };

  const publish = () => {
    const now = performance.now();
    const period = Math.max(1, now - lastTick);
    lastTick = now;
    const active = batch.frames > 0;
    sample = {
      time: clock(Math.max(0, Math.floor((Date.now() - startedAt) / 1000))),
      width: batch.width,
      height: batch.height,
      fps: Math.round((batch.frames * 1000) / period),
      kbps: Math.round((batch.bytes * 8) / period),
      codec: batch.codec,
      target: batch.target,
      tier: batch.tier,
      stale: !active && sample.hasTiming,
      hasTiming: active || sample.hasTiming,
      capture: active ? average(batch.capture, batch.frames) : sample.capture,
      encode: active ? average(batch.encode, batch.frames) : sample.encode,
      decode: active ? average(batch.decode, batch.frames) : sample.decode,
      render: active ? average(batch.render, batch.frames) : sample.render,
      delivery: batch.timed ? average(batch.delivery, batch.timed) : sample.delivery,
      total: batch.timed ? average(batch.total, batch.timed) : sample.total,
    };
    Object.assign(batch, counters());
    for (const listener of listeners) {
      listener();
    }
  };

  return {
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getSnapshot() {
      return sample;
    },
    onFrame(frame, decodeMs, renderMs) {
      batch.frames++;
      batch.bytes += frame.encodedBytes.byteLength;
      batch.decode += decodeMs;
      batch.render += renderMs;
      batch.codec = frame.stream?.codec ?? "JPEG";
      batch.target = frame.stream?.targetFps ?? 0;
      batch.tier = frame.stream?.tier ?? 0;
      if (frame.stream) {
        const { captureMs, encodeMs, receivedMs } = frame.stream;
        batch.capture += captureMs;
        batch.encode += encodeMs;
        const age = Date.now() - frame.ptsMs;
        if (frame.ptsMs && age >= 0 && age < 30000) {
          batch.timed++;
          batch.delivery += Math.max(0, receivedMs - frame.ptsMs - captureMs - encodeMs);
          batch.total += age;
        }
      }
      batch.width = frame.srcWidth;
      batch.height = frame.srcHeight;
    },
    start() {
      if (timer !== null) return;
      lastTick = performance.now();
      timer = window.setInterval(publish, 1000);
    },
    stop() {
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    },
  };
}

export function useViewerStatsStore(elapsedMs: number): ViewerStatsStore {
  const [store] = useState(() => createViewerStatsStore(elapsedMs));
  useEffect(() => {
    store.start();
    return () => store.stop();
  }, [store]);
  return store;
}

export function useViewerSample(store: ViewerStatsStore): ViewerStatsSample {
  return useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
}

export function useViewerStats(elapsedMs: number) {
  const store = useViewerStatsStore(elapsedMs);
  const sample = useViewerSample(store);
  return { sample, onFrame: store.onFrame };
}
