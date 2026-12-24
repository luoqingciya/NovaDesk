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

  constructor(
    private fallback: () => void,
    private onRequestKeyframe?: () => void,
  ) {}

  private requestPli() {
    const now = performance.now();
    if (now - this.lastPliAt >= 150) {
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
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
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
        if (!this.decoder) {
          this.decoder = new VideoDecoder({
            output: frame => {
              if (isKey) this.awaitingKey = false;
              this.finish(frame);
            },
            error: () => this.fail(),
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
        this.fail();
      }
    });
  }
}
