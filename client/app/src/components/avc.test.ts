import { afterEach, expect, it, vi } from "vitest";
import { AvcDecoder } from "./avc";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("prefers hardware and withdraws H.264 if the decoder stops producing frames", async () => {
  vi.useFakeTimers();
  const fallback = vi.fn();
  const close = vi.fn();
  const probe = vi.fn(async () => ({ supported: true }));
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = probe;
    configure() {}
    decode() {}
    close = close;
  });
  vi.stubGlobal("EncodedVideoChunk", class {});
  const avc = new AvcDecoder(fallback);
  expect(await avc.available()).toBe(true);
  expect(probe).toHaveBeenCalledWith(expect.objectContaining({ hardwareAcceleration: "prefer-hardware" }));
  const result = avc.decode(new Uint8Array(10));
  await vi.advanceTimersByTimeAsync(801);
  expect(await result).toBeNull();
  expect(fallback).toHaveBeenCalledTimes(1);
  expect(close).toHaveBeenCalledOnce();
  expect(await avc.decode(new Uint8Array(10))).toBeNull();
});

it("leaves JPEG active in a WebView without WebCodecs", async () => {
  vi.stubGlobal("VideoDecoder", undefined);
  expect(await new AvcDecoder(vi.fn()).available()).toBe(false);
});
