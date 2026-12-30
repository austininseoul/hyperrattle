import "./timeline.css";
import { canSplit, splitSelection } from "../core/actions";
import { insertMedia } from "../core/insert";
import { h, icon, type IconName } from "../core/dom";
import { mediaBySrc, onMedia } from "../core/media";
import type { Store } from "../core/store";
import { addTrack, isFree } from "../core/tracks";
import { openNote } from "../shell/notes";
import type { Ctx } from "./axis";
import { announceKeys, deleteKeys, makeView, menu, setEasing } from "./keys";
import { buildRows, selectedKeys, type Reveal } from "./model";
import { TrackCanvas } from "./track-canvas";
import { LayerTree } from "./tree";

/** Set while a library item is dragged; drag events may not read their data before the drop. */
export const dragged: { src: string | null } = { src: null };

export function mountTimeline(root: HTMLElement, store: Store): void {
  const view = makeView();
  let raf = 0;
  const draw = () => { raf = 0; view.scrollY = tree.scrollTop; track.draw(); bar(); };
  const ctx: Ctx = {
    store, view, rows: [],
    refresh() { ctx.rows = buildRows(store.s.doc, view); layers.sync(); ctx.redraw(); },
    redraw() { raf ||= requestAnimationFrame(draw); },
    keysChanged() { announceKeys(store); ctx.redraw(); },
    scrollRows(dy) { tree.scrollTop += dy; },
  };
  const button = (name: IconName, label: string, run: (e: MouseEvent) => void) =>
    h("button", { class: "tl-tool", type: "button", "aria-label": label, title: label, onclick: run }, icon(name, 15));

  const snap = button("magnet", "Snap", () => store.set({ snapping: !store.s.snapping }));
  const split = button("split", "Split at playhead (S)", () => void splitSelection(store));
  const add = h("button", { class: "tl-add", type: "button", title: "Add a track", onclick: () => {
    const r = add.getBoundingClientRect();
    menu(r.left, r.bottom + 4, [["Graphics track", "", () => void addTrack(store, false)], ["Camera track", "", () => void addTrack(store, false, "Camera")], null,
      ["Sound track", "", () => void addTrack(store, true)], ["Voice track", "", () => void addTrack(store, true, "Voice")], ["Music track", "", () => void addTrack(store, true, "Music")]]);
  } }, icon("plus", 14), "Add");

  const tree = h("div", { class: "tl-tree" });
  const trackEl = h("canvas", { class: "tl-canvas", "aria-label": "Timeline tracks" });
  const grip = h("div", { class: "tl-grip", role: "separator", "aria-orientation": "vertical", "aria-label": "Resize track names" });
  const stage = h("div", { class: "tl-stage" }, trackEl);
  const left = h("div", { class: "tl-left" }, h("div", { class: "tl-cols" }, snap, split, add), tree);
  const thumb = h("div", { class: "tl-thumb" }, h("i"), h("i")), mark = h("b");
  const scroll = h("div", { class: "tl-scroll", title: "Drag to scroll, drag an end to zoom, double-click to fit" }, thumb, mark);
  const body = h("div", { class: "tl-body" }, left, grip, h("div", { class: "tl-main" }, stage, scroll));
  root.replaceChildren(h("div", { class: "tl" }, body));
  const layers = new LayerTree(tree, ctx), track = new TrackCanvas(trackEl, ctx), { surface } = track;
  track.onNote = (time, x, y) => openNote(store, time, x, y);

  tree.addEventListener("scroll", () => ctx.redraw(), { passive: true });
  grip.addEventListener("pointerdown", (e) => {
    grip.setPointerCapture(e.pointerId);
    const x0 = e.clientX, w0 = left.offsetWidth;
    const move = (m: PointerEvent) => { left.style.width = `${Math.max(140, Math.min(body.clientWidth - 200, w0 + m.clientX - x0))}px`; };
    const up = () => { grip.removeEventListener("pointermove", move); grip.removeEventListener("lostpointercapture", up); };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("lostpointercapture", up);
  });

  // ---- scroll and zoom bar ----
  /** Seconds the bar spans: the composition and the free space behind it. */
  const span = () => { const d = store.s.doc; return d ? Math.max(d.duration, stage.clientWidth / surface.minPps) : 1; };
  const bar = () => {
    const d = store.s.doc, w = scroll.clientWidth;
    if (!d || !w) return;
    const a = Math.max(0, view.scrollX / view.pps / span()), b = Math.min(1, (view.scrollX + stage.clientWidth) / view.pps / span());
    thumb.style.left = `${a * w}px`;
    thumb.style.width = `${Math.max(28, (b - a) * w)}px`;
    mark.style.left = `${(store.s.time / span()) * w}px`;
  };
  const fit = () => { view.pps = surface.fitPps * 0.9; view.scrollX = 0; ctx.redraw(); };
  scroll.addEventListener("dblclick", fit);
  scroll.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const w = scroll.clientWidth, x0 = e.clientX, edge = [...thumb.children].indexOf(e.target as Element);
    if (e.target === scroll) { view.scrollX = ((e.clientX - scroll.getBoundingClientRect().left) / w) * span() * view.pps - stage.clientWidth / 2; surface.clampScroll(); ctx.redraw(); }
    const from = view.scrollX / view.pps, to = from + stage.clientWidth / view.pps, k = span() / w;
    scroll.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      const dt = (m.clientX - x0) * k;
      const a = edge === 0 ? Math.min(to - 0.2, Math.max(0, from + dt)) : edge === 1 ? from : from + dt, b = edge === 1 ? Math.max(from + 0.2, to + dt) : edge === 0 ? to : to + dt;
      view.pps = Math.min(surface.maxPps, Math.max(surface.minPps, stage.clientWidth / (b - a)));
      view.scrollX = a * view.pps;
      surface.clampScroll();
      ctx.redraw();
    };
    const up = () => { scroll.removeEventListener("pointermove", move); scroll.removeEventListener("lostpointercapture", up); };
    scroll.addEventListener("pointermove", move);
    scroll.addEventListener("lostpointercapture", up);
  });

  // ---- files from the library ----
  stage.addEventListener("dragover", (e) => {
    const item = dragged.src ? mediaBySrc(dragged.src) : undefined;
    if (!item || !store.s.doc) return;
    e.preventDefault();
    e.stopPropagation();
    const at = track.dropAt(e), fits = at.track && at.track.audio === (item.kind === "audio") ? at.track : null, length = item.duration || 3;
    view.drop = { key: fits?.key ?? "", start: at.time, duration: length, free: !!fits && isFree(fits, at.time, at.time + length) };
    ctx.redraw();
  });
  const leave = () => { if (view.drop) { view.drop = null; ctx.redraw(); } };
  stage.addEventListener("dragleave", leave);
  stage.addEventListener("drop", (e) => {
    const item = dragged.src ? mediaBySrc(dragged.src) : undefined;
    if (!item) return;
    e.preventDefault();
    e.stopPropagation();
    const at = track.dropAt(e), ok = view.drop?.free;
    leave();
    void insertMedia(store, item, at.time, ok ? at.track : null);
  });

  let fitted = "", wasFit = true, width = 0, fitPps = 0;
  const layout = () => {
    const d = store.s.doc, w = stage.clientWidth;
    if (!d || !w) return;
    const id = `${store.s.docId}`;
    if (id !== fitted || (wasFit && w !== width)) { fitted = id; fit(); }
    else if (view.pps < surface.minPps) fit();
    width = w;
    fitPps = surface.fitPps;
    surface.clampScroll();
    ctx.redraw();
  };
  // A timeline that showed the whole composition keeps showing it when the panel is resized.
  new ResizeObserver(() => { wasFit = width === 0 || view.pps <= fitPps * 0.95; layout(); }).observe(stage);

  // ---- store ----
  const tools = () => { split.disabled = !canSplit(store); snap.setAttribute("aria-pressed", String(store.s.snapping)); };
  store.on(["doc"], () => { ctx.refresh(); tools(); layout(); });
  store.on(["selection"], () => { ctx.refresh(); tools(); });
  store.on(["snapping"], tools);
  // The engine always wraps at the work area end; with looping off, the wrap stops playback on the last frame.
  let lastTime = -1;
  store.on(["playing"], () => { lastTime = -1; });
  store.on(["time"], () => {
    const { playing, time, loop, workArea: [a, b], doc } = store.s, mid = (a + b) / 2, prev = lastTime;
    lastTime = playing ? time : -1;
    if (playing && doc && !loop && prev >= mid && prev < b && time < mid) {
      store.set({ playing: false });
      store.seek(b - 1 / doc.fps);
      return;
    }
    tools();
    layers.time();
    if (store.s.playing) {
      const x = surface.x(store.s.time);
      if (x < 0 || x > surface.w) { view.scrollX += x - 40; surface.clampScroll(); }
    }
    ctx.redraw();
  });
  store.on(["cached", "workArea", "keysRev", "theme"], () => ctx.redraw());
  onMedia(() => ctx.redraw());

  // ---- keys ----
  const reveal = (mode: Reveal) => {
    for (const id of store.s.selection) {
      if (view.open.has(id) && view.reveal.get(id) === mode) { view.open.delete(id); view.reveal.delete(id); }
      else { view.open.add(id); view.reveal.set(id, mode); }
    }
    ctx.refresh();
  };
  const jump = (dir: 1 | -1) => {
    const { doc, selection, time } = store.s;
    if (!doc) return;
    const half = 0.5 / doc.fps, els = selection.length ? doc.elements.filter((e) => selection.includes(e.id)) : doc.elements;
    const times = els.flatMap((e) => e.keyframes.map((k) => k.time)).filter((t) => (dir > 0 ? t > time + half : t < time - half));
    if (times.length) store.seek(dir > 0 ? Math.min(...times) : Math.max(...times));
  };
  // Capture phase: Delete must be claimed before the global delete-layer shortcut sees it.
  window.addEventListener("keydown", (e) => {
    const t = e.target;
    if (t instanceof HTMLElement && (t.isContentEditable || t.closest("textarea, select, input:not([type=range]):not([type=checkbox])"))) return;
    if (document.querySelector("dialog[open], [aria-modal=true]")) return;
    const ctrl = e.ctrlKey || e.metaKey, plain = !ctrl && !e.altKey && !e.shiftKey;
    let run: (() => void) | null = null;
    if (e.code === "F9" && !e.altKey) run = ctrl && e.shiftKey ? () => setEasing(store, "easeOut") : ctrl ? null : () => setEasing(store, e.shiftKey ? "easeIn" : "ease");
    else if (e.code === "KeyS" && e.altKey && !ctrl && !e.shiftKey) run = () => reveal("scale");
    else if (plain) {
      switch (e.code) {
        case "KeyS": run = () => void splitSelection(store); break;
        case "KeyJ": run = () => jump(-1); break;
        case "KeyK": run = () => jump(1); break;
        case "KeyP": run = () => reveal("position"); break;
        case "KeyR": run = () => reveal("rotation"); break;
        case "KeyT": run = () => reveal("opacity"); break;
        case "KeyU": run = () => reveal("animated"); break;
        case "Delete": case "Backspace": if (selectedKeys(store.s.doc, view.keys).length) run = () => deleteKeys(store); break;
      }
    }
    if (!run) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    run();
  }, true);

  tools();
  ctx.refresh();
  layout();
}
