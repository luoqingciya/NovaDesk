import { afterEach, expect, it, vi } from "vitest";
import { AvcDecoder, extractAvcCodec } from "./avc";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("extracts exact avc1 profile/constraint/level string from Annex B SPS NALs", () => {
  const sps1080p = new Uint8Array([0, 0, 0, 1, 0x67, 0x42, 0x40, 0x2a, 0x95, 0x00]);
  expect(extractAvcCodec(sps1080p)).toBe("avc1.42402A");
  const spsMain = new Uint8Array([0, 0, 1, 0x27, 0x4d, 0x40, 0x33, 0xaa]);
  expect(extractAvcCodec(spsMain)).toBe("avc1.4D4033");
  expect(extractAvcCodec(new Uint8Array([0, 0, 0, 1, 0x41, 0x9a, 0x22]))).toBeNull();
});

it("prefers hardware, retries software on stall, and withdraws H.264 if decoder stops producing frames", async () => {
  vi.useFakeTimers();
  const fallback = vi.fn();
  const pli = vi.fn();
  const close = vi.fn();
  const configured: VideoDecoderConfig[] = [];
  const probe = vi.fn(async () => ({ supported: true }));
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = probe;
    state = "configured";
    configure(cfg: VideoDecoderConfig) {
      configured.push(cfg);
    }
    decode() {}
    close = () => {
      this.state = "closed";
      close();
    };
  });
  vi.stubGlobal("EncodedVideoChunk", class {});
  const avc = new AvcDecoder(fallback, pli);
  expect(await avc.available()).toBe(true);
  expect(probe).toHaveBeenCalledWith(expect.objectContaining({ hardwareAcceleration: "prefer-hardware" }));

  // First stall switches from prefer-hardware to no-preference and requests a fresh keyframe
  const first = avc.decode(new Uint8Array(10), true);
  await vi.advanceTimersByTimeAsync(1201);
  expect(await first).toBeNull();
  expect(fallback).not.toHaveBeenCalled();
  expect(pli).toHaveBeenCalledTimes(1);
  expect(close).toHaveBeenCalledTimes(1);

  // Second stall withdraws H.264 cleanly
  const second = avc.decode(new Uint8Array(10), true);
  await vi.advanceTimersByTimeAsync(1201);
  expect(await second).toBeNull();
  expect(configured.map(c => c.hardwareAcceleration)).toEqual(["prefer-hardware", "no-preference"]);
  expect(fallback).toHaveBeenCalledTimes(1);
  expect(await avc.decode(new Uint8Array(10), true)).toBeNull();
});

it("leaves JPEG active in a WebView without WebCodecs", async () => {
  vi.stubGlobal("VideoDecoder", undefined);
  expect(await new AvcDecoder(vi.fn()).available()).toBe(false);
});

it("streams pipelined P-frames without deadlocking when hardware decoder buffers 1 frame", async () => {
  const emitted: { tag: string; ts: number }[] = [];
  const configured: VideoDecoderConfig[] = [];
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = vi.fn(async () => ({ supported: true }));
    state = "configured";
    private cb: (f: VideoFrame) => void;
    private bufferedTs: number | null = null;
    constructor(init: { output: (f: VideoFrame) => void }) {
      this.cb = init.output;
    }
    configure(cfg: VideoDecoderConfig) {
      configured.push(cfg);
    }
    decode(chunk: { timestamp: number }) {
      // Simulate D3D11VA/GStreamer 1-frame pipeline delay: frame N emits when frame N+1 arrives.
      if (this.bufferedTs !== null) {
        this.cb({ timestamp: this.bufferedTs, close: vi.fn() } as unknown as VideoFrame);
      }
      this.bufferedTs = chunk.timestamp;
    }
    close() {
      this.state = "closed";
    }
  });
  vi.stubGlobal("EncodedVideoChunk", class {
    type: string;
    timestamp: number;
    constructor(init: { type: string; timestamp: number }) {
      this.type = init.type;
      this.timestamp = init.timestamp;
    }
  });

  const fallback = vi.fn();
  const avc = new AvcDecoder<string>(fallback, vi.fn(), (frame, _ms, tag) => {
    emitted.push({ tag, ts: frame.timestamp });
    frame.close();
  });
  expect(await avc.available()).toBe(true);

  const idr1080p = new Uint8Array([0, 0, 0, 1, 0x67, 0x42, 0x40, 0x2a, 0x00, 0x00, 0x01, 0x65]);
  const delta = new Uint8Array([0, 0, 0, 1, 0x41, 0x9a, 0x22]);
  expect(avc.submit(idr1080p, true, "f0")).toBe(true);
  expect(emitted).toHaveLength(0);
  expect(avc.submit(delta, false, "f1")).toBe(true);
  expect(avc.submit(delta, false, "f2")).toBe(true);

  expect(configured[0].codec).toBe("avc1.42402A");
  expect(emitted.map(e => e.tag)).toEqual(["f0", "f1"]);
  expect(fallback).not.toHaveBeenCalled();
});

