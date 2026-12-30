import { h, icon, numberField, type IconName } from "../core/dom";
import { deleteTrack, renameTrack, toggleTrack, trackFlag, type TrackFlag } from "../core/tracks";
import type { PatchOp } from "../core/types";
import type { Ctx } from "./axis";
import { menu } from "./keys";
import { kebab, rowKeys, rowValue, sameTime, setAttr, setEffects, setValueOps, stopwatchOps, toggleKeyOps, type PropRow, type Row } from "./model";

const MASK_MODES = ["none", "add", "subtract", "intersect", "lighten", "darken", "difference"];
/** Inline 16x16 stroke icon for shapes the core set lacks. */
export function glyph(d: string): SVGSVGElement {
  const svg = icon("minus");
  svg.firstElementChild!.setAttribute("d", d);
  return svg;
}
const STOPWATCH = "M8 13.500a4.800 4.800 0 1 0 0-9.600 4.800 4.800 0 0 0 0 9.600zM8 3.900V2M6.500 2h3M8 8.700V6";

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
      v.node.style.height = `${row.height}px`;
      if (this.host.children[i] !== v.node) this.host.insertBefore(v.node, this.host.children[i] ?? null);
    });
    for (const [key, v] of this.views) if (!seen.has(key)) { v.node.remove(); this.views.delete(key); }
  }
  /** Values at the CTI only. */
  time(): void { for (const v of this.views.values()) v.time?.(); }

  private patch(ops: PatchOp | PatchOp[], label: string): void { void this.ctx.store.patch(ops, undefined, label); }
  private button(name: string, label: string, glyphs: SVGSVGElement[], run: () => void): HTMLButtonElement {
    return h("button", { class: `tl-b ${name}`, type: "button", "aria-label": label, title: label, onclick: (e: MouseEvent) => { e.stopPropagation(); run(); } }, ...glyphs);
  }
  private disclosure(toggle: () => void): { node: HTMLButtonElement; set(open: boolean): void } {
    const node = this.button("tl-disc", "Expand", [icon("chevronRight", 12)], toggle);
    return { node, set(open) { node.setAttribute("aria-expanded", String(open)); const l = open ? "Collapse" : "Expand"; node.title = l; node.setAttribute("aria-label", l); } };
  }

  private create(row: Row): RowView {
    if (row.type === "track") return this.track(row);
    if (row.type === "gap") return { node: h("div", { class: "tl-gap" }), update() {} };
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

  /** A track header: name, then eye and lock for pictures or mute, solo and lock for sounds. */
  private track(first: Extract<Row, { type: "track" }>): RowView {
    let cur = first.track;
    const { store } = this.ctx, name = h("span", { class: "tl-name" });
    name.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      const input = h("input", { class: "tl-rename", type: "text", spellcheck: "false", "aria-label": "Track name", value: cur.name });
      let live = true;
      const close = (save: boolean) => {
        if (!live) return;
        live = false;
        const v = input.value.trim();
        input.replaceWith(name);
        if (save && v && v !== cur.name) renameTrack(store, cur, v);
      };
      input.addEventListener("keydown", (k) => { k.stopPropagation(); if (k.key === "Enter") close(true); else if (k.key === "Escape") close(false); });
      input.addEventListener("blur", () => close(true));
      input.addEventListener("click", (c) => c.stopPropagation());
      name.replaceWith(input);
      input.focus();
      input.select();
    });
    const icons = (attr: TrackFlag, off: string, on: string, a: IconName, b: IconName) => ({ attr, off, on, el: this.button("tl-flag", off, [icon(a, 14), icon(b, 14)], () => toggleTrack(store, cur, attr)) });
    const letter = (attr: TrackFlag, off: string, on: string, text: string) => {
      const el = this.button(`tl-letter ${attr.slice(5)}`, off, [], () => toggleTrack(store, cur, attr));
      el.append(text);
      return { attr, off, on, el };
    };
    const lock = icons("data-locked", "Lock track", "Unlock track", "unlock", "lock");
    const flags = first.track.audio
      ? [letter("data-muted", "Mute track", "Unmute track", "M"), letter("data-audio-solo", "Solo track", "Unsolo track", "S"), lock]
      : [icons("data-hidden", "Hide track", "Show track", "eye", "eyeOff"), lock];
    const node = h("div", {
      class: `tl-row track${first.track.audio ? " audio" : ""}`, "data-testid": "layer-row",
      onclick: (e: MouseEvent) => {
        const ids = cur.clips.map((c) => c.id), sel = store.s.selection;
        store.set({ selection: e.shiftKey || e.metaKey || e.ctrlKey ? [...new Set([...sel, ...ids])] : ids });
      },
      oncontextmenu: (e: MouseEvent) => {
        e.preventDefault();
        menu(e.clientX, e.clientY, [
          ["Rename", "Double-click", () => name.dispatchEvent(new MouseEvent("dblclick"))],
          ["Select clips", "", () => store.set({ selection: cur.clips.map((c) => c.id) })],
          null, ["Delete track", "", () => deleteTrack(store, cur)],
        ]);
      },
    }, name, ...flags.map((f) => f.el));
    return {
      node,
      update: (r) => {
        cur = (r as typeof first).track;
        name.textContent = name.title = cur.name;
        // Tests and tools find a layer by its element.
        node.dataset.elementId = cur.clips[0]?.id ?? "";
        for (const f of flags) {
          const on = trackFlag(cur, f.attr);
          f.el.setAttribute("aria-pressed", String(on));
          f.el.title = on ? f.on : f.off;
          f.el.setAttribute("aria-label", f.el.title);
        }
        node.classList.toggle("selected", cur.clips.length > 0 && cur.clips.some((c) => store.s.selection.includes(c.id)));
        node.classList.toggle("dim", trackFlag(cur, "data-hidden"));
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
