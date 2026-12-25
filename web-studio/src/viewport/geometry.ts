import { flag } from "../core/store";
import type { HfDocument, HfElement, HfKeyframe, PatchOp } from "../core/types";
import { evaluateElement, type Evaluated } from "./evaluate";

export interface Point { x: number; y: number }
export interface Box { left: number; top: number; right: number; bottom: number }
export interface Handle { hx: -1 | 0 | 1; hy: -1 | 0 | 1 }

export const HANDLES: readonly Handle[] = [
  { hx: -1, hy: -1 }, { hx: 1, hy: -1 }, { hx: 1, hy: 1 }, { hx: -1, hy: 1 },
  { hx: 0, hy: -1 }, { hx: 1, hy: 0 }, { hx: 0, hy: 1 }, { hx: -1, hy: 0 },
];
export const MIN_SIZE = 1;
const RAD = Math.PI / 180;
export const round2 = (v: number): number => Math.round(v * 100) / 100 || 0;

export function rotate(p: Point, deg: number): Point {
  const c = Math.cos(deg * RAD), s = Math.sin(deg * RAD);
  return { x: p.x * c - p.y * s, y: p.x * s + p.y * c };
}
export const anchorPoint = (e: Evaluated): Point => ({ x: e.x + e.anchorX * e.width, y: e.y + e.anchorY * e.height });

/** Layer-local px to composition px. */
export function toComp(e: Evaluated, p: Point): Point {
  const a = anchorPoint(e);
  const r = rotate({ x: (p.x - e.anchorX * e.width) * e.scaleX, y: (p.y - e.anchorY * e.height) * e.scaleY }, e.rotation);
  return { x: a.x + r.x, y: a.y + r.y };
}
/** Composition px to layer-local px; null when a scale axis is zero. */
export function toLocal(e: Evaluated, p: Point): Point | null {
  if (Math.abs(e.scaleX) < 1e-6 || Math.abs(e.scaleY) < 1e-6) return null;
  const a = anchorPoint(e);
  const r = rotate({ x: p.x - a.x, y: p.y - a.y }, -e.rotation);
  return { x: r.x / e.scaleX + e.anchorX * e.width, y: r.y / e.scaleY + e.anchorY * e.height };
}
export const handlePoint = (e: Evaluated, { hx, hy }: Handle): Point =>
  toComp(e, { x: (hx + 1) / 2 * e.width, y: (hy + 1) / 2 * e.height });

/** Clockwise from the layer's top-left. */
export const corners = (e: Evaluated): Point[] => HANDLES.slice(0, 4).map((c) => handlePoint(e, c));

/** A point of the layer's flat plane, where it shows in the picture, and back. */
export const seen = (e: Evaluated, p: Point): Point => e.lens?.out(p) ?? p;
export const unseen = (e: Evaluated, p: Point): Point => e.lens?.back(p) ?? p;
export const seenCorners = (e: Evaluated): Point[] => corners(e).map((p) => seen(e, p));

export function bounds(points: readonly Point[]): Box {
  const xs = points.map((p) => p.x), ys = points.map((p) => p.y);
  return { left: Math.min(...xs), top: Math.min(...ys), right: Math.max(...xs), bottom: Math.max(...ys) };
}

/** Separating-axis test between an axis-aligned box and a convex quad. */
export function boxHitsQuad(b: Box, quad: readonly Point[]): boolean {
  const box = [{ x: b.left, y: b.top }, { x: b.right, y: b.top }, { x: b.right, y: b.bottom }, { x: b.left, y: b.bottom }];
  const axes: Point[] = [{ x: 1, y: 0 }, { x: 0, y: 1 }];
  for (let i = 0; i < 2; i++) {
    const p = quad[i]!, q = quad[i + 1]!;
    axes.push({ x: p.y - q.y, y: q.x - p.x });
  }
  return axes.every((a) => {
    const s = box.map((p) => p.x * a.x + p.y * a.y), t = quad.map((p) => p.x * a.x + p.y * a.y);
    return Math.max(...s) >= Math.min(...t) && Math.max(...t) >= Math.min(...s);
  });
}

