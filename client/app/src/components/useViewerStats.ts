import { useCallback, useEffect, useRef, useState } from "react";
import type { VideoFrameMessage } from "../types/session";

function clock(seconds: number) {
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map(value => String(value).padStart(2, "0")).join(":");
}

const counters = () => ({
  frames: 0, bytes: 0, decode: 0, render: 0, capture: 0, encode: 0,
  timed: 0, delivery: 0, total: 0,
});
const average = (sum: number, count: number) => count ? Math.round(sum * 10 / count) / 10 : 0;

// Keep the hot frame path out of React. Only publish one sample per second.
export function useViewerStats(elapsedMs: number) {
  const [start] = useState(() => Date.now() - elapsedMs);
  const batch = useRef({ ...counters(), width: 0, height: 0, codec: "JPEG", target: 0, tier: 0 });
  const [sample, setSample] = useState({
    capture: 0, encode: 0, render: 0, delivery: null as number | null, total: null as number | null,
    codec: "JPEG", target: 0, tier: 0, stale: false, hasTiming: false,
    time: clock(Math.floor(elapsedMs / 1000)), fps: 0, kbps: 0, decode: 0, width: 0, height: 0,
  });
  const onFrame = useCallback((frame: VideoFrameMessage, decodeMs: number, renderMs: number) => {
    const b = batch.current;
    b.frames++;
    b.bytes += frame.encodedBytes.byteLength;
    b.decode += decodeMs;
    b.render += renderMs;
    b.codec = frame.stream?.codec ?? "JPEG";
    b.target = frame.stream?.targetFps ?? 0;
    b.tier = frame.stream?.tier ?? 0;
    if (frame.stream) {
      const { captureMs, encodeMs, receivedMs } = frame.stream;
      b.capture += captureMs;
      b.encode += encodeMs;
      const age = Date.now() - frame.ptsMs;
      if (frame.ptsMs && age >= 0 && age < 30000) {
        b.timed++;
        b.delivery += Math.max(0, receivedMs - frame.ptsMs - captureMs - encodeMs);
        b.total += age;
      }
    }
    b.width = frame.srcWidth;
    b.height = frame.srcHeight;
  }, []);

  useEffect(() => {
    let last = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      const period = Math.max(1, now - last);
      last = now;
      const b = batch.current;
      const active = b.frames > 0;
      setSample(prev => ({
        time: clock(Math.max(0, Math.floor((Date.now() - start) / 1000))),
        width: b.width,
        height: b.height,
        fps: Math.round(b.frames * 1000 / period),
        kbps: Math.round(b.bytes * 8 / period),
        codec: b.codec, target: b.target, tier: b.tier,
        stale: !active && prev.hasTiming,
        hasTiming: active || prev.hasTiming,
        capture: active ? average(b.capture, b.frames) : prev.capture,
        encode: active ? average(b.encode, b.frames) : prev.encode,
        decode: active ? average(b.decode, b.frames) : prev.decode,
        render: active ? average(b.render, b.frames) : prev.render,
        delivery: b.timed ? average(b.delivery, b.timed) : prev.delivery,
        total: b.timed ? average(b.total, b.timed) : prev.total,
      }));
      Object.assign(b, counters());
    }, 1000);
    return () => window.clearInterval(timer);
  }, [start]);

  return { sample, onFrame };
}
