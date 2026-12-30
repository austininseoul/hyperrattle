import { deleteSelection, duplicateSelection, setClipFlag, splitSelection } from "../core/actions";
import { LABEL_COLORS, flag, labelOf } from "../core/store";
import { h as dom } from "../core/dom";
import { mediaBySrc } from "../core/media";
import { clipEnd, isFree, moveToTrack, trackOf, tracksOf, type Track } from "../core/tracks";
import type { HfElement, HfKeyframe } from "../core/types";
import { Surface, diamond, type Ctx } from "./axis";
import { paintClip } from "./clips";
import { keyMenu, menu } from "./keys";
import {
  RULER, clipOps, dragClip, keyId, locked, moveKeyOps, rowKeys, selectedKeys, setAttr, snapCandidates, snapTo,
  type Clip, type ClipDrag, type Row,
} from "./model";
import { closePopover } from "./popover";

type Hit =
  | { kind: "key"; el: HfElement; keys: HfKeyframe[] }
  | { kind: "clip"; el: HfElement; track: Track; mode: ClipDrag }
  | { kind: "cti" }
  | { kind: "empty"; row: Row | undefined };

export class TrackCanvas {
  readonly surface: Surface;
  private marquee: [number, number, number, number] | null = null;
  /** Opens the note under a mark in the ruler. */
  onNote: (time: number, x: number, y: number) => void = () => {};

