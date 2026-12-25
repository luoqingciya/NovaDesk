// Decodes Annex B H.264 streams supporting both all-IDR legacy streams and
// inter-frame P-frame streams via non-blocking pipelined WebCodecs decoding.
// Dynamically extracts the exact SPS avc1.PPCCLL profile/level from keyframes
// so 720p, 1080p, 1440p, and 4K hardware encoders never trip Level 3.2 limits.
const PROBE_CODECS = ["avc1.42E033", "avc1.42E02A", "avc1.42E020"] as const;

export function extractAvcCodec(annexB: Uint8Array): string | null {
  for (let i = 0; i + 6 < annexB.length; i++) {
    let nalStart = -1;
    if (annexB[i] === 0 && annexB[i + 1] === 0) {
      if (annexB[i + 2] === 1) {
        nalStart = i + 3;
      } else if (annexB[i + 2] === 0 && annexB[i + 3] === 1) {
        nalStart = i + 4;
      }
    }
    if (nalStart >= 0 && nalStart + 3 < annexB.length && (annexB[nalStart] & 0x1f) === 7) {
      const p = annexB[nalStart + 1];
      const c = annexB[nalStart + 2];
      const l = annexB[nalStart + 3];
      const hex = (n: number) => n.toString(16).toUpperCase().padStart(2, "0");
      return `avc1.${hex(p)}${hex(c)}${hex(l)}`;
    }
  }
  return null;
}

