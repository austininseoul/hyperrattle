// Where the engine drew a 3D layer, against where its flat box lies. Editing works on the flat box; the
// overlay and the pointer go through the lens, so handles sit on the picture under any camera.
import type { LayerGeometry } from "../core/types";
import type { Evaluated } from "./evaluate";
import { corners, type Point } from "./geometry";

type Matrix = readonly [number, number, number, number, number, number, number, number, number];

/** The projective map that takes the unit square to `q`: top-left, top-right, bottom-right, bottom-left. */
function fromSquare(q: readonly Point[]): Matrix | null {
  const [a, b, c, d] = q as [Point, Point, Point, Point];
  const ux = b.x - c.x, uy = b.y - c.y, vx = d.x - c.x, vy = d.y - c.y, det = ux * vy - vx * uy;
  if (Math.abs(det) < 1e-6) return null;
  const sx = a.x - b.x + c.x - d.x, sy = a.y - b.y + c.y - d.y;
  const g = (sx * vy - vx * sy) / det, h = (ux * sy - sx * uy) / det;
  return [b.x - a.x + g * b.x, d.x - a.x + h * d.x, a.x, b.y - a.y + g * b.y, d.y - a.y + h * d.y, a.y, g, h, 1];
}
const adjugate = ([a, b, c, d, e, f, g, h, i]: Matrix): Matrix =>
  [e * i - f * h, c * h - b * i, b * f - c * e, f * g - d * i, a * i - c * g, c * d - a * f, d * h - e * g, b * g - a * h, a * e - b * d];
const times = (m: Matrix, n: Matrix): Matrix =>
  [0, 3, 6].flatMap((r) => [0, 1, 2].map((c) => m[r]! * n[c]! + m[r + 1]! * n[c + 3]! + m[r + 2]! * n[c + 6]!)) as unknown as Matrix;
const through = (m: Matrix) => (p: Point): Point => {
  const w = m[6] * p.x + m[7] * p.y + m[8];
  return Math.abs(w) < 1e-9 ? p : { x: (m[0] * p.x + m[1] * p.y + m[2]) / w, y: (m[3] * p.x + m[4] * p.y + m[5]) / w };
};

export interface Lens { out(p: Point): Point; back(p: Point): Point }

/** `flat` is the layer evaluated at the time of the frame that `drawn` belongs to. */
export function lensOf(flat: Evaluated, drawn: LayerGeometry | undefined): Lens | undefined {
  const quad = drawn?.quad.map(([x, y]) => ({ x, y }));
  if (!quad?.every((p) => Number.isFinite(p.x) && Number.isFinite(p.y))) return undefined;
  const from = fromSquare(corners(flat)), to = fromSquare(quad);
  return from && to ? { out: through(times(to, adjugate(from))), back: through(times(from, adjugate(to))) } : undefined;
}
