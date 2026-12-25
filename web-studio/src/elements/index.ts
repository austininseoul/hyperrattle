// Left panel: insertable elements, effects and presets behind one tab bar.
import { h, icon } from "../core/dom";
import type { Rail, Store } from "../core/store";
import { mountEffects } from "../effects/index";
import { TEMPLATES, insertTemplate, type TemplateId } from "./templates";
import "./elements.css";

const SECTIONS: [title: string, ids: TemplateId[]][] = [
  ["Text", ["heading", "subtitle", "caption", "badge"]],
  ["Shapes", ["rectangle", "card", "circle", "bar"]],
];
/** Text shown inside the miniature of a text element. */
const SAMPLE: Partial<Record<TemplateId, string>> = { heading: "Heading", subtitle: "Subtitle", caption: "Caption", badge: "NEW" };

function elementsPanel(store: Store, pickImage: () => void): HTMLElement {
  const card = (id: TemplateId) => {
    const t = TEMPLATES.find((x) => x.id === id)!;
    return h("button", { class: "card-btn", type: "button", "data-template": id, title: `Add ${t.name.toLowerCase()} at the playhead`, onclick: () => void insertTemplate(store, t) },
      h("span", { class: "card-art" }, h("span", { class: `art art-${id}` }, SAMPLE[id])), h("span", null, t.name));
  };
  const wide = (glyph: "image" | "compare", name: string, note: string, run: () => void, id?: TemplateId) =>
    h("button", { class: "card-btn card-wide", type: "button", "data-template": id ?? "image", onclick: run },
      icon(glyph), h("span", null, h("strong", null, name), h("small", null, note)));
  const adjustment = TEMPLATES.find((t) => t.id === "adjustment")!;
  return h("div", { class: "el-panel" },
    ...SECTIONS.flatMap(([title, ids]) => [h("h3", { class: "el-title" }, title), h("div", { class: "el-grid" }, ...ids.map(card))]),
    h("h3", { class: "el-title" }, "Media and layers"),
    wide("image", "Image", "A picture from your computer", pickImage),
    wide("compare", "Adjustment Layer", "Effects for everything below it", () => void insertTemplate(store, adjustment), "adjustment"));
}

export function mountRail(root: HTMLElement, store: Store, pickImage: () => void): void {
  const tab = (id: Rail, label: string) =>
    h("button", { type: "button", role: "tab", id: `rail-${id}`, "aria-controls": id === "elements" ? "rail-create" : "rail-browse", "data-testid": `${id}-tab`, onclick: () => store.set({ rail: id }) }, label);
  const tabs: [Rail, HTMLButtonElement][] = [["elements", tab("elements", "Elements")], ["effects", tab("effects", "Effects")], ["presets", tab("presets", "Presets")]];
  const bar = h("div", { class: "seg rail-tabs", role: "tablist", "aria-label": "Create and effects" }, ...tabs.map(([, b]) => b));
  bar.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    e.stopPropagation();
    const at = tabs.findIndex(([id]) => id === store.s.rail);
    const [id, button] = tabs[(at + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length]!;
    store.set({ rail: id });
    button.focus();
  });
  const create = h("div", { class: "rail-page", id: "rail-create", role: "tabpanel" }, elementsPanel(store, pickImage));
  const browse = h("div", { class: "rail-page", id: "rail-browse", role: "tabpanel" });
  root.append(h("div", { class: "rail" }, bar, create, browse));

  const sync = () => {
    const { rail } = store.s;
    for (const [id, b] of tabs) {
      b.setAttribute("aria-selected", String(id === rail));
      b.tabIndex = id === rail ? 0 : -1;
    }
    create.hidden = rail !== "elements";
    browse.hidden = rail === "elements";
    browse.setAttribute("aria-labelledby", `rail-${rail}`);
  };
  create.setAttribute("aria-labelledby", "rail-elements");
  store.on(["rail"], sync);
  sync();
  mountEffects(browse, store);
}
