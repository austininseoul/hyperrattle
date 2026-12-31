// Effect stack of the selected layer; params are generated from the catalogue spec.
import { h, icon } from "../core/dom";
import type { EffectParamSpec, HfEffect, HfElement, PatchOp } from "../core/types";
import { sample, type Target } from "./anim";
import { check, colorField, iconButton, num, parseColor, row, select, textField, type Rgba, type Syncs } from "./fields";
import type { Section } from "./sections";

const collapsed = new Set<string>();

// Effect colours are linear; CSS pickers are sRGB.
const toSrgb = (v: number) => (v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055);
const toLinear = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);

function stepFor(p: EffectParamSpec): number {
  if (p.kind === "Angle") return 1;
  const range = p.min !== null && p.max !== null ? p.max - p.min : Math.abs(Number(p.default)) || 100;
  return range <= 2 ? 0.01 : range <= 20 ? 0.1 : range <= 500 ? 1 : 5;
}

function param(t: Target, s: Syncs, index: number, spec: EffectParamSpec): HTMLElement | null {
  if (spec.kind === "Curves" || spec.kind === "LayerRef") return null;
  const property = `vfx.${index}.${spec.id}`;
  const value = (): unknown => sample(t.el.keyframes, property, t.store.s.time) ?? t.el.vfx_effects[index]?.params[spec.id] ?? spec.default;
  const update = (v: unknown): PatchOp => ({ op: "update_effect_param", element_id: t.id, effect_index: index, param: spec.id, value: v });
  const put = (v: unknown, key?: string) =>
    t.patch(t.animated(property) ? t.keyOp(property, v as number | number[]) : update(v), key, `Set ${spec.name}`);
  const diamond = () => t.keyButton(s, spec.name, () => [property], () => value() as number | number[], (_, v) => update(v));
  const list = (): number[] => { const v = value(); return Array.isArray(v) ? v.map(Number) : []; };
  let controls: HTMLElement[];
  let animatable = false;
  switch (spec.kind) {
    case "Scalar": case "Slider": case "Angle":
      animatable = true;
      controls = [num(t.store, s, {
        label: spec.name, step: stepFor(spec), min: spec.min ?? undefined, max: spec.max ?? undefined, precision: 3,
        unit: spec.unit || undefined, get: () => Number(value()) || 0, put,
      })];
      break;
    case "Point2D": case "Point3D":
      animatable = true;
      controls = ["X", "Y", "Z"].slice(0, spec.kind === "Point2D" ? 2 : 3).map((axis, i) => num(t.store, s, {
        label: `${spec.name} ${axis}`, get: () => list()[i] ?? 0,
        put: (v, key) => { const next = list(); next[i] = v; put(next, key); },
      }));
      break;
    case "Color":
      animatable = true;
      controls = [colorField(s, {
        label: spec.name,
        get: () => {
          const [r = 0, g = 0, b = 0, a = 1] = list();
          const rgb = [r, g, b].map((v) => Math.round(Math.min(1, Math.max(0, toSrgb(v))) * 255));
          return a >= 1 ? `#${rgb.map((v) => v.toString(16).padStart(2, "0")).join("")}` : `rgba(${rgb.join(", ")}, ${Number(a.toFixed(3))})`;
        },
        put: (css, key) => {
          const c: Rgba | null = parseColor(css);
          if (c) put([toLinear(c[0]), toLinear(c[1]), toLinear(c[2]), c[3]], key);
        },
      })];
      break;
    case "Checkbox":
      controls = [check(s, spec.name, () => value() === true, (v) => put(v))];
      break;
    case "Popup":
      controls = [select(s, spec.name, spec.options.map((o, i) => [String(i), o] as const), () => String(value()), (v) => put(Number(v)))];
      break;
    default:
      controls = [textField(s, { label: spec.name, get: () => String(value() ?? ""), put: (v, key) => put(v, key) })];
  }
  const el = row(spec.name, ...controls);
  el.append(animatable ? diamond() : h("span", { class: "i-key" }));
  return el;
}

function build(t: Target, s: Syncs): Node[] {
  const effects = t.el.vfx_effects;
  if (!effects.length) return [h("button", { class: "btn i-wide", type: "button", onclick: () => t.store.set({ rail: "effects" }) }, icon("fx", 14), "Browse effects")];
  // Enable and reset have no dedicated op: rewrite the list.
  const writeList = (index: number, change: Partial<HfEffect>, label: string) =>
    t.patch({ op: "set_style", element_id: t.id, property: "data-vfx", value: JSON.stringify(t.el.vfx_effects.map((e, i) => (i === index ? { ...e, ...change } : e))) }, undefined, label);
  return effects.map((effect, index) => {
    const spec = t.store.s.effects.find((e) => e.id === effect.effect_id);
    const name = effect.display_name || spec?.name || effect.effect_id;
    const fold = `${t.id}:${index}:${effect.effect_id}`;
    const body = h("div", { class: "i-fxbody" }, ...(spec?.params ?? []).map((p) => param(t, s, index, p)));
    const head = h("button", { class: "i-fxname", type: "button", title: name, "aria-expanded": String(!collapsed.has(fold)) }, name);
    body.hidden = collapsed.has(fold);
    head.addEventListener("click", () => {
      body.hidden = !body.hidden;
      head.setAttribute("aria-expanded", String(!body.hidden));
      if (body.hidden) collapsed.add(fold); else collapsed.delete(fold);
    });
    const enabled = check(s, `Enable ${name}`, () => t.el.vfx_effects[index]?.enabled ?? false, (v) => writeList(index, { enabled: v }, `${v ? "Enable" : "Disable"} ${name}`));
    enabled.className = "i-switch";
    enabled.setAttribute("role", "switch");
    return h("div", { class: "i-fx" },
      h("div", { class: "i-fxhead" }, enabled, head,
        iconButton(`Reset ${name}`, "undo", () => writeList(index, { params: {} }, `Reset ${name}`)),
        iconButton(`Remove ${name}`, "trash", () => t.patch({ op: "remove_effect", element_id: t.id, effect_index: index }, undefined, `Remove ${name}`))),
      body);
  });
}

export const EFFECTS_SECTION: Section = {
  title: "Effects",
  folded: (el) => !el.vfx_effects.length,
  // Catalogue size is part of the key so params appear once it has loaded.
  key: (el: HfElement) => el.kind === "audio" ? null : `${el.vfx_effects.map((e) => e.effect_id).join("|")}`,
  build,
};
