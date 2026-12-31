// Pure row, keyframe, snapping and timing logic. No DOM layout, no drawing.
import { easingPoints, flag, type Store } from "../core/store";
import { notesOf, tracksOf, type Track } from "../core/tracks";
import type { HfDocument, HfElement, HfKeyframe, PatchOp } from "../core/types";

export const ROW = 25;
export const RULER = 27;
export const PAD = 10;

export const kebab = (s: string): string => s.trim().toLowerCase().replace(/[\s_]+/g, "-");

export interface PropSpec {
  /** Keyframe properties shown on this row; the first is written when none is keyed yet. */
  props: string[];
  label: string;
  /** Engine value times this is the displayed value. */
  factor: number;
  unit: string;
  step: number;
  min?: number;
  max?: number;
}
type RowKind =
  | { type: "track"; key: string; track: Track }
  /** The bar between pictures and sounds. */
  | { type: "gap"; key: string }
  | { type: "group"; key: string; el: HfElement; label: string; open: boolean }
  | { type: "effect"; key: string; el: HfElement; fx: number }
  | { type: "mask"; key: string; el: HfElement }
  | { type: "prop"; key: string; el: HfElement; spec: PropSpec; depth: number };
/** `top` counts from the first row, without the ruler. */
export type Row = RowKind & { top: number; height: number };
export type PropRow = Extract<Row, { type: "prop" }>;

export type Reveal = "position" | "scale" | "rotation" | "opacity" | "animated";
export interface View {
  open: Set<string>;
  /** Group rows are open unless listed. */
  closed: Set<string>;
  reveal: Map<string, Reveal>;
  /** Selected keyframes, see `keyId`. */
  keys: Set<string>;
  /** Property row the graph is limited to. */
  focus: string | null;
  /** Pixels per second. */
  pps: number;
  scrollX: number;
  scrollY: number;
  /** Live clip geometry during a drag, ahead of the engine. */
  clips: Map<string, Clip>;
  /** Seconds the selected keys are displaced by during a drag. */
  keyShift: number;
  /** Where the clip or file being dragged would land. */
  drop: { key: string; start: number; duration: number; free: boolean } | null;
}
export interface Clip { start: number; duration: number; shift: number }

const P = (props: string[], label: string, factor = 1, unit = "", step = 1, min?: number, max?: number): PropSpec =>
  ({ props, label, factor, unit, step, ...(min === undefined ? {} : { min }), ...(max === undefined ? {} : { max }) });
const REVEAL: Record<Reveal, string[]> = {
  position: ["x", "y", "z"], scale: ["scale"], rotation: ["rotation", "rotation_x", "rotation_y"], opacity: ["opacity"], animated: [],
};

export function transformSpecs(el: HfElement): PropSpec[] {
  if (el.kind === "audio") return [P(["volume"], "Level", 100, "%", 1, 0, 400)];
  const out = [P(["x"], "Position X"), P(["y"], "Position Y")];
  if (el.is_3d) out.push(P(["z"], "Position Z"));
  out.push(P(["scale", "scale_x", "scale_y"], "Scale", 100, "%", 0.5));
  if (el.is_3d) out.push(P(["rotation_x"], "X Rotation", 1, "°", 0.5), P(["rotation_y"], "Y Rotation", 1, "°", 0.5));
  out.push(P(["rotation"], "Rotation", 1, "°", 0.5), P(["opacity"], "Opacity", 100, "%", 0.5, 0, 100));
  return out;
}
function effectSpecs(el: HfElement, i: number): PropSpec[] {
  const prefix = `vfx.${i}.`;
  const names = new Set(el.keyframes.filter((k) => k.property.startsWith(prefix)).map((k) => k.property));
  return [...names].map((p) => P([p], p.slice(prefix.length).replace(/[_-]+/g, " "), 1, "", 0.5));
}
export const rowKeys = (el: HfElement, spec: PropSpec): HfKeyframe[] => el.keyframes.filter((k) => spec.props.includes(k.property));

const HEIGHT: Record<Track["role"], number> = { graphics: 39, camera: 50, sync: 38, voice: 44, sfx: 33, music: 40 };
export const GAP = 9;

