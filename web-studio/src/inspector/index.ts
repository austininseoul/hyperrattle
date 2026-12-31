import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
import { Target } from "./anim";
import { EFFECTS_SECTION } from "./applied";
import { buildComposition, compositionKey } from "./composition";
import type { HfElement } from "../core/types";
import type { Syncs } from "./fields";
import { sectionsFor, type Section } from "./sections";
import "./inspector.css";

interface Mounted { el: HTMLElement; body: HTMLElement; key: string | null; syncs: Syncs; paint(): void }

export function mountInspector(root: HTMLElement, store: Store): void {
  const panel = h("div", { class: "insp" });
  root.append(panel);
  /** Sections the user folded or unfolded, by title. */
  const folds = new Map<string, boolean>();
  let sections: Section[] = [];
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

  function mountSection(section: Section, el: HfElement): Mounted {
    const body = h("div", { class: "i-body" });
    const head = h("button", { class: "i-title", type: "button" });
    const paint = () => {
      const open = !(folds.get(section.title) ?? section.folded?.(target?.el ?? el) ?? false);
      head.replaceChildren(icon(open ? "chevronDown" : "chevronRight", 13), section.title);
      head.setAttribute("aria-expanded", String(open));
      body.hidden = !open;
    };
    head.addEventListener("click", () => {
      folds.set(section.title, !(folds.get(section.title) ?? section.folded?.(target?.el ?? el) ?? false));
      paint();
    });
    paint();
    return { el: h("section", { class: "i-sec", "data-section": section.title }, head, body), body, key: null, syncs: [], paint };
  }

  /** Puts the cursor in the field a new layer is most likely to need. */
  function focusMain(): void {
    const field = panel.querySelector<HTMLElement>("[data-section='Transform'] textarea, [data-section='Transform'] .i-swatch");
    if (!field) return;
    panel.scrollTop = 0;
    field.focus({ preventScroll: true });
    if (field instanceof HTMLTextAreaElement) field.select();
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
      panel.scrollTop = 0;
      if (target) {
        sections = sectionsFor(EFFECTS_SECTION);
        mounted = sections.map((section) => mountSection(section, el!));
        panel.append(...mounted.map((m) => m.el));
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
    sections.forEach((section, i) => {
      const m = mounted[i]!;
      const key = section.key(el);
      m.el.hidden = key === null;
      if (key !== m.key || (specsChanged && section === EFFECTS_SECTION)) {
        release(m.body);
        m.key = key;
        m.paint();
        m.syncs = [];
        m.body.replaceChildren(...(key === null ? [] : section.build(target!, m.syncs)));
      } else for (const sync of m.syncs) sync();
    });
  }

  // Time-only changes arrive once per frame at most; DOM is updated in place.
  let frame = 0;
  store.on(["time"], () => { frame ||= requestAnimationFrame(() => { frame = 0; update(); }); });
  store.on(["doc", "selection", "effects"], update);
  // After the flush, so the fields of the new selection exist.
  store.on(["inspect"], () => queueMicrotask(focusMain));
  update();
}
