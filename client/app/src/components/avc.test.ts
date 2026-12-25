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

it("requests a keyframe when a delta frame arrives before an IDR and decodes P-frames after keyframe", async () => {
  const chunks: { type: string }[] = [];
  const pli = vi.fn();
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = vi.fn(async () => ({ supported: true }));
    private cb: (f: { close: () => void }) => void;
    constructor(init: { output: (f: { close: () => void }) => void }) {
      this.cb = init.output;
    }
    configure() {}
    decode(chunk: { type: string }) {
      chunks.push(chunk);
      this.cb({ close: vi.fn() });
    }
    close() {}
  });
  vi.stubGlobal("EncodedVideoChunk", class {
    type: string;
    constructor(init: { type: string }) {
      this.type = init.type;
    }
  });
  const avc = new AvcDecoder(vi.fn(), pli);
  expect(await avc.available()).toBe(true);
  // Delta before first keyframe must be dropped and trigger PLI
  expect(await avc.decode(new Uint8Array(8), false)).toBeNull();
  expect(pli).toHaveBeenCalledTimes(1);
  // Keyframe unlocks P-frame decoding
  expect(await avc.decode(new Uint8Array(8), true)).not.toBeNull();
  expect(await avc.decode(new Uint8Array(8), false)).not.toBeNull();
  expect(chunks.map(c => c.type)).toEqual(["key", "delta"]);
});

it("recovers from transient decoder errors via PLI and falls back after 3 consecutive errors", async () => {
  const fallback = vi.fn();
  const pli = vi.fn();
  let shouldThrow = true;
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = vi.fn(async () => ({ supported: true }));
    state = "configured";
    private out: (f: { close: () => void }) => void;
    constructor(init: { output: (f: { close: () => void }) => void }) {
      this.out = init.output;
    }
    configure() {}
    decode() {
      if (shouldThrow) throw new Error("corrupt nal");
      this.out({ close: vi.fn() });
    }
    close() {
      this.state = "closed";
    }
  });
  vi.stubGlobal("EncodedVideoChunk", class {});
  const avc = new AvcDecoder(fallback, pli);
  expect(await avc.available()).toBe(true);

  // First transient error triggers PLI recovery without permanently disabling H.264.
  expect(await avc.decode(new Uint8Array(8), true)).toBeNull();
  expect(pli).toHaveBeenCalledTimes(1);
  expect(fallback).not.toHaveBeenCalled();

  // Recovery succeeds on the next keyframe and resets the consecutive error counter.
  shouldThrow = false;
  expect(await avc.decode(new Uint8Array(8), true)).not.toBeNull();
  expect(fallback).not.toHaveBeenCalled();

  // Three consecutive errors permanently withdraw H.264 and fall back to JPEG.
  shouldThrow = true;
  expect(await avc.decode(new Uint8Array(8), true)).toBeNull();
  expect(await avc.decode(new Uint8Array(8), true)).toBeNull();
  expect(fallback).not.toHaveBeenCalled();
  expect(await avc.decode(new Uint8Array(8), true)).toBeNull();
  expect(fallback).toHaveBeenCalledTimes(1);
});
