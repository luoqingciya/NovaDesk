import { describe, expect, it, vi } from "vitest";
import { TouchViewport } from "./touchViewport";

describe("mobile viewport", () => {
  const rect = { dx: 0, dy: 50, dw: 200, dh: 100 };
  const center = { x: 100, y: 100 };
  const edge = { x: 200, y: 100 };

  it("ignores letterboxing and sends a right click after a hold", () => {
    const touch = new TouchViewport();
    const send = vi.fn();
    touch.update("touchstart", [{ x: 30, y: 10 }], 0, rect, 1, send);
    touch.update("touchend", [], 20, rect, 1, send);
    touch.update("touchstart", [center], 100, rect, 1, send);
    expect(send).not.toHaveBeenCalled();
    touch.update("touchend", [], 700, rect, 1, send);
    expect(send.mock.calls.flat()).toEqual([
      { kind: "pointer_move", norm_x: 0.5, norm_y: 0.5, monitor_id: 1 },
      { kind: "pointer_button", button: "right", pressed: true },
      { kind: "pointer_button", button: "right", pressed: false },
    ]);
  });

  it("zooms around the fingers without clicking on lift", () => {
    const touch = new TouchViewport();
    const send = vi.fn();
    touch.update("touchstart", [center], 0, rect, 1, send);
    touch.update("touchstart", [center, edge], 10, rect, 1, send);
    touch.update("touchmove", [{ x: 0, y: 100 }, edge], 40, rect, 1, send);
    expect(touch.zoom).toBe(2);
    const scaled = { dx: -100, dy: 0, dw: 400, dh: 200 };
    touch.position(scaled);
    expect(scaled.dx).toBe(-200);
    touch.update("touchend", [center], 70, scaled, 1, send);
    touch.update("touchend", [], 90, scaled, 1, send);
    expect(send).not.toHaveBeenCalled();
  });

  it("releases a drag on cancellation", () => {
    const touch = new TouchViewport();
    const send = vi.fn();
    touch.update("touchstart", [center], 0, rect, 1, send);
    touch.update("touchmove", [edge], 100, rect, 1, send);
    touch.update("touchcancel", [], 120, rect, 1, send);
    expect(send).toHaveBeenLastCalledWith({ kind: "pointer_button", button: "left", pressed: false });
  });
});
