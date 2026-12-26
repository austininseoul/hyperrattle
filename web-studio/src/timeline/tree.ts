import { h, icon, numberField, type IconName } from "../core/dom";
import { LABEL_COLORS, flag, labelOf } from "../core/store";
import type { HfElement, PatchOp } from "../core/types";
import type { Ctx } from "./axis";
import {
  kebab, rowKeys, rowValue, sameTime, setAttr, setEffects, setFlag, setValueOps, stopwatchOps, toggleKeyOps,
  type PropRow, type Row,
} from "./model";
import { closePopover, popover } from "./popover";

const LABEL_NAMES = ["None", "Red", "Yellow", "Aqua", "Pink", "Lavender", "Peach", "Sea Foam", "Blue", "Green", "Purple", "Orange", "Brown", "Fuchsia", "Cyan", "Sandstone", "Dark Green"];
const MASK_MODES = ["none", "add", "subtract", "intersect", "lighten", "darken", "difference"];
const KIND_ICON: Record<HfElement["kind"], IconName> = {
  video: "play", image: "image", text: "text", audio: "audio", shape: "rect", svg: "code", lottie: "loop",
  composition: "layers", camera: "camera", light: "light", adjustment: "compare", null: "safe",
};

/** Inline 16x16 stroke icon for shapes the core set lacks. */
export function glyph(d: string): SVGSVGElement {
  const svg = icon("minus");
  svg.firstElementChild!.setAttribute("d", d);
  return svg;
}
const STOPWATCH = "M8 13.500a4.800 4.800 0 1 0 0-9.600 4.800 4.800 0 0 0 0 9.600zM8 3.900V2M6.500 2h3M8 8.700V6";

/** A label someone chose shows its own colour; otherwise cobalt for 3D, white for text and grey for the rest. */
const dotColor = (el: HfElement): string =>
  el.style.css_raw["data-label"] !== undefined ? LABEL_COLORS[labelOf(el)]! : el.is_3d ? "var(--curve)" : el.kind === "text" ? "var(--text)" : "var(--text3)";

interface RowView { node: HTMLElement; update(row: Row): void; time?(): void }

export class LayerTree {
  private views = new Map<string, RowView>();
  constructor(private readonly host: HTMLElement, private readonly ctx: Ctx) {}

  sync(): void {
    const seen = new Set<string>();
    this.ctx.rows.forEach((row, i) => {
      const key = `${row.type}:${row.key}`;
      seen.add(key);
      let v = this.views.get(key);
      if (!v) this.views.set(key, (v = this.create(row)));
      v.update(row);
      if (this.host.children[i] !== v.node) this.host.insertBefore(v.node, this.host.children[i] ?? null);
    });
    for (const [key, v] of this.views) if (!seen.has(key)) { v.node.remove(); this.views.delete(key); }
  }
  /** Values at the CTI only. */
  time(): void { for (const v of this.views.values()) v.time?.(); }

  private patch(ops: PatchOp | PatchOp[], label: string): void { void this.ctx.store.patch(ops, undefined, label); }
  private select(e: MouseEvent, el: HfElement): void {
    const { store } = this.ctx, sel = store.s.selection;
    if (e.ctrlKey || e.metaKey) store.set({ selection: sel.includes(el.id) ? sel.filter((i) => i !== el.id) : [...sel, el.id] });
    else if (e.shiftKey && sel.length) {
      const ids = this.ctx.rows.filter((r) => r.type === "layer").map((r) => r.el.id), a = ids.indexOf(sel[0]!), b = ids.indexOf(el.id);
      store.set({ selection: [sel[0]!, ...ids.slice(Math.min(a, b), Math.max(a, b) + 1).filter((i) => i !== sel[0])] });
    } else store.set({ selection: [el.id] });
  }
  private button(name: string, label: string, glyphs: SVGSVGElement[], run: () => void): HTMLButtonElement {
    return h("button", { class: `tl-b ${name}`, type: "button", "aria-label": label, title: label, onclick: (e: MouseEvent) => { e.stopPropagation(); run(); } }, ...glyphs);
  }
  private disclosure(toggle: () => void): { node: HTMLButtonElement; set(open: boolean): void } {
    const node = this.button("tl-disc", "Expand", [icon("chevronRight", 12)], toggle);
    return { node, set(open) { node.setAttribute("aria-expanded", String(open)); const l = open ? "Collapse" : "Expand"; node.title = l; node.setAttribute("aria-label", l); } };
  }

