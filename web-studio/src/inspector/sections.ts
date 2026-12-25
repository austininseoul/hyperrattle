// Layer sections. `key` describes structure: a section is rebuilt only when it changes.
import { MOTIONS, applyMotion, clearMotion } from "../core/actions";
import { h, icon, numberField, type IconName } from "../core/dom";
import type { HfElement } from "../core/types";
import { rowKeys, transformSpecs } from "../timeline/model";
import type { Channel, Target } from "./anim";
import { check, colorField, iconButton, newKey, num, row, select, textField, type Syncs } from "./fields";

export interface Section {
  title: string;
  key: (el: HfElement) => string | null;
  build: (t: Target, syncs: Syncs) => Node[];
  /** Starts folded: rarely needed. */
  folded?: true;
}

const BLEND_MODES = [
  "normal", "dissolve", "dancing-dissolve", "darken", "multiply", "color-burn", "classic-color-burn", "linear-burn", "darker-color",
  "add", "lighten", "screen", "color-dodge", "classic-color-dodge", "linear-dodge", "lighter-color", "overlay", "soft-light",
  "hard-light", "linear-light", "vivid-light", "pin-light", "hard-mix", "difference", "classic-difference", "exclusion", "subtract",
  "divide", "hue", "saturation", "color", "luminosity", "stencil-alpha", "stencil-luma", "silhouette-alpha", "silhouette-luma",
  "alpha-add", "luminescent-premul",
];
const title = (s: string) => (s ? s[0]!.toUpperCase() + s.slice(1).replaceAll("-", " ") : "None");
const opts = (values: readonly string[]) => values.map((v) => [v, title(v)] as const);
const px = (v: string) => parseFloat(v) || 0;
const visual = (el: HfElement) => el.kind !== "audio" && el.kind !== "camera" && el.kind !== "light";

function transform(t: Target, s: Syncs): Node[] {
  const { store } = t;
  const flat = !visual(t.el);
  const z = () => flat || t.el.is_3d;
  const channel = (c: Channel, label: string, o: { factor?: number; step?: number; min?: number; max?: number; unit?: string; prefix?: string; testid?: string } = {}) => {
    const f = o.factor ?? 1;
    return num(store, s, { label, step: o.step ?? 1, min: o.min, max: o.max, unit: o.unit, prefix: o.prefix, testid: o.testid, precision: 2, get: () => t.read(c) * f, put: (v, key) => t.write([[c, v / f]], key) });
  };
  /** One field with its keyframe diamond; two cells share a row. */
  const cell = (field: Node, key: Node | null) => h("div", { class: "i-cell" }, field, key ?? h("span", { class: "i-key" }));
  const keyed = (c: Channel, name: string, prefix: string, o: Parameters<typeof channel>[2] = {}) =>
    cell(channel(c, name, { ...o, prefix }), t.channelKey(s, name.toLowerCase(), () => [c]));
  const pair = (...cells: Node[]) => h("div", { class: "i-pair" }, ...cells);
  const position = pair(keyed("x", "Position X", "X", { testid: "inspector-x" }), keyed("y", "Position Y", "Y"), ...(z() ? [keyed("z", "Position Z", "Z")] : []));
  if (flat) return [position];
  const size = (p: "width" | "height", label: string) => num(store, s, {
    label, prefix: label[0], min: 0, get: () => t.el.rect[p], put: (v, key) => t.patch({ op: "set_transform", element_id: t.id, [p]: v }, key, "Resize"),
  });
  let linked = Math.abs(t.read("scale_x") - t.read("scale_y")) < 1e-6;
  const scale = (c: "scale_x" | "scale_y", other: "scale_x" | "scale_y", label: string) => num(store, s, {
    label, unit: "%", get: () => t.read(c) * 100,
    put: (v, key) => {
      const values: [Channel, number][] = [[c, v / 100]];
      if (linked) {
        const old = t.read(c);
        values.push([other, Math.abs(old) < 1e-6 ? v / 100 : (t.read(other) * (v / 100)) / old]);
      }
      t.write(values, key);
    },
  });
  const link = iconButton("Link scale axes", "link", () => { linked = !linked; link.setAttribute("aria-pressed", String(linked)); });
  link.setAttribute("aria-pressed", String(linked));
  const anchor = (axis: "x" | "y") => num(store, s, {
    label: `Anchor ${axis.toUpperCase()}`, prefix: axis.toUpperCase(), unit: "%",
    get: () => { const v = t.css(`data-anchor-${axis}`); return v === "" ? 50 : Number(v) * 100; },
    put: (v, key) => t.style(`data-anchor-${axis}`, String(v / 100), key),
  });
  const scaleRow = row("Scale", scale("scale_x", "scale_y", "Scale X"), scale("scale_y", "scale_x", "Scale Y"), link);
  scaleRow.append(t.channelKey(s, "scale", () => ["scale_x", "scale_y"]));
  return [
    position,
    pair(cell(size("width", "Width"), null), cell(size("height", "Height"), null)),
    scaleRow,
    pair(keyed("rotation", "Rotation", "Rotate", { unit: "°" }), keyed("opacity", "Opacity", "Opacity", { factor: 100, min: 0, max: 100, unit: "%" })),
    ...(t.el.is_3d ? [pair(keyed("rotation_x", "Rotation X", "Tilt X", { unit: "°" }), keyed("rotation_y", "Rotation Y", "Tilt Y", { unit: "°" }))] : []),
    row("Anchor", anchor("x"), anchor("y")),
  ];
}

