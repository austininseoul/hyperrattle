// The drawer beside the icon rail: insertable elements, or the effects and presets browser.
import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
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

const TITLES = { elements: "Elements", effects: "Effects", presets: "Presets" } as const;

export function mountPanel(root: HTMLElement, store: Store, pickImage: () => void): void {
  const title = h("h2", null);
  const close = h("button", { class: "ibtn", type: "button", "aria-label": "Close panel", title: "Close panel", onclick: () => store.set({ railOpen: false }) }, icon("close", 14));
  const create = h("div", { class: "rail-page", id: "rail-create", role: "tabpanel", "aria-labelledby": "rail-elements" }, elementsPanel(store, pickImage));
  const browse = h("div", { class: "rail-page", id: "rail-browse", role: "tabpanel" });
  root.append(h("div", { class: "rail" }, h("header", { class: "rail-head" }, title, close), create, browse));

  const sync = () => {
    const { rail } = store.s;
    title.textContent = TITLES[rail];
    create.hidden = rail !== "elements";
    browse.hidden = rail === "elements";
    browse.setAttribute("aria-labelledby", `rail-${rail}`);
  };
  store.on(["rail"], sync);
  sync();
  mountEffects(browse, store);
}