export async function avcConfig(): Promise<VideoDecoderConfig | null> {
  if (typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined") return null;
  for (const hardwareAcceleration of ["prefer-hardware", "no-preference"] as const) {
    for (const codec of PROBE_CODECS) {
      const candidate: VideoDecoderConfig = {
        codec,
        optimizeForLatency: true,
        hardwareAcceleration,
      };
      try {
        if ((await VideoDecoder.isConfigSupported(candidate)).supported) {
          return candidate;
        }
      } catch {
        // Try next codec/acceleration candidate
      }
    }
  }
  return null;
}

interface InFlightMeta<T> {
  timestamp: number;
  epoch: number;
  started: number;
  tag: T;
}

export class AvcDecoder<T = undefined> {
  private decoder?: VideoDecoder;
  private readonly supported: Promise<VideoDecoderConfig | null>;
  private activeConfig: VideoDecoderConfig | null = null;
  private configuredCodec: string | null = null;
  private resolvedSupported: VideoDecoderConfig | null | undefined = undefined;
  private inflight: InFlightMeta<T>[] = [];
  private pendingResolve?: (frame: VideoFrame | null) => void;
  private stallTimer?: number;
  private stamp = 0;
  private epoch = 0;
  private hasEmitted = false;
  private failed = false;
  private awaitingKey = true;
  private lastPliAt = 0;
  private consecutiveErrors = 0;
  private stallRecoveries = 0;

  constructor(
    private fallback: () => void,
    private onRequestKeyframe?: () => void,
    private onOutput?: (frame: VideoFrame, decodeMs: number, tag: T) => void,
  ) {
    this.supported = avcConfig().then(cfg => {
      this.resolvedSupported = cfg;
      this.activeConfig = cfg;
      return cfg;
    });
  }

  async available() {
    return !!(await this.supported);
  }

  get queueSize() {
    return this.decoder?.decodeQueueSize ?? 0;
  }

  private requestPli(force = false) {
    const now = performance.now();
    if (force || now - this.lastPliAt >= 200) {
      this.lastPliAt = now;
      this.onRequestKeyframe?.();
    }
  }

  private resetDecoderPipeline() {
    this.epoch += 1;
    if (this.decoder && this.decoder.state === "configured") {
      try {
        this.decoder.reset();
        this.configuredCodec = null;
      } catch {
        this.closeDecoderInstance();
      }
    }
  }

  resetForKeyframe() {
    this.awaitingKey = true;
    this.clearStallTimer();
    this.inflight = [];
    this.resetDecoderPipeline();
    this.resolvePending(null);
    this.requestPli();
  }

  /** Resets transient decoder state when host switches temporarily to JPEG without disabling H.264. */
  resetStream() {
    this.awaitingKey = true;
    this.hasEmitted = false;
    this.clearStallTimer();
    this.inflight = [];
    this.resetDecoderPipeline();
    this.resolvePending(null);
  }

  private clearStallTimer() {
    if (this.stallTimer !== undefined) {
      clearTimeout(this.stallTimer);
      this.stallTimer = undefined;
    }
  }

  private armStallTimer() {
    if (this.stallTimer !== undefined || this.failed || this.inflight.length === 0) return;
    // After the pipeline has already emitted frames, a single buffered frame on a static desktop
    // may legitimately wait up to 2s for the next keepalive frame; only arm the watchdog when
    // waiting for initial output, a blocking decode() call, or >= 2 frames are queued.
    if (this.hasEmitted && !this.pendingResolve && this.inflight.length < 2) return;
    const timeoutMs = !this.hasEmitted || this.pendingResolve ? 1200 : 3500;
    this.stallTimer = window.setTimeout(() => {
      this.stallTimer = undefined;
      this.handleStall();
    }, timeoutMs);
  }

  private resolvePending(frame: VideoFrame | null) {
    const fn = this.pendingResolve;
    this.pendingResolve = undefined;
    if (fn) {
      fn(frame);
      return true;
    }
    return false;
  }

  private closeDecoderInstance() {
    if (this.decoder && this.decoder.state !== "closed") {
      try {
        this.decoder.close();
      } catch {
        // Ignore close errors on already-faulted decoder
      }
    }
    this.decoder = undefined;
    this.configuredCodec = null;
  }

  private handleStall() {
    if (this.failed || this.inflight.length === 0) return;
    this.epoch += 1;
    this.inflight = [];
    this.resolvePending(null);
    this.closeDecoderInstance();
    // If hardware decoding stalled without emitting any output, retry once with automatic acceleration.
    if (this.stallRecoveries === 0 && this.activeConfig?.hardwareAcceleration === "prefer-hardware") {
      this.stallRecoveries += 1;
      this.activeConfig = { ...this.activeConfig, hardwareAcceleration: "no-preference" };
      this.awaitingKey = true;
      this.hasEmitted = false;
      this.requestPli(true);
      return;
    }
    this.fail();
  }

  private recoverOrFail() {
    if (this.failed) return;
    this.epoch += 1;
    this.consecutiveErrors += 1;
    this.clearStallTimer();
    this.inflight = [];
    this.resolvePending(null);
    this.closeDecoderInstance();
    if (this.consecutiveErrors === 1 && this.activeConfig?.hardwareAcceleration === "prefer-hardware") {
      // Downgrade to no-preference acceleration on first hardware decoder fault before giving up.
      this.activeConfig = { ...this.activeConfig, hardwareAcceleration: "no-preference" };
    }
    if (this.consecutiveErrors >= 3) {
      this.fail();
      return;
    }
    this.awaitingKey = true;
    this.hasEmitted = false;
    this.requestPli(true);
  }

  private fail() {
    if (this.failed) return;
    this.failed = true;
    this.close();
    this.fallback();
  }

  close() {
    this.epoch += 1;
    this.failed = true;
    this.awaitingKey = true;
    this.hasEmitted = false;
    this.clearStallTimer();
    this.inflight = [];
    this.resolvePending(null);
    this.closeDecoderInstance();
  }

  private handleOutput(frame: VideoFrame) {
    this.clearStallTimer();
    if (this.failed) {
      frame.close();
      return;
    }

    let matched: InFlightMeta<T> | undefined;
    const idx = this.inflight.findIndex(m => m.timestamp === frame.timestamp && m.epoch === this.epoch);
    if (idx >= 0) {
      matched = this.inflight[idx];
      this.inflight.splice(0, idx + 1);
    } else if (this.inflight.length > 0 && this.inflight[0].epoch === this.epoch) {
      matched = this.inflight.shift();
    }
    if (!matched) {
      // Discard frames from a previous decoder epoch (e.g. after resetStream or resetForKeyframe).
      frame.close();
      return;
    }

    this.consecutiveErrors = 0;
    this.stallRecoveries = 0;
    this.hasEmitted = true;
    if (this.inflight.length > 0) {
      this.armStallTimer();
    }

    const decodeMs = Math.max(0, performance.now() - matched.started);
    if (this.resolvePending(frame)) {
      return;
    }
    if (this.onOutput) {
      this.onOutput(frame, decodeMs, matched.tag);
      return;
    }
    frame.close();
  }

  private ensureDecoder(config: VideoDecoderConfig, targetCodec: string) {
    if (!this.decoder || this.decoder.state === "closed") {
      this.decoder = new VideoDecoder({
        output: frame => this.handleOutput(frame),
        error: () => this.recoverOrFail(),
      });
      this.configuredCodec = null;
    }
    if (this.configuredCodec !== targetCodec) {
      this.decoder.configure({
        ...config,
        codec: targetCodec,
      });
      this.configuredCodec = targetCodec;
    }
  }

  /**
   * Non-blocking pipelined submission for real-time H.264 streams.
   * Never blocks feeding frame N+1 while waiting for frame N output, preventing
   * deadlocks on GPU/GStreamer decoders that buffer 1-2 frames on P-frame streams.
   */
  submit(data: Uint8Array<ArrayBuffer>, isKey: boolean, tag: T): boolean {
    if (this.failed) return false;
    const selected = this.activeConfig ?? this.resolvedSupported;
    if (!selected) {
      // Config probe not yet settled; wait asynchronously and request a clean keyframe once ready.
      if (this.resolvedSupported === undefined) {
        void this.supported.then(cfg => {
          if (cfg && !this.failed) this.requestPli();
        });
      }
      return false;
    }
    if (!isKey && this.awaitingKey) {
      this.requestPli();
      return false;
    }
    try {
      const detectedCodec = isKey ? extractAvcCodec(data) : null;
      const targetCodec = detectedCodec ?? this.configuredCodec ?? selected.codec;
      this.ensureDecoder(selected, targetCodec);
      const timestamp = ++this.stamp * 16667;
      if (this.inflight.length > 24) {
        this.inflight.splice(0, this.inflight.length - 12);
      }
      this.inflight.push({ timestamp, epoch: this.epoch, started: performance.now(), tag });
      this.decoder!.decode(new EncodedVideoChunk({
        type: isKey ? "key" : "delta",
        timestamp,
        data,
      }));
      if (isKey) {
        this.awaitingKey = false;
      }
      this.armStallTimer();
      return true;
    } catch {
      this.recoverOrFail();
      return false;
    }
  }

  /** Promise wrapper for single-frame test callers. */
  async decode(data: Uint8Array<ArrayBuffer>, isKey = true): Promise<VideoFrame | null> {
    const selected = await this.supported;
    if (this.failed || !selected) return null;
    if (!isKey && this.awaitingKey) {
      this.requestPli();
      return null;
    }
    return new Promise(resolve => {
      this.pendingResolve = resolve;
      if (!this.submit(data, isKey, undefined as T)) {
        this.resolvePending(null);
      }
    });
  }
}