export const zIndex = (e: HfElement): number => {
  const v = Number.parseInt(e.style.css_raw["z-index"] ?? "", 10);
  return Number.isFinite(v) ? v : 0;
};
/** Back to front: z-index, then DOM order. */
export const paintOrder = (els: readonly HfElement[]): HfElement[] => [...els].sort((a, b) => zIndex(a) - zIndex(b));

const NO_SURFACE = new Set<HfElement["kind"]>(["audio", "camera", "light", "adjustment"]);

export const isActive = (e: HfElement, time: number): boolean => time >= e.start - 1e-6 && time < e.start + e.duration - 1e-6;
export const isLocked = (e: HfElement): boolean => flag(e, "data-locked");

/** Unlocked layers with a visible surface at `time`, back to front. */
export function pickable(doc: HfDocument, time: number): HfElement[] {
  const solo = doc.elements.some((e) => flag(e, "data-solo"));
  return paintOrder(doc.elements).filter((e) =>
    !NO_SURFACE.has(e.kind) && isActive(e, time) && !isLocked(e) && !flag(e, "data-hidden") && (!solo || flag(e, "data-solo")));
}
/** `drawn` filters out layers the engine did not paint, such as a consumed track matte. */
export function hitTest(doc: HfDocument, time: number, p: Point, evaluate = evaluateElement, drawn: (e: HfElement) => boolean = () => true): HfElement | null {
  const els = pickable(doc, time).filter(drawn);
  for (let i = els.length - 1; i >= 0; i--) {
    const e = evaluate(els[i]!, time);
    if (e.opacity <= 0) continue;
    const l = toLocal(e, unseen(e, p));
    if (l && l.x >= 0 && l.y >= 0 && l.x <= e.width && l.y <= e.height) return els[i]!;
  }
  return null;
}

/** Resizes from `h` by a composition-space drag; the opposite side (or the centre) stays where it is. */
export function resizeBox(e: Evaluated, h: Handle, delta: Point, keepRatio: boolean, fromCentre: boolean): Evaluated {
  const d = rotate(delta, -e.rotation);
  const grow = fromCentre ? 2 : 1;
  const sx = Math.abs(e.scaleX) < 1e-6 ? 1 : e.scaleX, sy = Math.abs(e.scaleY) < 1e-6 ? 1 : e.scaleY;
  let width = Math.max(MIN_SIZE, e.width + h.hx * grow * d.x / sx);
  let height = Math.max(MIN_SIZE, e.height + h.hy * grow * d.y / sy);
  if (keepRatio && e.width > 0 && e.height > 0) {
    const kx = width / e.width, ky = height / e.height;
    const wanted = h.hx === 0 ? ky : h.hy === 0 ? kx : Math.abs(kx - 1) > Math.abs(ky - 1) ? kx : ky;
    const k = Math.max(wanted, MIN_SIZE / e.width, MIN_SIZE / e.height);
    width = e.width * k;
    height = e.height * k;
  }
  width = round2(width);
  height = round2(height);
  const fx = fromCentre ? 0.5 : (1 - h.hx) / 2, fy = fromCentre ? 0.5 : (1 - h.hy) / 2;
  const fixed = toComp(e, { x: fx * e.width, y: fy * e.height });
  const r = rotate({ x: (fx - e.anchorX) * width * e.scaleX, y: (fy - e.anchorY) * height * e.scaleY }, e.rotation);
  return { ...e, width, height, x: round2(fixed.x - r.x - e.anchorX * width), y: round2(fixed.y - r.y - e.anchorY * height) };
}

/** Moves the anchor to composition point `p` without moving the pixels. */
export function moveAnchor(e: Evaluated, p: Point): Evaluated {
  const l = toLocal(e, p);
  if (!l || e.width <= 0 || e.height <= 0) return e;
  const anchorX = Math.round(l.x / e.width * 1e4) / 1e4, anchorY = Math.round(l.y / e.height * 1e4) / 1e4;
  const a = toComp(e, { x: anchorX * e.width, y: anchorY * e.height });
  return { ...e, anchorX, anchorY, x: round2(a.x - anchorX * e.width), y: round2(a.y - anchorY * e.height) };
}

