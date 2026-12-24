import { fireEvent, render, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { createTestBridge } from "../api/clientBridge";
import { SessionAudio } from "./SessionAudio";
import { decodeAdpcm, decodeAudioBlock, decodePcm, playback } from "./pcm";

it("decodes a 20ms little-endian signed block and rejects truncated data", () => {
  const bytes = new Uint8Array(1924);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, 48000, true);
  view.setInt16(4, -32768, true);
  view.setInt16(6, 16384, true);
  expect(decodePcm(bytes)?.samples.slice(0, 2)).toEqual(new Float32Array([-1, 0.5]));
  expect(decodePcm(bytes.subarray(0, 1923))).toBeUndefined();
});

it("decodes 4:1 IMA-ADPCM audio blocks via ADPC header", () => {
  const rate = 48000;
  const count = rate / 50; // 960 samples
  const nibbleBytes = Math.ceil((count - 1) / 2); // 480 bytes
  const bytes = new Uint8Array(11 + nibbleBytes);
  bytes.set([0x41, 0x44, 0x50, 0x43], 0); // "ADPC"
  const view = new DataView(bytes.buffer);
  view.setUint32(4, rate, true);
  view.setInt16(8, 16384, true); // initial sample = 0.5
  bytes[10] = 0; // initial index
  const decoded = decodeAudioBlock(bytes);
  expect(decoded?.rate).toBe(48000);
  expect(decoded?.samples.length).toBe(960);
  expect(decoded?.samples[0]).toBeCloseTo(0.5);
  expect(decodeAdpcm(bytes.subarray(0, 10))).toBeUndefined();
});

it("sends host approval only after an explicit click", async () => {
  const { bridge } = createTestBridge(true);
  const call = vi.spyOn(bridge, "setAudio");
  const ui = render(<SessionAudio host zh bridge={bridge} sid="current" status="requested" />);
  expect(call).not.toHaveBeenCalled();
  fireEvent.click(ui.getByText("允许共享"));
  await waitFor(() => expect(call).toHaveBeenCalledWith("current", true));
  ui.unmount();
});

it("stops listening when the viewer is closed", async () => {
  const { bridge } = createTestBridge(true);
  const call = vi.spyOn(bridge, "setAudio");
  const close = vi.fn(async () => {});
  vi.stubGlobal("AudioContext", class { close = close; async resume() {} });
  try {
    const ui = render(<SessionAudio zh bridge={bridge} sid="current" status="off" />);
    fireEvent.click(ui.getByLabelText("请求收听系统声音"));
    await waitFor(() => expect(call).toHaveBeenCalledWith("current", true, expect.any(Function)));
    ui.unmount();
    expect(close).toHaveBeenCalledOnce();
    expect(call).toHaveBeenLastCalledWith("current", false);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("caps playback latency and reschedules after a gap", () => {
  const start = vi.fn();
  const ctx = {
    state: "running", currentTime: 5, destination: {},
    createBuffer: () => ({ duration: 0.02, getChannelData: () => new Float32Array(960) }),
    createBufferSource: () => ({ connect: vi.fn(), start }),
  };
  const queue = playback(ctx as unknown as AudioContext);
  const block = new Uint8Array(1924);
  new DataView(block.buffer).setUint32(0, 48000, true);
  for (let i = 0; i < 100; i++) queue(block);
  expect(start.mock.calls.length).toBeLessThanOrEqual(5);
  expect(start.mock.calls[0][0]).toBeCloseTo(5.04);
  ctx.currentTime = 8;
  queue(block);
  expect(start.mock.calls.at(-1)?.[0]).toBeCloseTo(8.04);
  ctx.state = "closed";
  start.mockClear();
  queue(block);
  expect(start).not.toHaveBeenCalled();
});
