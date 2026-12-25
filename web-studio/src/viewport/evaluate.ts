import { easingPoints } from "../core/store";
import type { HfElement, HfKeyframe } from "../core/types";
import type { Lens } from "./lens";

/** Composition-space box at one instant. Rotation and scale pivot on the anchor (0..1 of the box). */
export interface Evaluated {
  x: number; y: number; width: number; height: number;
  scaleX: number; scaleY: number; rotation: number; opacity: number;
  anchorX: number; anchorY: number;
  /** Set on 3D layers: maps this flat box to the pixels the engine drew. */
  lens?: Lens;
}

/** Solves y(x) on a cubic-bezier through (0,0) and (1,1). */
export function bezierEase([x1, y1, x2, y2]: readonly [number, number, number, number], x: number): number {
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  const at = (a: number, b: number, t: number) => 3 * a * t * (1 - t) ** 2 + 3 * b * t * t * (1 - t) + t ** 3;
  const cx1 = Math.min(1, Math.max(0, x1)), cx2 = Math.min(1, Math.max(0, x2));
  let lo = 0, hi = 1, t = x;
  for (let i = 0; i < 40; i++) {
    const d = at(cx1, cx2, t) - x;
    if (Math.abs(d) < 1e-7) break;
    if (d > 0) hi = t; else lo = t;
    t = (lo + hi) / 2;
  }
  return at(y1, y2, t);
}

const component = (v: number | number[], i: number): number => Array.isArray(v) ? v[i] ?? v[0] ?? NaN : v;

/** Value of `property` at `time`, or null when it has no usable keys. `index` picks a vector component. */
export function sampleKeys(keys: readonly HfKeyframe[], property: string, time: number, index = 0): number | null {
  let before: HfKeyframe | null = null, after: HfKeyframe | null = null;
  for (const k of keys) {
    if (k.property !== property || !Number.isFinite(component(k.value, index))) continue;
    if (k.time <= time) { if (!before || k.time >= before.time) before = k; }
    else if (!after || k.time < after.time) after = k;
  }
  if (!before) return after ? component(after.value, index) : null;
  const a = component(before.value, index);
  if (!after) return a;
  const points = easingPoints(before.easing);
  if (!points) return a;
  const u = (time - before.time) / (after.time - before.time);
  return a + (component(after.value, index) - a) * bezierEase(points, u);
}

/** Static style plus `keyframes` at composition `time` (seconds). */
export function evaluateElement(el: HfElement, time: number): Evaluated {
  const s = el.style, k = el.keyframes;
  const attr = (name: string, fallback: number) => {
    const raw = s.css_raw[name];
    const v = raw === undefined || raw.trim() === "" ? NaN : Number(raw);
    return Number.isFinite(v) ? v : fallback;
  };
  const key = (p: string, fallback: number, i = 0) => sampleKeys(k, p, time, i) ?? fallback;
  return {
    x: key("x", el.rect.x), y: key("y", el.rect.y), width: el.rect.width, height: el.rect.height,
    scaleX: key("scale_x", key("scale", s.scale_x ?? 1, 0)),
    scaleY: key("scale_y", key("scale", s.scale_y ?? 1, 1)),
    rotation: key("rotation", s.rotation ?? 0),
    opacity: key("opacity", s.opacity ?? 1),
    anchorX: attr("data-anchor-x", 0.5), anchorY: attr("data-anchor-y", 0.5),
  };
}