/** `from`/`to` are pointer positions around the anchor. Continuous across the +-180 seam. */
export function rotationFrom(e: Evaluated, from: Point, to: Point, step: boolean): number {
  const a = anchorPoint(e);
  let d = (Math.atan2(to.y - a.y, to.x - a.x) - Math.atan2(from.y - a.y, from.x - a.x)) / RAD;
  d = ((d + 540) % 360) - 180;
  const v = e.rotation + d;
  return step ? Math.round(v / 15) * 15 : Math.round(v * 10) / 10;
}

export interface SnapTargets { x: number[]; y: number[] }
export function snapTargets(doc: HfDocument, others: readonly Box[], safeAreas: boolean): SnapTargets {
  const { width: w, height: h } = doc;
  const x = [0, w / 2, w], y = [0, h / 2, h];
  if (safeAreas) for (const m of [0.05, 0.1]) { x.push(w * m, w * (1 - m)); y.push(h * m, h * (1 - m)); }
  for (const b of others) {
    x.push(b.left, (b.left + b.right) / 2, b.right);
    y.push(b.top, (b.top + b.bottom) / 2, b.bottom);
  }
  return { x, y };
}

export interface AxisSnap { offset: number; guides: number[] }
/** Smallest shift that puts one of `edges` on a target, and every target then aligned. */
export function snapAxis(edges: readonly number[], targets: readonly number[], threshold: number): AxisSnap {
  let best = Infinity;
  for (const e of edges) for (const t of targets) if (Math.abs(t - e) < Math.abs(best)) best = t - e;
  if (Math.abs(best) > threshold) return { offset: 0, guides: [] };
  const guides = new Set(targets.filter((t) => edges.some((e) => Math.abs(e + best - t) < 0.01)));
  return { offset: best, guides: [...guides] };
}

type Editable = "x" | "y" | "width" | "height" | "rotation";

/** Whether `data-keyframes` holds this property; other keys come from GSAP and are replaced by it as a whole. */
export function dataKeyed(el: HfElement, property: string): boolean {
  try {
    const keys: unknown = JSON.parse(el.style.css_raw["data-keyframes"] ?? "[]");
    return Array.isArray(keys) && keys.some((k) => (k as HfKeyframe | null)?.property === property);
  } catch { return false; }
}

/** Picks the values an edit has changed so far, so a sideways drag leaves the keys of `y` alone. One per drag. */
export function changes(): (base: Evaluated, next: Evaluated, properties: readonly Editable[], id?: string) => Partial<Record<Editable, number>> {
  // Once changed, a value stays in: dragging back to the start has to write the start.
  const seen = new Set<string>();
  return (base, next, properties, id = "") => {
    for (const p of properties) if (Math.abs(next[p] - base[p]) > 0.005) seen.add(`${id}/${p}`);
    return Object.fromEntries(properties.filter((p) => seen.has(`${id}/${p}`)).map((p) => [p, next[p]]));
  };
}

/** Patches for changed values: a key at `time` for animated properties, the static value otherwise. */
export function transformOps(el: HfElement, change: Partial<Record<Editable, number>>, time: number): PatchOp[] {
  const ops: PatchOp[] = [];
  const fixed: Partial<Record<Editable, number>> = {};
  for (const [property, value] of Object.entries(change) as [Editable, number][]) {
    const keys = el.keyframes.filter((k) => k.property === property);
    if (keys.length === 0) { fixed[property] = value; continue; }
    // data-keyframes replaces the GSAP keys of a property, so carry those over with the new one.
    if (!dataKeyed(el, property)) for (const k of keys) ops.push({ op: "add_keyframe", element_id: el.id, keyframe: k });
    const same = keys.find((k) => Math.abs(k.time - time) < 1e-4);
    ops.push({ op: "add_keyframe", element_id: el.id, keyframe: { property, time: same?.time ?? time, value, easing: same?.easing || "linear" } });
  }
  if (Object.keys(fixed).length) ops.unshift({ op: "set_transform", element_id: el.id, ...fixed });
  return ops;
}
