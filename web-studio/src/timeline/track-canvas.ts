import { flag } from "../core/store";
import type { HfElement, HfKeyframe } from "../core/types";
import { Surface, diamond, type Ctx } from "./axis";
import { BarLane, LANE } from "./lane";
import {
  ROW, RULER, clipOps, dragClip, keyId, locked, moveKeyOps, rowKeys, selectedKeys, snapCandidates, snapTo,
  type ClipDrag, type Row,
} from "./model";

type Hit =
  | { kind: "key"; el: HfElement; keys: HfKeyframe[] }
  | { kind: "clip"; el: HfElement; mode: ClipDrag }
  | { kind: "cti" }
  | { kind: "empty"; row: Row | undefined };

export class TrackCanvas {
  readonly surface: Surface;
  readonly lane: BarLane;
  private marquee: [number, number, number, number] | null = null;

  constructor(canvas: HTMLCanvasElement, private readonly ctx: Ctx) {
    this.surface = new Surface(canvas, ctx);
    this.lane = new BarLane(ctx.store, () => ctx.redraw());
    canvas.addEventListener("pointerdown", (e) => this.down(e));
    canvas.addEventListener("pointermove", (e) => { if (!e.buttons) this.hover(e); });
    canvas.addEventListener("dblclick", (e) => {
      const [x, y] = this.surface.point(e), d = ctx.store.s.doc;
      if (d && this.surface.workPart(x, y)) ctx.store.set({ workArea: [0, d.duration] });
    });
    canvas.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const [x, y] = this.surface.point(e), hit = y < RULER || this.onLane(y) ? null : this.hit(x, y);
      if (hit?.kind !== "key" || locked(hit.el)) return;
      const ids = hit.keys.map((k) => keyId(hit.el, k));
      if (!ids.every((id) => ctx.view.keys.has(id))) { ctx.view.keys = new Set(ids); ctx.keysChanged(); }
      ctx.menu(e.clientX, e.clientY);
    });
  }

  private onLane(y: number): boolean { return y >= this.surface.canvas.clientHeight - LANE; }
  private rowAt(y: number): Row | undefined { return this.ctx.rows[Math.floor((y - RULER + this.ctx.view.scrollY) / ROW)]; }

  private hit(x: number, y: number): Hit {
    const s = this.surface, row = this.rowAt(y);
    if (row?.type === "prop") {
      const near = rowKeys(row.el, row.spec).filter((k) => Math.abs(s.x(k.time) - x) <= 6);
      if (near.length) {
        const best = near.reduce((a, b) => (Math.abs(s.x(b.time) - x) < Math.abs(s.x(a.time) - x) ? b : a));
        return { kind: "key", el: row.el, keys: near.filter((k) => k.time === best.time) };
      }
    }
    const onCti = Math.abs(s.x(this.ctx.store.s.time) - x) <= 3;
    if (row?.type === "layer") {
      const a = s.x(row.el.start), b = s.x(row.el.start + row.el.duration), edge = Math.min(6, (b - a) / 3);
      if (!locked(row.el)) {
        if (x >= a - 3 && x <= a + edge) return { kind: "clip", el: row.el, mode: "in" };
        if (x <= b + 3 && x >= b - edge) return { kind: "clip", el: row.el, mode: "out" };
      }
      if (onCti) return { kind: "cti" };
      if (x > a && x < b) return { kind: "clip", el: row.el, mode: "move" };
    }
    return onCti ? { kind: "cti" } : { kind: "empty", row };
  }

  private hover(e: PointerEvent): void {
    const [x, y] = this.surface.point(e);
    let cursor = "default";
    if (y < RULER) { const p = this.surface.workPart(x, y); cursor = p === "in" || p === "out" ? "ew-resize" : p ? "grab" : "default"; }
    else if (!this.onLane(y)) { const h = this.hit(x, y); if (h.kind === "cti" || (h.kind === "clip" && h.mode !== "move")) cursor = "ew-resize"; }
    if (this.surface.canvas.style.cursor !== cursor) this.surface.canvas.style.cursor = cursor;
  }

  private down(e: PointerEvent): void {
    if (e.button !== 0 || !this.ctx.store.s.doc) return;
    const [x, y] = this.surface.point(e);
    if (y < RULER) return this.surface.rulerDown(e);
    if (this.onLane(y)) return this.surface.scrub(e);
    const hit = this.hit(x, y);
    if (hit.kind === "cti") this.surface.scrub(e);
    else if (hit.kind === "key") this.keyDown(e, hit.el, hit.keys);
    else if (hit.kind === "clip") this.clipDown(e, hit.el, hit.mode);
    else this.marqueeDown(e, hit.row);
  }

  private clipDown(e: PointerEvent, el: HfElement, mode: ClipDrag): void {
    const { store, view } = this.ctx, s = this.surface, d = store.s.doc!;
    const sel = store.s.selection, was = sel.includes(el.id), multi = e.shiftKey || e.ctrlKey || e.metaKey;
    if (!was) store.set({ selection: multi ? [...sel, el.id] : [el.id] });
    else if (multi) { store.set({ selection: sel.filter((id) => id !== el.id) }); return; }
    if (locked(el)) return;
    const els = d.elements.filter((x) => store.s.selection.includes(x.id) && !locked(x));
    const ids = new Set(els.map((x) => x.id)), candidates = snapCandidates(store, ids), t0 = s.t(s.point(e)[0]), live = s.live();
    const floor = -Math.min(...els.map((x) => x.start));
    store.set({ playing: false });
    s.drag(e, (x) => {
      store.set({ scrubbing: true });
      let dt = s.t(x) - t0;
      const edges = mode === "in" ? [el.start] : mode === "out" ? [el.start + el.duration] : [el.start, el.start + el.duration];
      let best = Infinity;
      const raw = dt;
      for (const edge of edges) {
        const c = snapTo(edge + raw, candidates, s.tolerance);
        if (c !== null && Math.abs(c - edge - raw) < best) { best = Math.abs(c - edge - raw); dt = c - edge; }
      }
      if (mode === "move") dt = Math.max(dt, floor);
      for (const x of els) view.clips.set(x.id, dragClip(x, mode, dt, d.fps));
      this.ctx.redraw();
      live.push(() => els.flatMap((x) => clipOps(x, mode, view.clips.get(x.id)!)));
    }, (moved) => {
      if (!moved) { if (was && !multi) store.set({ selection: [el.id] }); return; }
      void live.finish(mode === "move" ? "Move layer" : "Trim layer").then(() => {
        view.clips.clear();
        store.set({ scrubbing: false });
        this.ctx.redraw();
      });
    });
  }

  private keyDown(e: PointerEvent, el: HfElement, keys: HfKeyframe[]): void {
    const { store, view } = this.ctx, s = this.surface, fps = store.s.doc!.fps;
    const ids = keys.map((k) => keyId(el, k)), was = ids.every((id) => view.keys.has(id));
    if (e.shiftKey) { for (const id of ids) if (was) view.keys.delete(id); else view.keys.add(id); }
    else if (!was) view.keys = new Set(ids);
    if (!store.s.selection.includes(el.id)) store.set({ selection: e.shiftKey ? [...store.s.selection, el.id] : [el.id] });
    this.ctx.keysChanged();
    if (locked(el) || (e.shiftKey && was)) return;
    const refs = selectedKeys(store.s.doc, view.keys), origin = keys[0]!.time, t0 = s.t(s.point(e)[0]);
    const floor = -Math.min(...refs.map((r) => r.key.time)), candidates = snapCandidates(store, new Set());
    s.drag(e, (x) => {
      const dt = s.t(x) - t0, t = snapTo(origin + dt, candidates, s.tolerance) ?? origin + dt;
      view.keyShift = Math.max(floor, Math.round(t * fps) / fps - origin);
      store.set({ scrubbing: true });
      this.ctx.redraw();
    }, (moved) => {
      if (!moved) return;
      const shift = view.keyShift;
      // Committed on release: a live edit would overwrite every key the drag passes over.
      const done = () => { view.keyShift = 0; store.set({ scrubbing: false }); this.ctx.keysChanged(); };
      if (Math.abs(shift) < 0.5 / fps) return done();
      const { ops, ids: next } = moveKeyOps(refs, shift, fps);
      void store.patch(ops, undefined, "Move keyframes").then((r) => { if (r) view.keys = next; done(); });
    });
  }

  private marqueeDown(e: PointerEvent, row: Row | undefined): void {
    const { store, view } = this.ctx, s = this.surface, [x0, y0] = s.point(e);
    const base = e.shiftKey ? new Set(view.keys) : new Set<string>(), t0 = s.t(x0), top0 = y0 + view.scrollY;
    s.drag(e, (x, y) => {
      const ta = Math.min(t0, s.t(x)), tb = Math.max(t0, s.t(x)), ya = Math.min(top0, y + view.scrollY) - RULER, yb = Math.max(top0, y + view.scrollY) - RULER;
      const next = new Set(base);
      this.ctx.rows.forEach((r, i) => {
        const mid = i * ROW + ROW / 2;
        if (r.type === "prop" && mid >= ya && mid <= yb) for (const k of rowKeys(r.el, r.spec)) if (k.time >= ta && k.time <= tb) next.add(keyId(r.el, k));
      });
      view.keys = next;
      this.marquee = [s.x(ta), ya + RULER - view.scrollY, s.x(tb) - s.x(ta), yb - ya];
      this.ctx.keysChanged();
    }, (moved) => {
      this.marquee = null;
      if (!moved) {
        view.keys = base;
        if (!e.shiftKey) store.set({ selection: row ? [row.el.id] : [] });
      }
      this.ctx.keysChanged();
    });
  }

  /** One clip bar with its keyframes. Its name is in the layer list beside it. */
  private clip(el: HfElement, left: number, right: number, y: number, on: boolean, shift: number): void {
    const { surface: s } = this, { g, pal } = s, top = y + 3, height = ROW - 6, width = Math.max(3, right - left), middle = top + height / 2;
    g.save();
    g.globalAlpha = flag(el, "data-hidden") ? 0.4 : locked(el) ? 0.65 : 1;
    g.beginPath();
    g.roundRect(left + 0.5, top + 0.5, width - 1, height - 1, 4);
    g.fillStyle = on ? pal["clip-on"] : pal.clip;
    g.fill();
    g.strokeStyle = on ? pal["clip-on-line"] : pal["clip-line"];
    g.lineWidth = 1;
    g.stroke();
    if (on && width > 40 && !locked(el)) {
      g.fillStyle = pal["on-primary"];
      g.globalAlpha *= 0.55;
      for (const x of [left + 5, right - 7]) { g.beginPath(); g.roundRect(x, middle - 4, 2, 8, 1); g.fill(); }
      g.globalAlpha /= 0.55;
    }
    // One marker per moment, whatever the number of properties keyed there.
    g.fillStyle = pal.keyframe;
    for (const x of new Set(el.keyframes.map((k) => Math.round(s.x(k.time + shift))))) if (x >= left - 4 && x <= right + 4) { diamond(g, x, middle, 5.5); g.fill(); }
    g.restore();
  }

  draw(): void {
    const s = this.surface;
    if (!s.begin()) return;
    const { g, pal, w, h } = s, { store, view, rows } = this.ctx, d = store.s.doc;
    g.fillStyle = pal.lane;
    g.fillRect(0, 0, w, h);
    if (!d) return;
    const selected = new Set(store.s.selection);
    const first = Math.max(0, Math.floor(view.scrollY / ROW)), last = Math.min(rows.length, Math.ceil((view.scrollY + h - RULER) / ROW));
    for (let i = first; i < last; i++) {
      const row = rows[i]!, y = RULER + i * ROW - view.scrollY, el = row.el, clip = view.clips.get(el.id);
      const a = s.x(clip?.start ?? el.start), b = s.x((clip?.start ?? el.start) + (clip?.duration ?? el.duration));
      if (row.type === "layer") {
        const left = Math.max(a, -8), right = Math.min(b, w + 8);
        if (right <= left) continue;
        this.clip(el, left, right, y, selected.has(el.id), clip?.shift ?? 0);
      } else {
        g.fillStyle = pal.hover;
        g.fillRect(Math.max(0, a), y, Math.max(0, Math.min(w, b) - Math.max(0, a)), ROW - 1);
        if (row.type !== "prop") continue;
        for (const k of rowKeys(el, row.spec)) {
          const on = view.keys.has(keyId(el, k)), x = s.x(k.time + (clip?.shift ?? 0) + (on && !locked(el) ? view.keyShift : 0));
          if (x < -6 || x > w + 6) continue;
          if (k.easing === "hold") { g.beginPath(); g.rect(x - 4, y + ROW / 2 - 4.5, 8, 8); } else diamond(g, x, y + ROW / 2 - 0.5);
          g.fillStyle = pal.keyframe;
          g.fill();
          if (on) { g.strokeStyle = pal.text; g.lineWidth = 2; g.stroke(); }
        }
      }
    }
    if (this.marquee) {
      const [mx, my, mw, mh] = this.marquee;
      g.fillStyle = pal.selection;
      g.fillRect(mx, my, mw, mh);
      g.strokeStyle = pal.accent;
      g.lineWidth = 1;
      g.strokeRect(mx + 0.5, my + 0.5, mw, mh);
    }
    this.lane.draw(s);
    s.ruler();
    s.cti();
  }
}