/** Seconds an added in or out animation takes; kept between layers. */
let motionLength = 0.5;
function motion(t: Target, s: Syncs): Node[] {
  const length = numberField({ label: "Animation length", value: motionLength, step: 0.05, min: 0.05, max: 10, precision: 2, unit: "s", onInput: (v) => { motionLength = v; } });
  const clear = h("button", { class: "btn", type: "button", title: "Remove all position, scale, rotation and opacity keyframes", onclick: () => clearMotion(t.store, t.el) }, "Clear animation");
  const sync = () => { clear.disabled = !transformSpecs(t.el).some((spec) => rowKeys(t.el, spec).length); };
  sync();
  s.push(sync);
  return [
    h("div", { class: "i-pills" }, ...MOTIONS.map(({ id, label }) =>
      h("button", { class: "pill", type: "button", "data-motion": id, title: `${label} at the ${id === "fade-out" ? "end" : "start"} of the layer, as editable keyframes`, onclick: () => void applyMotion(t.store, id, motionLength) }, label))),
    row("Length", length.el, clear),
  ];
}

function timing(t: Target, s: Syncs): Node[] {
  const field = (p: "start" | "duration", label: string) => num(t.store, s, {
    label, unit: "s", step: 0.02, precision: 3, min: p === "duration" ? 0.001 : 0, get: () => t.el[p],
    put: (v, key) => t.patch({ op: "set_timing", element_id: t.id, [p]: v }, key, "Timing"),
  });
  return [
    row("Start", field("start", "Start")),
    row("Duration", field("duration", "Duration")),
    row("Rate", num(t.store, s, { label: "Playback rate", unit: "×", step: 0.01, min: 0.01, get: () => t.el.playback_rate, put: (v, key) => t.style("data-playback-rate", String(v), key) })),
  ];
}

const WEIGHTS = [
  ["100", "Thin"], ["200", "Extra light"], ["300", "Light"], ["400", "Regular"], ["500", "Medium"], ["600", "Semibold"], ["700", "Bold"], ["800", "Extra bold"], ["900", "Black"],
] as const;

