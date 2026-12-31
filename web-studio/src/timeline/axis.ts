// Shared by the track canvas and the graph editor: time mapping, palette, ruler, CTI, zoom and pan.
import { timecode, type Store } from "../core/store";
import { notesOf, type Note } from "../core/tracks";
import { LivePatch, PAD, RULER, quantize, snapCandidates, snapTo, tickStep, type Row, type View } from "./model";

export interface Ctx {
  store: Store;
  view: View;
  rows: Row[];
  /** Rebuild rows after a change to view state, then redraw. */
  refresh(): void;
  /** Queue one canvas redraw. */
  redraw(): void;
  /** Keyframe selection changed. */
  keysChanged(): void;
  scrollRows(dy: number): void;
}

const TOKENS = ["chrome", "panel", "raised", "line", "line-strong", "text", "text2", "text3", "accent", "accent-text", "lane", "selection", "hover", "ok", "warn", "keyframe", "playhead", "clip", "clip-line", "clip-on", "clip-on-line", "wave", "wave-bg", "curve", "fill-grip", "axis-x", "axis-y", "axis-z", "on-primary", "tick", "note", "lane-audio", "lane-line", "lane-gap"] as const;
export type Palette = Record<(typeof TOKENS)[number], string>;

export class Surface {
  readonly g: CanvasRenderingContext2D;
  w = 0;
  h = 0;
  private colors: Palette | null = null;
  constructor(readonly canvas: HTMLCanvasElement, readonly ctx: Ctx) {
    this.g = canvas.getContext("2d")!;
    ctx.store.on(["theme"], () => { this.colors = null; ctx.redraw(); });
    canvas.addEventListener("wheel", (e) => this.wheel(e), { passive: false });
  }
  get pal(): Palette {
    if (!this.colors) {
      const css = getComputedStyle(document.documentElement);
      this.colors = Object.fromEntries(TOKENS.map((t) => [t, css.getPropertyValue(`--${t}`).trim()])) as Palette;
    }
    return this.colors;
  }
  /** Sizes the backing store and clears. False while the canvas is hidden. */
  begin(): boolean {
    const w = this.canvas.clientWidth, h = this.canvas.clientHeight, dpr = window.devicePixelRatio || 1;
    if (!w || !h) return false;
    const bw = Math.round(w * dpr), bh = Math.round(h * dpr);
    if (this.canvas.width !== bw || this.canvas.height !== bh) { this.canvas.width = bw; this.canvas.height = bh; }
    this.w = w; this.h = h;
    this.g.setTransform(bw / w, 0, 0, bh / h, 0, 0);
    this.g.clearRect(0, 0, w, h);
    this.g.textBaseline = "middle";
    return true;
  }
  x(t: number): number { return PAD + t * this.ctx.view.pps - this.ctx.view.scrollX; }
  t(x: number): number { return (x - PAD + this.ctx.view.scrollX) / this.ctx.view.pps; }
  point(e: { clientX: number; clientY: number }): [number, number] {
    const r = this.canvas.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  }
  get fitPps(): number {
    const d = this.ctx.store.s.doc;
    return d ? Math.max(1, (this.canvas.clientWidth || this.w) - PAD * 2) / Math.max(d.duration, 1 / d.fps) : 100;
  }
  /** Zoomed out, a quarter of the view stays free behind the last clip. */
  get minPps(): number { return this.fitPps * 0.75; }
  get maxPps(): number { return Math.max(this.minPps, (this.ctx.store.s.doc?.fps ?? 30) * 48); }
  clampScroll(): void {
    const v = this.ctx.view, dur = this.ctx.store.s.doc?.duration ?? 0;
    v.scrollX = Math.max(0, Math.min(v.scrollX, dur * v.pps + PAD + this.canvas.clientWidth * 0.25 - this.canvas.clientWidth));
  }
  /** Keeps the time under `x` in place. */
  zoom(pps: number, x: number): void {
    const v = this.ctx.view, t = this.t(x);
    v.pps = Math.min(this.maxPps, Math.max(this.minPps, pps));
    v.scrollX = PAD + t * v.pps - x;
    this.clampScroll();
    this.ctx.redraw();
  }
  private wheel(e: WheelEvent): void {
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? this.h : 1;
    if (e.ctrlKey || e.metaKey) return this.zoom(this.ctx.view.pps * Math.exp(-e.deltaY * unit * 0.002), this.point(e)[0]);
    const dx = (e.shiftKey ? e.deltaX || e.deltaY : e.deltaX) * unit;
    if (dx) { this.ctx.view.scrollX += dx; this.clampScroll(); this.ctx.redraw(); }
    if (!e.shiftKey && e.deltaY) this.ctx.scrollRows(e.deltaY * unit);
  }