it("requests a keyframe when a delta frame arrives before an IDR and decodes P-frames after keyframe", async () => {
  const chunks: { type: string }[] = [];
  const pli = vi.fn();
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = vi.fn(async () => ({ supported: true }));
    state = "configured";
    private cb: (f: { timestamp: number; close: () => void }) => void;
    constructor(init: { output: (f: { timestamp: number; close: () => void }) => void }) {
      this.cb = init.output;
    }
    configure() {}
    decode(chunk: { type: string; timestamp: number }) {
      chunks.push(chunk);
      this.cb({ timestamp: chunk.timestamp, close: vi.fn() });
    }
    close() {
      this.state = "closed";
    }
  });
  vi.stubGlobal("EncodedVideoChunk", class {
    type: string;
    timestamp: number;
    constructor(init: { type: string; timestamp: number }) {
      this.type = init.type;
      this.timestamp = init.timestamp;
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
    private out: (f: { timestamp: number; close: () => void }) => void;
    constructor(init: { output: (f: { timestamp: number; close: () => void }) => void }) {
      this.out = init.output;
    }
    configure() {}
    decode(chunk: { timestamp: number }) {
      if (shouldThrow) throw new Error("corrupt nal");
      this.out({ timestamp: chunk.timestamp, close: vi.fn() });
    }
    close() {
      this.state = "closed";
    }
  });
  vi.stubGlobal("EncodedVideoChunk", class {
    timestamp: number;
    constructor(init: { timestamp: number }) {
      this.timestamp = init.timestamp;
    }
  });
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

it("does not falsely stall on a single buffered frame over a static desktop and drops stale post-reset frames", async () => {
  vi.useFakeTimers();
  const fallback = vi.fn();
  const emitted: string[] = [];
  let emitCb!: (f: VideoFrame) => void;
  const resetSpy = vi.fn();
  vi.stubGlobal("VideoDecoder", class {
    static isConfigSupported = vi.fn(async () => ({ supported: true }));
    state = "configured";
    constructor(init: { output: (f: VideoFrame) => void }) {
      emitCb = init.output;
    }
    configure() {}
    decode() {}
    reset() {
      resetSpy();
    }
    close() {
      this.state = "closed";
    }
  });
  vi.stubGlobal("EncodedVideoChunk", class {
    timestamp: number;
    constructor(init: { timestamp: number }) {
      this.timestamp = init.timestamp;
    }
  });

  const avc = new AvcDecoder<string>(fallback, vi.fn(), (frame, _ms, tag) => {
    emitted.push(tag);
    frame.close();
  });
  expect(await avc.available()).toBe(true);

  // Initial keyframe emits normally -> hasEmitted becomes true.
  expect(avc.submit(new Uint8Array(8), true, "k0")).toBe(true);
  emitCb({ timestamp: 16667, close: vi.fn() } as unknown as VideoFrame);
  expect(emitted).toEqual(["k0"]);

  // A single buffered P-frame sitting on a static desktop for 5s must NOT trigger fallback.
  expect(avc.submit(new Uint8Array(8), false, "p1")).toBe(true);
  await vi.advanceTimersByTimeAsync(5000);
  expect(fallback).not.toHaveBeenCalled();

  // After resetStream, any late output from the previous epoch must be closed and discarded.
  avc.resetStream();
  expect(resetSpy).toHaveBeenCalledTimes(1);
  const staleClose = vi.fn();
  emitCb({ timestamp: 33334, close: staleClose } as unknown as VideoFrame);
  expect(staleClose).toHaveBeenCalledTimes(1);
  expect(emitted).toEqual(["k0"]);
});
