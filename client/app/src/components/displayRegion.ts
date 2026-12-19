export interface Geometry {
  id: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

export function displayRegion(list: Geometry[], id: number): Geometry | undefined {
  const base = list.find(m => m.id === 1);
  const m = list.find(m => m.id === id);
  if (!base || !m || id === 1 || !(m.width > 0 && m.height > 0)) return;
  const x = m.x - base.x, y = m.y - base.y;
  if (!(x >= 0 && y >= 0 && x + m.width <= base.width && y + m.height <= base.height)) return;
  return { id, x: x / base.width, y: y / base.height, width: m.width / base.width, height: m.height / base.height };
}

export function sourceRect(w: number, h: number, region?: Geometry) {
  if (!region) return [0, 0, w, h];
  const x = Math.min(w - 1, Math.round(region.x * w));
  const y = Math.min(h - 1, Math.round(region.y * h));
  return [x, y, Math.max(1, Math.round((region.x + region.width) * w) - x),
    Math.max(1, Math.round((region.y + region.height) * h) - y)];
}
