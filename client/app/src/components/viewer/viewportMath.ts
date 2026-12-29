import type { PointerButton, ScaleMode } from "../../types/session";

export interface DrawRect {
  dx: number;
  dy: number;
  dw: number;
  dh: number;
  srcW: number;
  srcH: number;
}

export function computeDrawRect(
  cw: number,
  ch: number,
  srcW: number,
  srcH: number,
  mode: ScaleMode,
  zoom: number,
  dpr: number,
): DrawRect {
  if (cw <= 0 || ch <= 0 || srcW <= 0 || srcH <= 0) {
    return { dx: 0, dy: 0, dw: cw, dh: ch, srcW: 1, srcH: 1 };
  }
  let baseW = cw;
  let baseH = ch;
  if (mode === "fit") {
    const ratio = Math.min(cw / srcW, ch / srcH);
    baseW = srcW * ratio;
    baseH = srcH * ratio;
  } else if (mode === "actual") {
    const safeDpr = dpr > 0 ? dpr : 1;
    baseW = srcW / safeDpr;
    baseH = srcH / safeDpr;
  }
  const dw = baseW * Math.max(1.0, zoom);
  const dh = baseH * Math.max(1.0, zoom);
  const dx = (cw - dw) * 0.5;
  const dy = (ch - dh) * 0.5;
  return { dx, dy, dw, dh, srcW, srcH };
}

export function isModifierVk(vk: number): boolean {
  return (
    vk === 0x10 ||
    vk === 0x11 ||
    vk === 0x12 ||
    vk === 0x5b ||
    vk === 0x5c ||
    (vk >= 0xa0 && vk <= 0xa5)
  );
}

export function mapPointerButton(button: number): PointerButton | null {
  switch (button) {
    case 0:
      return "left";
    case 1:
      return "middle";
    case 2:
      return "right";
    default:
      return null;
  }
}