  private create(row: Row): RowView {
    if (row.type === "layer") return this.layer(row);
    if (row.type === "prop") return this.prop(row);
    if (row.type === "effect") return this.effect(row);
    let cur = row;
    if (cur.type === "mask") {
      const mode = this.selectBox("Mask mode", MASK_MODES.map((m) => [m, m[0]!.toUpperCase() + m.slice(1)]), (v) => this.patch(setAttr(cur.el, "data-mask-mode", v), "Mask mode"));
      const node = h("div", { class: "tl-row d2" }, h("span", { class: "tl-name" }, "Mask Path"), mode);
      return { node, update: (r) => { cur = r as typeof cur; mode.value = kebab(cur.el.mask_mode ?? "add"); } };
    }
    const flip = () => {
      const c = this.ctx.view.closed;
      if (!c.delete(cur.key)) c.add(cur.key);
      this.ctx.refresh();
    };
    const disc = this.disclosure(flip), name = h("span", { class: "tl-name" });
    const node = h("div", { class: "tl-row d1", ondblclick: flip }, disc.node, name);
    return { node, update: (r) => { cur = r as typeof cur; if (cur.type === "group") { name.textContent = cur.label; disc.set(cur.open); } } };
  }

  private selectBox(label: string, options: string[][], change: (v: string) => void): HTMLSelectElement {
    const node = h("select", { class: "tl-select", "aria-label": label, title: label }, ...options.map(([v, t]) => h("option", { value: v }, t)));
    node.addEventListener("change", () => change(node.value));
    node.addEventListener("click", (e) => e.stopPropagation());
    return node;
  }

