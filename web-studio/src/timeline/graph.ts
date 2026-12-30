import { h as dom } from "../core/dom";
import { easingPoints } from "../core/store";
import type { HfElement, HfKeyframe } from "../core/types";
import { Surface, diamond, type Ctx, type Palette } from "./axis";
import { keyMenu } from "./keys";
import { RULER, keyId, keysOf, locked, quantize, replaceKeyOps, rowKeys, sample, snapCandidates, snapTo, transformSpecs } from "./model";

interface Curve { prop: string; comp: number; label: string; factor: number; color: string; keys: HfKeyframe[] }
type Points = [number, number, number, number];
type Hit = { curve: Curve; i: number; part: "key" | "out" | "in" };

const at = (v: number | number[], comp: number): number => (typeof v === "number" ? v : v[comp] ?? 0);
const replaceAt = (v: number | number[], comp: number, n: number): number | number[] => (typeof v === "number" ? n : v.map((o, i) => (i === comp ? n : o)));

/** Handle positions. Zero-length handles are drawn along their tangent so they can be grabbed. */
function handles(p: Points): Points {
  const [x1, y1, x2, y2] = p;
  const zeroA = x1 === 0 && y1 === 0, zeroB = x2 === 1 && y2 === 1;
  if (zeroA && zeroB) return [1 / 3, 1 / 3, 2 / 3, 2 / 3];
  if (zeroA) return [x2 * 0.2, y2 * 0.2, x2, y2];
  if (zeroB) return [x1, y1, 1 + (x1 - 1) * 0.2, 1 + (y1 - 1) * 0.2];
  return p;
}
function colorOf(prop: string, comp: number, multi: boolean, pal: Palette): string {
  if (multi) return [pal["axis-x"], pal["axis-y"], pal["axis-z"], pal.text2][comp] ?? pal.text2;
  if (prop === "x" || prop.endsWith("_x")) return pal["axis-x"];
  if (prop === "y" || prop.endsWith("_y")) return pal["axis-y"];
  if (prop === "z" || prop === "rotation") return pal["axis-z"];
  return prop === "scale" ? pal.curve : prop === "opacity" ? pal.ok : pal.warn;
}
function niceStep(range: number, count: number): number {
  const raw = range / Math.max(1, count), mag = 10 ** Math.floor(Math.log10(raw)), n = raw / mag;
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 5 ? 5 : 10) * mag;
}

export class GraphEditor {
  readonly surface: Surface;
  private range: [number, number] = [0, 1];
  private dragging = false;
  /** Dragged property ahead of the engine. */
  private preview: { id: string; prop: string; keys: HfKeyframe[] } | null = null;

  /** Shown over the canvas when there is no curve to draw. */
  readonly empty: HTMLElement;
  private readonly note = dom("span");
  private readonly jump = dom("button", { class: "btn", type: "button", onclick: () => {
    const el = this.firstAnimated();
    if (el) this.ctx.store.set({ selection: [el.id] });
  } }, "Select first animated layer");

