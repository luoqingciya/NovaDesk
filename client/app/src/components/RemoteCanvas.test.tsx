import { act, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { createTestBridge } from "../api/clientBridge";
import { RemoteCanvas } from "./RemoteCanvas";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function setup() {
  const h = createTestBridge(true);
  await h.bridge.startCall("918273645", "control", "");
  h.pushRemoteAccept("control");
  const decoded = vi.fn();
  const { getByLabelText } = render(
    <RemoteCanvas bridge={h.bridge} inputEnabled scaleMode="fit" zoom={1} embedded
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
