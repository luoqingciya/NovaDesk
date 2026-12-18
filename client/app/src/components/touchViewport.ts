import type { RemoteInputEvent } from "../types/session";

type Point = { x: number; y: number };
type Rect = { dx: number; dy: number; dw: number; dh: number };
type Send = (event: RemoteInputEvent) => void;
const distance = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);
const clamp = (value: number, max: number) => Math.min(max, Math.max(-max, value));

export class TouchViewport {
  private x = 0;
  private y = 0;
  private start?: Point;
  private startedAt = 0;
  private dragging = false;
  private pair?: Point[];
  zoom?: number;

  position(rect: Rect) {
    this.x = clamp(this.x, Math.max(0, -rect.dx));
    this.y = clamp(this.y, Math.max(0, -rect.dy));
    rect.dx += this.x;
    rect.dy += this.y;
  }

  cancel() {
    this.start = this.pair = this.zoom = undefined;
    this.dragging = false;
  }

  reset() {
    this.x = this.y = 0;
  }

  update(type: string, points: Point[], time: number, rect: Rect, zoom: number, send: Send) {
    const { dx, dy, dw, dh } = rect;
    const move = (p: Point) => send({
      kind: "pointer_move", monitor_id: 1,
      norm_x: Math.max(0, Math.min(1, (p.x - dx) / dw)),
      norm_y: Math.max(0, Math.min(1, (p.y - dy) / dh)),
    });
    const button = (pressed: boolean, right = false) =>
      send({ kind: "pointer_button", pressed, button: right ? "right" : "left" });
    const [a, b] = points;
    if (type === "touchcancel") {
      if (this.dragging) button(false);
      this.cancel();
      return;
    }
    if (b) {
      if (this.dragging) button(false);
      this.dragging = false;
      this.start = undefined;
      if (this.pair && type === "touchmove") {
        const [u, v] = this.pair;
        const current = this.zoom ?? zoom;
        this.zoom = Math.min(5, Math.max(1, current * distance(a, b) / Math.max(1, distance(u, v))));
        // Keep the same remote point under the moving midpoint.
        const ratio = this.zoom / current;
        this.x += (a.x + b.x) / 2 - dx - ((u.x + v.x) / 2 - dx) * ratio;
        this.y += (a.y + b.y) / 2 - dy - ((u.y + v.y) / 2 - dy) * ratio;
      }
      this.pair = points;
      return;
    }
    this.pair = undefined;
    if (type === "touchstart") {
      if (a.x >= dx && a.x <= dx + dw && a.y >= dy && a.y <= dy + dh) {
        this.start = a;
        this.startedAt = time;
      }
    } else if (this.start && a && distance(a, this.start) > 7 && !this.dragging) {
      move(this.start);
      button(true);
      this.dragging = true;
    }
    if (this.dragging && a) move(a);
    if (!a) {
      if (this.dragging) button(false);
      else if (this.start) {
        move(this.start);
        const right = time - this.startedAt >= 500;
        button(true, right);
        button(false, right);
      }
      this.start = undefined;
      this.dragging = false;
    }
  }
}
