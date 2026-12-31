// Field builders. Every builder returns a node and registers a syncer that refreshes it in place.
import { h, icon, numberField, type NumberOpts } from "../core/dom";
import type { Store } from "../core/store";

export type Syncs = (() => void)[];
export type Rgba = [number, number, number, number];

let session = 0;
export const newKey = (): string => `insp-${++session}`;

/** Diamond, fields, label, reset: the same four columns in every section. */
export function row(label: string, ...controls: (Node | null)[]): HTMLElement {
  return h("div", { class: "i-row" }, h("div", { class: "i-ctl" }, ...controls), h("span", { class: "i-label", title: label }, label));
}
/** A row with a keyframe diamond, and an arrow back to the default that shows while the value differs from it. */
export function prop(syncs: Syncs, label: string, o: { key?: HTMLElement; changed?: () => boolean; reset?: () => void }, ...controls: (Node | null)[]): HTMLElement {
  const el = row(label, ...controls);
  if (o.key) el.prepend(o.key);
  if (!o.changed) return el;
  const back = h("button", { class: "ibtn i-reset", type: "button", title: `Reset ${label.toLowerCase()}`, "aria-label": `Reset ${label.toLowerCase()}`, onclick: () => o.reset?.() }, icon("reset", 14));
  const sync = () => { const on = o.changed!(); el.classList.toggle("plain", !on); back.hidden = !on; };
  el.append(back);
  sync();
  syncs.push(sync);
  return el;
}

/** What a write returns: a promise while the edit is queued, `false` when the value was refused. */
export type Put = Promise<unknown> | false | void;

/** Counts a field's own queued edits: until they land the store still holds older values. */
function inflight(settled: () => void) {
  let n = 0;
  return {
    get busy() { return n > 0; },
    track(p: Put): void {
      if (!(p instanceof Promise)) return;
      n++;
      void p.finally(() => { if (--n === 0) settled(); });
    },
  };
}

export interface NumField extends Omit<NumberOpts, "value" | "onInput" | "onScrub"> {
  /** The stored value, which is what an edit changes. */
  get: () => number;
  /** Result of an expression at this time, shown instead of the stored value until the field is edited. */
  evaluated?: () => number | null;
  /** `relative`: a drag or arrow key, as opposed to a typed number. */
  put: (v: number, coalesce: string, relative: boolean) => Put;
}
export function num(store: Store, syncs: Syncs, o: NumField): HTMLElement {
  const f = numberField({
    ...o,
    value: o.get(),
    onInput: (v, key) => { dirty = false; queue.track(o.put(v, key || newKey(), key !== "" || arrow)); },
    onScrub: (on) => { scrubbing = on; store.set({ scrubbing: on }); if (!on) sync(); },
  });
  const input = f.el.querySelector("input")!;
  const text = (v: number) => (o.fixed ? v.toFixed(o.precision ?? 2) : String(Number(v.toFixed(o.precision ?? 2))));
  let dirty = false, arrow = false, scrubbing = false;
  const sync = () => {
    const result = o.evaluated?.() ?? null;
    f.el.classList.toggle("expression", result !== null);
    if (queue.busy || scrubbing) return;
    const v = o.get();
    f.set(v);
    // An untouched focused field must follow the model, or blur would write the stale number back.
    if (document.activeElement === input) { if (!dirty) input.value = text(v); }
    else if (result !== null) input.value = text(result);
  };
  const queue = inflight(() => sync());
  f.el.addEventListener("keydown", (e) => { arrow = e.key === "ArrowUp" || e.key === "ArrowDown"; }, true);
  input.addEventListener("input", () => { dirty = true; arrow = false; });
  input.addEventListener("focus", () => { if (o.evaluated?.() != null) input.value = text(o.get()); });
  input.addEventListener("blur", () => { dirty = false; arrow = false; sync(); });
  sync();
  syncs.push(sync);
  return f.el;
}

/** Commits on Enter/blur; with `live`, on every keystroke (one undo step per focus session). Escape reverts. */
export function textField(
  syncs: Syncs,
  o: { label: string; get: () => string; put: (v: string, coalesce: string) => Put; mono?: boolean; area?: boolean; live?: boolean; placeholder?: string },
): HTMLInputElement | HTMLTextAreaElement {
  const el = h(o.area ? "textarea" : "input", {
    class: `field i-text${o.mono ? " mono" : ""}`, "aria-label": o.label, spellcheck: o.area ? "true" : "false",
    placeholder: o.placeholder, rows: o.area ? "3" : undefined,
  }) as HTMLInputElement | HTMLTextAreaElement;
  let dirty = false;
  let key = newKey();
  /** Model text right after the last own edit landed. The engine may normalise it, so it can differ from the field. */
  let echo = o.get();
  const queue = inflight(() => { echo = o.get(); if (document.activeElement !== el) sync(); });
  const send = () => {
    const r = o.put(el.value, key);
    if (r === false) el.value = o.get();
    else queue.track(r);
  };
  const commit = () => {
    if (!dirty) return;
    dirty = false;
    if (queue.busy || el.value !== o.get()) send();
  };
  el.addEventListener("focus", () => { key = newKey(); });
  el.addEventListener("input", () => {
    dirty = true;
    if (o.live) send();
  });
  // After a commit the model is still the old one, so only an uncommitted field is re-read here.
  el.addEventListener("blur", () => {
    if (!o.live && dirty) return commit();
    dirty = false;
    sync();
  });
  el.addEventListener("keydown", (ev) => {
    const e = ev as KeyboardEvent;
    e.stopPropagation();
    if (e.key === "Escape") { dirty = false; if (!queue.busy) el.value = o.get(); el.blur(); }
    else if (e.key === "Enter" && (!o.area || e.ctrlKey || e.metaKey)) { e.preventDefault(); commit(); }
  });
  const sync = () => {
    // While own edits are queued the store is behind the field, focused or not.
    if (queue.busy) return;
    const v = o.get();
    if (document.activeElement === el && (o.live ? v === echo : dirty)) return;
    echo = v;
    if (el.value !== v) el.value = v;
  };
  el.value = o.get();
  syncs.push(sync);
  return el;
}

