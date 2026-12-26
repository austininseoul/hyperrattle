// The slim rail at the far left: what slides out of it, and the timeline's own tools at its foot.
import { h, icon } from "../core/dom";
import type { IconName } from "../core/dom";
import type { Rail, Store } from "../core/store";

const TABS: [id: Rail, label: string, glyph: IconName][] = [["elements", "Elements", "plus"], ["presets", "Presets", "curve"], ["effects", "Effects", "spark"]];

export function iconRail(store: Store): HTMLElement {
  const button = (glyph: IconName, label: string, tip: string, onclick: () => void, extra: Record<string, unknown> = {}) =>
    h("button", { class: "rail-btn", type: "button", "aria-label": label, "data-tip": tip, onclick, ...extra }, icon(glyph, 19));

  const tabs = TABS.map(([id, label, glyph]) => ({
    id,
    el: button(glyph, label, label, () => store.set(store.s.railOpen && store.s.rail === id ? { railOpen: false } : { rail: id, railOpen: true }), {
      role: "tab", id: `rail-${id}`, "aria-controls": id === "elements" ? "rail-create" : "rail-browse", "data-testid": `${id}-tab`,
    }),
  }));
  const list = h("div", { class: "rail-tabs", role: "tablist", "aria-label": "Create and effects", "aria-orientation": "vertical" }, ...tabs.map((t) => t.el));
  list.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    e.stopPropagation();
    const at = tabs.findIndex((t) => t.el === document.activeElement);
    tabs[(at + (e.key === "ArrowDown" ? 1 : tabs.length - 1)) % tabs.length]!.el.focus();
  });
  const html = button("code", "HTML source", "HTML, frame.md and activity", () => store.set({ drawerOpen: !store.s.drawerOpen }), { "data-testid": "html-drawer-toggle" });

  const graph = button("graph", "Graph editor", "Graph editor", () => store.set({ graphOpen: !store.s.graphOpen }), { "data-testid": "graph-editor-toggle" });
  const undo = button("undo", "Undo", "Undo (Ctrl+Z)", () => void store.undo());
  const redo = button("redo", "Redo", "Redo (Ctrl+Shift+Z)", () => void store.redo());

  const sync = () => {
    const { s } = store;
    tabs.forEach(({ id, el }) => {
      el.setAttribute("aria-selected", String(s.railOpen && s.rail === id));
      el.setAttribute("aria-expanded", String(s.railOpen && s.rail === id));
      el.tabIndex = s.rail === id ? 0 : -1;
    });
    html.setAttribute("aria-pressed", String(s.drawerOpen));
    graph.setAttribute("aria-pressed", String(s.graphOpen));
    undo.disabled = !s.canUndo;
    redo.disabled = !s.canRedo;
  };
  store.on(["rail", "railOpen", "drawerOpen", "graphOpen", "canUndo", "canRedo"], sync);
  sync();
  return h("nav", { class: "iconrail", "aria-label": "Tools" }, h("div", null, list, html), h("div", { role: "group", "aria-label": "Timeline tools" }, graph, undo, redo));
}
