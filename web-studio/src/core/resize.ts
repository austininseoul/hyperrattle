// Composition formats, and moving a finished layout from one to another.
import { dataKeyed, round2 } from "../viewport/geometry";
import type { Store } from "./store";
import type { HfDocument, HfElement, HfKeyframe, PatchOp } from "./types";

export interface Aspect { label: string; ratio: string; note: string; width: number; height: number; glyph: boolean }
export const ASPECTS: readonly Aspect[] = [
  { label: "16:9 HD", ratio: "16:9", note: "HD", width: 1920, height: 1080, glyph: true },
  { label: "9:16 Reels", ratio: "9:16", note: "Reels", width: 1080, height: 1920, glyph: true },
  { label: "1:1 Square", ratio: "1:1", note: "Square", width: 1080, height: 1080, glyph: true },
  { label: "4K", ratio: "16:9", note: "4K UHD", width: 3840, height: 2160, glyph: false },
];

/** Lengths a layer declares in px besides its box. */
const LENGTHS = ["font-size", "letter-spacing", "line-height", "border-radius", "border", "border-width", "padding", "box-shadow", "text-shadow", "gap"];
const DEPTHS = ["data-pos-z", "data-zoom"];

/** To 0.01 px, and to the whole pixel beside it, so the rounding of one switch does not outlive the next. */
const tidy = (v: number): number => { const n = Math.round(v); return Math.abs(v - n) < 0.025 ? n || 0 : round2(v); };

const covers = (el: HfElement, doc: HfDocument): boolean =>
  !el.is_3d && el.rect.x <= 0.5 && el.rect.y <= 0.5 && el.rect.x + el.rect.width >= doc.width - 0.5 && el.rect.y + el.rect.height >= doc.height - 0.5;

/** Scales an SVG path. The radii and end point of an arc are lengths; its angle and flags are not. */
const scalePath = (path: string, k: number): string => path.replace(/([a-z])([^a-z]*)/gi, (_, cmd: string, rest: string) => {
  let i = 0;
  return cmd + rest.replace(/-?(?:\d+\.?\d*|\.\d+)/g, (n) => { const at = i++ % 7; return /a/i.test(cmd) && at > 1 && at < 5 ? n : String(tidy(Number(n) * k)); });
});

/** Moves every layer with the centre of the frame, `k` times its size. Layers that cover the frame keep covering it. */
export function resizeOps(store: Store, doc: HfDocument, width: number, height: number, k: number): PatchOp[] {
  const x = (v: number) => tidy((v - doc.width / 2) * k + width / 2), y = (v: number) => tidy((v - doc.height / 2) * k + height / 2);
  const px = (css: string) => css.replace(/(-?[\d.]+)px/g, (_, n: string) => `${tidy(Number(n) * k)}px`);
  const ops: PatchOp[] = [{ op: "set_composition_meta", width, height }];
  for (const el of doc.elements) {
    const id = el.id, r = el.rect, raw = el.style.css_raw;
    const keep = covers(el, doc) && !el.keyframes.some((key) => key.property === "x" || key.property === "y");
    if (keep) ops.push({ op: "set_transform", element_id: id, x: 0, y: 0, width, height });
    else {
      ops.push({ op: "set_transform", element_id: id, x: x(r.x), y: y(r.y), ...(k !== 1 && r.width ? { width: tidy(r.width * k), height: tidy(r.height * k) } : {}) });
      const move = (property: string, to: (v: number) => number) => {
        const keys = el.keyframes.filter((key) => key.property === property);
        // Script keys are replaced as a set by data-keyframes, so all of them are written; data keys are replaced one by one.
        if (keys.length || dataKeyed(el, property)) {
          ops.push(...keys.map((key): PatchOp => ({ op: "add_keyframe", element_id: id, keyframe: { ...key, value: typeof key.value === "number" ? to(key.value) : key.value } satisfies HfKeyframe })));
        }
      };
      move("x", x);
      move("y", y);
      if (k !== 1) move("z", (v) => tidy(v * k));
    }
    if (k === 1) continue;
    for (const name of LENGTHS) if (raw[name]?.includes("px")) ops.push({ op: "set_style", element_id: id, property: name, value: px(raw[name]) });
    for (const name of DEPTHS) if (Number(raw[name])) ops.push({ op: "set_style", element_id: id, property: name, value: String(tidy(Number(raw[name]) * k)) });
    if (el.mask_path) ops.push({ op: "set_style", element_id: id, property: "data-mask-path", value: scalePath(el.mask_path, k) });
    el.vfx_effects.forEach((fx, index) => {
      for (const spec of store.s.effects.find((e) => e.id === fx.effect_id)?.params ?? []) {
        const value = fx.params[spec.id];
        if (spec.unit === "px" && typeof value === "number") ops.push({ op: "update_effect_param", element_id: id, effect_index: index, param: spec.id, value: tidy(value * k) });
      }
    });
  }
  return ops;
}

/** The size each composition was laid out for, and the sizes given to it since. */
let origin = { id: "", width: 0, height: 0, sizes: new Set<string>() };

/**
 * The whole layout stays in the frame: its scale is how the size it was made for fits the new one. Measuring from
 * that size, not the last one, brings the layout back unchanged whichever formats came between.
 */
function layoutScale(doc: HfDocument, width: number, height: number): number {
  const key = (w: number, h: number) => `${w}x${h}`;
  if (origin.id !== doc.composition_id || !origin.sizes.has(key(doc.width, doc.height))) {
    origin = { id: doc.composition_id, width: doc.width, height: doc.height, sizes: new Set([key(doc.width, doc.height)]) };
  }
  origin.sizes.add(key(width, height));
  const fit = (w: number, h: number) => Math.min(w / origin.width, h / origin.height);
  return fit(width, height) / fit(doc.width, doc.height);
}

export function resizeComposition(store: Store, width: number, height: number, label: string): Promise<unknown> | void {
  const { doc } = store.s;
  if (!doc || (doc.width === width && doc.height === height)) return;
  return store.patch(resizeOps(store, doc, width, height, layoutScale(doc, width, height)), undefined, `Resize to ${label}`);
}
