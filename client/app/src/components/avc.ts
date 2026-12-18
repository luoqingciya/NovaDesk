// The host sends independently decodable Annex B access units, so a busy
// viewer can skip directly to the latest one without a keyframe request.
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

  constructor(private fallback: () => void) {}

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
    this.finish(null);
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    this.decoder = undefined;
  }

  async decode(data: Uint8Array<ArrayBuffer>): Promise<VideoFrame | null> {
    const selected = await this.supported;
    if (this.failed || !selected) return null;
    return new Promise(resolve => {
      this.pending = resolve;
      try {
        if (!this.decoder) {
          this.decoder = new VideoDecoder({
            output: frame => this.finish(frame),
            error: () => this.fail(),
          });
          this.decoder.configure(selected);
        }
        this.timer = window.setTimeout(() => this.fail(), 800);
        this.decoder.decode(new EncodedVideoChunk({ type: "key", timestamp: ++this.stamp * 16667, data }));
      } catch {
        this.fail();
      }
    });
  }
}
