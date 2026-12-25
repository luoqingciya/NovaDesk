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

  it("anchors unclamped pinch-zoom exactly under the finger midpoint", () => {
    const touch = new TouchViewport();
    const send = vi.fn();
    // Midpoint at x=125 -> remote normalized x = 125 / 200 = 0.625.
    touch.update("touchstart", [{ x: 100, y: 100 }, { x: 150, y: 100 }], 0, rect, 1, send);
    // Spread 2x symmetrically around x=125 -> zoom = 2, dw = 400.
    touch.update("touchmove", [{ x: 75, y: 100 }, { x: 175, y: 100 }], 30, rect, 1, send);
    expect(touch.zoom).toBe(2);
    const scaled = { dx: -100, dy: 0, dw: 400, dh: 200 };
    touch.position(scaled);
    // Remote x=0.625 must land at scaled.dx + 0.625 * 400 = 125 => scaled.dx = -125.
    expect(scaled.dx).toBe(-125);
    expect(send).not.toHaveBeenCalled();
  });

  it("maps parallel two-finger swipes at 1x zoom to remote scroll events", () => {
    const touch = new TouchViewport();
    const send = vi.fn();
    touch.update("touchstart", [{ x: 80, y: 100 }, { x: 120, y: 100 }], 0, rect, 1, send);
    touch.update("touchmove", [{ x: 80, y: 130 }, { x: 120, y: 130 }], 20, rect, 1, send);
    expect(touch.zoom).toBeUndefined();
    expect(send.mock.calls.flat()).toEqual([{ kind: "pointer_scroll", dx: 0, dy: 1 }]);
  });
});