/** Front track first, sounds last. The keyframe rows of an opened clip follow its track. */
export function buildRows(doc: HfDocument | null, view: View): Row[] {
  const rows: Row[] = [], tracks = tracksOf(doc);
  let top = 0;
  const push = (row: RowKind, height = ROW) => { rows.push({ ...row, top, height }); top += height; };
  // A composition of many single layers keeps them all in reach.
  const dense = tracks.length > 12;
  tracks.forEach((track, i) => {
    if (track.audio && !tracks[i - 1]?.audio && i > 0) push({ type: "gap", key: "#gap" }, GAP);
    push({ type: "track", key: track.key, track }, dense && track.role === "graphics" ? 30 : HEIGHT[track.role]);
    for (const el of track.clips) if (view.open.has(el.id)) details(el, view, push);
  });
  return rows;
}
function details(el: HfElement, view: View, push: (row: RowKind) => void): void {
  const id = el.id, prop = (spec: PropSpec, depth: number) => push({ type: "prop", key: `${id}/${spec.props[0]}`, el, spec, depth });
  const mode = view.reveal.get(id);
  if (mode) {
    const all = [...transformSpecs(el), ...el.vfx_effects.flatMap((_, f) => effectSpecs(el, f))];
    for (const s of all) if (mode === "animated" ? rowKeys(el, s).length > 0 : REVEAL[mode].includes(s.props[0]!)) prop(s, 1);
    return;
  }
  const group = (name: string, label: string): boolean => {
    const key = `${id}/#${name}`, isOpen = !view.closed.has(key);
    push({ type: "group", key, el, label, open: isOpen });
    return isOpen;
  };
  if (group("transform", `${el.name || id}: Transform`)) for (const s of transformSpecs(el)) prop(s, 2);
  if (el.vfx_effects.length && group("effects", "Effects")) {
    el.vfx_effects.forEach((_, f) => {
      push({ type: "effect", key: `${id}/#fx${f}`, el, fx: f });
      for (const s of effectSpecs(el, f)) prop(s, 3);
    });
  }
  if (el.mask_path && group("masks", "Masks")) push({ type: "mask", key: `${id}/#mask`, el });
}

// ---- values ----

const bez = (a: number, b: number, t: number): number => { const u = 1 - t; return 3 * u * u * t * a + 3 * u * t * t * b + t * t * t; };
/** Eased progress for linear progress `p`. */
export function ease(easing: string, p: number): number {
  const c = easingPoints(easing);
  if (!c) return p >= 1 ? 1 : 0;
  if (p <= 0 || p >= 1) return p <= 0 ? 0 : 1;
  if (c[0] === c[1] && c[2] === c[3]) return p;
  let lo = 0, hi = 1;
  for (let i = 0; i < 24; i++) {
    const m = (lo + hi) / 2;
    if (bez(c[0], c[2], m) < p) lo = m; else hi = m;
  }
  return bez(c[1], c[3], (lo + hi) / 2);
}
export const keysOf = (el: HfElement, prop: string): HfKeyframe[] =>
  el.keyframes.filter((k) => k.property === prop).sort((a, b) => a.time - b.time);

/** `keys` sorted by time and non-empty. */
export function sample(keys: HfKeyframe[], time: number): number | number[] {
  const first = keys[0]!, last = keys[keys.length - 1]!;
  if (time <= first.time) return first.value;
  if (time >= last.time) return last.value;
  let i = 0;
  while (keys[i + 1]!.time <= time) i++;
  const a = keys[i]!, b = keys[i + 1]!;
  const e = ease(a.easing, (time - a.time) / (b.time - a.time));
  if (typeof a.value === "number" && typeof b.value === "number") return a.value + (b.value - a.value) * e;
  if (Array.isArray(a.value) && Array.isArray(b.value)) {
    const bv = b.value;
    return a.value.map((v, n) => v + ((bv[n] ?? v) - v) * e);
  }
  return a.value;
}
function baseValue(el: HfElement, prop: string): number | number[] {
  switch (prop) {
    case "x": return el.rect.x;
    case "y": return el.rect.y;
    case "z": return el.pos_z;
    case "scale": case "scale_x": return el.style.scale_x ?? 1;
    case "scale_y": return el.style.scale_y ?? 1;
    case "rotation": return el.style.rotation ?? el.rot_xyz[2];
    case "rotation_x": return el.rot_xyz[0];
    case "rotation_y": return el.rot_xyz[1];
    case "opacity": return el.style.opacity ?? 1;
    case "volume": return el.volume;
  }
  const m = /^vfx\.(\d+)\.(.+)$/.exec(prop);
  const v = m ? el.vfx_effects[Number(m[1])]?.params[m[2]!] : undefined;
  return typeof v === "number" || (Array.isArray(v) && v.every((n) => typeof n === "number")) ? (v as number | number[]) : 0;
}
export function valueAt(el: HfElement, prop: string, time: number): number | number[] {
  const keys = keysOf(el, prop);
  return keys.length ? sample(keys, time) : baseValue(el, prop);
}
const keyedProps = (el: HfElement, spec: PropSpec): string[] => spec.props.filter((p) => el.keyframes.some((k) => k.property === p));
export const rowValue = (el: HfElement, spec: PropSpec, time: number): number | number[] =>
  valueAt(el, keyedProps(el, spec)[0] ?? spec.props[0]!, time);

