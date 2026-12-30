// The right panel: properties of the selection or presets for it, the graph editor, and what can be added.
import { h, icon } from "../core/dom";
import { renameLayer } from "../core/actions";
import type { Store } from "../core/store";
import type { PatchOp } from "../core/types";
import { mountEffects } from "../effects/index";
import { openExport } from "../export/index";
import { mountInspector } from "../inspector/index";
import type { Ctx } from "../timeline/axis";
import { GraphEditor } from "../timeline/graph";
import { EASINGS, announceKeys, makeView, setEasing } from "../timeline/keys";
import { PAD, selectedKeys } from "../timeline/model";

export function mountSide(root: HTMLElement, store: Store): void {
  const { s } = store;
  const tab = (id: "properties" | "presets", label: string) => h("button", { type: "button", role: "tab", onclick: () => store.set({ side: id }) }, label);
  const properties = tab("properties", "Properties"), presets = tab("presets", "Presets"), name = h("input", { class: "side-name", type: "text", spellcheck: "false", "aria-label": "Name" });
  // The name belongs to the clip that was shown when typing began.
  let named = store.selected;
  name.addEventListener("focus", () => { named = store.selected; });
  name.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Escape") name.value = named?.name ?? ""; if (e.key === "Enter" || e.key === "Escape") name.blur(); });
  name.addEventListener("change", () => { if (named && name.value.trim()) void renameLayer(store, named, name.value.trim()); });
  const out = h("button", { class: "btn primary", type: "button", title: "Export", "data-testid": "export-menu", onclick: () => openExport(store) }, "Export");
  const first = h("div", { class: "side-page", role: "tabpanel", "aria-label": "Properties" }), second = h("div", { class: "side-page", role: "tabpanel", "aria-label": "Presets" });
  root.append(h("div", { class: "side" }, h("header", { class: "side-head" }, h("div", { class: "seg", role: "tablist", "aria-label": "Panel" }, properties, presets), name, out), first, second));
  mountInspector(first, store);
  mountEffects(second, store, "presets");

  // ---- graph editor ----
  const view = makeView();
  let raf = 0;
  const ctx: Ctx = { store, view, rows: [], refresh: () => ctx.redraw(), redraw() { raf ||= requestAnimationFrame(draw); }, keysChanged() { announceKeys(store); ctx.redraw(); }, scrollRows() {} };
  const canvas = h("canvas", { "aria-label": "Graph editor", "data-testid": "graph-canvas" }), plot = h("div", { class: "side-plot" }, canvas), graph = new GraphEditor(canvas, ctx);
  const about = h("span"), eases = h("div", { class: "side-ease", role: "group", "aria-label": "Easing" }, ...EASINGS.map(([id, label, key, path]) => {
    const b = h("button", { class: "ibtn", type: "button", title: key ? `${label} (${key})` : label, "aria-label": label, onclick: () => setEasing(store, id) }, icon("curve", 14));
    b.querySelector("path")!.setAttribute("d", path);
    return b;
  }));
  /** Folds the plot. With nothing selected it opens on an animated clip, the one at the playhead if there is one. */
  const fold = h("button", { class: "side-fold", type: "button", title: "Show or hide the graph editor", "data-testid": "graph-editor-toggle", onclick: () => {
    if (store.selected) return store.set({ graphOpen: !s.graphOpen });
    const keyed = s.doc?.elements.filter((e) => e.keyframes.length > 1) ?? [], el = keyed.find((e) => s.time >= e.start && s.time < e.start + e.duration) ?? keyed[0];
    store.set(el ? { graphOpen: true, selection: [el.id] } : { graphOpen: true });
  } }, "Graph editor");
  first.append(h("section", { class: "side-graph", "aria-label": "Graph editor" }, h("header", null, fold, about, eases), plot));
  const draw = () => {
    raf = 0;
    const el = store.selected;
    if (plot.hidden || !el || !plot.clientWidth) return;
    // The plot always spans the clip; there is nothing to scroll.
    view.pps = Math.max(1, (plot.clientWidth - PAD * 2 - 16) / Math.max(el.duration, 0.1));
    view.scrollX = el.start * view.pps - 8;
    graph.draw();
  };
  const sync = () => {
    const el = store.selected, keyed = !!el?.keyframes.length, picked = keyed && selectedKeys(s.doc, view.keys).length;
    plot.hidden = !keyed || !s.graphOpen;
    eases.hidden = !picked || !s.graphOpen;
    fold.disabled = !!el && !keyed;
    fold.setAttribute("aria-expanded", String(!plot.hidden));
    about.textContent = !el ? "select a clip" : !keyed ? "press a diamond to begin" : picked || !s.graphOpen ? "" : "pick a keyframe to ease it";
    ctx.redraw();
  };
  new ResizeObserver(() => ctx.redraw()).observe(plot);

  // ---- things to add ----
  const foot = h("footer", { class: "side-foot" });
  first.append(foot);
  let had = "";
  const add = () => {
    const el = store.selected, css = el?.style.css_raw ?? {}, items: [string, () => void][] = [];
    const put = (property: string, value: string, label: string) => () => void store.patch(s.selection.map((id): PatchOp => ({ op: "set_style", element_id: id, property, value })), undefined, label);
    if (el?.kind === "audio" && !css["data-eq"]) items.push(["EQ", put("data-eq", "0,0,0", "Add EQ")]);
    if (el && (el.kind === "audio" || el.kind === "video") && !css["data-playback-rate"]) items.push(["Speed", put("data-playback-rate", "1", "Add speed")]);
    if (el && el.kind !== "audio") items.push(["Effect", () => store.set({ rail: "effects" })], ["Preset", () => store.set({ side: "presets" })]);
    const key = `${s.selection.join()}|${items.map((i) => i[0]).join()}`;
    if (key === had) return;
    had = key;
    foot.hidden = !items.length;
    foot.replaceChildren(...items.map(([label, run]) => h("button", { class: "tbtn", type: "button", onclick: run }, icon("plus", 14), label)));
  };

  const head = () => {
    const { side, doc, sequences, sequence, selection } = s, el = store.selected;
    first.hidden = side !== "properties";
    second.hidden = side !== "presets";
    properties.setAttribute("aria-selected", String(side === "properties"));
    presets.setAttribute("aria-selected", String(side === "presets"));
    const text = selection.length > 1 ? `${selection.length} clips` : el ? el.name || el.id : sequences.find((q) => q.id === sequence)?.title ?? "";
    name.readOnly = selection.length !== 1;
    if (document.activeElement !== name || named?.id !== el?.id) name.value = name.title = text;
    out.disabled = !doc;
  };
  store.on(["side", "doc", "selection", "sequences", "sequence"], head);
  store.on(["doc", "selection", "keysRev", "side", "graphOpen"], sync);
  store.on(["doc", "selection"], add);
  store.on(["time", "theme"], () => ctx.redraw());
  head(); sync(); add();
}
