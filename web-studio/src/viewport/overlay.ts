import type { Evaluated } from "./evaluate";
import { HANDLES, anchorPoint, handlePoint, seen, seenCorners, type Box, type Handle, type Point } from "./geometry";

export interface View { zoom: number; x: number; y: number }
export interface OverlayState {
  view: View; width: number; height: number; dpr: number;
  comp: { width: number; height: number };
  safeAreas: boolean; thirds: boolean;
  hover: Evaluated | null; selected: Evaluated[]; handles: Evaluated | null;
  guides: { x: number[]; y: number[] }; marquee: Box | null; draft: Box | null;
  accent: string; contrast: string; soft: string; selection: string;
}
export type Grip = { kind: "resize"; handle: Handle } | { kind: "rotate" } | { kind: "anchor" };

export const toScreen = (v: View, p: Point): Point => ({ x: v.x + p.x * v.zoom, y: v.y + p.y * v.zoom });
export const fromScreen = (v: View, p: Point): Point => ({ x: (p.x - v.x) / v.zoom, y: (p.y - v.y) / v.zoom });

function rotateGrip(e: Evaluated, v: View): { from: Point; at: Point } {
  const on = (hy: 0 | -1 | 1) => toScreen(v, seen(e, handlePoint(e, { hx: 0, hy })));
  const from = on(-1), foot = on(1), flat = (e.rotation - 90) * Math.PI / 180;
  const a = e.lens ? Math.atan2(from.y - foot.y, from.x - foot.x) : flat, s = !e.lens && e.scaleY < 0 ? -22 : 22;
  return { from, at: { x: from.x + Math.cos(a) * s, y: from.y + Math.sin(a) * s } };
}
const gripHandles = (e: Evaluated, v: View): readonly Handle[] =>
  Math.min(Math.abs(e.width * e.scaleX), Math.abs(e.height * e.scaleY)) * v.zoom < 28 ? HANDLES.slice(0, 4) : HANDLES;

export function gripAt(e: Evaluated, v: View, p: Point): Grip | null {
  const near = (q: Point, r: number) => Math.hypot(p.x - q.x, p.y - q.y) <= r;
  for (const handle of gripHandles(e, v)) if (near(toScreen(v, seen(e, handlePoint(e, handle))), 7)) return { kind: "resize", handle };
  if (near(rotateGrip(e, v).at, 8)) return { kind: "rotate" };
  return near(toScreen(v, seen(e, anchorPoint(e))), 7) ? { kind: "anchor" } : null;
}

export function drawOverlay(c: CanvasRenderingContext2D, s: OverlayState): void {
  c.setTransform(s.dpr, 0, 0, s.dpr, 0, 0);
  c.clearRect(0, 0, s.width, s.height);
  const snap = (v: number) => Math.round(v) + 0.5;
  const line = (x1: number, y1: number, x2: number, y2: number) => { c.beginPath(); c.moveTo(x1, y1); c.lineTo(x2, y2); c.stroke(); };
  const box = (b: Box) => {
    const p = toScreen(s.view, { x: b.left, y: b.top }), q = toScreen(s.view, { x: b.right, y: b.bottom });
    return [snap(p.x), snap(p.y), Math.round(q.x - p.x), Math.round(q.y - p.y)] as const;
  };
  const outline = (e: Evaluated) => {
    c.beginPath();
    seenCorners(e).forEach((p, i) => { const q = toScreen(s.view, p); if (i) c.lineTo(q.x, q.y); else c.moveTo(q.x, q.y); });
    c.closePath(); c.stroke();
  };
  c.lineWidth = 1;
  if (s.safeAreas) {
    c.strokeStyle = s.soft;
    for (const m of [0.05, 0.1]) c.strokeRect(...box({ left: s.comp.width * m, top: s.comp.height * m, right: s.comp.width * (1 - m), bottom: s.comp.height * (1 - m) }));
  }
  if (s.thirds) {
    c.strokeStyle = "rgb(255 255 255 / 38%)";
    for (const m of [1 / 3, 2 / 3]) {
      const p = toScreen(s.view, { x: s.comp.width * m, y: s.comp.height * m }), a = toScreen(s.view, { x: 0, y: 0 }), b = toScreen(s.view, { x: s.comp.width, y: s.comp.height });
      line(snap(p.x), a.y, snap(p.x), b.y); line(a.x, snap(p.y), b.x, snap(p.y));
    }
  }
  c.strokeStyle = s.accent;
  if (s.hover) { c.globalAlpha = 0.6; outline(s.hover); c.globalAlpha = 1; }
  s.selected.forEach(outline);
  for (const x of s.guides.x) { const p = snap(s.view.x + x * s.view.zoom); line(p, 0, p, s.height); }
  for (const y of s.guides.y) { const p = snap(s.view.y + y * s.view.zoom); line(0, p, s.width, p); }
  if (s.handles) {
    const e = s.handles, r = rotateGrip(e, s.view);
    c.fillStyle = s.contrast;
    line(r.from.x, r.from.y, r.at.x, r.at.y);
    c.beginPath(); c.arc(r.at.x, r.at.y, 4, 0, Math.PI * 2); c.fill(); c.stroke();
    for (const h of gripHandles(e, s.view)) {
      const p = toScreen(s.view, seen(e, handlePoint(e, h)));
      c.save(); c.translate(p.x, p.y); c.rotate(e.rotation * Math.PI / 180);
      const r = h.hx && h.hy ? 5 : 3;
      c.fillRect(-r, -r, 2 * r, 2 * r); c.strokeRect(-r, -r, 2 * r, 2 * r); c.restore();
    }
    const a = toScreen(s.view, seen(e, anchorPoint(e)));
    c.beginPath(); c.arc(a.x, a.y, 3.5, 0, Math.PI * 2); c.stroke();
    line(a.x - 7, a.y, a.x + 7, a.y); line(a.x, a.y - 7, a.x, a.y + 7);
  }
  for (const b of [s.marquee, s.draft]) if (b) { c.fillStyle = s.selection; c.fillRect(...box(b)); c.strokeRect(...box(b)); }
}
