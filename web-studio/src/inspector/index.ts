import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
import { Target } from "./anim";
import { EFFECTS_SECTION } from "./applied";
import { buildComposition, compositionKey } from "./composition";
import type { Syncs } from "./fields";
import { SECTIONS, type Section } from "./sections";
import "./inspector.css";

interface Mounted { el: HTMLElement; body: HTMLElement; key: string | null; syncs: Syncs }

export function mountInspector(root: HTMLElement, store: Store): void {
  const panel = h("div", { class: "insp" });
  root.append(panel);
  const folded = new Set<string>();
  const sections: Section[] = [...SECTIONS, EFFECTS_SECTION];
  let shown: string | null = null;
  let target: Target | null = null;
  let mounted: Mounted[] = [];
  let compSyncs: Syncs = [];
  let compKey = "";
  let catalogue = store.s.effects;

  /** Blur first, while the old closures still point at the old element, so pending input commits there. */
  const release = (el: HTMLElement) => {
    const a = document.activeElement;
    if (a instanceof HTMLElement && el.contains(a)) a.blur();
  };

  function mountSection(section: Section): Mounted {
    const body = h("div", { class: "i-body" });
    const head = h("button", { class: "i-title", type: "button" });
    const paint = () => {
      const open = !folded.has(section.title);
      head.replaceChildren(icon(open ? "chevronDown" : "chevronRight", 12), section.title);
      head.setAttribute("aria-expanded", String(open));
      body.hidden = !open;
    };
    head.addEventListener("click", () => {
      if (!folded.delete(section.title)) folded.add(section.title);
      paint();
    });
    paint();
    return { el: h("section", { class: "i-sec" }, head, body), body, key: null, syncs: [] };
  }

  function update(): void {
    const el = store.selected;
    const doc = store.s.doc;
    const id = !doc ? null : el ? el.id : "";
    const specsChanged = catalogue !== store.s.effects;
    catalogue = store.s.effects;
    if (id !== shown) {
      release(panel);
      shown = id;
      mounted = [];
      compKey = "";
      compSyncs = [];
      target = id ? new Target(store, id) : null;
      panel.replaceChildren();
      if (target) {
        mounted = sections.map(mountSection);
        panel.append(h("div", { class: "i-head" }, el!.name || el!.id, h("span", { class: "i-kind" }, el!.kind)), ...mounted.map((m) => m.el));
      }
    }
    if (id === null) return;
    if (!el) {
      const key = compositionKey(store);
      if (key !== compKey) {
        release(panel);
        compKey = key;
        compSyncs = [];
        panel.replaceChildren(...buildComposition(store, compSyncs));
      } else for (const sync of compSyncs) sync();
      return;
    }
    const name = panel.firstElementChild!.firstChild!;
    if (name.textContent !== (el.name || el.id)) name.textContent = el.name || el.id;
    sections.forEach((section, i) => {
      const m = mounted[i]!;
      const key = section.key(el);
      m.el.hidden = key === null;
      if (key !== m.key || (specsChanged && section === EFFECTS_SECTION)) {
        release(m.body);
        m.key = key;
        m.syncs = [];
        m.body.replaceChildren(...(key === null ? [] : section.build(target!, m.syncs)));
      } else for (const sync of m.syncs) sync();
    });
  }

  // Time-only changes arrive once per frame at most; DOM is updated in place.
  let frame = 0;
  store.on(["time"], () => { frame ||= requestAnimationFrame(() => { frame = 0; update(); }); });
  store.on(["doc", "selection", "effects"], update);
  update();
}
