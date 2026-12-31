import "./viewport.css";
import { addLayers, canSplit, centerSelection, deleteSelection, duplicateSelection, editable, isDrawn, isLightUnder, splitSelection } from "../core/actions";
import { h, icon, type IconName } from "../core/dom";
import type { State, Store, Tool } from "../core/store";
import type { HfElement, PatchOp } from "../core/types";
import { transport } from "../shell/transport";
import { evaluateElement, type Evaluated } from "./evaluate";
import { bounds, boxHitsQuad, changes, hitTest, isActive, isLocked, moveAnchor, pickable, resizeBox, rotationFrom, round2, seenCorners, snapAxis, snapTargets, transformOps, unseen, type Box, type Point } from "./geometry";
import { lensOf } from "./lens";
import { drawOverlay, fromScreen, gripAt, toScreen, type View } from "./overlay";
import { Presenter, type Rgb } from "./present";

interface Drag { move(e: PointerEvent): void; up(e: PointerEvent): void; cancel?(): void }
let serial = 0;

export function mountViewport(root: HTMLElement, store: Store): void {
  const s = store.s;
  const overlay = h("canvas", { class: "vp-overlay", "aria-hidden": "true" });
  const ctx = overlay.getContext("2d");
  const split = h("div", { class: "vp-split", role: "separator", "aria-label": "Compare divider" }, h("span", null, "Original"), h("span", null, "Effects"));
  const stage = h("div", { class: "vp-stage", tabindex: "-1", "aria-label": "Composition" });
  // Spans exactly the composition, unlike the timeline, which zooms and scrolls.
  const scrub = h("input", { class: "vp-scrub", type: "range", min: 0, max: 1, step: "any", value: 0, "aria-label": "Time", "data-testid": "timeline-scrubber" });
  const vp = h("div", { class: "vp empty" }, stage, scrub);
  root.append(vp);

  const view: View = { zoom: 1, x: 0, y: 0 };
  let fit = true, wipe = 0.5, width = 0, height = 0, raf = 0;
  let hover: string | null = null, drag: Drag | null = null, lastMove: PointerEvent | null = null;
  let space = false, spacePanned = false, inside = false;
  let guides = { x: [] as number[], y: [] as number[] }, marquee: Box | null = null, draft: Box | null = null;
  let editor: { place(): void; finish(commit: boolean): void } | null = null;
  const overrides = new Map<string, { value: Evaluated; owner: number }>();
  let colors: { stage: Rgb; a: Rgb; b: Rgb; accent: string; contrast: string; soft: string; selection: string };

  const invalidate = () => { raf ||= requestAnimationFrame(render); };
  const presenter = new Presenter(invalidate);
  stage.append(presenter.canvas, overlay, split);

  function readColors(): void {
    const css = getComputedStyle(document.documentElement);
    const v = (n: string) => css.getPropertyValue(n).trim();
    const rgb = (n: string): Rgb => {
      let x = v(n).slice(1);
      if (x.length === 3) x = [...x].map((c) => c + c).join("");
      const i = Number.parseInt(x, 16) || 0;
      return [(i >> 16 & 255) / 255, (i >> 8 & 255) / 255, (i & 255) / 255];
    };
    colors = { stage: rgb("--stage"), a: rgb("--panel"), b: rgb("--control"), accent: v("--accent"), contrast: v("--knob"), soft: v("--text3"), selection: v("--selection") };
    invalidate();
  }
  readColors();
  new MutationObserver(readColors).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });

  const drawn = (el: HfElement) => isDrawn(store, el);
  // A drag keeps the lens it began with, so the box stays under the pointer while frames catch up.
  const evaluate = (el: HfElement, time: number): Evaluated => {
    const held = overrides.get(el.id)?.value;
    if (held) return held;
    const e = evaluateElement(el, time);
    return el.is_3d && s.frame ? { ...e, lens: lensOf(evaluateElement(el, s.frame.time), s.frame.layers[el.id]) } : e;
  };
  const byId = (id: string) => s.doc?.elements.find((e) => e.id === id);
  const frameTime = () => s.doc ? Math.round(s.time * s.doc.fps) / s.doc.fps : 0;
  const screenPoint = (e: MouseEvent): Point => { const r = stage.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top }; };
  const compPoint = (e: MouseEvent) => fromScreen(view, screenPoint(e));
  /** The one selected, unlocked, visible layer that shows handles. */
  const handled = (): HfElement | null => {
    const el = s.selection.length === 1 ? byId(s.selection[0]!) : undefined;
    return el && s.tool === "select" && !s.playing && isActive(el, s.time) && !isLocked(el) && el.kind !== "audio" ? el : null;
  };

  function refit(): void {
    if (!s.doc || !width || !height) return;
    view.zoom = Math.max(0.01, Math.min((width - 22) / s.doc.width, (height - 20) / s.doc.height));
    view.x = (width - s.doc.width * view.zoom) / 2;
    view.y = (height - s.doc.height * view.zoom) / 2;
  }
  function zoomTo(zoom: number, at: Point = { x: width / 2, y: height / 2 }): void {
    const p = fromScreen(view, at);
    view.zoom = Math.min(32, Math.max(0.02, zoom));
    view.x = at.x - p.x * view.zoom; view.y = at.y - p.y * view.zoom;
    fit = false;
    invalidate();
  }

  function render(): void {
    raf = 0;
    if (drag && lastMove) { const e = lastMove; lastMove = null; drag.move(e); }
    if (fit) refit();
    const doc = s.doc, dpr = window.devicePixelRatio || 1;
    const wide = (doc?.width ?? 0) * view.zoom, high = (doc?.height ?? 0) * view.zoom;
    const comparing = !!doc && s.compare && !!s.bypassFrame && !!s.frame;
    const pw = Math.max(1, Math.round(width * dpr)), ph = Math.max(1, Math.round(height * dpr));
    // The canvas holds the frame pixel for pixel; CSS places and scales it.
    const frame = doc ? s.frame : null, original = comparing ? s.bypassFrame : null, { canvas } = presenter;
    canvas.style.display = frame ? "" : "none";
    if (frame) {
      canvas.style.transform = `translate(${Math.round(view.x * dpr) / dpr}px, ${Math.round(view.y * dpr) / dpr}px)`;
      canvas.style.width = `${wide}px`;
      canvas.style.height = `${high}px`;
      canvas.style.imageRendering = view.zoom > 2 ? "pixelated" : "";
      presenter.draw({
        frame, original, x: 0, y: 0, width: frame.width, height: frame.height, split: wipe * frame.width,
        nearest: !original || original.width === frame.width, cell: 8 * frame.width / wide, stage: colors.stage, checkA: colors.a, checkB: colors.b,
      }, frame.width, frame.height);
    }
    split.style.display = comparing ? "" : "none";
    split.style.transform = `translate(${view.x + wipe * wide}px, ${view.y}px)`;
    split.style.height = `${high}px`;
    if (overlay.width !== pw) overlay.width = pw;
    if (overlay.height !== ph) overlay.height = ph;
    if (ctx && doc) {
      const main = editor ? null : handled(), over = hover && !s.selection.includes(hover) && !drag ? byId(hover) : undefined;
      const live = s.playing || editor ? [] : s.selection.map(byId).filter((e): e is HfElement => !!e && isActive(e, s.time) && e.kind !== "audio");
      drawOverlay(ctx, {
        view, width, height, dpr, comp: doc, safeAreas: s.safeAreas, thirds: s.thirds, hover: over && !s.playing ? evaluate(over, s.time) : null,
        selected: live.map((e) => evaluate(e, s.time)), handles: main && evaluate(main, s.time), guides, marquee, draft,
        accent: colors.accent, contrast: colors.contrast, soft: colors.soft, selection: colors.selection,
      });
    }
    editor?.place();
    const pct = `${Math.round(view.zoom * 100)}%`;
    if (fitOption.text !== `Fit ${pct}`) { fitOption.text = `Fit ${pct}`; custom.text = pct; }
    zoom.value = fit ? "fit" : [...zoom.options].some((o) => o.value === String(view.zoom)) ? String(view.zoom) : "custom";
  }

  /** One undo step; only the newest patch waits while another is in flight. */
  function edits(label: string) {
    const owner = ++serial, key = `viewport-${owner}`;
    let pending: PatchOp[] | null = null, running: Promise<void> | null = null, sent = false;
    const pump = async () => {
      while (pending) { const ops = pending; pending = null; const first = !sent; sent = true; await store.patch(ops, key, first ? label : undefined); }
      running = null;
    };
    const clear = () => { for (const [id, o] of overrides) if (o.owner === owner) overrides.delete(id); invalidate(); };
    return {
      show(id: string, value: Evaluated) { overrides.set(id, { value, owner }); },
      push(ops: PatchOp[]) { if (!ops.length) return; pending = ops; store.set({ scrubbing: true }); running ??= pump(); },
      async finish() { store.set({ scrubbing: false }); await running; clear(); },
      async cancel() { pending = null; store.set({ scrubbing: false }); await running; if (sent) await store.undo(); clear(); },
    };
  }

  function moveDrag(start: PointerEvent, el: HfElement, wasSelected: boolean): Drag {
    const from = compPoint(start), time = frameTime(), doc = s.doc!;
    const els = s.selection.map(byId).filter((e): e is HfElement => !!e && !isLocked(e) && isActive(e, s.time));
    const base = els.map((e) => evaluate(e, time));
    const area = bounds(base.flatMap(seenCorners));
    const targets = snapTargets(doc, pickable(doc, s.time).filter((e) => !els.includes(e)).map((e) => bounds(seenCorners(evaluate(e, s.time)))), s.safeAreas);
    const edit = edits("Move layer"), changed = changes();
    let moved = false, movedX = false, movedY = false;
    return {
      move(e) {
        if (!moved && Math.hypot(e.clientX - start.clientX, e.clientY - start.clientY) < 3) return;
        moved = true;
        const p = compPoint(e);
        let dx = p.x - from.x, dy = p.y - from.y;
        const lockX = e.shiftKey && Math.abs(dx) < Math.abs(dy), lockY = e.shiftKey && !lockX;
        if (lockX) dx = 0;
        if (lockY) dy = 0;
        // An axis the pointer has not moved along does not snap either.
        movedX ||= dx !== 0;
        movedY ||= dy !== 0;
        guides = { x: [], y: [] };
        if (s.snapping && !e.ctrlKey) {
          const t = 6 / view.zoom, mx = (area.left + area.right) / 2, my = (area.top + area.bottom) / 2;
          if (!lockX && movedX) { const r = snapAxis([area.left, mx, area.right].map((v) => v + dx), targets.x, t); dx += r.offset; guides.x = r.guides; }
          if (!lockY && movedY) { const r = snapAxis([area.top, my, area.bottom].map((v) => v + dy), targets.y, t); dy += r.offset; guides.y = r.guides; }
        }
        edit.push(els.flatMap((l, i) => {
          const b = base[i]!, a = unseen(b, from), z = unseen(b, { x: from.x + dx, y: from.y + dy });
          const next = { ...b, x: round2(b.x + z.x - a.x), y: round2(b.y + z.y - a.y) };
          edit.show(l.id, next);
          return transformOps(l, changed(b, next, ["x", "y"], l.id), time);
        }));
      },
      up(e) {
        guides = { x: [], y: [] };
        void edit.finish();
        if (!moved && wasSelected) store.set({ selection: e.shiftKey ? s.selection.filter((id) => id !== el.id) : [el.id] });
      },
      cancel() { guides = { x: [], y: [] }; void edit.cancel(); },
    };
  }

  function gripDrag(start: PointerEvent, el: HfElement): Drag | null {
    const time = frameTime(), base = evaluate(el, time), grip = gripAt(base, view, screenPoint(start));
    if (!grip) return null;
    const from = unseen(base, compPoint(start)), edit = edits(grip.kind === "resize" ? "Resize layer" : grip.kind === "rotate" ? "Rotate layer" : "Move anchor"), changed = changes();
    return {
      move(e) {
        const p = unseen(base, compPoint(e));
        let next: Evaluated, ops: PatchOp[];
        if (grip.kind === "resize") {
          next = resizeBox(base, grip.handle, { x: p.x - from.x, y: p.y - from.y }, e.shiftKey, e.altKey);
          ops = transformOps(el, changed(base, next, ["x", "y", "width", "height"]), time);
        } else if (grip.kind === "rotate") {
          next = { ...base, rotation: rotationFrom(base, from, p, e.shiftKey) };
          ops = transformOps(el, { rotation: next.rotation }, time);
        } else {
          next = moveAnchor(base, p);
          ops = [
            { op: "set_style", element_id: el.id, property: "data-anchor-x", value: String(next.anchorX) },
            { op: "set_style", element_id: el.id, property: "data-anchor-y", value: String(next.anchorY) },
            ...transformOps(el, changed(base, next, ["x", "y"]), time),
          ];
        }
        edit.show(el.id, next);
        edit.push(ops);
      },
      up() { void edit.finish(); }, cancel() { void edit.cancel(); },
    };
  }

  function boxDrag(start: PointerEvent, shape: boolean): Drag {
    const a = compPoint(start), keep = start.shiftKey ? s.selection : [];
    const at = (e: PointerEvent): Box => {
      const p = compPoint(e);
      if (shape && e.shiftKey) { const n = Math.max(Math.abs(p.x - a.x), Math.abs(p.y - a.y)); p.x = a.x + (p.x < a.x ? -n : n); p.y = a.y + (p.y < a.y ? -n : n); }
      return bounds([a, p]);
    };
    if (!shape) store.set({ selection: keep });
    return {
      move(e) {
        if (shape) { draft = at(e); return; }
        const b = marquee = at(e);
        const hits = pickable(s.doc!, s.time).filter((l) => boxHitsQuad(b, seenCorners(evaluate(l, s.time)))).map((l) => l.id);
        store.set({ selection: [...new Set([...keep, ...hits])] });
      },
      up(e) {
        const b = at(e);
        marquee = draft = null;
        if (shape && b.right - b.left >= 2 && b.bottom - b.top >= 2) void add("shape", b);
      },
      cancel() { marquee = draft = null; },
    };
  }

  async function add(kind: "text" | "shape", b: Box): Promise<void> {
    const css = kind === "text"
      ? `font-family:Inter;font-size:${Math.round(s.doc!.height / 15)}px;font-weight:600;color:${isLightUnder(store, b) ? "#16181d" : "#ffffff"};`
      : "background:#335cff;";
    const el = await addLayers(store, kind, [{ name: kind === "text" ? "Text" : "Shape", kind, box: b, css, text: kind === "text" ? "Text" : undefined }]);
    if (el && kind === "text") editText(el);
  }

  function editText(el: HfElement): void {
    editor?.finish(true);
    const raw = el.style.css_raw, st = el.style;
    const box = h("div", { class: "vp-edit", contenteditable: "plaintext-only", role: "textbox", "aria-label": "Layer text", "aria-multiline": "true", spellcheck: "false" }, el.text ?? "");
    for (const p of ["font-style", "letter-spacing", "line-height", "text-transform", "padding", "text-shadow"]) if (raw[p]) box.style.setProperty(p, raw[p]);
    Object.assign(box.style, { fontFamily: st.font_family ?? "Inter", fontSize: `${st.font_size ?? 16}px`, fontWeight: String(st.font_weight ?? 400), color: st.color ?? "", textAlign: st.text_align ?? "", background: st.background ?? s.doc?.background ?? "" });
    let done = false;
    editor = {
      place() {
        const e = evaluate(el, s.time), p = toScreen(view, e);
        Object.assign(box.style, {
          width: `${e.width}px`, minHeight: `${e.height}px`, transformOrigin: `${e.anchorX * e.width}px ${e.anchorY * e.height}px`,
          transform: `translate(${p.x + (view.zoom - 1) * e.anchorX * e.width}px, ${p.y + (view.zoom - 1) * e.anchorY * e.height}px) rotate(${e.rotation}deg) scale(${e.scaleX * view.zoom}, ${e.scaleY * view.zoom})`,
        });
      },
      finish(commit) {
        if (done) return;
        done = true; editor = null;
        const text = box.innerText.replace(/\n$/, "");
        box.remove();
        if (commit && text !== (el.text ?? "")) void store.patch({ op: "set_text", element_id: el.id, text }, undefined, "Edit text");
        invalidate();
      },
    };
    const current = editor;
    box.addEventListener("pointerdown", (e) => e.stopPropagation());
    box.addEventListener("dblclick", (e) => e.stopPropagation());
    box.addEventListener("blur", () => current.finish(true));
    box.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape" || (e.key === "Enter" && (e.ctrlKey || e.metaKey))) { e.preventDefault(); current.finish(e.key === "Enter"); }
    });
    stage.append(box);
    current.place();
    box.focus({ preventScroll: true });
    getSelection()?.selectAllChildren(box);
    invalidate();
  }

  stage.addEventListener("pointerdown", (e) => {
    if (!s.doc || drag || (e.button !== 0 && e.button !== 1)) return;
    const editing = !!editor;
    stage.focus({ preventScroll: true });
    if (editing) return;
    const p = compPoint(e), at = screenPoint(e);
    if (e.button === 1 || space || s.tool === "hand") {
      e.preventDefault();
      const x = view.x, y = view.y;
      drag = { move(m) { fit = false; spacePanned = true; view.x = x + m.clientX - e.clientX; view.y = y + m.clientY - e.clientY; }, up() {} };
    } else if (s.tool === "zoom") { zoomTo(view.zoom * (e.altKey ? 0.5 : 2), at); return; }
    else {
      if (s.playing) store.set({ playing: false });
      const hit = hitTest(s.doc, s.time, p, evaluate, drawn);
      if (s.tool === "text") {
        e.preventDefault();
        const size = s.doc.height / 15;
        if (hit?.kind === "text") { store.set({ tool: "select", selection: [hit.id] }); editText(hit); }
        else void add("text", { left: p.x, top: p.y - size * 0.6, right: p.x + size * 8, bottom: p.y + size * 0.6 });
        return;
      }
      if (s.tool === "shape") drag = boxDrag(e, true);
      else {
        const main = handled();
        drag = main && gripDrag(e, main);
        if (!drag && hit) {
          const was = s.selection.includes(hit.id);
          if (!was) store.set({ selection: e.shiftKey ? [...s.selection, hit.id] : [hit.id] });
          drag = moveDrag(e, hit, was);
        }
        drag ??= boxDrag(e, false);
      }
    }
    lastMove = null;
    stage.setPointerCapture(e.pointerId);
    invalidate();
  });
  stage.addEventListener("pointermove", (e) => {
    if (drag) { lastMove = e; invalidate(); return; }
    if (!s.doc) return;
    const id = s.tool === "select" && !space ? hitTest(s.doc, s.time, compPoint(e), evaluate, drawn)?.id ?? null : null;
    if (id !== hover) { hover = id; invalidate(); }
    const el = handled(), v = el && evaluate(el, s.time), grip = v && gripAt(v, view, screenPoint(e));
    let cursor = space || s.tool === "hand" ? "grab" : s.tool === "zoom" ? "zoom-in" : s.tool === "text" ? "text" : s.tool === "shape" ? "crosshair" : "default";
    if (grip && v && !space) {
      if (grip.kind === "resize") {
        const a = Math.atan2(grip.handle.hy * v.scaleY, grip.handle.hx * v.scaleX) * 180 / Math.PI + v.rotation;
        cursor = ["ew-resize", "nwse-resize", "ns-resize", "nesw-resize"][((Math.round(a / 45) % 4) + 4) % 4]!;
      } else cursor = grip.kind === "rotate" ? "grab" : "move";
    }
    stage.style.cursor = cursor;
  });
  const end = (e: PointerEvent, commit: boolean) => {
    const d = drag;
    if (!d) return;
    if (commit && lastMove) d.move(lastMove);
    drag = lastMove = null;
    if (commit || !d.cancel) d.up(e); else d.cancel();
    invalidate();
  };
  stage.addEventListener("pointerup", (e) => end(e, true));
  stage.addEventListener("pointercancel", (e) => end(e, false));
  stage.addEventListener("pointerenter", () => { inside = true; });
  stage.addEventListener("pointerleave", () => { inside = false; hover = null; invalidate(); });
  stage.addEventListener("dblclick", (e) => {
    const hit = s.doc && s.tool === "select" ? hitTest(s.doc, s.time, compPoint(e), evaluate, drawn) : null;
    if (hit?.kind === "text") editText(hit);
  });
  stage.addEventListener("wheel", (e) => {
    if (!s.doc) return;
    e.preventDefault();
    const d = Math.max(-60, Math.min(60, e.deltaY * (e.deltaMode ? 20 : 1)));
    zoomTo(view.zoom * Math.exp(-d * (e.ctrlKey ? 0.01 : 0.003)), screenPoint(e));
  }, { passive: false });

  // Space pans while held over the stage; a tap without a pan still toggles playback.
  addEventListener("keydown", (e) => {
    if (e.key === "Escape" && drag) {
      const d = drag; drag = lastMove = null; d.cancel?.(); e.stopImmediatePropagation(); invalidate(); return;
    }
    if (e.code !== "Space" || !s.doc || !(inside || space) || (e.target as HTMLElement).closest?.("input,textarea,select,button,[contenteditable]")) return;
    e.preventDefault(); e.stopImmediatePropagation();
    if (!space) { space = true; spacePanned = false; stage.style.cursor = "grab"; }
  }, true);
  addEventListener("keyup", (e) => {
    if (e.code !== "Space" || !space) return;
    space = false; stage.style.cursor = "default"; e.stopImmediatePropagation();
    if (!spacePanned) store.set({ playing: !s.playing });
  }, true);
  addEventListener("blur", () => { space = false; });

  split.addEventListener("pointerdown", (e) => { if (e.button === 0 && !space) { e.stopPropagation(); split.setPointerCapture(e.pointerId); } });
  split.addEventListener("pointermove", (e) => {
    if (!split.hasPointerCapture(e.pointerId) || !s.doc) return;
    wipe = Math.min(1, Math.max(0, compPoint(e).x / s.doc.width)); invalidate();
  });

  const button = (name: IconName, label: string, onclick: () => void) => h("button", { class: "ibtn", type: "button", "aria-label": label, title: label, onclick }, icon(name, 14));
  const tools = ([["select", "cursor", "Selection (V)"], ["hand", "hand", "Hand (H)"], ["zoom", "zoom", "Zoom (Z)"], ["text", "text", "Type (Ctrl+T)"], ["shape", "rect", "Rectangle (Q)"]] as [Tool, IconName, string][])
    .map(([tool, name, label]) => ({ tool, el: button(name, label, () => store.set({ tool })) }));
  const fitOption = h("option", { value: "fit" }, "Fit"), custom = h("option", { value: "custom", hidden: true }, "100%");
  const zoom = h("select", { class: "select vp-zoom", "aria-label": "Zoom", title: "Zoom" }, fitOption, custom, ...[0.25, 0.5, 1, 2, 4, 8].map((z) => h("option", { value: z }, `${z * 100}%`)));
  zoom.addEventListener("change", () => { if (zoom.value === "fit") { fit = true; invalidate(); } else zoomTo(Number(zoom.value)); zoom.blur(); });
  const quality = h("select", { class: "select", "aria-label": "Preview resolution", title: "Preview resolution" }, ...([[0, "Auto"], [1, "Full"], [0.5, "1/2"], [0.25, "1/4"]] as const).map(([v, t]) => h("option", { value: v }, t)));
  quality.addEventListener("change", () => { store.set({ quality: Number(quality.value) as State["quality"] }); quality.blur(); });
  const toggles = ([["snapping", "magnet", "Snap to layers, center and guides"], ["compare", "compare", "Compare original and effects"]] as ["snapping" | "compare", IconName, string][])
    .map(([key, name, label]) => ({ key, el: button(name, label, () => store.set({ [key]: !s[key] })) }));
  const size = h("span", { class: "vp-read" });
  const action = (name: IconName, label: string, title: string, run: () => void) =>
    h("button", { class: "ibtn", type: "button", title, "aria-label": label, onclick: run }, icon(name, 14));
  const splitAction = action("split", "Split", "Split at playhead (S)", () => void splitSelection(store));
  const actions = h("div", { class: "vp-actions", role: "group", "aria-label": "Selected layer" },
    splitAction, action("copy", "Duplicate", "Duplicate (Ctrl+D)", () => void duplicateSelection(store)),
    button("centerH", "Center horizontally", () => centerSelection(store, "x")), button("centerV", "Center vertically", () => centerSelection(store, "y")),
    button("trash", "Delete (Del)", () => void deleteSelection(store)));
  const more = h("div", { class: "vp-more" }, h("div", null, ...tools.map((t) => t.el), h("span", { class: "vp-gap" }), ...toggles.map((t) => t.el)), h("div", null, zoom, quality), actions, h("div", null, size));
  vp.append(h("div", { class: "vp-bar" }, ...transport(store, more)));

  scrub.addEventListener("input", () => {
    if (!s.doc) return;
    if (s.playing) store.set({ playing: false });
    store.seek(Math.round(Number(scrub.value) * s.doc.fps) / s.doc.fps);
  });
  // While the thumb is held, frames may be previews; the release renders the sharp one.
  scrub.addEventListener("pointerdown", () => {
    store.set({ scrubbing: true });
    const done = () => { removeEventListener("pointerup", done); removeEventListener("pointercancel", done); store.set({ scrubbing: false }); };
    addEventListener("pointerup", done);
    addEventListener("pointercancel", done);
  });

  const controls = () => {
    tools.forEach((t) => t.el.setAttribute("aria-pressed", String(s.tool === t.tool)));
    toggles.forEach((t) => t.el.setAttribute("aria-pressed", String(s[t.key])));
    quality.value = String(s.quality);
    invalidate();
  };
  const readout = () => {
    if (s.doc) {
      scrub.value = String(s.time);
      scrub.style.setProperty("--at", `${(s.time / Math.max(s.doc.duration, 1e-3)) * 100}%`);
      scrub.setAttribute("aria-valuetext", `${s.time.toFixed(2)} seconds`);
    }
    splitAction.disabled = !canSplit(store);
    invalidate();
  };
  const context = () => {
    actions.hidden = editable(store).length === 0;
    readout();
  };
  const document_ = () => {
    vp.classList.toggle("empty", !s.doc);
    if (!s.doc) editor?.finish(false);
    if (s.doc) scrub.max = String(s.doc.duration);
    size.textContent = s.doc ? `${s.doc.width} × ${s.doc.height}, ${round2(s.doc.fps)} fps` : "";
    context();
  };
  store.on(["tool", "snapping", "safeAreas", "thirds", "compare", "quality"], controls);
  store.on(["time"], readout);
  store.on(["doc"], document_);
  store.on(["selection"], context);
  store.on(["frame", "bypassFrame", "playing"], invalidate);
  controls();
  document_();
  new ResizeObserver(() => { width = stage.clientWidth; height = stage.clientHeight; invalidate(); }).observe(stage);
}
