import { describe, expect, it } from "vitest";
import { computeDrawRect, isModifierVk, mapPointerButton } from "./viewportMath";
import { accumulateWheelEvent } from "./wheelAccumulator";

describe("viewportMath", () => {
  it("computes centered letterboxed rect in fit mode and applies zoom", () => {
    const fit = computeDrawRect(1000, 1000, 1920, 1080, "fit", 1, 1);
    expect(fit.dx).toBeCloseTo(0, 10);
    expect(fit.dy).toBeCloseTo(218.75, 10);
    expect(fit.dw).toBeCloseTo(1000, 10);
    expect(fit.dh).toBeCloseTo(562.5, 10);
    expect(fit.srcW).toBe(1920);
    expect(fit.srcH).toBe(1080);

    const zoomed = computeDrawRect(1000, 1000, 1920, 1080, "fit", 2, 1);
    expect(zoomed.dw).toBeCloseTo(2000, 10);
    expect(zoomed.dh).toBeCloseTo(1125, 10);
    expect(zoomed.dx).toBeCloseTo(-500, 10);
    expect(zoomed.dy).toBeCloseTo(-62.5, 10);
  });

  it("computes DPR-aware 1:1 size in actual mode and full canvas in stretch mode", () => {
    expect(computeDrawRect(1200, 800, 1920, 1080, "actual", 1, 2)).toEqual({
      dx: 120,
      dy: 130,
      dw: 960,
      dh: 540,
      srcW: 1920,
      srcH: 1080,
    });

    expect(computeDrawRect(1200, 800, 1920, 1080, "stretch", 0.5, 1)).toEqual({
      dx: 0,
      dy: 0,
      dw: 1200,
      dh: 800,
      srcW: 1920,
      srcH: 1080,
    });

    expect(computeDrawRect(0, 800, 1920, 1080, "fit", 1, 1)).toEqual({
      dx: 0,
      dy: 0,
      dw: 0,
      dh: 800,
      srcW: 1,
      srcH: 1,
    });
  });

  it("classifies modifier VKs and pointer buttons accurately", () => {
    expect(isModifierVk(0x10)).toBe(true);
    expect(isModifierVk(0x5b)).toBe(true);
    expect(isModifierVk(0xa2)).toBe(true);
    expect(isModifierVk(0x41)).toBe(false);

    expect(mapPointerButton(0)).toBe("left");
    expect(mapPointerButton(1)).toBe("middle");
    expect(mapPointerButton(2)).toBe("right");
    expect(mapPointerButton(4)).toBeNull();
  });
});

describe("accumulateWheelEvent", () => {
  it("emits discrete notches immediately and clamps extreme deltas to 3", () => {
    const acc = { x: 0, y: 0, lastAt: 0 };
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 0, deltaY: 120 }, 100)).toEqual({
      dx: 0,
      dy: -1,
    });
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 0, deltaY: -600 }, 120)).toEqual({
      dx: 0,
      dy: 3,
    });
  });

  it("accumulates trackpad pixel deltas, resets on direction flip and after idle timeout", () => {
    const acc = { x: 0, y: 0, lastAt: 0 };
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 0, deltaY: 30 }, 100)).toEqual({
      dx: 0,
      dy: 0,
    });
    // Reversing direction clears residual positive accumulator
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 0, deltaY: -30 }, 120)).toEqual({
      dx: 0,
      dy: 0,
    });
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 0, deltaY: -20 }, 140)).toEqual({
      dx: 0,
      dy: 1,
    });
    // After >180ms gap, accumulator resets cleanly
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 40, deltaY: 0 }, 500)).toEqual({
      dx: 0,
      dy: 0,
    });
    expect(accumulateWheelEvent(acc, { deltaMode: 0, deltaX: 20, deltaY: 0 }, 750)).toEqual({
      dx: 0,
      dy: 0,
    });
  });

  it("handles line/page deltaMode directly", () => {
    const acc = { x: 0, y: 0, lastAt: 0 };
    expect(accumulateWheelEvent(acc, { deltaMode: 1, deltaX: 3, deltaY: -3 }, 100)).toEqual({
      dx: 1,
      dy: 1,
    });
  });
});
