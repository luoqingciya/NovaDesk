// Decodes Annex B H.264 streams supporting both all-IDR legacy streams and
// inter-frame P-frame streams with PLI keyframe recovery on gaps or errors.
const config: VideoDecoderConfig = {
  codec: "avc1.42E020",
  optimizeForLatency: true,
  hardwareAcceleration: "prefer-hardware",
};

export async function avcConfig(): Promise<VideoDecoderConfig | null> {
  if (typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined") return null;
  try {
    if ((await VideoDecoder.isConfigSupported(config)).supported) return config;
    const automatic: VideoDecoderConfig = { ...config, hardwareAcceleration: "no-preference" };
    return (await VideoDecoder.isConfigSupported(automatic)).supported ? automatic : null;
  } catch {
    return null;
  }
}

export class AvcDecoder {
  private decoder?: VideoDecoder;
  private readonly supported = avcConfig();

  async available() { return !!(await this.supported); }
  private pending?: (frame: VideoFrame | null) => void;
  private timer?: number;
  private stamp = 0;
  private failed = false;
  private awaitingKey = true;
  private lastPliAt = 0;
  private consecutiveErrors = 0;

  constructor(
    private fallback: () => void,
    private onRequestKeyframe?: () => void,
  ) {}

  get queueSize() {
    return this.decoder?.decodeQueueSize ?? 0;
  }

  private requestPli(force = false) {
    const now = performance.now();
    if (force || now - this.lastPliAt >= 150) {
      this.lastPliAt = now;
      this.onRequestKeyframe?.();
    }
  }

  resetForKeyframe() {
    this.awaitingKey = true;
    this.requestPli();
  }

  private finish(frame: VideoFrame | null) {
    clearTimeout(this.timer);
    if (!this.pending) frame?.close();
    this.pending?.(frame);
    this.pending = undefined;
  }

  private recoverOrFail() {
    if (this.failed) return;
    this.consecutiveErrors += 1;
    this.finish(null);
    if (this.decoder && this.decoder.state !== "closed") {
      try {
        this.decoder.close();
      } catch {
        // Ignore close errors on already-faulted decoder
      }
    }
    this.decoder = undefined;
    if (this.consecutiveErrors >= 3) {
      this.fail();
      return;
    }
    // Recover seamlessly by resetting the decoder and requesting a fresh IDR keyframe.
    this.awaitingKey = true;
    this.requestPli(true);
  }

  private fail() {
    if (this.failed) return;
    this.failed = true;
    this.close();
    this.fallback();
  }

  close() {
    this.failed = true;
    this.awaitingKey = true;
    this.finish(null);
    if (this.decoder && this.decoder.state !== "closed") {
      try {
        this.decoder.close();
      } catch {
        // Ignore close errors
      }
    }
    this.decoder = undefined;
  }

  async decode(data: Uint8Array<ArrayBuffer>, isKey = true): Promise<VideoFrame | null> {
    const selected = await this.supported;
    if (this.failed || !selected) return null;
    if (!isKey && this.awaitingKey) {
      this.requestPli();
      return null;
    }
    return new Promise(resolve => {
      this.pending = resolve;
      try {
        if (!this.decoder || this.decoder.state === "closed") {
          this.decoder = new VideoDecoder({
            output: frame => {
              this.consecutiveErrors = 0;
              this.finish(frame);
            },
            error: () => this.recoverOrFail(),
          });
          this.decoder.configure(selected);
        }
        this.timer = window.setTimeout(() => this.fail(), 800);
        this.decoder.decode(new EncodedVideoChunk({
          type: isKey ? "key" : "delta",
          timestamp: ++this.stamp * 16667,
          data,
        }));
        if (isKey) {
          this.awaitingKey = false;
        }
      } catch {
        this.recoverOrFail();
      }
    });
  }
}