  constructor(canvas: HTMLCanvasElement, private readonly ctx: Ctx) {
    this.surface = new Surface(canvas, ctx);
    canvas.addEventListener("pointerdown", (e) => this.down(e));
    canvas.addEventListener("pointermove", (e) => { if (!e.buttons) this.hover(e); });
    canvas.addEventListener("dblclick", (e) => {
      const [x, y] = this.surface.point(e), d = ctx.store.s.doc;
      if (!d) return;
      if (this.surface.workPart(x, y)) return ctx.store.set({ workArea: [0, d.duration] });
      const hit = y < RULER ? null : this.hit(x, y);
      if (hit?.kind !== "clip") return;
      // A double click opens the keyframe rows of a clip, and closes them again.
      const { open, reveal } = ctx.view;
      reveal.delete(hit.el.id);
      if (!open.delete(hit.el.id)) open.add(hit.el.id);
      ctx.refresh();
    });
    canvas.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const [x, y] = this.surface.point(e), hit = y < RULER ? null : this.hit(x, y);
      if (hit?.kind === "key" && !locked(hit.el)) {
        const ids = hit.keys.map((k) => keyId(hit.el, k));
        if (!ids.every((id) => ctx.view.keys.has(id))) { ctx.view.keys = new Set(ids); ctx.keysChanged(); }
        keyMenu(ctx.store, e.clientX, e.clientY);
      } else if (hit?.kind === "clip") this.clipMenu(e, hit.el);
    });
  }

  private clipMenu(e: MouseEvent, el: HfElement): void {
    const { store, view } = this.ctx;
    if (!store.s.selection.includes(el.id)) store.set({ selection: [el.id] });
    const swatches = dom("div", { class: "tl-swatches", role: "group", "aria-label": "Label colour" }, ...LABEL_COLORS.map((c, i) =>
      dom("button", { type: "button", style: `--c:${c}`, title: `Label ${i}`, "aria-label": `Label colour ${i}`, "aria-pressed": String(labelOf(el) === i), onclick: () => { closePopover(); void store.patch(setAttr(el, "data-label", String(i)), undefined, "Label colour"); } })));
    const set = (name: string, on: string, off: string): [string, string, () => void] => [flag(el, name) ? off : on, "", () => setClipFlag(store, name)];
    menu(e.clientX, e.clientY, [
      ["Split at playhead", "S", () => void splitSelection(store)], ["Duplicate", "Ctrl+D", () => void duplicateSelection(store)],
      [view.open.has(el.id) ? "Hide keyframes" : "Show keyframes", "Double-click", () => { if (!view.open.delete(el.id)) view.open.add(el.id); this.ctx.refresh(); }], null,
      el.kind === "audio" ? set("data-muted", "Mute", "Unmute") : set("data-hidden", "Hide", "Show"),
      ...(el.kind === "audio" ? [] : [set("data-solo", "Solo", "Unsolo")]), set("data-locked", "Lock", "Unlock"), null,
      ["Delete", "Del", () => void deleteSelection(store)],
    ]);
    document.querySelector(".tl-pop .tl-menu")?.append(swatches);
  }

  private rowAt(y: number): Row | undefined {
    const at = y - RULER + this.ctx.view.scrollY;
    return this.ctx.rows.find((r) => at >= r.top && at < r.top + r.height);
  }
  private topOf(row: Row): number { return RULER + row.top - this.ctx.view.scrollY; }
  /** Track and time under a point, for files dropped from the library. */
  dropAt(e: { clientX: number; clientY: number }): { track: Track | null; time: number } {
    const [x, y] = this.surface.point(e), row = this.rowAt(y), s = this.surface, raw = Math.max(0, s.t(x));
    return { track: row?.type === "track" ? row.track : null, time: snapTo(raw, snapCandidates(this.ctx.store, new Set()), s.tolerance) ?? raw };
  }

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
    if (row?.type === "track") {
      const { track } = row, el = track.clips.find((c) => x >= s.x(c.start) - 1 && x <= s.x(clipEnd(c)) + 1);
      if (el) {
        const a = s.x(el.start), b = s.x(clipEnd(el)), edge = Math.min(6, (b - a) / 4);
        if (y > this.topOf(row) + row.height - 14) {
          const near = el.keyframes.filter((k) => Math.abs(s.x(k.time) - x) <= 4), time = near[0]?.time;
          if (near.length) return { kind: "key", el, keys: el.keyframes.filter((k) => Math.abs(k.time - time!) < 1e-6) };
        }
        if (!locked(el)) {
          if (x <= a + edge) return { kind: "clip", el, track, mode: "in" };
          if (x >= b - edge) return { kind: "clip", el, track, mode: "out" };
        }
        if (onCti) return { kind: "cti" };
        return { kind: "clip", el, track, mode: "move" };
      }
    }
    return onCti ? { kind: "cti" } : { kind: "empty", row };
  }

  private hover(e: PointerEvent): void {
    const [x, y] = this.surface.point(e);
    let cursor = "default";
    if (y < RULER) { const p = this.surface.workPart(x, y); cursor = this.surface.noteAt(x, y) ? "pointer" : p === "in" || p === "out" ? "ew-resize" : p ? "grab" : "default"; }
    else { const h = this.hit(x, y); if (h.kind === "cti" || (h.kind === "clip" && h.mode !== "move")) cursor = "ew-resize"; }
    if (this.surface.canvas.style.cursor !== cursor) this.surface.canvas.style.cursor = cursor;
  }

  private down(e: PointerEvent): void {
    if (e.button !== 0 || !this.ctx.store.s.doc) return;
    const [x, y] = this.surface.point(e);
    if (y < RULER) {
      const note = this.surface.noteAt(x, y);
      if (!note) return this.surface.rulerDown(e);
      this.ctx.store.seek(note.time);
      return this.onNote(note.time, e.clientX, e.clientY);
    }
    const hit = this.hit(x, y);
    if (hit.kind === "cti") this.surface.scrub(e);
    else if (hit.kind === "key") this.keyDown(e, hit.el, hit.keys);
    else if (hit.kind === "clip") this.clipDown(e, hit.el, hit.track, hit.mode);
    else this.marqueeDown(e, hit.row);
  }

  private clipDown(e: PointerEvent, el: HfElement, home: Track, mode: ClipDrag): void {
    const { store, view } = this.ctx, s = this.surface, d = store.s.doc!;
    const sel = store.s.selection, was = sel.includes(el.id), multi = e.shiftKey || e.ctrlKey || e.metaKey;
    if (!was) store.set({ selection: multi ? [...sel, el.id] : [el.id] });
    else if (multi) { store.set({ selection: sel.filter((id) => id !== el.id) }); return; }
    if (locked(el)) return;
    const els = d.elements.filter((x) => store.s.selection.includes(x.id) && !locked(x));
    const ids = new Set(els.map((x) => x.id)), candidates = snapCandidates(store, ids), t0 = s.t(s.point(e)[0]), live = s.live();
    const floor = -Math.min(...els.map((x) => x.start)), tracks = tracksOf(d);
    const shelves = tracks.filter((t) => t.audio === home.audio), from = shelves.indexOf(home);
    let lift = 0, free = true;
    /** Every dragged clip with the track it would land on, `by` rows from its own among tracks of its kind. */
    const landing = (by: number) => els.map((x) => {
      const own = trackOf(d, x)!, same = tracks.filter((t) => t.audio === own.audio), at = same.indexOf(own) + (own.audio === home.audio ? by : 0);
      return { el: x, own, track: same[at] ?? own, fits: !!same[at] };
    });
    /** A trim stops at the neighbour, and a sound or video at the end of its file. */
    const limit = (x: HfElement, clip: Clip): Clip => {
      const others = trackOf(d, x)?.clips.filter((c) => !ids.has(c.id)) ?? [], end = clip.start + clip.duration, rate = x.playback_rate || 1;
      const file = x.src && x.kind !== "image" ? mediaBySrc(x.src)?.duration ?? 0 : 0, last = file ? x.start + Math.max(1 / d.fps, (file - x.trim_start) / rate) : Infinity, first = file ? x.start - x.trim_start / rate : 0;
      if (mode === "out") {
        const wall = Math.min(last, ...others.filter((c) => c.start >= x.start + 1e-4).map((c) => c.start));
        return { ...clip, duration: Math.min(end, wall) - clip.start };
      }
      const wall = Math.max(0, first, ...others.filter((c) => clipEnd(c) <= clipEnd(x) - 1e-4).map(clipEnd)), start = Math.max(clip.start, wall);
      return { ...clip, start, duration: end - start };
    };
    store.set({ playing: false });
    s.drag(e, (x, y) => {
      store.set({ scrubbing: true });
      let dt = s.t(x) - t0;
      const edges = mode === "in" ? [el.start] : mode === "out" ? [clipEnd(el)] : [el.start, clipEnd(el)];
      let best = Infinity;
      const raw = dt;
      for (const edge of edges) {
        const c = snapTo(edge + raw, candidates, s.tolerance);
        if (c !== null && Math.abs(c - edge - raw) < best) { best = Math.abs(c - edge - raw); dt = c - edge; }
      }
      if (mode === "move") {
        dt = Math.max(dt, floor);
        const row = this.rowAt(y), over = row?.type === "track" ? shelves.indexOf(row.track) : -1;
        if (over >= 0 && landing(over - from).every((l) => l.fits)) lift = over - from;
      }
      for (const x2 of els) view.clips.set(x2.id, mode === "move" ? dragClip(x2, mode, dt, d.fps) : limit(x2, dragClip(x2, mode, dt, d.fps)));
      if (mode === "move") {
        const to = landing(lift);
        free = to.every(({ el: x2, track }) => { const c = view.clips.get(x2.id)!; return isFree(track, c.start, c.start + c.duration, ids); });
        const c = view.clips.get(el.id)!;
        view.drop = { key: shelves[from + lift]!.key, start: c.start, duration: c.duration, free };
        this.lifted = lift ? new Map(to.map((l) => [l.el.id, l.track.key])) : null;
      } else live.push(() => els.flatMap((x2) => clipOps(x2, mode, view.clips.get(x2.id)!)));
      this.ctx.redraw();
    }, (moved) => {
      view.drop = null;
      this.lifted = null;
      if (!moved) { if (was && !multi) store.set({ selection: [el.id] }); return; }
      const settle = () => { view.clips.clear(); store.set({ scrubbing: false }); this.ctx.redraw(); };
      if (mode !== "move") return void live.finish("Trim clip").then(settle);
      if (!free) { store.hint("Another clip is in the way"); return settle(); }
      const ops = els.flatMap((x2) => clipOps(x2, mode, view.clips.get(x2.id)!));
      void (lift ? moveToTrack(store, landing(lift).map(({ el: x2, track }) => ({ el: x2, track })), ops) : store.patch(ops, undefined, "Move clip")).then(settle);
    });
  }
  /** Track key per clip while a drag carries clips to other rows. */
  private lifted: Map<string, string> | null = null;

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
    const base = e.shiftKey ? new Set(view.keys) : new Set<string>(), t0 = s.t(x0), top0 = y0 + view.scrollY, kept = e.shiftKey ? store.s.selection : [];
    s.drag(e, (x, y) => {
      const ta = Math.min(t0, s.t(x)), tb = Math.max(t0, s.t(x)), ya = Math.min(top0, y + view.scrollY) - RULER, yb = Math.max(top0, y + view.scrollY) - RULER;
      const next = new Set(base), clips = new Set(kept);
      for (const r of this.ctx.rows) {
        if (r.top + r.height < ya || r.top > yb) continue;
        if (r.type === "prop") { if (r.top + r.height / 2 >= ya && r.top + r.height / 2 <= yb) for (const k of rowKeys(r.el, r.spec)) if (k.time >= ta && k.time <= tb) next.add(keyId(r.el, k)); }
        else if (r.type === "track") for (const c of r.track.clips) if (c.start < tb && clipEnd(c) > ta) clips.add(c.id);
      }
      view.keys = next;
      store.set({ selection: [...clips] });
      this.marquee = [s.x(ta), ya + RULER - view.scrollY, s.x(tb) - s.x(ta), yb - ya];
      this.ctx.keysChanged();
    }, (moved) => {
      this.marquee = null;
      if (!moved) {
        view.keys = base;
        if (!e.shiftKey) store.set({ selection: row && "el" in row ? [row.el.id] : [] });
      }
      this.ctx.keysChanged();
    });
  }

  draw(): void {
    const s = this.surface;
    if (!s.begin()) return;
    const { g, pal, w, h } = s, { store, view, rows } = this.ctx, d = store.s.doc;
    g.fillStyle = pal.lane;
    g.fillRect(0, 0, w, h);
    if (!d) return;
    const selected = new Set(store.s.selection), low = rows.at(-1);
    // Below the last row the ground keeps the colour of the sounds.
    if (low?.type === "track" && low.track.audio) { const y = this.topOf(low); g.fillStyle = pal["lane-audio"]; g.fillRect(0, y, w, Math.max(0, h - y)); }
    const lifted: (() => void)[] = [];
    for (const row of rows) {
      const y = this.topOf(row), { height } = row;
      if (y + height < RULER || y > h) continue;
      if (row.type === "gap") {
        g.fillStyle = pal["lane-gap"];
        g.fillRect(0, y, w, height);
        g.fillStyle = pal["line-strong"];
        g.fillRect(0, y + Math.floor(height / 2), w, 1);
        continue;
      }
      if (row.type === "track") {
        const { track } = row;
        g.fillStyle = track.audio ? pal["lane-audio"] : pal.lane;
        g.fillRect(0, y, w, height);
        g.fillStyle = pal["lane-line"];
        g.fillRect(0, y + height - 1, w, 1);
        for (const el of track.clips) {
          const key = this.lifted?.get(el.id), target = key ? rows.find((r) => r.type === "track" && r.key === key) : undefined;
          const paint = (at: Row, ghost: boolean) => paintClip(s, el, track.role, this.topOf(at), at.height, view.clips.get(el.id), selected.has(el.id), ghost);
          if (target) lifted.push(() => paint(target, true)); else paint(row, view.drop?.free === false && selected.has(el.id));
        }
        if (view.drop && !this.lifted && !view.clips.size && view.drop.key === row.key) {
          const a = s.x(view.drop.start), wide = Math.max(4, view.drop.duration * view.pps);
          g.fillStyle = view.drop.free ? pal.selection : "rgb(255 120 110 / 22%)";
          g.strokeStyle = view.drop.free ? pal.accent : pal.warn;
          g.beginPath(); g.roundRect(a + 0.5, y + 1.5, wide - 1, height - 4, 3); g.fill(); g.lineWidth = 1; g.stroke();
        }
        continue;
      }
      const { el } = row, clip = view.clips.get(el.id), a = s.x(clip?.start ?? el.start), b = s.x((clip?.start ?? el.start) + (clip?.duration ?? el.duration));
      g.fillStyle = pal.hover;
      g.fillRect(Math.max(0, a), y, Math.max(0, Math.min(w, b) - Math.max(0, a)), height - 1);
      if (row.type !== "prop") continue;
      for (const k of rowKeys(el, row.spec)) {
        const on = view.keys.has(keyId(el, k)), x = s.x(k.time + (clip?.shift ?? 0) + (on && !locked(el) ? view.keyShift : 0));
        if (x < -6 || x > w + 6) continue;
        if (k.easing === "hold") { g.beginPath(); g.rect(x - 4, y + height / 2 - 4.5, 8, 8); } else diamond(g, x, y + height / 2 - 0.5, 4.5);
        g.fillStyle = pal.keyframe;
        g.fill();
        if (on) { g.strokeStyle = pal.text; g.lineWidth = 2; g.stroke(); }
      }
    }
    for (const paint of lifted) paint();
    if (this.marquee) {
      const [mx, my, mw, mh] = this.marquee;
      g.fillStyle = pal.selection;
      g.fillRect(mx, my, mw, mh);
      g.strokeStyle = pal.accent;
      g.lineWidth = 1;
      g.strokeRect(mx + 0.5, my + 0.5, mw, mh);
    }
    s.ruler();
    s.cti();
  }
}
