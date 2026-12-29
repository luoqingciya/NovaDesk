import { describe, expect, it } from "vitest";
import { parseSharedCredentials } from "./validators";
import { parseTileDiff } from "./wire";

function buildTileDiffBuffer(
  encW: number,
  encH: number,
  patches: Array<{ x: number; y: number; w: number; h: number; payload: number[] }>,
  opts?: { magic?: number; countOverride?: number },
): Uint8Array {
  const totalLen =
    10 + patches.reduce((sum, p) => sum + 12 + p.payload.length, 0);
  const buf = new Uint8Array(totalLen);
  const dv = new DataView(buf.buffer);
  dv.setUint32(0, opts?.magic ?? 0x4e445654); // "NDVT"
  dv.setUint16(4, encW, true);
  dv.setUint16(6, encH, true);
  dv.setUint16(8, opts?.countOverride ?? patches.length, true);
  let pos = 10;
  for (const p of patches) {
    dv.setUint16(pos, p.x, true);
    dv.setUint16(pos + 2, p.y, true);
    dv.setUint16(pos + 4, p.w, true);
    dv.setUint16(pos + 6, p.h, true);
    dv.setUint32(pos + 8, p.payload.length, true);
    pos += 12;
    buf.set(p.payload, pos);
    pos += p.payload.length;
  }
  return buf;
}

describe("parseTileDiff", () => {
  it("parses valid multi-patch NDVT payloads including subarray offsets", () => {
    const raw = buildTileDiffBuffer(1920, 1080, [
      { x: 64, y: 128, w: 64, h: 64, payload: [0xff, 0xd8, 0x01, 0xd9] },
      { x: 320, y: 256, w: 128, h: 64, payload: [0xff, 0xd8, 0x02, 0x03, 0xd9] },
    ]);
    // Wrap inside a larger buffer with non-zero byteOffset (matches NDS1 40-byte prefix).
    const wrapped = new Uint8Array(40 + raw.length);
    wrapped.set(raw, 40);
    const parsed = parseTileDiff(wrapped.subarray(40));

    expect(parsed).not.toBeNull();
    expect(parsed?.encW).toBe(1920);
    expect(parsed?.encH).toBe(1080);
    expect(parsed?.patches).toHaveLength(2);
    expect(parsed?.patches[0]).toMatchObject({ x: 64, y: 128, w: 64, h: 64 });
    expect(Array.from(parsed?.patches[0].bytes ?? [])).toEqual([0xff, 0xd8, 0x01, 0xd9]);
    expect(parsed?.patches[1]).toMatchObject({ x: 320, y: 256, w: 128, h: 64 });
    expect(Array.from(parsed?.patches[1].bytes ?? [])).toEqual([0xff, 0xd8, 0x02, 0x03, 0xd9]);
  });

  it("rejects bad magic, empty/oversized counts, and truncated payloads", () => {
    expect(parseTileDiff(new Uint8Array(9))).toBeNull();

    const badMagic = buildTileDiffBuffer(
      1280,
      720,
      [{ x: 0, y: 0, w: 64, h: 64, payload: [1, 2] }],
      { magic: 0x12345678 },
    );
    expect(parseTileDiff(badMagic)).toBeNull();

    const zeroCount = buildTileDiffBuffer(1280, 720, [], { countOverride: 0 });
    expect(parseTileDiff(zeroCount)).toBeNull();

    const tooMany = buildTileDiffBuffer(1280, 720, [], { countOverride: 257 });
    expect(parseTileDiff(tooMany)).toBeNull();

    const valid = buildTileDiffBuffer(1280, 720, [
      { x: 0, y: 0, w: 64, h: 64, payload: [0xff, 0xd8, 0xff, 0xd9] },
    ]);
    // Truncate payload by 1 byte
    expect(parseTileDiff(valid.subarray(0, valid.length - 1))).toBeNull();
    // Truncate patch header
    expect(parseTileDiff(valid.subarray(0, 15))).toBeNull();
  });
});

describe("parseSharedCredentials", () => {
  it("parses formatted device ID and 6-character password", () => {
    expect(parseSharedCredentials("482 910 374 (A3K9M2)")).toEqual({
      id: "482910374",
      password: "A3K9M2",
    });
    expect(parseSharedCredentials("  desk_01 (12abCD)  ")).toEqual({
      id: "desk_01",
      password: "12abCD",
    });
  });

  it("rejects malformed strings, too-short IDs, or non-6-char passwords", () => {
    expect(parseSharedCredentials("123 (A3K9M2)")).toBeNull();
    expect(parseSharedCredentials("482910374 (SHORT)")).toBeNull();
    expect(parseSharedCredentials("482910374 (TOOLONG)")).toBeNull();
    expect(parseSharedCredentials("482910374")).toBeNull();
  });
});