// ---- edits ----

export const round = (n: number): number => Math.round(n * 1e6) / 1e6;
export const quantize = (t: number, fps: number): number => round(Math.round(t * fps) / fps);
export const sameTime = (a: number, b: number, fps: number): boolean => Math.abs(a - b) < 0.5 / fps;
const attr = (el: HfElement, property: string, value: string): PatchOp => ({ op: "set_style", element_id: el.id, property, value });
export const setFlag = (el: HfElement, name: string): PatchOp => attr(el, name, flag(el, name) ? "" : "true");
export const setAttr = attr;
export const setEffects = (el: HfElement, effects: HfElement["vfx_effects"]): PatchOp => attr(el, "data-vfx", JSON.stringify(effects));

export function staticOps(el: HfElement, prop: string, value: number | number[]): PatchOp[] {
  const id = el.id;
  if (typeof value === "number") {
    switch (prop) {
      case "x": return [{ op: "set_transform", element_id: id, x: value }];
      case "y": return [{ op: "set_transform", element_id: id, y: value }];
      case "scale": {
        const sx = el.style.scale_x ?? 1, sy = el.style.scale_y ?? 1;
        return [{ op: "set_transform", element_id: id, scale_x: value, scale_y: sx ? round((value * sy) / sx) : value }];
      }
      case "scale_x": return [{ op: "set_transform", element_id: id, scale_x: value }];
      case "scale_y": return [{ op: "set_transform", element_id: id, scale_y: value }];
      case "rotation": return [{ op: "set_transform", element_id: id, rotation: value }];
      case "opacity": return [{ op: "set_transform", element_id: id, opacity: value }];
      case "z": return [attr(el, "data-pos-z", String(value))];
      case "volume": return [attr(el, "data-volume", String(value))];
      case "rotation_x": return [attr(el, "data-rot-x", String(value))];
      case "rotation_y": return [attr(el, "data-rot-y", String(value))];
    }
  }
  const m = /^vfx\.(\d+)\.(.+)$/.exec(prop);
  return m ? [{ op: "update_effect_param", element_id: id, effect_index: Number(m[1]), param: m[2]!, value }] : [];
}
const addKey = (el: HfElement, property: string, time: number, value: number | number[], easing: string): PatchOp =>
  ({ op: "add_keyframe", element_id: el.id, keyframe: { property, time: round(time), value, easing } });
const removeKey = (el: HfElement, k: HfKeyframe): PatchOp => ({ op: "remove_keyframe", element_id: el.id, property: k.property, time: k.time });

/** Writes a value at `time`: a key when the row is animated, the static value otherwise. */
export function setValueOps(el: HfElement, spec: PropSpec, value: number, time: number, fps: number): PatchOp[] {
  const keyed = keyedProps(el, spec);
  if (!keyed.length) return staticOps(el, spec.props[0]!, round(value));
  const lead = valueAt(el, keyed[0]!, time);
  return keyed.map((p) => {
    const old = valueAt(el, p, time);
    const v = typeof old === "number" && typeof lead === "number" && lead !== 0 ? (old * value) / lead : value;
    const at = keysOf(el, p).find((k) => sameTime(k.time, time, fps));
    return addKey(el, p, at?.time ?? time, round(v), at?.easing ?? "linear");
  });
}
/** Stopwatch: first key at `time`, or drop every key and keep the current value. */
export function stopwatchOps(el: HfElement, spec: PropSpec, time: number): PatchOp[] {
  const keyed = keyedProps(el, spec);
  if (keyed.length) {
    return [...rowKeys(el, spec).map((k) => removeKey(el, k)), ...keyed.flatMap((p) => staticOps(el, p, valueAt(el, p, time)))];
  }
  const sx = el.style.scale_x ?? 1, sy = el.style.scale_y ?? 1;
  const props = spec.props[0] === "scale" && sx !== sy ? ["scale_x", "scale_y"] : [spec.props[0]!];
  return props.map((p) => addKey(el, p, time, valueAt(el, p, time), "linear"));
}
/** Diamond: removes the key under the CTI, or adds one holding the current value. */
export function toggleKeyOps(el: HfElement, spec: PropSpec, time: number, fps: number): PatchOp[] {
  const here = rowKeys(el, spec).filter((k) => sameTime(k.time, time, fps));
  if (here.length) return here.map((k) => removeKey(el, k));
  const keyed = keyedProps(el, spec);
  return keyed.length ? keyed.map((p) => addKey(el, p, time, valueAt(el, p, time), "linear")) : stopwatchOps(el, spec, time);
}

