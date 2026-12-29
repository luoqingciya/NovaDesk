import type { VideoFrameMessage } from "../types/session";

export interface TileDiffPatch {
  x: number;
  y: number;
  w: number;
  h: number;
  bytes: Uint8Array<ArrayBuffer>;
}

export interface ParsedTileDiff {
  encW: number;
  encH: number;
  patches: TileDiffPatch[];
}

export function toContiguousBytes(raw: unknown): Uint8Array | null {
  if (raw instanceof ArrayBuffer) {
    return new Uint8Array(raw);
  }
  if (ArrayBuffer.isView(raw)) {
    return new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength);
  }
  if (Array.isArray(raw)) {
    return Uint8Array.from(raw);
  }
  return null;
}

export function decodeVideoFrameBuffer(raw: unknown): VideoFrameMessage | null {
  const bytes = toContiguousBytes(raw);
  if (!bytes || bytes.byteLength <= 16) {
    return null;
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  // NDS1 contains host timing, clock-corrected by the native receiver.
  // bytes[4]: 0=JPEG, 1=H.264 keyframe, 2=H.264 delta (P-frame), 3=JPEG-TILES (NDVT).
  // bytes[6] bit 7 (0x80): frame already cropped to active monitor by host.
  if (view.getUint32(0) === 0x4e445331) {
    if (bytes.length <= 40 || bytes[4] > 3 || bytes[7] > 3) return null;
    const codecTag = bytes[4];
    const codec =
      codecTag === 1 || codecTag === 2
        ? "H.264"
        : codecTag === 3
          ? "JPEG-TILES"
          : "JPEG";
    return {
      srcWidth: view.getUint32(8, true),
      srcHeight: view.getUint32(12, true),
      ptsMs: Number(view.getBigUint64(16, true)),
      encodedBytes: bytes.subarray(40),
      stream: {
        codec,
        keyframe: codecTag !== 2 && codecTag !== 3,
        hostCropped: (bytes[6] & 0x80) !== 0,
        targetFps: bytes[5],
        tier: bytes[7],
        captureMs: view.getUint32(24, true) / 1000,
        encodeMs: view.getUint32(28, true) / 1000,
        receivedMs: Number(view.getBigUint64(32, true)),
      },
    };
  }
  const srcWidth = view.getUint32(0, true);
  const srcHeight = view.getUint32(4, true);
  const low = view.getUint32(8, true);
  const high = view.getUint32(12, true);
  const ptsMs = high * 4294967296 + low;
  const encodedBytes = bytes.subarray(16);
  return { srcWidth, srcHeight, ptsMs, encodedBytes };
}

export function parseTileDiff(view: Uint8Array): ParsedTileDiff | null {
  if (view.byteLength < 10) return null;
  const dv = new DataView(view.buffer, view.byteOffset, view.byteLength);
  if (dv.getUint32(0) !== 0x4e445654) return null; // "NDVT"
  const encW = dv.getUint16(4, true);
  const encH = dv.getUint16(6, true);
  const count = dv.getUint16(8, true);
  if (!encW || !encH || !count || count > 256) return null;
  const patches: TileDiffPatch[] = [];
  let pos = 10;
  for (let i = 0; i < count; i++) {
    if (pos + 12 > view.byteLength) return null;
    const x = dv.getUint16(pos, true);
    const y = dv.getUint16(pos + 2, true);
    const w = dv.getUint16(pos + 4, true);
    const h = dv.getUint16(pos + 6, true);
    const len = dv.getUint32(pos + 8, true);
    pos += 12;
    if (pos + len > view.byteLength) return null;
    const slice = view.subarray(pos, pos + len);
    const bytes = slice.buffer instanceof ArrayBuffer
      ? new Uint8Array(slice.buffer, slice.byteOffset, slice.byteLength)
      : slice.slice();
    patches.push({ x, y, w, h, bytes });
    pos += len;
  }
  return { encW, encH, patches };
}