  ruler(): void {
    const { g, pal, w } = this, { doc, workArea, cached } = this.ctx.store.s;
    if (!doc) return;
    g.fillStyle = pal.chrome;
    g.fillRect(0, 0, w, RULER);
    const a = this.x(workArea[0]), b = this.x(workArea[1]);
    // The work area only shows once it is narrower than the composition; its ends can be dragged either way.
    if (workArea[0] > 0 || workArea[1] < doc.duration - 1e-6) {
      g.fillStyle = pal["clip-line"];
      g.fillRect(a, 0, b - a, 3);
      g.fillStyle = pal.accent;
      g.fillRect(a, 0, 3, 5);
      g.fillRect(b - 3, 0, 3, 5);
    }
    const { major, minor } = tickStep(this.ctx.view.pps, doc.fps, 100), rate = Math.max(1, Math.round(doc.fps));
    // Whole seconds are halved once; a fraction of a second keeps its frame marks.
    const parts = major % rate === 0 && major > rate ? 2 : minor, step = major / parts;
    const last = Math.round(doc.duration * doc.fps);
    g.font = "10.5px 'Segoe UI', Inter, system-ui, sans-serif";
    g.textAlign = "left";
    for (let n = Math.max(0, Math.floor((this.t(-90) * doc.fps) / step)); ; n++) {
      const f = n * step, x = Math.round(this.x(f / doc.fps));
      if (x > w) break;
      const big = n % parts === 0;
      g.fillStyle = big ? pal["tick"] : pal["line-strong"];
      g.fillRect(x, big ? RULER - 15 : RULER - 7, 1, big ? 15 : 7);
      if (!big) continue;
      g.fillStyle = f > last ? pal.text3 : pal.text2;
      g.fillText(timecode(f / doc.fps, doc.fps).replace(/^00:/, ""), x + 4, 9.5);
    }
    if (cached.size) {
      g.fillStyle = pal.wave;
      const f1 = Math.min(last, Math.ceil(this.t(w) * doc.fps));
      let run = -1;
      for (let f = Math.max(0, Math.floor(this.t(0) * doc.fps)); f <= f1 + 1; f++) {
        const hit = f <= f1 && cached.has(f);
        if (hit && run < 0) run = f;
        else if (!hit && run >= 0) { g.fillRect(this.x(run / doc.fps), RULER - 1, ((f - run) / doc.fps) * this.ctx.view.pps, 1); run = -1; }
      }
    }
    for (const n of notesOf(doc)) {
      const x = Math.round(this.x(n.time));
      if (x < -10 || x > w + 10) continue;
      g.fillStyle = n.done ? pal["line-strong"] : pal.note;
      g.beginPath();
      g.roundRect(x - 6, RULER - 16, 12, 9, 2.5);
      g.moveTo(x - 3, RULER - 7.5); g.lineTo(x + 3, RULER - 7.5); g.lineTo(x, RULER - 4); g.closePath();
      g.fill();
    }
  }
  /** The note whose mark is under the pointer. */
  noteAt(x: number, y: number): Note | null {
    if (y < RULER - 17 || y > RULER) return null;
    return notesOf(this.ctx.store.s.doc).find((n) => Math.abs(this.x(n.time) - x) <= 7) ?? null;
  }
  cti(): void {
    const { g, pal } = this, x = Math.round(this.x(this.ctx.store.s.time)) + 0.5;
    if (x < -8 || x > this.w + 8) return;
    g.fillStyle = pal.playhead;
    g.fillRect(x - 0.5, RULER - 8, 1, this.h - RULER + 8);
    g.beginPath();
    g.moveTo(x - 6, RULER - 16); g.lineTo(x + 6, RULER - 16); g.lineTo(x + 6, RULER - 9); g.lineTo(x, RULER - 3); g.lineTo(x - 6, RULER - 9);
    g.closePath();
    g.fill();
  }