export const keyId = (el: HfElement, k: HfKeyframe): string => `${el.id}|${k.property}|${Math.round(k.time * 1000)}`;
export interface KeyRef { el: HfElement; key: HfKeyframe }
export const locked = (el: HfElement): boolean => flag(el, "data-locked");
/** Selected keys on unlocked layers. */
export function selectedKeys(doc: HfDocument | null, keys: ReadonlySet<string>): KeyRef[] {
  if (!doc || !keys.size) return [];
  return doc.elements.flatMap((el) => (locked(el) ? [] : el.keyframes.filter((k) => keys.has(keyId(el, k))).map((key) => ({ el, key }))));
}
export const easingOps = (refs: KeyRef[], easing: string): PatchOp[] => refs.map(({ el, key }) => addKey(el, key.property, key.time, key.value, easing));
export const deleteKeyOps = (refs: KeyRef[]): PatchOp[] => refs.map(({ el, key }) => removeKey(el, key));
/** Removes every moved key before adding any, so keys sliding over each other survive. */
export function moveKeyOps(refs: KeyRef[], dt: number, fps: number): { ops: PatchOp[]; ids: Set<string> } {
  const ids = new Set<string>();
  const adds = refs.map(({ el, key }) => {
    const time = quantize(key.time + dt, fps);
    ids.add(keyId(el, { ...key, time }));
    return addKey(el, key.property, time, key.value, key.easing);
  });
  return { ops: [...deleteKeyOps(refs), ...adds], ids };
}
/** Replaces one key; `from` is the time it currently has in the document. */
export const replaceKeyOps = (el: HfElement, from: number, key: HfKeyframe): PatchOp[] =>
  [...(from === key.time ? [] : [removeKey(el, { ...key, time: from })]), addKey(el, key.property, key.time, key.value, key.easing)];

export const hasMedia = (el: HfElement): boolean => ["video", "audio", "lottie", "composition"].includes(el.kind);

export type ClipDrag = "move" | "in" | "out";
export function dragClip(el: HfElement, mode: ClipDrag, dt: number, fps: number): Clip {
  const frame = 1 / fps, end = el.start + el.duration;
  if (mode === "move") {
    const start = Math.max(0, quantize(el.start + dt, fps));
    return { start, duration: el.duration, shift: start - el.start };
  }
  if (mode === "out") return { start: el.start, duration: round(Math.max(frame, quantize(end + dt, fps) - el.start)), shift: 0 };
  const floor = hasMedia(el) ? Math.max(0, el.start - el.trim_start / (el.playback_rate || 1)) : 0;
  const start = round(Math.min(end - frame, Math.max(floor, quantize(el.start + dt, fps))));
  return { start, duration: round(end - start), shift: 0 };
}
/** Absolute against the drag origin `el`, so resending a gesture never accumulates. */
export function clipOps(el: HfElement, mode: ClipDrag, clip: Clip): PatchOp[] {
  const ops: PatchOp[] = [{ op: "set_timing", element_id: el.id, start: clip.start, duration: clip.duration }];
  if (mode === "in" && hasMedia(el)) {
    ops.push(attr(el, "data-media-start", String(round(Math.max(0, el.trim_start + (clip.start - el.start) * (el.playback_rate || 1))))));
  }
  // Keys are stored in composition seconds; a moved layer carries them along.
  if (mode === "move" && el.keyframes.length) {
    ops.push(attr(el, "data-keyframes", JSON.stringify(el.keyframes.map((k) => ({ ...k, time: round(k.time + clip.shift) })))));
  }
  return ops;
}

/** Nearest candidate within `tolerance`, else null. */
export function snapTo(time: number, candidates: number[], tolerance: number): number | null {
  let best: number | null = null, d = tolerance;
  for (const c of candidates) {
    const e = Math.abs(c - time);
    if (e <= d) { d = e; best = c; }
  }
  return best;
}
export function snapCandidates(store: Store, exclude: ReadonlySet<string>, withCti = true): number[] {
  const { doc, workArea, time } = store.s;
  if (!doc) return [];
  const out = [0, doc.duration, ...workArea];
  if (withCti) out.push(time);
  for (const e of doc.elements) if (!exclude.has(e.id)) out.push(e.start, e.start + e.duration);
  for (const n of notesOf(doc)) out.push(n.time);
  return out;
}