  constructor(canvas: HTMLCanvasElement, private readonly ctx: Ctx) {
    this.surface = new Surface(canvas, ctx);
    canvas.dataset.keyframeCount = "0";
    this.empty = dom("div", { class: "tl-empty", hidden: true }, this.note, this.jump);
    canvas.addEventListener("pointerdown", (e) => this.down(e));
    canvas.addEventListener("pointermove", (e) => {
      if (e.buttons) return;
      const [x, y] = this.surface.point(e);
      canvas.style.cursor = y > RULER && this.hit(x, y) ? "move" : "default";
    });
    canvas.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const [x, y] = this.surface.point(e), hit = this.hit(x, y), el = ctx.store.selected;
      if (!hit || hit.part !== "key" || !el || locked(el)) return;
      const id = keyId(el, hit.curve.keys[hit.i]!);
      if (!ctx.view.keys.has(id)) { ctx.view.keys = new Set([id]); ctx.keysChanged(); }
      keyMenu(ctx.store, e.clientX, e.clientY);
    });
  }

  private firstAnimated(): HfElement | undefined { return this.ctx.store.s.doc?.elements.find((e) => e.keyframes.length > 0); }

  private curves(el: HfElement): Curve[] {
    const specs = transformSpecs(el), pal = this.surface.pal, out: Curve[] = [];
    const focus = this.ctx.rows.find((r) => r.key === this.ctx.view.focus);
    const only = focus?.type === "prop" && focus.el.id === el.id && rowKeys(el, focus.spec).length ? focus.spec.props : null;
    for (const prop of new Set(el.keyframes.map((k) => k.property))) {
      if (only && !only.includes(prop)) continue;
      const keys = this.preview?.id === el.id && this.preview.prop === prop ? this.preview.keys : keysOf(el, prop);
      const v = keys[0]!.value, n = typeof v === "number" ? 1 : v.length;
      const spec = specs.find((s) => s.props.includes(prop));
      const label = spec && spec.props[0] === prop ? spec.label : prop.replace(/^vfx\.\d+\./, "").replace(/_/g, " ");
      for (let comp = 0; comp < n; comp++) {
        out.push({ prop, comp, keys, factor: spec?.factor ?? 1, color: colorOf(prop, comp, n > 1, pal), label: n > 1 ? `${label} ${"xyzw"[comp] ?? comp}` : label });
      }
    }
    return out;
  }

  private y(v: number): number { const [a, b] = this.range, h = this.surface.h - RULER - 24; return RULER + 12 + h * (1 - (v - a) / (b - a)); }
  private v(y: number): number { const [a, b] = this.range, h = this.surface.h - RULER - 24; return a + (1 - (y - RULER - 12) / h) * (b - a); }

  private fit(curves: Curve[]): void {
    let lo = Infinity, hi = -Infinity;
    const add = (v: number) => { lo = Math.min(lo, v); hi = Math.max(hi, v); };
    for (const c of curves) c.keys.forEach((k, i) => {
      add(at(k.value, c.comp) * c.factor);
      const n = c.keys[i + 1];
      if (n) for (let s = 1; s < 16; s++) add(at(sample(c.keys, k.time + ((n.time - k.time) * s) / 16), c.comp) * c.factor);
    });
    if (lo === Infinity) return;
    const pad = (hi - lo) * 0.12 || Math.max(1, Math.abs(hi) * 0.1);
    this.range = [lo - pad, hi + pad];
  }

  /** Screen position of the leaving (`out`) and arriving (`in`) handle of segment `i`. */
  private handlePos(c: Curve, i: number): { out: [number, number]; in: [number, number] } | null {
    const a = c.keys[i]!, b = c.keys[i + 1], p = easingPoints(a.easing);
    if (!b || !p) return null;
    const [x1, y1, x2, y2] = handles(p), va = at(a.value, c.comp) * c.factor, dv = at(b.value, c.comp) * c.factor - va, dt = b.time - a.time;
    const pos = (x: number, y: number): [number, number] => [this.surface.x(a.time + x * dt), this.y(va + y * dv)];
    return { out: pos(x1, y1), in: pos(x2, y2) };
  }

  private hit(x: number, y: number): Hit | null {
    const el = this.ctx.store.selected;
    if (!el) return null;
    let best: Hit | null = null, d = 8;
    const test = (p: [number, number], h: Hit) => { const e = Math.hypot(p[0] - x, p[1] - y); if (e < d) { d = e; best = h; } };
    for (const curve of this.curves(el)) curve.keys.forEach((k, i) => {
      test([this.surface.x(k.time), this.y(at(k.value, curve.comp) * curve.factor)], { curve, i, part: "key" });
      const p = this.handlePos(curve, i);
      if (p) { test(p.out, { curve, i, part: "out" }); test(p.in, { curve, i, part: "in" }); }
    });
    return best;
  }

  private down(e: PointerEvent): void {
    const s = this.surface, { store, view } = this.ctx, doc = store.s.doc, el = store.selected, [x, y] = s.point(e);
    if (e.button !== 0 || !doc) return;
    if (y < RULER) return s.rulerDown(e);
    const hit = this.hit(x, y);
    if (!hit || !el) {
      if (Math.abs(s.x(store.s.time) - x) <= 3) return s.scrub(e);
      if (!e.shiftKey && view.keys.size) { view.keys = new Set(); this.ctx.keysChanged(); }
      return;
    }
    const { curve: c, i, part } = hit, key = c.keys[i]!, id = keyId(el, key);
    if (part === "key") {
      if (e.shiftKey && view.keys.has(id)) { view.keys.delete(id); this.ctx.keysChanged(); return; }
      view.keys = e.shiftKey ? new Set([...view.keys, id]) : new Set([id]);
      this.ctx.keysChanged();
    }
    if (locked(el)) return;
    const live = s.live(), prev = c.keys[i - 1], next = c.keys[i + 1], frame = 1 / doc.fps;
    const candidates = snapCandidates(store, new Set());
    const v0 = at(key.value, c.comp), grabT = s.t(x) - key.time, grabV = this.v(y) - v0 * c.factor;
    let committed = key.time;
    s.drag(e, (mx, my) => {
      this.dragging = true;
      store.set({ scrubbing: true, playing: false });
      let edited: HfKeyframe;
      if (part === "key") {
        const raw = s.t(mx) - grabT, t = quantize(snapTo(raw, candidates, s.tolerance) ?? raw, doc.fps);
        const time = Math.min(next ? next.time - frame : Infinity, Math.max(prev ? prev.time + frame : 0, t));
        let v = (this.v(my) - grabV) / c.factor;
        if (c.prop === "opacity") v = Math.min(1, Math.max(0, v));
        edited = { ...key, time: quantize(time, doc.fps), value: replaceAt(key.value, c.comp, Number(v.toFixed(c.factor === 1 ? 2 : 4))) };
      } else {
        if (!next) return;
        const p = handles(easingPoints(key.easing) ?? [0, 0, 1, 1]), dv = at(next.value, c.comp) - v0, o = part === "out" ? 0 : 2;
        p[o] = Math.min(1, Math.max(0, (s.t(mx) - key.time) / (next.time - key.time)));
        // A flat segment has no value axis to read the handle against.
        if (dv !== 0) p[o + 1] = (this.v(my) / c.factor - v0) / dv;
        edited = { ...key, easing: `cubic-bezier(${p.map((n) => Number(n.toFixed(3))).join(",")})` };
      }
      this.preview = { id: el.id, prop: c.prop, keys: c.keys.map((k, n) => (n === i ? edited : k)) };
      if (part === "key") view.keys = new Set([...view.keys].filter((k) => k !== id && !k.startsWith(`${el.id}|${c.prop}|`)).concat(keyId(el, edited)));
      this.ctx.redraw();
      live.push(() => { const from = committed; committed = edited.time; return replaceKeyOps(el, from, edited); });
    }, (moved) => {
      if (!moved) return;
      void live.finish(part === "key" ? "Edit keyframe" : "Edit easing").then(() => {
        this.dragging = false;
        this.preview = null;
        store.set({ scrubbing: false });
        this.ctx.keysChanged();
      });
    });
  }

  draw(): void {
    const s = this.surface;
    if (!s.begin()) return;
    const { g, pal, w, h } = s, { store, view } = this.ctx, el = store.selected;
    g.fillStyle = pal.lane;
    g.fillRect(0, 0, w, h);
    const curves = el ? this.curves(el) : [];
    // Handles drawn on the canvas, for assistive tools and tests: one per key of every curve.
    s.canvas.dataset.keyframeCount = String(curves.reduce((n, c) => n + c.keys.length, 0));
    this.empty.hidden = curves.length > 0;
    if (!el || !curves.length) {
      const any = this.firstAnimated() !== undefined;
      this.jump.hidden = !any;
      this.note.textContent = !any ? "Nothing is animated yet. Add a motion preset or a keyframe to see its curve."
        : el ? `${el.name || el.id} has no keyframes.` : "Select an animated layer to edit its curves.";
      s.ruler();
      s.cti();
      return;
    }
    if (!this.dragging) this.fit(curves);
    const [lo, hi] = this.range, step = niceStep(hi - lo, (h - RULER) / 40);
    g.font = "10.5px Inter, sans-serif";
    g.textAlign = "left";
    for (let n = Math.ceil(lo / step); n * step <= hi; n++) {
      const y = Math.round(this.y(n * step));
      g.fillStyle = n === 0 ? pal["line-strong"] : pal.line;
      g.fillRect(0, y, w, 1);
      g.fillStyle = pal.text3;
      g.fillText(String(Number((n * step).toFixed(4))), 6, y - 7);
    }
    for (const c of curves) {
      g.strokeStyle = c.color;
      g.lineWidth = 2;
      g.beginPath();
      const first = c.keys[0]!, last = c.keys[c.keys.length - 1]!, Y = (v: number | number[]) => this.y(at(v, c.comp) * c.factor);
      g.moveTo(0, Y(sample(c.keys, s.t(0))));
      if (s.x(first.time) > 0) g.lineTo(s.x(first.time), Y(first.value));
      c.keys.forEach((k, i) => {
        const n = c.keys[i + 1];
        if (!n) return;
        const xa = s.x(k.time), xb = s.x(n.time);
        if (xb < 0 || xa > w) return;
        const p = easingPoints(k.easing);
        g.lineTo(xa, Y(k.value));
        if (!p) { g.lineTo(xb, Y(k.value)); g.lineTo(xb, Y(n.value)); return; }
        const ya = Y(k.value), yb = Y(n.value);
        g.bezierCurveTo(xa + p[0] * (xb - xa), ya + p[1] * (yb - ya), xa + p[2] * (xb - xa), ya + p[3] * (yb - ya), xb, yb);
      });
      if (s.x(last.time) < w) { g.lineTo(s.x(last.time), Y(last.value)); g.lineTo(w, Y(last.value)); }
      g.stroke();
      c.keys.forEach((k, i) => {
        const n = c.keys[i + 1], p = this.handlePos(c, i);
        if (n && p) {
          g.strokeStyle = pal.text3;
          g.lineWidth = 1;
          g.beginPath();
          g.moveTo(s.x(k.time), Y(k.value)); g.lineTo(...p.out);
          g.moveTo(s.x(n.time), Y(n.value)); g.lineTo(...p.in);
          g.stroke();
          g.fillStyle = pal.text2;
          for (const q of [p.out, p.in]) { g.beginPath(); g.arc(q[0], q[1], 3, 0, Math.PI * 2); g.fill(); }
        }
      });
      for (const k of c.keys) {
        diamond(g, s.x(k.time), Y(k.value));
        const on = view.keys.has(keyId(el, k));
        g.fillStyle = pal.keyframe;
        g.fill();
        g.strokeStyle = on ? pal.text : pal.lane;
        g.lineWidth = on ? 2 : 1;
        g.stroke();
      }
    }
    let lx = w - 10;
    g.font = "550 11.5px Inter, sans-serif";
    g.textAlign = "right";
    for (const c of [...curves].reverse()) {
      g.fillStyle = c.color;
      g.fillText(c.label, lx, RULER + 12);
      lx -= g.measureText(c.label).width + 12;
    }
    s.ruler();
    s.cti();
  }
}
