// Ready-made layers. Sizes follow the composition, so they fit 16:9, 9:16 and 4K alike.
import { addLayers, isLightUnder, type LayerSpec } from "../core/actions";
import type { IconName } from "../core/dom";
import type { Store } from "../core/store";
import type { HfDocument } from "../core/types";
import type { Box } from "../viewport/geometry";

export type TemplateId = "heading" | "subtitle" | "caption" | "badge" | "rectangle" | "card" | "circle" | "bar" | "adjustment";
export interface Template {
  id: TemplateId;
  name: string;
  icon: IconName;
  /** Back layer first. */
  make(store: Store, doc: HfDocument): LayerSpec[];
}

const INK = "#16181d", PAPER = "#f4f5f7", BRAND = "#335cff";
const unit = (doc: HfDocument) => Math.min(doc.width, doc.height) / 1080;

function centered(doc: HfDocument, width: number, height: number, cy = 0.5): Box {
  const left = (doc.width - width) / 2, top = doc.height * cy - height / 2;
  return { left, top, right: left + width, bottom: top + height };
}
/** One centred line. Its box is one line high, because text starts at the top of its box. */
function line(doc: HfDocument, o: { name: string; text: string; size: number; weight: number; width: number; cy: number; color: (box: Box) => string }): LayerSpec {
  const size = Math.round(o.size * unit(doc)), box = centered(doc, o.width, Math.round(size * 1.2), o.cy);
  return {
    name: o.name, kind: "text", text: o.text, box,
    css: `font-family:Inter;font-size:${size}px;font-weight:${o.weight};color:${o.color(box)};text-align:center;line-height:1.2;`,
  };
}
const shape = (name: string, box: Box, css: string): LayerSpec => ({ name, kind: "shape", box, css });
const contrast = (store: Store) => (box: Box) => (isLightUnder(store, box) ? INK : PAPER);
const box = (doc: HfDocument, width: number, height: number) => centered(doc, Math.round(width * unit(doc)), Math.round(height * unit(doc)));

export const TEMPLATES: readonly Template[] = [
  { id: "heading", name: "Heading", icon: "text", make: (s, d) => [line(d, { name: "Heading", text: "Your heading", size: 120, weight: 600, width: d.width * 0.86, cy: 0.45, color: contrast(s) })] },
  { id: "subtitle", name: "Subtitle", icon: "text", make: (s, d) => [line(d, { name: "Subtitle", text: "Add a subtitle", size: 52, weight: 400, width: d.width * 0.8, cy: 0.58, color: contrast(s) })] },
  {
    id: "caption", name: "Caption Pill", icon: "text",
    make: (_, d) => {
      const u = unit(d), width = Math.min(760 * u, d.width * 0.86);
      return [
        shape("Caption background", centered(d, width, 100 * u, 0.82), `background:#101114;border-radius:${Math.round(50 * u)}px;`),
        line(d, { name: "Caption", text: "Your caption here", size: 46, weight: 600, width: width - 60 * u, cy: 0.82, color: () => PAPER }),
      ];
    },
  },
  {
    id: "badge", name: "Badge", icon: "card",
    make: (_, d) => {
      const u = unit(d), width = 200 * u;
      return [
        shape("Badge background", centered(d, width, 68 * u, 0.2), `background:${BRAND};border-radius:${Math.round(34 * u)}px;`),
        line(d, { name: "Badge", text: "NEW", size: 32, weight: 600, width: width - 20 * u, cy: 0.2, color: () => "#ffffff" }),
      ];
    },
  },
  { id: "rectangle", name: "Rectangle", icon: "rect", make: (_, d) => [shape("Rectangle", box(d, 560, 360), `background:${BRAND};`)] },
  { id: "card", name: "Rounded Card", icon: "card", make: (s, d) => { const b = box(d, 720, 440); return [shape("Card", b, `background:${contrast(s)(b)};border-radius:${Math.round(32 * unit(d))}px;`)]; } },
  { id: "circle", name: "Circle", icon: "circle", make: (_, d) => { const b = box(d, 360, 360); return [shape("Circle", b, `background:${BRAND};border-radius:${(b.right - b.left) / 2}px;`)]; } },
  { id: "bar", name: "Accent Bar", icon: "bar", make: (_, d) => { const u = unit(d); return [shape("Accent bar", centered(d, 320 * u, 12 * u, 0.66), `background:${BRAND};border-radius:${Math.round(6 * u)}px;`)]; } },
  { id: "adjustment", name: "Adjustment Layer", icon: "compare", make: (_, d) => [{ name: "Adjustment", kind: "adjustment", box: { left: 0, top: 0, right: d.width, bottom: d.height }, css: "" }] },
];

export async function insertTemplate(store: Store, template: Template): Promise<void> {
  const { doc } = store.s;
  if (!doc || !(await addLayers(store, template.name, template.make(store, doc)))) return;
  if (template.id === "adjustment") {
    store.set({ rail: "effects", railOpen: true });
    store.hint("Effects on an adjustment layer change every layer below it");
  } else store.set({ inspect: store.s.inspect + 1 });
}