  /** Runs a drag; `move` fires at most once per animation frame, and once more before `end`. */
  drag(e: PointerEvent, move: (x: number, y: number, e: PointerEvent) => void, end: (moved: boolean) => void, threshold = 3): void {
    const c = this.canvas, [x0, y0] = this.point(e);
    let last: PointerEvent | null = null, raf = 0, moved = threshold === 0;
    c.setPointerCapture(e.pointerId);
    const run = () => { raf = 0; if (last) { const [x, y] = this.point(last); const ev = last; last = null; move(x, y, ev); } };
    const onMove = (m: PointerEvent) => {
      const [x, y] = this.point(m);
      if (!moved && Math.hypot(x - x0, y - y0) < threshold) return;
      moved = true;
      last = m;
      raf ||= requestAnimationFrame(run);
    };
    const up = () => {
      cancelAnimationFrame(raf);
      run();
      c.removeEventListener("pointermove", onMove);
      c.removeEventListener("pointerup", up);
      c.removeEventListener("pointercancel", up);
      end(moved);
    };
    c.addEventListener("pointermove", onMove);
    c.addEventListener("pointerup", up);
    c.addEventListener("pointercancel", up);
  }
  /** Seconds covered by the 8px snapping radius, or 0 with snapping off. */
  get tolerance(): number { return this.ctx.store.s.snapping ? 8 / this.ctx.view.pps : 0; }

  scrub(e: PointerEvent): void {
    const { store } = this.ctx;
    store.set({ playing: false, scrubbing: true });
    const go = (x: number, shift: boolean) => {
      const t = this.t(x);
      store.seek(shift ? snapTo(t, snapCandidates(store, new Set(), false), 8 / this.ctx.view.pps) ?? t : t);
    };
    go(this.point(e)[0], e.shiftKey);
    this.drag(e, (x, _y, m) => go(x, m.shiftKey), () => store.set({ scrubbing: false }), 0);
  }
  /** Work area bar, then scrubbing. */
  rulerDown(e: PointerEvent): void {
    const { store } = this.ctx, d = store.s.doc;
    if (!d) return;
    const [x, y] = this.point(e), part = this.workPart(x, y);
    if (!part) return this.scrub(e);
    const [a, b] = store.s.workArea, t0 = this.t(x), frame = 1 / d.fps;
    const exclude = new Set<string>();
    this.drag(e, (mx) => {
      const dt = this.t(mx) - t0;
      const at = (t: number) => {
        const c = snapCandidates(store, exclude).filter((v) => v !== store.s.workArea[0] && v !== store.s.workArea[1]);
        return quantize(snapTo(t, c, this.tolerance) ?? t, d.fps);
      };
      if (part === "in") store.set({ workArea: [Math.min(b - frame, Math.max(0, at(a + dt))), b] });
      else if (part === "out") store.set({ workArea: [a, Math.max(a + frame, Math.min(d.duration, at(b + dt)))] });
      else {
        const s = quantize(Math.max(0, Math.min(d.duration - (b - a), a + dt)), d.fps);
        store.set({ workArea: [s, s + (b - a)] });
      }
    }, () => {});
  }
  workPart(x: number, y: number): "in" | "out" | "bar" | null {
    if (y > 7) return null;
    const [a, b] = this.ctx.store.s.workArea, xa = this.x(a), xb = this.x(b);
    if (Math.abs(x - xb) <= 6) return "out";
    if (Math.abs(x - xa) <= 6) return "in";
    return x > xa && x < xb ? "bar" : null;
  }
  live(): LivePatch { return new LivePatch(this.ctx.store); }
}

export function diamond(g: CanvasRenderingContext2D, x: number, y: number, r = 5): void {
  g.beginPath();
  g.moveTo(x, y - r); g.lineTo(x + r, y); g.lineTo(x, y + r); g.lineTo(x - r, y);
  g.closePath();
}