  private layer(first: Extract<Row, { type: "layer" }>): RowView {
    let cur = first;
    const { ctx } = this;
    const disc = this.disclosure(() => {
      const { open, reveal } = ctx.view;
      reveal.delete(cur.el.id);
      if (!open.delete(cur.el.id)) open.add(cur.el.id);
      ctx.refresh();
    });
    const swatch = this.button("tl-swatch", "Label colour", [], () => {
      const r = swatch.getBoundingClientRect();
      popover(r.left, r.bottom + 4, h("div", { class: "tl-swatches", role: "group", "aria-label": "Label colour" }, ...LABEL_COLORS.map((c, i) =>
        h("button", {
          type: "button", style: `--c:${c}`, title: LABEL_NAMES[i], "aria-label": LABEL_NAMES[i], "aria-pressed": String(labelOf(cur.el) === i),
          onclick: () => { closePopover(); this.patch(setAttr(cur.el, "data-label", String(i)), "Label colour"); },
        }))));
    });
    const index = h("span", { class: "tl-index mono" }), kind = h("span", { class: "tl-kind" }), name = h("span", { class: "tl-name" });
    name.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      const input = h("input", { class: "tl-rename", type: "text", spellcheck: "false", "aria-label": "Layer name", value: cur.el.name });
      let live = true;
      const close = (save: boolean) => {
        if (!live) return;
        live = false;
        const v = input.value.trim();
        input.replaceWith(name);
        if (save && v && v !== cur.el.name) this.patch(setAttr(cur.el, "data-name", v), "Rename layer");
      };
      input.addEventListener("keydown", (k) => { k.stopPropagation(); if (k.key === "Enter") close(true); else if (k.key === "Escape") close(false); });
      input.addEventListener("blur", () => close(true));
      input.addEventListener("click", (c) => c.stopPropagation());
      name.replaceWith(input);
      input.focus();
      input.select();
    });
    const toggles: [string, string, string, IconName, IconName][] = [
      ["data-3d", "Enable 3D layer", "Disable 3D layer", "cube", "cube"], ["data-solo", "Solo", "Unsolo", "solo", "solo"],
      ["data-hidden", "Hide layer", "Show layer", "eye", "eyeOff"], ["data-locked", "Lock", "Unlock", "unlock", "lock"],
    ];
    const flags = toggles.map(([attr, off, on, a, b]) => {
      const node = this.button(`tl-flag ${attr.slice(5)}`, off, [icon(a, 14), ...(a === b ? [] : [icon(b, 14)])], () => this.patch(setFlag(cur.el, attr), node.title));
      return { node, set: () => { const v = flag(cur.el, attr); node.setAttribute("aria-pressed", String(v)); node.title = v ? on : off; node.setAttribute("aria-label", node.title); } };
    });
    const count = h("span", { class: "mono" });
    const fx = this.button("tl-fx", "Toggle effects", [icon("fx", 14)], () => {
      const on = cur.el.vfx_effects.some((f) => f.enabled);
      this.patch(setEffects(cur.el, cur.el.vfx_effects.map((f) => ({ ...f, enabled: !on }))), "Toggle effects");
    });
    fx.append(count);
    const node = h("div", { class: "tl-row layer", "data-testid": "layer-row", "data-element-id": first.el.id, onclick: (e: MouseEvent) => this.select(e, cur.el) },
      swatch, index, kind, name, fx, ...flags.map((f) => f.node), disc.node);
    let shown = "";
    return {
      node,
      update: (r) => {
        cur = r as typeof cur;
        const el = cur.el, n = el.vfx_effects.length;
        disc.set(cur.open);
        swatch.style.setProperty("--c", dotColor(el));
        index.textContent = String(cur.index);
        name.textContent = name.title = el.name || el.id;
        if (shown !== el.kind) { shown = el.kind; kind.title = el.kind; kind.replaceChildren(icon(KIND_ICON[el.kind], 14)); }
        for (const f of flags) f.set();
        fx.hidden = n === 0;
        fx.setAttribute("aria-pressed", String(el.vfx_effects.some((f) => f.enabled)));
        count.textContent = String(n);
        node.classList.toggle("selected", this.ctx.store.s.selection.includes(el.id));
        node.classList.toggle("dim", flag(el, "data-hidden"));
      },
    };
  }

  private effect(first: Extract<Row, { type: "effect" }>): RowView {
    let cur = first;
    const on = this.button("tl-flag", "Toggle effect", [icon("fx", 14)], () =>
      this.patch(setEffects(cur.el, cur.el.vfx_effects.map((f, i) => (i === cur.fx ? { ...f, enabled: !f.enabled } : f))), "Toggle effect"));
    const name = h("span", { class: "tl-name" });
    const del = this.button("", "Remove effect", [icon("trash", 14)], () => this.patch({ op: "remove_effect", element_id: cur.el.id, effect_index: cur.fx }, "Remove effect"));
    return {
      node: h("div", { class: "tl-row d2" }, on, name, del),
      update: (r) => {
        cur = r as typeof cur;
        const f = cur.el.vfx_effects[cur.fx]!;
        name.textContent = f.display_name || f.effect_id;
        on.setAttribute("aria-pressed", String(f.enabled));
      },
    };
  }

  private prop(first: PropRow): RowView {
    let cur = first;
    const { ctx } = this, { store, view } = ctx, fps = () => store.s.doc?.fps ?? 30;
    const watch = this.button("tl-watch", "Toggle animation", [glyph(STOPWATCH)], () => this.patch(stopwatchOps(cur.el, cur.spec, store.s.time), "Toggle animation"));
    const go = (dir: 1 | -1) => {
      const half = 0.5 / fps(), t = store.s.time;
      const times = rowKeys(cur.el, cur.spec).map((k) => k.time).filter((k) => (dir > 0 ? k > t + half : k < t - half));
      if (times.length) store.seek(dir > 0 ? Math.min(...times) : Math.max(...times));
    };
    const prev = this.button("tl-nav", "Previous keyframe (J)", [icon("prev", 12)], () => go(-1));
    const next = this.button("tl-nav", "Next keyframe (K)", [icon("next", 12)], () => go(1));
    const key = this.button("tl-key", "Add or remove keyframe", [icon("keyOutline", 12), icon("key", 12)], () => this.patch(toggleKeyOps(cur.el, cur.spec, store.s.time, fps()), "Keyframe"));
    const s = first.spec;
    const field = numberField({
      label: s.label, value: 0, step: s.step, unit: s.unit, precision: 1,
      ...(s.min === undefined ? {} : { min: s.min }), ...(s.max === undefined ? {} : { max: s.max }),
      onInput: (v, c) => void store.patch(setValueOps(cur.el, cur.spec, v / cur.spec.factor, store.s.time, fps()), c || undefined),
      onScrub: (scrubbing) => store.set({ scrubbing }),
    });
    field.el.addEventListener("click", (e) => e.stopPropagation());
    const name = h("span", { class: "tl-name" }, s.label), multi = h("span", { class: "tl-multi mono" });
    const node = h("div", {
      class: `tl-row d${first.depth}`,
      onclick: () => {
        view.focus = view.focus === cur.key ? null : cur.key;
        if (!store.s.selection.includes(cur.el.id)) store.set({ selection: [cur.el.id] });
        ctx.refresh();
      },
    }, watch, name, field.el, multi, prev, key, next);
    const time = () => {
      const v = rowValue(cur.el, cur.spec, store.s.time), scalar = typeof v === "number";
      field.el.hidden = !scalar;
      multi.hidden = scalar;
      if (scalar) field.set(v * cur.spec.factor);
      else multi.textContent = v.map((n) => Number(n.toFixed(2))).join(", ");
      const half = fps();
      key.setAttribute("aria-pressed", String(rowKeys(cur.el, cur.spec).some((k) => sameTime(k.time, store.s.time, half))));
    };
    return {
      node, time,
      update: (r) => {
        cur = r as PropRow;
        const animated = rowKeys(cur.el, cur.spec).length > 0;
        watch.setAttribute("aria-pressed", String(animated));
        prev.style.visibility = next.style.visibility = animated ? "" : "hidden";
        node.classList.toggle("selected", view.focus === cur.key);
        time();
      },
    };
  }
}
