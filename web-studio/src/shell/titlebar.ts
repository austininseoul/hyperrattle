import { brandMark, h, icon } from "../core/dom";
import type { IconName } from "../core/dom";
import { ASPECTS, resizeComposition } from "../core/resize";
import type { Store } from "../core/store";
import { demos } from "../demos/index";
import { openExport } from "../export/index";
import { round2 } from "../viewport/geometry";
import { BLANK_HTML, acceptDrops, filePicker } from "./files";
import type { OpenDocument } from "./files";

const iconButton = (name: IconName, label: string, onclick: () => void, testid?: string) =>
  h("button", { class: "ibtn", type: "button", "aria-label": label, title: label, "data-testid": testid, onclick }, icon(name));

/** `title` names the document shown in the switcher. */
export function titlebar(app: HTMLElement, store: Store, open: OpenDocument): { el: HTMLElement; setTitle(title: string): void } {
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

  const theme = iconButton("sun", "Light theme", () => {
    const next = store.s.theme === "dark" ? "light" : "dark";
    localStorage.setItem("hr.theme", next);
    store.set({ theme: next });
  }, "theme-toggle");
  const link = h("span", { class: "link-state" }, h("span", { class: "link-dot" }), h("span", { class: "link-text" }));
  const exportButton = h("button", { class: "btn primary", type: "button", title: "Export", "data-testid": "export-menu", onclick: () => openExport(store) }, "Export");

  const spec = h("span", { class: "doc-spec" });
  const aspects = ASPECTS.map((a) => {
    const long = 15, w = a.width >= a.height ? long : (long * a.width) / a.height, tall = (w * a.height) / a.width;
    return {
      ...a,
      el: h("button", { class: "aspect", type: "button", title: `${a.width} x ${a.height}`, onclick: () => void resizeComposition(store, a.width, a.height, a.label) },
        a.glyph && h("i", { style: `width:${w.toFixed(1)}px;height:${tall.toFixed(1)}px` }), a.label),
    };
  });

  const sync = () => {
    const { doc, connected } = store.s;
    exportButton.disabled = !doc;
    spec.textContent = doc ? `${doc.duration.toFixed(1)} s · ${round2(doc.fps)} fps · 32-bit float` : "";
    for (const a of aspects) {
      a.el.disabled = !doc;
      a.el.setAttribute("aria-pressed", String(doc?.width === a.width && doc.height === a.height));
    }
    link.classList.toggle("on", connected);
    link.lastElementChild!.textContent = connected ? "Live" : "Local";
    link.title = connected ? "Connected to hyperframes-server" : "Running in this browser only";
  };
  const syncTheme = () => {
    const { theme: now } = store.s;
    document.documentElement.dataset.theme = now;
    const label = now === "dark" ? "Light theme" : "Dark theme";
    theme.replaceChildren(icon(now === "dark" ? "sun" : "moon"));
    theme.title = label;
    theme.setAttribute("aria-label", label);
  };
  store.on(["doc", "connected"], sync);
  store.on(["theme"], syncTheme);
  sync();
  syncTheme();

  const el = h("header", { class: "titlebar" },
    h("div", { class: "tgroup" }, brandMark(28), select, spec,
      iconButton("file", "New composition", () => void open("Untitled", BLANK_HTML)), iconButton("folder", "Open HTML file", pick)),
    h("div", { class: "tgroup" }, h("div", { class: "aspects", role: "group", "aria-label": "Aspect ratio" }, ...aspects.map((a) => a.el)), link, theme, exportButton));
  return { el, setTitle };
}
