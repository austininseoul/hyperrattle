import { h, icon } from "../core/dom";
import type { IconName } from "../core/dom";
import type { Store } from "../core/store";
import { demos } from "../demos/index";
import { TEMPLATES, insertTemplate } from "../elements/templates";
import { openExport } from "../export/index";
import { BLANK_HTML, acceptDrops, filePicker } from "./files";
import type { OpenDocument } from "./files";

const iconButton = (name: IconName, label: string, onclick: () => void, testid?: string) =>
  h("button", { class: "ibtn", type: "button", "aria-label": label, title: label, "data-testid": testid, onclick }, icon(name));

/** `title` names the document shown in the switcher. */
export function titlebar(app: HTMLElement, store: Store, open: OpenDocument, pickImage: () => void): { el: HTMLElement; setTitle(title: string): void } {
  const other = h("option", { value: "", hidden: true });
  const select = h("select", { class: "select doc-select", "aria-label": "Composition", title: "Composition", "data-testid": "demo-select" },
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
  }, "theme-toggle");
  const drawer = h("button", {
    class: "tbtn", type: "button", "aria-label": "HTML source", title: "HTML, frame.md and activity", "data-testid": "html-drawer-toggle",
    onclick: () => store.set({ drawerOpen: !store.s.drawerOpen }),
  }, icon("code"), "HTML");
  const link = h("span", { class: "link-state" }, h("span", { class: "link-dot" }), h("span", { class: "link-text" }));
  const exportButton = h("button", { class: "btn primary", type: "button", title: "Export", "data-testid": "export-menu", onclick: () => openExport(store) }, icon("download"), "Export");

  const add = (label: string, glyph: IconName, title: string, run: () => void) =>
    h("button", { class: "tbtn", type: "button", title, "aria-label": title, onclick: run }, icon(glyph), label);
  const quick = (["heading", "rectangle", "card"] as const).map((id) => {
    const t = TEMPLATES.find((x) => x.id === id)!;
    return add({ heading: "Text", rectangle: "Shape", card: "Card" }[id], t.icon, `Add ${t.name.toLowerCase()} at the playhead`, () => void insertTemplate(store, t));
  });
  quick.push(add("Image", "image", "Add an image at the playhead", pickImage));

  const sync = () => {
    const { s } = store;
    undo.disabled = !s.canUndo;
    redo.disabled = !s.canRedo;
    for (const b of [exportButton, ...quick]) b.disabled = !s.doc;
    drawer.setAttribute("aria-pressed", String(s.drawerOpen));
    link.classList.toggle("on", s.connected);
    link.lastElementChild!.textContent = s.connected ? "Live" : "Local";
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
    h("div", { class: "tgroup" }, h("span", { class: "wordmark" }, "HyperRattle"), select,
      iconButton("file", "New composition", () => void open("Untitled", BLANK_HTML)), iconButton("folder", "Open HTML file", pick),
      h("span", { class: "tsep" }), undo, redo),
    h("div", { class: "quick-add", role: "group", "aria-label": "Quick add" }, ...quick),
    h("div", { class: "tgroup" }, link, drawer, theme, exportButton));
  return { el, setTitle };
}
