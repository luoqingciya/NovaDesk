export interface WheelAccumulator {
  x: number;
  y: number;
  lastAt: number;
}

export interface WheelDeltaInput {
  deltaMode: number;
  deltaX: number;
  deltaY: number;
}

const TRACKPAD_STEP_PX = 48;
const ACCUM_RESET_MS = 180;

/**
 * Maps discrete desktop wheel notches (~100-120px) 1:1 immediately while
 * accumulating fine trackpad pixel deltas (<80px) to prevent overscrolling.
 */
export function accumulateWheelEvent(
  acc: WheelAccumulator,
  e: WheelDeltaInput,
  now: number,
): { dx: number; dy: number } {
  let dx = 0;
  let dy = 0;
  if (e.deltaMode === 0) {
    if (now - acc.lastAt > ACCUM_RESET_MS) {
      acc.x = 0;
      acc.y = 0;
    }
    acc.lastAt = now;
    if (Math.abs(e.deltaY) >= 80) {
      acc.y = 0;
      const mag = Math.max(1, Math.min(3, Math.round(Math.abs(e.deltaY) / 120)));
      dy = e.deltaY < 0 ? mag : -mag;
    } else if (e.deltaY !== 0) {
      if ((e.deltaY > 0 && acc.y < 0) || (e.deltaY < 0 && acc.y > 0)) acc.y = 0;
      acc.y += e.deltaY;
      if (Math.abs(acc.y) >= TRACKPAD_STEP_PX) {
        const steps = Math.trunc(acc.y / TRACKPAD_STEP_PX);
        acc.y -= steps * TRACKPAD_STEP_PX;
        dy = Math.max(-3, Math.min(3, -steps));
      }
    }
    if (Math.abs(e.deltaX) >= 80) {
      acc.x = 0;
      const mag = Math.max(1, Math.min(3, Math.round(Math.abs(e.deltaX) / 120)));
      dx = e.deltaX > 0 ? mag : -mag;
    } else if (e.deltaX !== 0) {
      if ((e.deltaX > 0 && acc.x < 0) || (e.deltaX < 0 && acc.x > 0)) acc.x = 0;
      acc.x += e.deltaX;
      if (Math.abs(acc.x) >= TRACKPAD_STEP_PX) {
        const steps = Math.trunc(acc.x / TRACKPAD_STEP_PX);
        acc.x -= steps * TRACKPAD_STEP_PX;
        dx = Math.max(-3, Math.min(3, steps));
      }
    }
  } else {
    dy = e.deltaY === 0 ? 0 : e.deltaY < 0 ? 1 : -1;
    dx = e.deltaX === 0 ? 0 : e.deltaX > 0 ? 1 : -1;
  }
  return { dx, dy };
}