export function uniqueId(base: string, taken: Set<string>): string {
  const stem = base.replace(/-\d+$/, "") || "layer";
  let n = 2;
  while (taken.has(`${stem}-${n}`)) n++;
  const id = `${stem}-${n}`;
  taken.add(id);
  return id;
}
/** Splits every given clip that spans `time`. Returns the ids of the new right halves. */
export function splitOps(store: Store, els: HfElement[], time: number): { ops: PatchOp[]; ids: string[] } {
  const doc = store.s.doc, ops: PatchOp[] = [], ids: string[] = [];
  if (!doc) return { ops, ids };
  const taken = new Set(doc.elements.flatMap((e) => [e.id, e.hf_id]));
  for (const el of els) {
    const end = el.start + el.duration, frame = 0.5 / doc.fps;
    if (locked(el) || time <= el.start + frame || time >= end - frame) continue;
    const tpl = document.createElement("template");
    tpl.innerHTML = store.elementHtml(el);
    const node = tpl.content.firstElementChild;
    if (!node) continue;
    const id = uniqueId(el.id, taken);
    node.setAttribute("id", id);
    node.setAttribute("data-hf-id", id);
    node.setAttribute("data-insert-after", el.id);
    node.setAttribute("data-start", String(round(time)));
    node.setAttribute("data-duration", String(round(end - time)));
    if (hasMedia(el)) node.setAttribute("data-media-start", String(round(el.trim_start + (time - el.start) * (el.playback_rate || 1))));
    // GSAP tweens and `#id` rules address the old id: carry their result inline.
    if (el.keyframes.length) node.setAttribute("data-keyframes", JSON.stringify(el.keyframes));
    let style = node.getAttribute("style") ?? "";
    const inline = new Set(style.split(";").map((d) => d.slice(0, d.indexOf(":")).trim().toLowerCase()));
    for (const [p, v] of Object.entries(el.style.css_raw)) {
      if (!p.startsWith("data-") && !inline.has(p)) style += `${style.trim() && !style.trim().endsWith(";") ? ";" : ""}${p}:${v}`;
    }
    if (style) node.setAttribute("style", style);
    ops.push({ op: "set_timing", element_id: el.id, start: el.start, duration: round(time - el.start) }, { op: "add_element", html_snippet: node.outerHTML });
    ids.push(id);
  }
  return { ops, ids };
}

// ---- ruler ----

/** Label spacing in frames, with the number of minor divisions. */
export function tickStep(pps: number, fps: number, minPx = 84): { major: number; minor: number } {
  const rate = Math.max(1, Math.round(fps));
  const steps = [1, 2, 5, 10, ...(rate > 20 ? [Math.round(rate / 2)] : []), ...[1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600].map((s) => s * rate)];
  const major = steps.find((s) => (s / fps) * pps >= minPx) ?? steps[steps.length - 1]!;
  const px = (major / fps) * pps;
  const minor = [10, 5, 4, 2].find((d) => major % d === 0 && px / d >= 7) ?? 1;
  return { major, minor };
}
/** Accepts `HH:MM:SS:FF`, any right-aligned part of it, or a bare frame number. */
export function parseTimecode(text: string, fps: number): number | null {
  const parts = text.trim().split(/[:;.]/).map((p) => (/^\d+$/.test(p) ? Number(p) : NaN));
  if (!parts.length || parts.length > 4 || parts.some(Number.isNaN)) return null;
  const [f, s = 0, m = 0, hr = 0] = parts.reverse() as [number, number?, number?, number?];
  return ((hr * 3600 + m * 60 + s) * Math.max(1, Math.round(fps)) + f) / fps;
}

let gestures = 0;
/** Sends the newest state of a drag as fast as the engine accepts it, as one undo step. */
export class LivePatch {
  private next: (() => PatchOp[]) | null = null;
  private running: Promise<void> | null = null;
  private sent = false;
  private readonly key = `timeline-${++gestures}`;
  constructor(private readonly store: Store) {}
  push(make: () => PatchOp[]): void {
    this.next = make;
    this.running ??= this.run();
  }
  private async run(): Promise<void> {
    while (this.next) {
      const ops = this.next();
      this.next = null;
      if (ops.length) { this.sent = true; await this.store.patch(ops, this.key); }
    }
    this.running = null;
  }
  async finish(label: string): Promise<void> {
    await this.running;
    if (this.sent) this.store.log("local", label, "");
  }
}
