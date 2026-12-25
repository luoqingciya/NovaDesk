const IMA_INDEX_TABLE = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const IMA_STEP_TABLE = [
  7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
  73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
  494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
  2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
  10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

export function decodePcm(bytes: Uint8Array) {
  if (bytes.length < 4) return;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const rate = view.getUint32(0, true);
  const count = Math.floor(rate / 50);
  if (rate < 8000 || rate > 96000 || bytes.length !== 4 + count * 2) return;
  const samples = new Float32Array(count);
  for (let i = 0; i < count; i++) samples[i] = view.getInt16(4 + i * 2, true) / 32768;
  return { rate, samples };
}

export function decodeAdpcm(bytes: Uint8Array) {
  // Format: 4B "ADPC" + 4B rate (LE) + 2B initial sample (i16 LE) + 1B index + packed nibbles
  if (bytes.length < 11) return;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  if (view.getUint32(0) !== 0x41445043) return; // "ADPC"
  const rate = view.getUint32(4, true);
  const count = Math.floor(rate / 50);
  const expected = 11 + Math.ceil(Math.max(0, count - 1) / 2);
  if (rate < 8000 || rate > 96000 || bytes.length !== expected) return;

  const samples = new Float32Array(count);
  let predictor = view.getInt16(8, true);
  let index = Math.min(88, Math.max(0, bytes[10]));
  samples[0] = predictor / 32768;

  let outIdx = 1;
  for (let pos = 11; pos < bytes.length && outIdx < count; pos++) {
    const packed = bytes[pos];
    for (let shift = 0; shift < 8 && outIdx < count; shift += 4) {
      const nibble = (packed >> shift) & 0x0f;
      const step = IMA_STEP_TABLE[index];
      let delta = step >> 3;
      if (nibble & 4) delta += step;
      if (nibble & 2) delta += step >> 1;
      if (nibble & 1) delta += step >> 2;
      predictor += nibble & 8 ? -delta : delta;
      if (predictor > 32767) predictor = 32767;
      else if (predictor < -32768) predictor = -32768;
      index += IMA_INDEX_TABLE[nibble];
      if (index < 0) index = 0;
      else if (index > 88) index = 88;
      samples[outIdx++] = predictor / 32768;
    }
  }
  return { rate, samples };
}

export function decodeAudioBlock(bytes: Uint8Array) {
  if (bytes.length >= 4 && bytes[0] === 0x41 && bytes[1] === 0x44 && bytes[2] === 0x50 && bytes[3] === 0x43) {
    return decodeAdpcm(bytes);
  }
  return decodePcm(bytes);
}

const WORKLET_CODE = `
class NovaDeskPcmRing extends AudioWorkletProcessor {
  constructor() {
    super();
    this.cap = Math.max(16384, Math.ceil(sampleRate * 0.5));
    this.ring = new Float32Array(this.cap);
    this.read = 0;
    this.write = 0;
    this.count = 0;
    this.priming = true;
    this.lastOut = 0;
    this.resampPos = 0;
    this.prevSample = 0;
    this.hasPrev = false;
    this.lastInRate = 0;
    this.prefill = Math.min(Math.floor(this.cap * 0.25), Math.max(512, Math.round(sampleRate * 0.04)));
    this.target = Math.min(Math.floor(this.cap * 0.35), Math.max(1024, Math.round(sampleRate * 0.05)));
    this.maxBuf = Math.min(Math.floor(this.cap * 0.8), Math.max(2048, Math.round(sampleRate * 0.14)));
    this.port.onmessage = (e) => {
      const msg = e.data;
      const raw = msg instanceof Float32Array ? msg : msg?.samples;
      if (!(raw instanceof Float32Array) || raw.length === 0) return;
      const inRate = typeof msg?.rate === "number" && msg.rate > 0 ? msg.rate : sampleRate;
      let src = raw;
      if (inRate !== sampleRate) {
        // Continuous-phase linear resampler eliminates 50 Hz block-boundary buzz.
        if (this.lastInRate !== inRate) {
          this.lastInRate = inRate;
          this.resampPos = 0;
          this.prevSample = raw[0];
          this.hasPrev = true;
        }
        const step = inRate / sampleRate;
        const maxOut = Math.ceil((raw.length + 2) / step) + 2;
        const out = new Float32Array(maxOut);
        let written = 0;
        let pos = this.resampPos;
        const len = raw.length;
        while (pos < len) {
          let s0;
          let s1;
          let frac;
          if (pos < 0) {
            s0 = this.hasPrev ? this.prevSample : raw[0];
            s1 = raw[0];
            frac = pos + 1;
          } else {
            const idx = Math.floor(pos);
            frac = pos - idx;
            s0 = raw[idx];
            s1 = idx + 1 < len ? raw[idx + 1] : s0;
          }
          if (written < maxOut) {
            out[written++] = s0 + (s1 - s0) * frac;
          }
          pos += step;
        }
        this.resampPos = pos - len;
        this.prevSample = raw[len - 1];
        this.hasPrev = true;
        src = out.subarray(0, written);
      } else {
        this.lastInRate = inRate;
        this.resampPos = 0;
        this.prevSample = raw[raw.length - 1];
        this.hasPrev = true;
      }
      // Trim only the oldest excess down to target depth instead of dropping the whole buffer.
      if (this.count + src.length > this.maxBuf) {
        const drop = Math.min(this.count, this.count + src.length - this.target);
        this.read = (this.read + drop) % this.cap;
        this.count -= drop;
      }
      for (let i = 0; i < src.length; i++) {
        this.ring[this.write] = src[i];
        this.write = (this.write + 1) % this.cap;
      }
      this.count = Math.min(this.cap, this.count + src.length);
      if (this.priming && this.count >= this.prefill) {
        this.priming = false;
      }
    };
  }
  process(_inputs, outputs) {
    const out = outputs[0]?.[0];
    if (!out) return true;
    for (let i = 0; i < out.length; i++) {
      if (!this.priming && this.count > 0) {
        const s = this.ring[this.read];
        this.read = (this.read + 1) % this.cap;
        this.count--;
        this.lastOut = s;
        out[i] = s;
      } else {
        this.priming = true;
        // Exponential fade toward zero avoids audible clicks/pops on underrun.
        this.lastOut *= 0.92;
        if (Math.abs(this.lastOut) < 1e-4) this.lastOut = 0;
        out[i] = this.lastOut;
      }
    }
    return true;
  }
}
registerProcessor("novadesk-pcm-ring", NovaDeskPcmRing);
`;

export type PlaybackHandler = ((bytes: Uint8Array) => void) & { dispose: () => void };

export function playback(ctx: AudioContext): PlaybackHandler {
  let next = 0;
  let workletNode: AudioWorkletNode | null = null;
  let workletReady = false;
  let disposed = false;

  if (
    typeof AudioWorkletNode !== "undefined" &&
    ctx.audioWorklet &&
    typeof Blob !== "undefined" &&
    typeof URL !== "undefined" &&
    typeof URL.createObjectURL === "function"
  ) {
    const url = URL.createObjectURL(new Blob([WORKLET_CODE], { type: "application/javascript" }));
    void ctx.audioWorklet
      .addModule(url)
      .then(() => {
        URL.revokeObjectURL(url);
        if (disposed || ctx.state === "closed") return;
        const node = new AudioWorkletNode(ctx, "novadesk-pcm-ring");
        node.connect(ctx.destination);
        workletNode = node;
        workletReady = true;
      })
      .catch(() => {
        URL.revokeObjectURL(url);
      });
  }

  const handler = ((bytes: Uint8Array) => {
    if (disposed || ctx.state === "closed") return;
    if (ctx.state === "suspended") {
      void ctx.resume?.().catch(() => {});
      return;
    }
    if (ctx.state !== "running") return;
    const pcm = decodeAudioBlock(bytes);
    if (!pcm) return;

    if (workletReady && workletNode) {
      workletNode.port.postMessage({ samples: pcm.samples, rate: pcm.rate }, [pcm.samples.buffer]);
      return;
    }

    if (next > ctx.currentTime + 0.12) return;
    const buffer = ctx.createBuffer(1, pcm.samples.length, pcm.rate);
    buffer.getChannelData(0).set(pcm.samples);
    const source = ctx.createBufferSource();
    source.buffer = buffer;
    source.connect(ctx.destination);
    if (next < ctx.currentTime + 0.002) next = ctx.currentTime + 0.04;
    source.start(next);
    next += buffer.duration;
  }) as PlaybackHandler;

  handler.dispose = () => {
    disposed = true;
    workletReady = false;
    if (workletNode) {
      try {
        workletNode.port.onmessage = null;
        workletNode.disconnect();
      } catch {
        // Ignore disconnect errors on closing context
      }
      workletNode = null;
    }
  };

  return handler;
}
