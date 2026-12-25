import "./timeline.css";
import { canSplit, editable, splitSelection, toggleKeyframe } from "../core/actions";
import { h, icon, type IconName } from "../core/dom";
import { timecode, type Store } from "../core/store";
import type { Ctx } from "./axis";
import { GraphEditor } from "./graph";
import { buildRows, deleteKeyOps, easingOps, parseTimecode, selectedKeys, type Reveal, type View } from "./model";
import { closePopover, popover } from "./popover";
import { TrackCanvas } from "./track-canvas";
import { LANE } from "./lane";
import { LayerTree, glyph } from "./tree";

const EASINGS: [id: string, label: string, key: string, path: string][] = [
  ["linear", "Linear", "", "M3 13 13 3"],
  ["ease", "Easy Ease", "F9", "M3 13c5 0 5-10 10-10"],
  ["easeIn", "Ease In", "Shift+F9", "M3 13c6 0 9-4 10-10"],
  ["easeOut", "Ease Out", "Ctrl+Shift+F9", "M3 13C4 7 7 3 13 3"],
  ["hold", "Hold", "", "M3 13h7V3h3"],
];

export function mountTimeline(root: HTMLElement, store: Store): void {
  const view: View = {
    open: new Set(), closed: new Set(), reveal: new Map(), keys: new Set(), focus: null,
    pps: 100, scrollX: 0, scrollY: 0, clips: new Map(), keyShift: 0,
  };
  let raf = 0;
  const draw = () => {
    raf = 0;
    view.scrollY = tree.scrollTop;
    (store.s.graphOpen ? graph : track).draw();
    slider.value = String(zoomToSlider());
  };
  const ctx: Ctx = {
    store, view, rows: [],
    refresh() { ctx.rows = buildRows(store.s.doc, view); layers.sync(); ctx.redraw(); },
    redraw() { raf ||= requestAnimationFrame(draw); },
    keysChanged() {
      const n = selectedKeys(store.s.doc, view.keys).length;
      for (const b of easeButtons) b.disabled = n === 0;
      ease.hidden = n === 0;
      ctx.redraw();
    },
    scrollRows(dy) { tree.scrollTop += dy; },
    menu(x, y) {
      const item = (label: string, key: string, run: () => void) =>
        h("button", { type: "button", role: "menuitem", onclick: () => { closePopover(); run(); } }, h("span", null, label), h("kbd", null, key));
      popover(x, y, h("div", { class: "tl-menu", role: "menu" },
        ...EASINGS.map(([id, label, key]) => item(label, key, () => setEasing(id))), h("hr"), item("Delete", "Del", deleteKeys)));
    },
  };

  const button = (name: IconName, label: string, run: () => void) =>
    h("button", { class: "ibtn", type: "button", "aria-label": label, title: label, onclick: run }, icon(name));
  const step = (frames: number) => { const d = store.s.doc; if (d) { store.set({ playing: false }); store.seek(store.s.time + frames / d.fps); } };
  const setEasing = (easing: string) => {
    const refs = selectedKeys(store.s.doc, view.keys);
    if (refs.length) void store.patch(easingOps(refs, easing), undefined, "Keyframe easing");
  };
  const deleteKeys = () => {
    const refs = selectedKeys(store.s.doc, view.keys);
    if (refs.length) void store.patch(deleteKeyOps(refs), undefined, "Delete keyframes").then(() => { view.keys = new Set(); ctx.keysChanged(); });
  };

  // ---- header ----
  // The field holds HH:MM:SS:FF; the hours only show while typing, or once there are any.
  const code = h("input", { class: "tl-code mono", type: "text", spellcheck: "false", "aria-label": "Timecode", title: "Click to type a time", "data-testid": "timecode" });
  const short = h("span", { class: "tl-short mono", "aria-hidden": "true" }), length = h("span", { class: "tl-length mono", title: "Duration" });
  const brief = (text: string) => text.replace(/^00:/, "");
  code.addEventListener("focus", () => code.select());
  code.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter") {
      const t = parseTimecode(code.value, store.s.doc?.fps ?? 30);
      if (t !== null) store.seek(t);
      code.blur();
    } else if (e.key === "Escape") code.blur();
  });
  code.addEventListener("blur", () => showTime());
  const play = button("play", "Play (Space)", () => store.set({ playing: !store.s.playing }));
  play.classList.add("tl-play");
  play.dataset.testid = "play-toggle";
  const loop = button("loop", "Loop work area", () => {
    loop.setAttribute("aria-pressed", String(loop.getAttribute("aria-pressed") !== "true"));
  });
  loop.setAttribute("aria-pressed", "true");
  const splitBtn = h("button", { class: "tbtn tl-split", type: "button", "aria-label": "Split", title: "Split the selected clip at the playhead (S)", "data-testid": "split-clip", onclick: () => void splitSelection(store) }, icon("split"), "Split", h("kbd", null, "S"));
  const keyBtn = h("button", { class: "tbtn tl-addkey", type: "button", title: "Add or remove keyframes of the selected layer at the playhead", onclick: () => toggleKeyframe(store) }, icon("key"), "Keyframe");
  const snap = button("magnet", "Snapping", () => store.set({ snapping: !store.s.snapping }));
  const easeButtons = EASINGS.map(([id, label, key, path]) => {
    const text = key ? `${label} (${key})` : label;
    return h("button", { class: "ibtn", type: "button", "aria-label": text, title: text, disabled: true, onclick: () => setEasing(id) }, glyph(path));
  });
  const slider = h("input", { class: "tl-zoom", type: "range", min: 0, max: 1, step: 0.001, "aria-label": "Timeline zoom", title: "Timeline zoom (Ctrl+wheel)" });
  const surface = () => (store.s.graphOpen ? graph : track).surface;
  const zoomToSlider = () => { const s = surface(), span = Math.log(s.maxPps / s.fitPps); return span > 0 ? Math.log(view.pps / s.fitPps) / span : 0; };
  slider.addEventListener("input", () => {
    const s = surface(), x = s.x(store.s.time);
    s.zoom(s.fitPps * (s.maxPps / s.fitPps) ** Number(slider.value), x >= 0 && x <= s.w ? x : s.w / 2);
  });
  const fit = () => { view.pps = surface().fitPps; view.scrollX = 0; ctx.redraw(); };
  const ease = h("div", { class: "tl-ease", role: "group", "aria-label": "Easing of the selected keyframes", hidden: true }, ...easeButtons);
  const prev = button("prevFrame", "Previous frame (Page Up)", () => step(-1)), next = button("play", "Next frame (Page Down)", () => step(1));
  const header = h("div", { class: "tl-head" },
    h("div", { class: "tl-side" }, splitBtn, keyBtn, ease),
    h("div", { class: "tl-transport" }, h("label", { class: "tl-time" }, short, code), prev, play, next, length),
    h("div", { class: "tl-side tl-right" }, loop, snap, slider, button("fit", "Zoom to fit", fit)));

  // ---- body ----
  const tree = h("div", { class: "tl-tree" });
  const trackEl = h("canvas", { class: "tl-canvas", "aria-label": "Timeline tracks" });
  const graphEl = h("canvas", { class: "tl-canvas", "aria-label": "Graph editor", "data-testid": "graph-canvas", hidden: true });
  const grip = h("div", { class: "tl-grip", role: "separator", "aria-orientation": "vertical", "aria-label": "Resize layer list" });
  const stage = h("div", { class: "tl-stage" }, trackEl, graphEl);
  const laneName = h("div", { class: "tl-lane", style: `height:${LANE}px` });
  const left = h("div", { class: "tl-left" }, h("div", { class: "tl-cols" }), tree, laneName);
  const body = h("div", { class: "tl-body" }, left, grip, stage);
  root.replaceChildren(h("div", { class: "tl" }, header, body));
  const layers = new LayerTree(tree, ctx), track = new TrackCanvas(trackEl, ctx), graph = new GraphEditor(graphEl, ctx);
  stage.append(graph.empty);

  tree.addEventListener("scroll", () => ctx.redraw(), { passive: true });
  grip.addEventListener("pointerdown", (e) => {
    grip.setPointerCapture(e.pointerId);
    const x0 = e.clientX, w0 = left.offsetWidth;
    const move = (m: PointerEvent) => { left.style.width = `${Math.max(150, Math.min(body.clientWidth - 200, w0 + m.clientX - x0))}px`; };
    const up = () => { grip.removeEventListener("pointermove", move); grip.removeEventListener("lostpointercapture", up); };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("lostpointercapture", up);
  });

  let fitted = "", wasFit = true, width = 0, fitPps = 0;
  const layout = () => {
    const d = store.s.doc, s = surface(), w = stage.clientWidth;
    if (!d || !w) return;
    const id = `${d.composition_id}|${d.duration}`;
    if (id !== fitted || (wasFit && w !== width)) { fitted = id; fit(); }
    else if (view.pps < s.fitPps) fit();
    width = w;
    fitPps = s.fitPps;
    s.clampScroll();
    ctx.redraw();
  };
  // A timeline that showed the whole composition keeps showing it when the panel is resized.
  new ResizeObserver(() => { wasFit = width === 0 || view.pps <= fitPps * 1.001; layout(); }).observe(stage);

  // ---- store ----
  const showTime = () => {
    const d = store.s.doc, fps = d?.fps ?? 30;
    const text = timecode(store.s.time, fps);
    if (document.activeElement !== code) code.value = text;
    short.textContent = brief(text);
    length.textContent = brief(timecode(d?.duration ?? 0, fps));
    splitBtn.disabled = !canSplit(store);
    keyBtn.disabled = editable(store).length === 0;
  };
  store.on(["doc"], () => { laneName.textContent = track.lane.label; ctx.refresh(); ctx.keysChanged(); showTime(); layout(); });
  store.on(["selection"], () => { ctx.refresh(); showTime(); });
  // The engine always wraps at the work area end; with looping off, the wrap stops playback on the last frame.
  let lastTime = -1;
  store.on(["playing"], () => { lastTime = -1; });
  store.on(["time"], () => {
    const { playing, time, workArea: [a, b], doc } = store.s, mid = (a + b) / 2, prev = lastTime;
    lastTime = playing ? time : -1;
    if (playing && doc && loop.getAttribute("aria-pressed") !== "true" && prev >= mid && prev < b && time < mid) {
      store.set({ playing: false });
      store.seek(b - 1 / doc.fps);
      return;
    }
    showTime();
    layers.time();
    if (store.s.playing) {
      const s = surface(), x = s.x(store.s.time);
      if (x < 0 || x > s.w) { view.scrollX += x - 40; s.clampScroll(); }
    }
    ctx.redraw();
  });
  store.on(["cached", "workArea"], () => ctx.redraw());
  const toggles = () => {
    const { playing, graphOpen, snapping } = store.s;
    play.replaceChildren(icon(playing ? "pause" : "play", 18));
    play.title = playing ? "Pause (Space)" : "Play (Space)";
    play.setAttribute("aria-label", play.title);
    laneName.hidden = graphOpen;
    snap.setAttribute("aria-pressed", String(snapping));
    trackEl.hidden = graphOpen;
    graphEl.hidden = !graphOpen;
    if (!graphOpen) graph.empty.hidden = true;
    ctx.redraw();
  };
  store.on(["playing", "graphOpen", "snapping"], toggles);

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
    if (e.code === "F9" && !e.altKey) run = ctrl && e.shiftKey ? () => setEasing("easeOut") : ctrl ? null : () => setEasing(e.shiftKey ? "easeIn" : "ease");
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
        case "Delete": case "Backspace": if (selectedKeys(store.s.doc, view.keys).length) run = deleteKeys; break;
      }
    }
    if (!run) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    run();
  }, true);

  toggles();
  showTime();
  ctx.refresh();
  layout();
}
