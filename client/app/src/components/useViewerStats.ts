import { useCallback, useEffect, useRef, useState } from "react";
import type { VideoFrameMessage } from "../types/session";

function clock(seconds: number) {
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map(value => String(value).padStart(2, "0")).join(":");
}

// Keep the hot frame path out of React. Only publish one sample per second.
export function useViewerStats(elapsedMs: number) {
  const [start] = useState(() => Date.now() - elapsedMs);
  const batch = useRef({ frames: 0, bytes: 0, decode: 0, width: 0, height: 0 });
  const [sample, setSample] = useState({
    time: clock(Math.floor(elapsedMs / 1000)), fps: 0, kbps: 0, decode: 0, width: 0, height: 0,
  });
  const onFrame = useCallback((frame: VideoFrameMessage, decodeMs: number) => {
    const b = batch.current;
    b.frames++;
    b.bytes += frame.jpegBytes.byteLength;
    b.decode += decodeMs;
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
      setSample({
        time: clock(Math.max(0, Math.floor((Date.now() - start) / 1000))),
        width: b.width,
        height: b.height,
        fps: Math.round(b.frames * 1000 / period),
        kbps: Math.round(b.bytes * 8 / period),
        decode: b.frames ? Math.round(b.decode / b.frames) : 0,
      });
      b.frames = b.bytes = b.decode = 0;
    }, 1000);
    return () => window.clearInterval(timer);
  }, [start]);

  return { sample, onFrame };
}
