import { deleteSelection, duplicateSelection, renameLayer, toggleFlag } from "../core/actions";
import { h, icon } from "../core/dom";
import { flag, type Store } from "../core/store";
import { Target } from "./anim";
import { EFFECTS_SECTION } from "./applied";
import { buildComposition, compositionKey } from "./composition";
import type { HfElement } from "../core/types";
import { textField, iconButton, type Syncs } from "./fields";
import { sectionsFor, type Section } from "./sections";
import "./inspector.css";

interface Mounted { el: HTMLElement; body: HTMLElement; key: string | null; syncs: Syncs; paint(): void }

export function mountInspector(root: HTMLElement, store: Store): void {
  const panel = h("div", { class: "insp" });
  root.append(panel);
  /** Sections the user folded or unfolded, by title. */
  const folds = new Map<string, boolean>();
  let sections: Section[] = [];
  let headSyncs: Syncs = [];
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
      head.replaceChildren(section.title, icon(open ? "minus" : "plus", 13));
      head.setAttribute("aria-expanded", String(open));
      body.hidden = !open;
    };
    head.addEventListener("click", () => {
      folds.set(section.title, !(folds.get(section.title) ?? section.folded?.(target?.el ?? el) ?? false));
      paint();
    });
    paint();
    return { el: h("section", { class: section.bare ? "i-sec i-quick" : "i-sec", "data-section": section.title }, section.bare ? null : head, body), body, key: null, syncs: [], paint };
  }

  /** Layer name, kind and the switches that apply to the whole layer. */
  function header(t: Target, syncs: Syncs): HTMLElement {
    const name = textField(syncs, { label: "Layer name", get: () => t.el.name || t.el.id, put: (v) => (v.trim() ? renameLayer(store, t.el, v.trim()) : false) });
    name.classList.add("i-name");
    const more = h("span", { class: "i-more" }), about = h("div", { class: "i-about" });
    const hide = iconButton("Hide layer", "eye", () => toggleFlag(store, t.el, "data-hidden", hide.title));
    const lock = iconButton("Lock layer", "unlock", () => toggleFlag(store, t.el, "data-locked", lock.title));
    const paint = (b: HTMLButtonElement, on: boolean, glyph: "eye" | "eyeOff" | "lock" | "unlock", label: string) => {
      if (b.getAttribute("aria-pressed") === String(on)) return;
      b.setAttribute("aria-pressed", String(on));
      b.title = label;
      b.setAttribute("aria-label", label);
      b.replaceChildren(icon(glyph, 14));
    };
    const remove = iconButton("Delete layer", "trash", () => void deleteSelection(store));
    const sync = () => {
      const hidden = flag(t.el, "data-hidden"), locked = flag(t.el, "data-locked"), others = store.s.selection.length - 1;
      paint(hide, hidden, hidden ? "eyeOff" : "eye", hidden ? "Show layer" : "Hide layer");
      paint(lock, locked, locked ? "lock" : "unlock", locked ? "Unlock layer" : "Lock layer");
      remove.disabled = locked && others < 1;
      const { kind, is_3d, start, duration } = t.el, what = `${is_3d ? "3D " : ""}${kind} layer`;
      about.textContent = `${what[0]!.toUpperCase()}${what.slice(1)}, ${start.toFixed(1)} to ${(start + duration).toFixed(1)} s`;
      more.textContent = others > 0 ? `+${others}` : "";
      more.title = others > 0 ? `${others} more selected. Fields edit this layer.` : "";
    };
    sync();
    syncs.push(sync);
    return h("div", { class: "i-head" }, h("div", { class: "i-top" }, name, more, hide, lock,
      iconButton("Duplicate layer", "copy", () => void duplicateSelection(store)), remove), about);
  }

  const footer = (): HTMLElement => h("div", { class: "i-foot" },
    h("button", { class: "tbtn", type: "button", onclick: () => void duplicateSelection(store) }, icon("copy", 15), "Duplicate"),
    h("button", { class: "tbtn", type: "button", onclick: () => void deleteSelection(store) }, icon("trash", 15), "Delete"));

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
        headSyncs = [];
        panel.append(header(target, headSyncs), ...mounted.map((m) => m.el));
        mounted[1]!.el.after(footer());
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
    for (const sync of headSyncs) sync();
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
