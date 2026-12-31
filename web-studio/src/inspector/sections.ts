// Layer sections. `key` describes structure: a section is rebuilt only when it changes.
import { MOTIONS, activeMotions, applyMotion, clearMotion } from "../core/actions";
import { h, icon, numberField, type IconName } from "../core/dom";
import { eqOf, fadeIn, fadeOut, fromDb, panOf, toDb } from "../core/sound";
import type { HfElement } from "../core/types";
import { rowKeys, transformSpecs } from "../timeline/model";
import { sample, type Channel, type Target } from "./anim";
import { check, colorField, iconButton, newKey, num, prop, row, select, swatches, textField, type Syncs } from "./fields";

export interface Section {
  title: string;
  key: (el: HfElement) => string | null;
  build: (t: Target, syncs: Syncs) => Node[];
  /** Starts folded: rarely needed. */
  folded?: (el: HfElement) => boolean;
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

const words = (t: Target, s: Syncs): Node => textField(s, {
  label: "Text content", area: true, live: true, get: () => t.el.text ?? "",
  put: (v, key) => t.patch({ op: "set_text", element_id: t.id, text: v }, key, "Edit text"),
});

interface ChannelOpts { factor?: number; step?: number; min?: number; max?: number; unit?: string; testid?: string; prefix?: string; glyph?: IconName; precision?: number }
/** A transform value as a field. */
function channel(t: Target, s: Syncs, c: Channel, name: string, o: ChannelOpts = {}): HTMLElement {
  const { factor = 1, ...rest } = o;
  return num(t.store, s, { label: name, precision: 2, ...rest, get: () => t.read(c) * factor, put: (v, key) => t.write([[c, v / factor]], key) });
}
const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;
/** One channel in a row of its own, with its diamond and the way back to `rest`. */
const channelRow = (t: Target, s: Syncs, c: Channel, name: string, rest: number, o: ChannelOpts = {}): HTMLElement =>
  prop(s, name, { key: t.channelKey(s, name.toLowerCase(), () => [c]), changed: () => t.animated(c) || !near(t.read(c), rest), reset: () => t.write([[c, rest]], newKey()) }, channel(t, s, c, name, o));

/** Writes one scale axis; `linked` moves the other in proportion. */
function writeScale(t: Target, c: "scale_x" | "scale_y", v: number, key: string, linked: boolean): void {
  const values: [Channel, number][] = [[c, v]], other = c === "scale_x" ? "scale_y" : "scale_x", old = t.read(c);
  if (linked) values.push([other, Math.abs(old) < 1e-6 ? v : (t.read(other) * v) / old]);
  t.write(values, key);
}

/** What people reach for first: the words, the place, scale, rotation, opacity and one colour. */
function transform(t: Target, s: Syncs): Node[] {
  const place = prop(s, "Position", { key: t.channelKey(s, "position", () => ["x", "y"]) }, channel(t, s, "x", "Position X", { prefix: "X", testid: "inspector-x" }), channel(t, s, "y", "Position Y", { prefix: "Y" }));
  if (!visual(t.el)) return [place, channelRow(t, s, "z", "Depth", 0, { step: 5 })];
  let linked = near(t.read("scale_x"), t.read("scale_y"));
  const scale = (c: "scale_x" | "scale_y", label: string, prefix: string) => num(t.store, s, {
    label, prefix, unit: "%", precision: 1, get: () => t.read(c) * 100, put: (v, key) => writeScale(t, c, v / 100, key, linked),
  });
  const link = iconButton("Link scale axes", "link", () => { linked = !linked; link.setAttribute("aria-pressed", String(linked)); });
  link.setAttribute("aria-pressed", String(linked));
  const scales = prop(s, "Scale", {
    key: t.channelKey(s, "scale", () => ["scale_x", "scale_y"]), changed: () => t.animated("scale_x") || !near(t.read("scale_x"), 1) || !near(t.read("scale_y"), 1),
    reset: () => t.write([["scale_x", 1], ["scale_y", 1]], newKey()),
  }, scale("scale_x", "Scale X", "X"), scale("scale_y", "Scale Y", "Y"));
  scales.querySelector(".i-label")!.append(link);
  const color = t.el.kind === "text"
    ? { label: "Text color", get: () => t.el.style.color ?? "", put: (v: string, key: string) => t.style("color", v, key) }
    : { label: "Fill color", get: () => t.el.style.background ?? "", put: (v: string, key: string) => t.style("background", v, key) };
  return [
    ...(t.el.kind === "text" ? [words(t, s)] : []),
    place, scales,
    channelRow(t, s, "rotation", "Rotation", 0, { glyph: "rotate", unit: "°", precision: 1 }),
    channelRow(t, s, "opacity", "Opacity", 1, { glyph: "opacity", factor: 100, min: 0, max: 100, unit: "%", precision: 0 }),
    ...(["text", "shape"].includes(t.el.kind) ? [row("Color", colorField(s, color)), swatches(s, color)] : []),
  ];
}

function geometry(t: Target, s: Syncs): Node[] {
  const size = (p: "width" | "height", label: string) => num(t.store, s, {
    label, prefix: label[0], min: 0, get: () => t.el.rect[p], put: (v, key) => t.patch({ op: "set_transform", element_id: t.id, [p]: v }, key, "Resize"),
  });
  const anchor = (axis: "x" | "y") => num(t.store, s, {
    label: `Anchor ${axis.toUpperCase()}`, prefix: axis.toUpperCase(), unit: "%",
    get: () => { const v = t.css(`data-anchor-${axis}`); return v === "" ? 50 : Number(v) * 100; },
    put: (v, key) => t.style(`data-anchor-${axis}`, String(v / 100), key),
  });
  return [
    row("Size", size("width", "Width"), size("height", "Height")),
    prop(s, "Anchor", { changed: () => t.css("data-anchor-x") !== "" || t.css("data-anchor-y") !== "", reset: () => { const key = newKey(); t.style("data-anchor-x", "", key); t.style("data-anchor-y", "", key); } }, anchor("x"), anchor("y")),
  ];
}

// ---- sound ----

function sound(t: Target, s: Syncs): Node[] {
  const fps = () => t.store.s.doc?.fps ?? 30, clear = (...names: string[]) => t.patch(names.map((property) => ({ op: "set_style", element_id: t.id, property, value: "" })), undefined, "Reset");
  const gain = () => { const v = sample(t.el.keyframes, "volume", t.store.s.time); return typeof v === "number" ? v : t.el.volume; };
  const level = num(t.store, s, {
    label: "Level", glyph: "volume", unit: "dB", step: 0.1, min: -60, max: 12, precision: 1, fixed: true, testid: "inspector-level", get: () => Math.max(-60, toDb(gain())),
    put: (v, key) => { const g = Number(fromDb(v <= -60 ? -80 : v).toFixed(5)); if (t.animated("volume")) t.patch(t.keyOp("volume", g), key, "Level"); else t.style("data-volume", String(g), key); },
  });
  const fade = (name: "data-fade-in" | "data-fade-out", label: string, glyph: IconName, get: () => number) => num(t.store, s, {
    label, glyph, unit: "fr", step: 0.25, min: 0, max: Math.round(t.el.duration * fps()), precision: 0, get: () => Math.round(get() * fps()),
    put: (v, key) => t.style(name, v ? String(Number((v / fps()).toFixed(5))) : "", key),
  });
  return [
    prop(s, "Level", { key: t.keyButton(s, "level", () => ["volume"], gain, (_, v) => ({ op: "set_style", element_id: t.id, property: "data-volume", value: String(v) })), changed: () => t.animated("volume") || !near(t.el.volume, 1), reset: () => t.patch([
      ...t.el.keyframes.filter((k) => k.property === "volume").map((k) => ({ op: "remove_keyframe" as const, element_id: t.id, property: "volume", time: k.time })), { op: "set_style", element_id: t.id, property: "data-volume", value: "1" }], undefined, "Reset level") }, level),
    prop(s, "Fade in, out", { changed: () => fadeIn(t.el) + fadeOut(t.el) > 0, reset: () => clear("data-fade-in", "data-fade-out") },
      fade("data-fade-in", "Fade in", "fadeIn", () => fadeIn(t.el)), fade("data-fade-out", "Fade out", "fadeOut", () => fadeOut(t.el))),
    prop(s, "Pan", { changed: () => panOf(t.el) !== 0, reset: () => clear("data-pan") },
      num(t.store, s, { label: "Pan", glyph: "pan", min: -100, max: 100, precision: 0, get: () => panOf(t.el) * 100, put: (v, key) => t.style("data-pan", v ? String(v / 100) : "", key) })),
    ...(eqOf(t.el) ? [equaliser(t, s, clear)] : []),
  ].flat();
}
function equaliser(t: Target, s: Syncs, clear: (name: string) => void): Node[] {
  const now = () => eqOf(t.el) ?? [0, 0, 0];
  const bands = (["Low", "Mid", "High"] as const).map((name, i) => prop(s, `${name} (${["180 Hz", "1.2 kHz", "5 kHz"][i]})`, { changed: () => now()[i] !== 0, reset: () => band(i, 0, newKey()) },
    num(t.store, s, { label: `${name} gain`, unit: "dB", step: 0.1, min: -24, max: 24, precision: 1, fixed: true, get: () => now()[i]!, put: (v, key) => band(i, v, key) })));
  const band = (i: number, v: number, key: string) => { const next = [...now()]; next[i] = v; t.style("data-eq", next.join(","), key); };
  return [h("div", { class: "i-sub" }, h("span", null, "EQ"), iconButton("Remove EQ", "close", () => clear("data-eq"))), ...bands];
}
const speedRow = (t: Target, s: Syncs): Node => prop(s, "Speed", { changed: () => t.css("data-playback-rate") !== "", reset: () => t.style("data-playback-rate", "") },
  num(t.store, s, { label: "Speed", glyph: "speed", unit: "%", step: 1, min: 10, max: 800, precision: 0, get: () => t.el.playback_rate * 100, put: (v, key) => t.style("data-playback-rate", String(v / 100), key) }));

/** Seconds an added in or out animation takes; kept between layers. */
let motionLength = 0.5;
function motion(t: Target, s: Syncs): Node[] {
  const length = numberField({ label: "Animation length", value: motionLength, step: 0.05, min: 0.05, max: 10, precision: 2, prefix: "Length", unit: "s", onInput: (v) => { motionLength = v; } });
  const clear = h("button", { class: "tbtn", type: "button", "aria-label": "Clear animation", title: "Remove all position, scale, rotation and opacity keyframes", onclick: () => clearMotion(t.store, t.el) }, "Clear");
  const sync = () => { clear.disabled = !transformSpecs(t.el).some((spec) => rowKeys(t.el, spec).length); };
  sync();
  s.push(sync);
  const pills = MOTIONS.map(({ id, label }) =>
    h("button", { class: "pill", type: "button", "data-motion": id, title: `${label} at the ${id === "fade-out" ? "end" : "start"} of the layer, as editable keyframes`, onclick: () => void applyMotion(t.store, id, motionLength) }, label));
  const paint = () => { const on = activeMotions(t.el); for (const p of pills) p.setAttribute("aria-pressed", String(on.has(p.dataset.motion as (typeof MOTIONS)[number]["id"]))); };
  paint();
  s.push(paint);
  return [h("div", { class: "i-motion" }, length.el, clear), h("div", { class: "i-pills" }, ...pills)];
}

function timing(t: Target, s: Syncs): Node[] {
  const field = (p: "start" | "duration", label: string) => num(t.store, s, {
    label, unit: "s", step: 0.02, precision: 3, min: p === "duration" ? 0.001 : 0, get: () => t.el[p],
    put: (v, key) => t.patch({ op: "set_timing", element_id: t.id, [p]: v }, key, "Timing"),
  });
  return [row("Start, length", field("start", "Start"), field("duration", "Duration")), ...(["audio", "video"].includes(t.el.kind) ? [speedRow(t, s)] : [])];
}

const WEIGHTS = [
  ["100", "Thin"], ["200", "Extra light"], ["300", "Light"], ["400", "Regular"], ["500", "Medium"], ["600", "Semibold"], ["700", "Bold"], ["800", "Extra bold"], ["900", "Black"],
] as const;

function text(t: Target, s: Syncs): Node[] {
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
    row("Font", select(s, "Font family", [["", "Default"], ["Inter", "Inter"], ["JetBrains Mono", "JetBrains Mono"]], family,
      (v) => t.style("font-family", v.includes(" ") ? `"${v}"` : v))),
    row("Size", px1("Font size", "font-size", size, 1),
      select(s, "Font weight", WEIGHTS, () => String(t.el.style.font_weight ?? 400), (v) => t.style("font-weight", v))),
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
    // A shape's background is its fill, which the quick controls already show.
    t.el.kind === "shape" ? null : row("Background", colorField(s, { label: "Background color", get: () => t.el.style.background ?? "", put: (v, key) => t.style("background", v, key) })),
    row("Border", num(t.store, s, { label: "Border width", unit: "px", min: 0, get: () => border().width, put: (v, key) => setBorder(v, border().color, key) })),
    row("Border color", colorField(s, { label: "Border color", get: () => border().color, put: (v, key) => setBorder(border().width || 1, v, key) })),
    row("Radius", num(t.store, s, { label: "Corner radius", unit: "px", min: 0, get: () => t.el.style.border_radius ?? px(t.css("border-radius")), put: (v, key) => t.style("border-radius", `${v}px`, key) })),
  ].filter((n) => n !== null);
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
    ...(t.el.is_3d ? [
      channelRow(t, s, "z", "Depth", 0, { step: 5 }),
      channelRow(t, s, "rotation_x", "Tilt X", 0, { unit: "°" }),
      channelRow(t, s, "rotation_y", "Tilt Y", 0, { unit: "°" }),
    ] : []),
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

const folded = () => true;
const SOUND: Section = { title: "Sound", key: (el) => (el.kind === "audio" ? (eqOf(el) ? "eq" : "") : null), build: sound };
const TRANSFORM: Section = { title: "Transform", key: (el) => (el.kind === "audio" ? null : ""), build: transform };
const MOTION: Section = { title: "Motion", key: (el) => (visual(el) ? "" : null), build: motion };
const REST: Section[] = [
  { title: "Text", key: (el) => (el.kind === "text" ? "" : null), build: text },
  { title: "Camera", key: (el) => (el.kind === "camera" ? "" : null), build: camera },
  { title: "Light", key: (el) => (el.kind === "light" ? "" : null), build: light },
  { title: "Size and anchor", key: (el) => (visual(el) ? "" : null), build: geometry, folded },
  { title: "Fill and stroke", key: (el) => (visual(el) ? "" : null), build: fill, folded },
  { title: "Shadow", key: (el) => (visual(el) ? "" : null), build: shadow, folded },
  { title: "3D", key: (el) => (visual(el) ? `${el.is_3d}` : null), build: threeD, folded },
  { title: "Blending and masks", key: (el) => (visual(el) ? "" : null), build: compositing, folded },
  { title: "Timing", key: () => "", build: timing, folded },
  { title: "Expressions", key: (el) => (visual(el) ? "" : null), build: expressions, folded },
];

/** Sound, or place and motion, first; everything else waits in folded sections below. */
export const sectionsFor = (effects: Section): Section[] => [SOUND, TRANSFORM, MOTION, effects, ...REST];
