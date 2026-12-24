import { h, icon } from "../core/dom";
import type { IconName } from "../core/dom";
import type { Store } from "../core/store";
import { demos } from "../demos/index";
import { openExport } from "../export/index";
import { BLANK_HTML, acceptDrops, filePicker } from "./files";
import type { OpenDocument } from "./files";

const NS = "http://www.w3.org/2000/svg";
function drawerIcon(): SVGSVGElement {
  const svg = document.createElementNS(NS, "svg");
  for (const [k, v] of Object.entries({ viewBox: "0 0 16 16", width: "16", height: "16", "aria-hidden": "true", class: "icon" })) svg.setAttribute(k, v);
  const p = document.createElementNS(NS, "path");
  for (const [k, v] of Object.entries({ d: "M2.5 3.500h11v9h-11zM9.500 3.500v9", fill: "none", stroke: "currentColor", "stroke-width": "1.4", "stroke-linejoin": "round" })) p.setAttribute(k, v);
  svg.append(p);
  return svg;
}

const iconButton = (name: IconName | null, label: string, onclick: () => void) =>
  h("button", { class: "ibtn", type: "button", "aria-label": label, title: label, onclick }, name ? icon(name) : drawerIcon());

/** `title` names the document shown in the switcher. */
export function titlebar(app: HTMLElement, store: Store, open: OpenDocument): { el: HTMLElement; setTitle(title: string): void } {
  const other = h("option", { value: "", hidden: true });
  const select = h("select", { class: "select doc-select", "aria-label": "Composition", title: "Composition" },
    other, ...demos.map((d) => h("option", { value: d.id }, d.name)));
  select.addEventListener("change", () => {
    const demo = demos.find((d) => d.id === select.value);
    if (demo) void open(demo.name, demo.html);
  });
  const setTitle = (title: string) => {
    const demo = demos.find((d) => d.name === title);
    other.textContent = demo ? "" : title;
    select.value = demo?.id ?? "";
    document.title = `${title} - HyperRattle`;
  };

  const pick = filePicker(store, open);
  acceptDrops(app, store, open);

  const undo = iconButton("undo", "Undo (Ctrl+Z)", () => void store.undo());
  const redo = iconButton("redo", "Redo (Ctrl+Shift+Z)", () => void store.redo());
  const theme = iconButton("sun", "Light theme", () => {
    const next = store.s.theme === "dark" ? "light" : "dark";
    localStorage.setItem("hr.theme", next);
    store.set({ theme: next });
  });
  const drawer = iconButton(null, "Toggle drawer", () => store.set({ drawerOpen: !store.s.drawerOpen }));
  const link = h("span", { class: "link-state" }, h("span", { class: "link-dot" }), h("span", { class: "link-text" }));
  const exportButton = h("button", { class: "btn primary", type: "button", title: "Export", onclick: () => openExport(store) }, icon("download"), "Export");

  const sync = () => {
    const { s } = store;
    undo.disabled = !s.canUndo;
    redo.disabled = !s.canRedo;
    exportButton.disabled = !s.doc;
    drawer.setAttribute("aria-pressed", String(s.drawerOpen));
    link.classList.toggle("on", s.connected);
    link.lastElementChild!.textContent = s.connected ? "Connected" : "Local";
    link.title = s.connected ? "Connected to hyperframes-server" : "Running in this browser only";
  };
  const syncTheme = () => {
    const { theme: now } = store.s;
    document.documentElement.dataset.theme = now;
    const label = now === "dark" ? "Light theme" : "Dark theme";
    theme.replaceChildren(icon(now === "dark" ? "sun" : "moon"));
    theme.title = label;
    theme.setAttribute("aria-label", label);
  };
  store.on(["canUndo", "canRedo", "doc", "drawerOpen", "connected"], sync);
  store.on(["theme"], syncTheme);
  sync();
  syncTheme();

  const el = h("header", { class: "titlebar" },
    h("span", { class: "wordmark" }, "HyperRattle"), select,
    h("button", { class: "tbtn", type: "button", title: "New composition", onclick: () => void open("Untitled", BLANK_HTML) }, "New"),
    h("button", { class: "tbtn", type: "button", title: "Open HTML file", onclick: pick }, "Open"),
    h("span", { class: "tsep" }), undo, redo, h("span", { class: "tspace" }), link, theme, drawer, exportButton);
  return { el, setTitle };
}