function text(t: Target, s: Syncs): Node[] {
  const content = textField(s, {
    label: "Text content", area: true, live: true, get: () => t.el.text ?? "",
    put: (v, key) => t.patch({ op: "set_text", element_id: t.id, text: v }, key, "Edit text"),
  });
  const family = () => (t.el.style.font_family ?? "").split(",")[0]!.replace(/["']/g, "").trim();
  const px1 = (label: string, prop: string, fallback: () => number, min?: number) => num(t.store, s, {
    label, unit: "px", min, get: () => (t.css(prop) ? px(t.css(prop)) : fallback()), put: (v, key) => t.style(prop, `${v}px`, key),
  });
  const size = () => t.el.style.font_size ?? 16;
  const align = h("div", { class: "seg i-align", role: "group", "aria-label": "Text align" },
    ...([["left", "alignLeft"], ["center", "alignCenter"], ["right", "alignRight"], ["justify", "alignJustify"]] as [string, IconName][]).map(([v, glyph]) => {
      const b = h("button", { type: "button", title: `Align ${v}`, "aria-label": `Align ${v}`, onclick: () => t.style("text-align", v) }, icon(glyph, 14));
      const sync = () => b.setAttribute("aria-pressed", String((t.el.style.text_align ?? "left") === v));
      sync();
      s.push(sync);
      return b;
    }));
  return [
    content,
    row("Font", select(s, "Font family", [["", "Default"], ["Inter", "Inter"], ["JetBrains Mono", "JetBrains Mono"]], family,
      (v) => t.style("font-family", v.includes(" ") ? `"${v}"` : v))),
    row("Size", px1("Font size", "font-size", size, 1),
      select(s, "Font weight", WEIGHTS, () => String(t.el.style.font_weight ?? 400), (v) => t.style("font-weight", v))),
    row("Color", colorField(s, { label: "Text color", get: () => t.el.style.color ?? "", put: (v, key) => t.style("color", v, key) })),
    row("Align", align),
    row("Line height", textField(s, { label: "Line height", mono: true, placeholder: "normal", get: () => t.css("line-height"), put: (v) => t.style("line-height", v) })),
    row("Tracking", px1("Letter spacing", "letter-spacing", () => 0)),
  ];
}

/** Splits a CSS value at top-level spaces, so `rgba(0, 0, 0, .5)` stays one token. */
const tokens = (v: string): string[] => v.match(/(?:[^\s(]+(?:\((?:[^()]|\([^()]*\))*\))?)/g) ?? [];

function fill(t: Target, s: Syncs): Node[] {
  const border = () => {
    const parts = tokens(t.css("border"));
    const width = parts.find((p) => /^[\d.]/.test(p)) ?? t.css("border-width");
    const style = parts.find((p) => /^(none|solid|dashed|dotted|double)$/.test(p)) ?? "solid";
    const color = parts.find((p) => p !== width && p !== style) ?? t.css("border-color");
    return { width: px(width), style, color };
  };
  const setBorder = (width: number, color: string, key: string) => {
    const style = border().style === "none" ? "solid" : border().style;
    t.style("border", `${width}px ${style} ${color || "#ffffff"}`, key);
  };
  return [
    row("Background", colorField(s, { label: "Background color", get: () => t.el.style.background ?? "", put: (v, key) => t.style("background", v, key) })),
    row("Border", num(t.store, s, { label: "Border width", unit: "px", min: 0, get: () => border().width, put: (v, key) => setBorder(v, border().color, key) })),
    row("Border color", colorField(s, { label: "Border color", get: () => border().color, put: (v, key) => setBorder(border().width || 1, v, key) })),
    row("Radius", num(t.store, s, { label: "Corner radius", unit: "px", min: 0, get: () => t.el.style.border_radius ?? px(t.css("border-radius")), put: (v, key) => t.style("border-radius", `${v}px`, key) })),
  ];
}

/** First box-shadow only; further layers and `inset`/spread are carried through unchanged. */
function shadow(t: Target, s: Syncs): Node[] {
  const layers = () => t.css("box-shadow").split(/,(?![^(]*\))/).map((l) => l.trim()).filter((l) => l && l !== "none");
  const parse = () => {
    const parts = tokens(layers()[0] ?? "");
    const lengths = parts.filter((p) => /^-?[\d.]/.test(p)).map(px);
    return {
      x: lengths[0] ?? 0, y: lengths[1] ?? 0, blur: lengths[2] ?? 0, spread: lengths[3],
      inset: parts.includes("inset"), color: parts.find((p) => p !== "inset" && !/^-?[\d.]/.test(p)) ?? "",
    };
  };
  const put = (change: Partial<ReturnType<typeof parse>>, key: string) => {
    const v = { ...parse(), ...change };
    const first = [v.inset ? "inset" : "", `${v.x}px`, `${v.y}px`, `${v.blur}px`, v.spread === undefined ? "" : `${v.spread}px`, v.color || "rgba(0, 0, 0, 0.5)"]
      .filter(Boolean).join(" ");
    t.style("box-shadow", [first, ...layers().slice(1)].join(", "), key);
  };
  const field = (p: "x" | "y" | "blur", label: string) =>
    num(t.store, s, { label, unit: "px", min: p === "blur" ? 0 : undefined, get: () => parse()[p], put: (v, key) => put({ [p]: v }, key) });
  return [
    row("Offset", field("x", "Shadow offset X"), field("y", "Shadow offset Y")),
    row("Blur", field("blur", "Shadow blur")),
    row("Color", colorField(s, { label: "Shadow color", get: () => parse().color, put: (v, key) => put({ color: v }, key) }),
      iconButton("Remove shadow", "close", () => t.style("box-shadow", ""))),
  ];
}

const K = 0.5522847498;
function maskPath(shape: "rect" | "ellipse", w: number, h: number): string {
  if (shape === "rect") return `M 0 0 L ${w} 0 L ${w} ${h} L 0 ${h} Z`;
  const rx = w / 2, ry = h / 2, f = (v: number) => Number(v.toFixed(2));
  const [a, b, c, d] = [f(rx * (1 - K)), f(rx * (1 + K)), f(ry * (1 - K)), f(ry * (1 + K))];
  return `M ${rx} 0 C ${b} 0 ${w} ${c} ${w} ${ry} C ${w} ${d} ${b} ${h} ${rx} ${h} C ${a} ${h} 0 ${d} 0 ${ry} C 0 ${c} ${a} 0 ${rx} 0 Z`;
}

function compositing(t: Target, s: Syncs): Node[] {
  const path = () => t.el.mask_path ?? "";
  const shape = () => {
    const p = path(), { width, height } = t.el.rect;
    if (!p) return "";
    return p === maskPath("rect", width, height) ? "rect" : p === maskPath("ellipse", width, height) ? "ellipse" : "custom";
  };
  return [
    row("Blend", select(s, "Blend mode", opts(BLEND_MODES), () => t.el.style.blend_mode ?? "normal",
      (v) => t.patch({ op: "set_blend_mode", element_id: t.id, blend_mode: v }, undefined, "Blend mode"))),
    row("Track matte", select(s, "Track matte", opts(["", "alpha", "alpha-inverted", "luma", "luma-inverted"]), () => t.el.track_matte ?? "",
      (v) => t.style("data-track-matte", v))),
    row("Mask", select(s, "Mask preset", [["", "None"], ["rect", "Rectangle"], ["ellipse", "Ellipse"], ["custom", "Custom path"]], shape, (v) => {
      if (v === "rect" || v === "ellipse") t.style("data-mask-path", maskPath(v, t.el.rect.width, t.el.rect.height));
      else if (v === "") t.style("data-mask-path", "");
    })),
    row("Path", textField(s, { label: "Mask SVG path", mono: true, placeholder: "M 0 0 L …", get: path, put: (v) => t.style("data-mask-path", v.trim()) })),
    row("Mask mode", select(s, "Mask mode", opts(["add", "subtract", "intersect", "lighten", "darken", "difference", "none"]),
      () => t.el.mask_mode ?? "add", (v) => t.style("data-mask-mode", v))),
  ];
}

function threeD(t: Target, s: Syncs): Node[] {
  // Shadow flags write "false" explicitly: removing the attribute would restore the engine default.
  const toggle = (label: string, attr: string, off: string, get: () => boolean) =>
    row(label, check(s, label, get, (v) => t.style(attr, v ? "true" : off)));
  return [
    toggle("3D layer", "data-3d", "", () => t.el.is_3d),
    toggle("Casts shadows", "data-casts-shadows", "false", () => t.el.casts_shadows),
    toggle("Accepts shadows", "data-accepts-shadows", "false", () => t.el.accepts_shadows),
  ];
}

/** Empty removes the attribute, leaving the engine default. */
function attr(t: Target, s: Syncs, label: string, name: string): Node {
  return row(label, textField(s, {
    label, mono: true, placeholder: "Default", get: () => t.css(name),
    put: (v) => { if (v.trim() === "" || Number.isFinite(Number(v))) t.style(name, v.trim()); },
  }));
}
const camera = (t: Target, s: Syncs): Node[] => [attr(t, s, "Zoom", "data-zoom")];
const light = (t: Target, s: Syncs): Node[] => [
  row("Type", select(s, "Light type", [["", "Default"], ...opts(["parallel", "spot", "point", "ambient"])], () => t.css("data-light-type"), (v) => t.style("data-light-type", v))),
  attr(t, s, "Intensity", "data-intensity"),
  row("Color", colorField(s, { label: "Light color", get: () => t.css("data-light-color"), put: (v, key) => t.style("data-light-color", v, key) })),
  attr(t, s, "Cone angle", "data-cone-angle"),
  attr(t, s, "Shadow dark", "data-shadow-darkness"),
  attr(t, s, "Shadow soft", "data-shadow-diffusion"),
];

function expressions(t: Target, s: Syncs): Node[] {
  return ["position", "scale", "rotation", "opacity"].map((p) => {
    const put = (v: string) => t.patch({ op: "set_expression", element_id: t.id, property: p, expression: v.trim() || null }, newKey(), `Expression ${p}`);
    const input = textField(s, { label: `${title(p)} expression`, mono: true, get: () => t.el.expressions[p] ?? "", put });
    const menu = h("select", { class: "select i-insert", "aria-label": `Insert into ${p} expression`, title: "Insert expression" },
      h("option", { value: "" }, "+"), ...["wiggle(2,30)", "loopOut()", "time*90"].map((v) => h("option", { value: v }, v)));
    menu.addEventListener("change", () => {
      if (menu.value) put(input.value ? `${input.value} ${menu.value}` : menu.value);
      menu.value = "";
    });
    return row(title(p), input, menu, iconButton(`Clear ${p} expression`, "close", () => { input.value = ""; put(""); }));
  });
}

const TEXT: Section = { title: "Text", key: (el) => (el.kind === "text" ? "" : null), build: text };
const FILL: Section = { title: "Fill and stroke", key: (el) => (visual(el) ? "" : null), build: fill };
const TRANSFORM: Section = { title: "Transform", key: (el) => (el.kind === "audio" ? null : `${el.is_3d}`), build: transform };
const MOTION: Section = { title: "Motion", key: (el) => (visual(el) ? "" : null), build: motion };
const REST: Section[] = [
  { title: "Timing", key: () => "", build: timing },
  { title: "Shadow", key: (el) => (visual(el) ? "" : null), build: shadow, folded: true },
  { title: "Blending and masks", key: (el) => (visual(el) ? "" : null), build: compositing, folded: true },
  { title: "3D", key: (el) => (visual(el) ? "" : null), build: threeD, folded: true },
  { title: "Camera", key: (el) => (el.kind === "camera" ? "" : null), build: camera },
  { title: "Light", key: (el) => (el.kind === "light" ? "" : null), build: light },
  { title: "Expressions", key: (el) => (visual(el) ? "" : null), build: expressions, folded: true },
];

/** What people change most comes first: the words of a text, the fill of a shape, else where it is. */
export function sectionsFor(el: HfElement, effects: Section): Section[] {
  const main = [TRANSFORM, MOTION, effects];
  return el.kind === "shape" ? [FILL, ...main, ...REST] : [TEXT, ...main, FILL, ...REST];
}
