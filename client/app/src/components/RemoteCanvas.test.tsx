import { displayRegion, sourceRect, type Geometry } from "./displayRegion";
import { act, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { createTestBridge, decodeVideoFrameBuffer, normalizeTestSignalUrl } from "../api/clientBridge";
import { keyboardEventToVk } from "../utils/keyMap";
import { RemoteCanvas } from "./RemoteCanvas";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function setup(region?: Geometry) {
  const h = createTestBridge(true);
  await h.bridge.startCall("918273645", "control", "");
  h.pushRemoteAccept("control");
  const decoded = vi.fn();
  const { getByLabelText } = render(
    <RemoteCanvas region={region} bridge={h.bridge} inputEnabled scaleMode="fit" zoom={1} embedded
      waitingText="waiting" readOnlyHint="read only" controlHint="desktop"
      fullscreenBtnLabel="full" exitFullscreenBtnLabel="exit" onDecodedFrame={decoded} />
  );
  return { h, decoded, canvas: getByLabelText("desktop") };
}

it("flushes the newest pending mouse position before releasing a drag", async () => {
  const { h, canvas } = await setup();
  vi.stubGlobal("PointerEvent", MouseEvent);
  vi.spyOn(performance, "now").mockReturnValue(100);
  fireEvent.pointerDown(canvas, { button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerMove(canvas, { clientX: 0, clientY: 1 });
  fireEvent.pointerMove(canvas, { clientX: 1, clientY: 1 });
  fireEvent.pointerUp(canvas, { button: 0, clientX: 1, clientY: 1 });
  expect(h.sentInputs.slice(2)).toEqual([
    { kind: "pointer_move", norm_x: 1, norm_y: 1, monitor_id: 1 },
    { kind: "pointer_button", button: "left", pressed: false },
  ]);
});

it("decodes the latest frame immediately after a malformed frame", async () => {
  const { h, decoded } = await setup();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.stubGlobal("Image", class { constructor() { throw new Error("bad image"); } });
  const decode = vi.fn().mockRejectedValueOnce(new Error("bad JPEG"))
    .mockResolvedValue({ width: 1, height: 1, close: vi.fn() });
  vi.stubGlobal("createImageBitmap", decode);
  await act(async () => {
    for (const ptsMs of [1, 2, 3]) {
      h.pushVideoFrame({ srcWidth: 1, srcHeight: 1, ptsMs, encodedBytes: new Uint8Array(24).subarray(16) });
    }
  });
  expect(decode).toHaveBeenCalledTimes(2);
  expect(decode.mock.calls[1][0].size).toBe(8);
  expect(decoded).toHaveBeenCalledTimes(1);
  expect(decoded.mock.calls[0][0].ptsMs).toBe(3);
});

it("crops a scaled desktop with negative origin and targets the same output", async () => {
  const list = [
    { id: 1, x: -1920, y: -120, width: 3840, height: 1200 },
    { id: 2, x: -1920, y: -120, width: 1920, height: 1200 },
    { id: 3, x: 0, y: 0, width: 1920, height: 1080 },
  ];
  const region = displayRegion(list, 3);
  expect(sourceRect(1280, 400, region)).toEqual([640, 40, 640, 360]);
  expect(sourceRect(1280, 400, displayRegion(list, 1))).toEqual([0, 0, 1280, 400]);
  expect(displayRegion(list, 4)).toBeUndefined();
  const { h, canvas } = await setup(region);
  vi.stubGlobal("PointerEvent", MouseEvent);
  fireEvent.pointerDown(canvas, { button: 0, clientX: 0, clientY: 0 });
  expect(h.sentInputs[0]).toMatchObject({ kind: "pointer_move", monitor_id: 3 });
});

it("decodes NDS1 P-frame, tile-diff, and host-cropped header flags", () => {
  const buf = new Uint8Array(48);
  const view = new DataView(buf.buffer);
  view.setUint32(0, 0x4e445331); // "NDS1"
  buf[4] = 2; // H.264 delta
  buf[5] = 60;
  buf[6] = 68 | 0x80; // quality 68 + hostCropped
  buf[7] = 1;
  view.setUint32(8, 1920, true);
  view.setUint32(12, 1080, true);
  const delta = decodeVideoFrameBuffer(buf);
  expect(delta?.stream?.codec).toBe("H.264");
  expect(delta?.stream?.keyframe).toBe(false);
  expect(delta?.stream?.hostCropped).toBe(true);

  buf[4] = 3; // JPEG-TILES
  buf[6] = 70; // not hostCropped
  const tiles = decodeVideoFrameBuffer(buf);
  expect(tiles?.stream?.codec).toBe("JPEG-TILES");
  expect(tiles?.stream?.hostCropped).toBe(false);
});

it("forwards key repeats for editing keys while suppressing repeated modifiers", async () => {
  const { h, canvas } = await setup();
  fireEvent.keyDown(canvas, { code: "Backspace", key: "Backspace", repeat: false });
  fireEvent.keyDown(canvas, { code: "Backspace", key: "Backspace", repeat: true });
  fireEvent.keyDown(canvas, { code: "ControlLeft", key: "Control", repeat: false });
  fireEvent.keyDown(canvas, { code: "ControlLeft", key: "Control", repeat: true });
  expect(h.sentInputs).toEqual([
    { kind: "key", code: 0x08, pressed: true },
    { kind: "key", code: 0x08, pressed: true },
    { kind: "key", code: 0x11, pressed: true },
  ]);
});

it("maps discrete mouse wheel notches 1:1 and accumulates smooth trackpad pixel deltas", async () => {
  const { h, canvas } = await setup();
  vi.spyOn(performance, "now").mockReturnValue(1000);
  // Single discrete desktop mouse wheel click (120px) emits exactly 1 notch immediately.
  fireEvent.wheel(canvas, { deltaY: 120, deltaX: 0, deltaMode: 0 });
  expect(h.sentInputs).toEqual([{ kind: "pointer_scroll", dx: 0, dy: -1 }]);

  // Three small trackpad micro-deltas (-20px each) accumulate to a single +1 scroll notch.
  fireEvent.wheel(canvas, { deltaY: -20, deltaX: 0, deltaMode: 0 });
  fireEvent.wheel(canvas, { deltaY: -20, deltaX: 0, deltaMode: 0 });
  expect(h.sentInputs.length).toBe(1);
  fireEvent.wheel(canvas, { deltaY: -20, deltaX: 0, deltaMode: 0 });
  expect(h.sentInputs.slice(1)).toEqual([{ kind: "pointer_scroll", dx: 0, dy: 1 }]);
});

it("never requests desynchronized canvas 2d contexts that freeze WebView2/Wayland repaints", async () => {
  const { h } = await setup();
  const getCtx = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.stubGlobal("createImageBitmap", vi.fn().mockResolvedValue({ width: 16, height: 16, close: vi.fn() }));
  await act(async () => {
    h.pushVideoFrame({ srcWidth: 16, srcHeight: 16, ptsMs: 1, encodedBytes: new Uint8Array(16) });
  });
  expect(getCtx).toHaveBeenCalled();
  for (const call of getCtx.mock.calls) {
    const opts = call[1] as CanvasRenderingContext2DSettings | undefined;
    expect(opts?.desynchronized).not.toBe(true);
  }
});

it("maps extended keys, NumLock-aware numpad keys, and releases stuck keys on Meta keyup", async () => {
  expect(keyboardEventToVk("PrintScreen", "PrintScreen")).toBe(0x2c);
  expect(keyboardEventToVk("NumLock", "NumLock")).toBe(0x90);
  expect(keyboardEventToVk("NumpadAdd", "+")).toBe(0x6b);
  expect(keyboardEventToVk("Numpad8", "8")).toBe(0x68);
  expect(keyboardEventToVk("Numpad8", "ArrowUp")).toBe(0x26);
  expect(keyboardEventToVk("NumpadDecimal", ".")).toBe(0x6e);
  expect(keyboardEventToVk("NumpadDecimal", "Delete")).toBe(0x2e);
  expect(normalizeTestSignalUrl("::1")).toBe("ws://[::1]:18081/ws/v1");
  expect(normalizeTestSignalUrl("fe80::1")).toBe("ws://[fe80::1]:18081/ws/v1");

  const { h, canvas } = await setup();
  // IME Process events must not emit raw virtual keys
  fireEvent.keyDown(canvas, { code: "KeyA", key: "Process", keyCode: 229 });
  expect(h.sentInputs).toHaveLength(0);

  // Meta+C where OS swallows KeyC keyup -> releasing Meta releases KeyC cleanly
  fireEvent.keyDown(canvas, { code: "MetaLeft", key: "Meta" });
  fireEvent.keyDown(canvas, { code: "KeyC", key: "c" });
  fireEvent.keyUp(canvas, { code: "MetaLeft", key: "Meta" });
  expect(h.sentInputs).toEqual([
    { kind: "key", code: 0x5b, pressed: true },
    { kind: "key", code: 0x43, pressed: true },
    { kind: "key", code: 0x5b, pressed: false },
    { kind: "key", code: 0x43, pressed: false },
  ]);
});