export function select(
  syncs: Syncs, label: string, options: readonly (readonly [string, string])[], get: () => string, put: (v: string) => void,
): HTMLSelectElement {
  const el = h("select", { class: "select i-select", "aria-label": label }, ...options.map(([v, t]) => h("option", { value: v }, t)));
  el.addEventListener("change", () => put(el.value));
  const sync = () => {
    const v = get();
    if (![...el.options].some((o) => o.value === v)) el.append(h("option", { value: v }, v));
    el.value = v;
  };
  sync();
  syncs.push(sync);
  return el;
}

export function check(syncs: Syncs, label: string, get: () => boolean, put: (v: boolean) => void): HTMLInputElement {
  const el = h("input", { type: "checkbox", class: "i-check", "aria-label": label, checked: get() });
  el.addEventListener("change", () => put(el.checked));
  syncs.push(() => { el.checked = get(); });
  return el;
}

let ctx: CanvasRenderingContext2D | null = null;
/** Any CSS colour to 0..1 sRGB + alpha; null when it is not a plain colour (empty, gradient, var()). */
export function parseColor(css: string): Rgba | null {
  ctx ??= document.createElement("canvas").getContext("2d");
  if (!ctx || !css.trim() || !CSS.supports("color", css) || css.includes("var(")) return null;
  ctx.fillStyle = "#000";
  ctx.fillStyle = css;
  const s = String(ctx.fillStyle);
  if (s.startsWith("#")) return [1, 3, 5].map((i) => parseInt(s.slice(i, i + 2), 16) / 255).concat(1) as Rgba;
  const n = s.match(/[\d.]+/g)?.map(Number);
  if (!s.startsWith("rgb") || !n || n.length < 3) return null;
  return [n[0]! / 255, n[1]! / 255, n[2]! / 255, n[3] ?? 1];
}
const hex2 = (v: number) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, "0");
export const toHex = (c: Rgba): string => `#${hex2(c[0])}${hex2(c[1])}${hex2(c[2])}`;
export const toCss = (c: Rgba): string =>
  c[3] >= 1 ? toHex(c) : `rgba(${[0, 1, 2].map((i) => Math.round(c[i]! * 255)).join(", ")}, ${Number(c[3].toFixed(3))})`;

/** Swatch (native picker) + hex/CSS text + alpha %. Values are CSS colour strings. */
export function colorField(
  syncs: Syncs, o: { label: string; get: () => string; put: (css: string, coalesce: string) => Put },
): HTMLElement {
  const swatch = h("input", { type: "color", class: "i-swatch", "aria-label": `${o.label} picker`, title: `${o.label} picker` });
  let key = newKey();
  swatch.addEventListener("click", () => { key = newKey(); });
  swatch.addEventListener("input", () => {
    const rgb = parseColor(swatch.value)!;
    rgb[3] = parseColor(o.get())?.[3] ?? 1;
    o.put(toCss(rgb), key);
  });
  const hex = textField(syncs, { label: o.label, get: o.get, put: (v, k) => (v.trim() === "" || CSS.supports("background", v) ? o.put(v, k) : false), mono: true, placeholder: "None" });
  const alpha = h("input", { class: "field mono i-alpha", "aria-label": `${o.label} alpha percent`, title: "Alpha %" });
  const syncRest = () => {
    const c = parseColor(o.get());
    swatch.value = c ? toHex(c) : "#000000";
    alpha.disabled = !c;
    if (document.activeElement !== alpha) alpha.value = c ? String(Math.round(c[3] * 100)) : "";
  };
  alpha.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Enter") alpha.blur(); });
  alpha.addEventListener("change", () => {
    const c = parseColor(o.get());
    const a = Number(alpha.value);
    if (c && alpha.value.trim() && Number.isFinite(a)) { c[3] = Math.min(100, Math.max(0, a)) / 100; o.put(toCss(c), newKey()); }
    else syncRest();
  });
  syncRest();
  syncs.push(syncRest);
  return h("div", { class: "i-color" }, swatch, hex, alpha);
}

const PALETTE: [color: string, name: string][] = [
  ["#ffffff", "White"], ["#15171e", "Ink"], ["#dc4617", "Vermilion"], ["#c2216a", "Magenta"], ["#0f7f74", "Teal"], ["#335cff", "Cobalt"], ["#ffae3b", "Amber"],
];
/** One click sets the layer's main colour. Alpha is kept. */
export function swatches(syncs: Syncs, o: { label: string; get: () => string; put: (css: string, coalesce: string) => Put }): HTMLElement {
  return h("div", { class: "i-dots", role: "group", "aria-label": o.label }, ...PALETTE.map(([color, name]) => {
    const dot = h("button", { class: "i-dot", type: "button", style: `--c:${color}`, title: name, "aria-label": name, onclick: () => {
      const next = parseColor(color)!;
      next[3] = parseColor(o.get())?.[3] || 1;
      o.put(toCss(next), newKey());
    } });
    const sync = () => { const c = parseColor(o.get()); dot.setAttribute("aria-pressed", String(!!c && toHex(c) === color)); };
    sync();
    syncs.push(sync);
    return dot;
  }));
}

export function iconButton(label: string, name: Parameters<typeof icon>[0], onclick: () => void): HTMLButtonElement {
  return h("button", { class: "ibtn i-btn", type: "button", "aria-label": label, title: label, onclick }, icon(name, 14));
}
