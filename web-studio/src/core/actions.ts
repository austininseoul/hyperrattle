// One-click layer edits shared by the title bar, the panels, the stage, the timeline and the keyboard.
import {
  keysOf, quantize, round, rowKeys, sameTime, setAttr, setFlag, splitOps, staticOps, toggleKeyOps, transformSpecs, valueAt,
} from "../timeline/model";
import { evaluateElement } from "../viewport/evaluate";
import { bounds, corners, dataKeyed, isLocked, pickable, round2, transformOps, zIndex, type Box } from "../viewport/geometry";
import { flag, type Store } from "./store";
import { clipEnd, isFree, trackOf, tracksOf } from "./tracks";
import type { HfDocument, HfElement, HfKeyframe, PatchOp } from "./types";

// ---- targets ----

/** Selected layers that may be edited. */
export const editable = (store: Store): HfElement[] =>
  store.s.doc?.elements.filter((e) => store.s.selection.includes(e.id) && !isLocked(e)) ?? [];

/** False when the frame on screen shows that the engine did not paint this layer (e.g. a consumed track matte). */
/** Element ids consumed as a track-matte source and therefore not painted directly. */
function consumedMattes(doc: HfDocument): Set<string> {
  const used = new Set<string>();
  for (let i = 0; i < doc.elements.length; i++) {
    const raw = (doc.elements[i]!.track_matte ?? doc.elements[i]!.style.css_raw["data-track-matte"] ?? "").trim();
    if (!raw || raw === "none") continue;
    const hash = raw.match(/#([A-Za-z0-9_-]+)/);
    if (hash) { used.add(hash[1]!); continue; }
    const next = doc.elements[i + 1];
    if (next) used.add(next.id);
  }
  return used;
}

export function isDrawn(store: Store, el: HfElement): boolean {
  const { frame, doc, time } = store.s;
  if (doc && consumedMattes(doc).has(el.id)) return false;
  if (!frame || !doc || !sameTime(frame.time, time, doc.fps)) return true;
  return frame.layers[el.id]?.visible !== false;
}

/** The layer an effect lands on when nothing is selected: the front visible one, else any unlocked visual one. */
export function defaultTarget(store: Store): HfElement | null {
  const { doc, time } = store.s;
  if (!doc) return null;
  const seen = pickable(doc, time).filter((e) => isDrawn(store, e) && evaluateElement(e, time).opacity > 0);
  const visual = doc.elements.filter((e) => !isLocked(e) && !["audio", "camera", "light"].includes(e.kind));
  return seen.at(-1) ?? visual.at(-1) ?? null;
}

// ---- insert ----

export interface LayerSpec {
  name: string;
  kind: "text" | "shape" | "adjustment" | "image";
  box: Box;
  /** Declarations besides position and size. */
  css: string;
  text?: string;
  src?: string;
}

/** Playhead to the end of the composition, and at least one second when there is room. */
function layerSpan(doc: HfDocument, time: number): { start: number; duration: number } {
  const start = quantize(Math.max(0, Math.min(time, doc.duration - 1)), doc.fps);
  return { start, duration: round(doc.duration - start) };
}

/**
 * Adds layers in front of everything at the playhead, the last one frontmost, as one undo step. Selects
 * them with the last one first, so the inspector shows it, and returns that layer once it exists.
 */
export async function addLayers(store: Store, label: string, specs: LayerSpec[]): Promise<HfElement | null> {
  const doc = store.s.doc;
  if (!doc) return null;
  const { start, duration } = layerSpan(doc, store.s.time);
  const z = Math.max(0, ...doc.elements.map(zIndex));
  let track = Math.max(-1, ...tracksOf(doc).map((t) => t.index));
  // Repeated inserts cascade; an exact overlap would look as if the click did nothing.
  const step = Math.round(Math.min(doc.width, doc.height) * 0.04), first = specs[0]!;
  let shift = 0;
  if (first.kind !== "adjustment") {
    const occupied = () => doc.elements.some((e) => Math.abs(e.rect.x - first.box.left - shift) < 1 && Math.abs(e.rect.y - first.box.top - shift) < 1);
    while (occupied() && first.box.top + shift + step < doc.height) shift += step;
  }
  const ids: string[] = [];
  const ops = specs.map((spec): PatchOp => {
    const stem = spec.name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
    let n = 1;
    while (store.s.html.includes(`"${stem}-${n}"`) || doc.elements.some((e) => e.id === `${stem}-${n}`)) n++;
    const id = `${stem}-${n}`, { left, top, right, bottom } = spec.box;
    ids.unshift(id);
    const el = document.createElement(spec.kind === "image" ? "img" : "div");
    const attributes: Record<string, string | number | undefined> = {
      id, "data-name": n === 1 ? spec.name : `${spec.name} ${n}`, "data-kind": spec.kind,
      "data-start": start, "data-duration": duration, "data-track-index": ++track, src: spec.src,
      style: `position:absolute;left:${round2(left + shift)}px;top:${round2(top + shift)}px;width:${round2(right - left)}px;height:${round2(bottom - top)}px;${z ? `z-index:${z};` : ""}${spec.css}`,
    };
    for (const [name, value] of Object.entries(attributes)) if (value !== undefined) el.setAttribute(name, String(value));
    el.textContent = spec.text ?? "";
    return { op: "add_element", html_snippet: el.outerHTML };
  });
  store.set({ playing: false, tool: "select" });
  if (!(await store.patch(ops, undefined, `Add ${label}`))) return null;
  const added = ids.filter((id) => store.s.doc?.elements.some((e) => e.id === id));
  if (added.length) store.set({ selection: added });
  return store.selected;
}

/** Whether the picture under `box` is light, so new text can contrast with it. */
export function isLightUnder(store: Store, box: Box): boolean {
  const { frame, doc } = store.s;
  if (!frame || !doc) return false;
  const k = frame.width / doc.width, steps = 12;
  let sum = 0;
  for (let i = 0; i < steps * steps; i++) {
    const at = (from: number, to: number, n: number, size: number) =>
      Math.min(size - 1, Math.max(0, Math.floor((from + ((to - from) * (n + 0.5)) / steps) * k)));
    const p = (at(box.top, box.bottom, Math.floor(i / steps), frame.height) * frame.width + at(box.left, box.right, i % steps, frame.width)) * 4;
    sum += 0.299 * frame.pixels[p]! + 0.587 * frame.pixels[p + 1]! + 0.114 * frame.pixels[p + 2]!;
  }
  return sum / (steps * steps) > 140;
}

const readDataUrl = (blob: Blob) => new Promise<string>((resolve, reject) => {
  const reader = new FileReader();
  reader.onload = () => resolve(String(reader.result));
  reader.onerror = () => reject(reader.error ?? new Error("Unreadable file"));
  reader.readAsDataURL(blob);
});

/** Embeds the picture in the document, so it survives saving, undo and export. */
export async function addImage(store: Store, file: File): Promise<void> {
  const doc = store.s.doc;
  if (!doc) return;
  try {
    const bitmap = await createImageBitmap(file);
    const { width, height } = bitmap;
    let blob: Blob = file;
    // Pixels beyond the composition size only make the HTML heavier.
    const shrink = Math.min(1, Math.max(doc.width / width, doc.height / height));
    if (shrink < 1) {
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(width * shrink);
      canvas.height = Math.round(height * shrink);
      canvas.getContext("2d")!.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      const type = file.type === "image/jpeg" ? "image/jpeg" : "image/png";
      blob = await new Promise<Blob>((resolve) => canvas.toBlob((b) => resolve(b ?? file), type, 0.9));
    }
    bitmap.close();
    const src = await readDataUrl(blob);
    const fit = Math.min((doc.width * 0.6) / width, (doc.height * 0.6) / height);
    const w = width * fit, h = height * fit, left = (doc.width - w) / 2, top = (doc.height - h) / 2;
    await addLayers(store, "Image", [{ name: "Image", kind: "image", src, css: "", box: { left, top, right: left + w, bottom: top + h } }]);
  } catch (e) {
    store.set({ error: `${file.name} could not be added: ${e instanceof Error ? e.message : String(e)}` });
  }
}

// ---- edit ----

/** Self-contained copy: rules and scripts that target the original id do not reach the new one. */
function duplicateHtml(store: Store, el: HfElement, id: string): string | null {
  const template = document.createElement("template");
  template.innerHTML = store.elementHtml(el);
  const node = template.content.firstElementChild as HTMLElement | null;
  if (!node) return null;
  node.id = id;
  node.removeAttribute("data-hf-id");
  node.setAttribute("data-name", `${el.name} copy`);
  for (const [property, value] of Object.entries(el.style.css_raw)) {
    if (!property.startsWith("data-") && !node.style.getPropertyValue(property)) node.style.setProperty(property, value);
  }
  // A copied sound plays after the first one when its track has room; two at once would only be louder.
  const own = el.kind === "audio" ? trackOf(store.s.doc!, el) : undefined, by = own && isFree(own, clipEnd(el), clipEnd(el) + el.duration) ? el.duration : 0;
  if (by) node.setAttribute("data-start", String(round(el.start + by)));
  if (el.keyframes.length > 0) node.setAttribute("data-keyframes", JSON.stringify(el.keyframes.map((k) => ({ ...k, time: round(k.time + by) }))));
  return node.outerHTML;
}

export async function duplicateSelection(store: Store): Promise<void> {
  const taken = new Set(store.s.doc?.elements.map((e) => e.id));
  const ids: string[] = [];
  const ops: PatchOp[] = [];
  for (const el of editable(store)) {
    let n = 2;
    while (taken.has(`${el.id}-${n}`)) n++;
    const id = `${el.id}-${n}`;
    const html = duplicateHtml(store, el, id);
    if (!html) continue;
    taken.add(id);
    ids.push(id);
    ops.push({ op: "add_element", html_snippet: html });
  }
  if (ops.length && (await store.patch(ops, undefined, "Duplicate"))) store.set({ selection: ids });
}

export function deleteSelection(store: Store): boolean {
  const ops = editable(store).map((el): PatchOp => ({ op: "delete_element", element_id: el.id }));
  if (ops.length) void store.patch(ops, undefined, ops.length === 1 ? "Delete layer" : `Delete ${ops.length} layers`);
  return ops.length > 0;
}

/** Whether the playhead is strictly inside an editable selected clip. */
export function canSplit(store: Store): boolean {
  const { doc, time } = store.s;
  if (!doc) return false;
  const half = 0.5 / doc.fps;
  return editable(store).some((e) => time > e.start + half && time < e.start + e.duration - half);
}
/** Cuts the selected clips at the playhead in one undo step and selects the right halves. */
export async function splitSelection(store: Store): Promise<void> {
  const { ops, ids } = splitOps(store, editable(store), store.s.time);
  if (!ops.length) return store.hint(store.s.selection.length ? "Move the playhead inside the selected clip to split it" : "Select a clip to split it at the playhead");
  if (await store.patch(ops, undefined, "Split layer")) store.set({ selection: ids });
}

/** Centres what is visible at the playhead, so scale and rotation count. */
export function centerSelection(store: Store, axis: "x" | "y"): void {
  const { doc, time } = store.s;
  if (!doc) return;
  const ops = editable(store).flatMap((el) => {
    const e = evaluateElement(el, time), b = bounds(corners(e));
    const by = axis === "x" ? doc.width / 2 - (b.left + b.right) / 2 : doc.height / 2 - (b.top + b.bottom) / 2;
    return Math.abs(by) < 0.01 ? [] : transformOps(el, { [axis]: round2(e[axis] + by) }, time);
  });
  if (ops.length) void store.patch(ops, undefined, axis === "x" ? "Center horizontally" : "Center vertically");
}

export const toggleFlag = (store: Store, el: HfElement, name: "data-hidden" | "data-locked", label: string): void =>
  void store.patch(setFlag(el, name), undefined, label);
/** Switches a flag on every selected layer; it goes off only when all of them have it. */
export function setClipFlag(store: Store, name: string): void {
  const els = store.s.doc?.elements.filter((e) => store.s.selection.includes(e.id)) ?? [], on = !els.every((e) => flag(e, name));
  if (els.length) void store.patch(els.map((e) => setAttr(e, name, on ? "true" : "")), undefined, `${on ? "Set" : "Clear"} ${name.replace("data-", "")}`);
}
export const renameLayer = (store: Store, el: HfElement, name: string): Promise<unknown> =>
  store.patch(setAttr(el, "data-name", name), undefined, "Rename layer");

/**
 * Keys the selected layers at the playhead: every animated transform property, or all of them on a layer
 * without animation. When all of those are keyed here already, removes them instead.
 */
export function toggleKeyframe(store: Store): void {
  const { doc, time } = store.s;
  const els = editable(store);
  if (!doc) return;
  if (!els.length) return store.hint("Select a layer to add a keyframe");
  const rows = els.flatMap((el) => {
    const all = transformSpecs(el), animated = all.filter((spec) => rowKeys(el, spec).length);
    return (animated.length ? animated : all).map((spec) => ({ el, spec, here: rowKeys(el, spec).some((k) => sameTime(k.time, time, doc.fps)) }));
  });
  const missing = rows.filter((r) => !r.here);
  void store.patch((missing.length ? missing : rows).flatMap(({ el, spec }) => toggleKeyOps(el, spec, time, doc.fps)), undefined, missing.length ? "Add keyframe" : "Remove keyframe");
}

// ---- motion presets ----

export type Motion = "fade-in" | "slide-up" | "pop" | "slide-left" | "fade-out" | "kinetic";
export const MOTIONS: readonly { id: Motion; label: string }[] = [
  { id: "fade-in", label: "Fade In" }, { id: "pop", label: "Pop Scale" }, { id: "slide-up", label: "Slide Up" },
  { id: "kinetic", label: "Kinetic Beat" }, { id: "fade-out", label: "Fade Out" }, { id: "slide-left", label: "Slide Left" },
];
const SETTLE = "cubic-bezier(0.16,1,0.3,1)";
const SCALES = ["scale", "scale_x", "scale_y"];

/** `[position in the window 0..1, value from the resting value, easing to the next key]` */
type Beat = [at: number, value: (rest: number) => number, easing: string];

/** Replaces the keys of one property inside the window; keys outside it stay. */
function windowOps(el: HfElement, property: string, from: number, to: number, beats: Beat[], rest: number, fps: number): PatchOp[] {
  const old = keysOf(el, property), half = 0.5 / fps;
  const inside = (k: HfKeyframe) => k.time > from - half && k.time < to + half;
  // A curve that continues after the window keeps the easing of the segment it was in.
  const after = old.filter((k) => k.time <= to + half).at(-1)?.easing ?? "linear";
  const keys = beats.map(([at, value, easing], i): HfKeyframe => ({
    property, time: quantize(from + (to - from) * at, fps), value: round(value(rest)), easing: i === beats.length - 1 ? after : easing,
  }));
  const add = (k: HfKeyframe): PatchOp => ({ op: "add_keyframe", element_id: el.id, keyframe: k });
  if (!dataKeyed(el, property)) return [...old.filter((k) => !inside(k)), ...keys].map(add);
  return [...old.filter(inside).map((k): PatchOp => ({ op: "remove_keyframe", element_id: el.id, property, time: k.time })), ...keys.map(add)];
}

/** Real, editable keyframes at the layer's in or out point. Also gives the time range they cover. */
export function motionOps(doc: HfDocument, el: HfElement, motion: Motion, seconds: number): { ops: PatchOp[]; from: number; to: number } {
  const { fps } = doc, leaving = motion === "fade-out";
  const length = Math.max(1 / fps, quantize(Math.min(seconds, el.duration / 2), fps));
  const from = leaving ? round(el.start + el.duration - length) : el.start, to = round(from + length);
  const rest = (property: string): number => {
    const v = valueAt(el, property, leaving ? from : to);
    const n = typeof v === "number" ? v : v[0] ?? 0;
    // Fading to a layer's own invisible moment would leave it invisible.
    return property === "opacity" && n < 0.01 ? 1 : n;
  };
  const set = (property: string, ...beats: Beat[]) => windowOps(el, property, from, to, beats, rest(property), fps);
  const fadeIn = (by: number) => set("opacity", [0, () => 0, "easeOut"], [by, (v) => v, "linear"], ...(by < 1 ? [[1, (v: number) => v, "linear"] as Beat] : []));
  let ops: PatchOp[];
  switch (motion) {
    case "fade-in": ops = fadeIn(1); break;
    case "fade-out": ops = set("opacity", [0, (v) => v, "easeIn"], [1, () => 0, "linear"]); break;
    case "slide-up": ops = [...set("y", [0, (v) => v + doc.height * 0.1, SETTLE], [1, (v) => v, "linear"]), ...fadeIn(0.5)]; break;
    case "slide-left": ops = [...set("x", [0, (v) => v + doc.width * 0.1, SETTLE], [1, (v) => v, "linear"]), ...fadeIn(0.5)]; break;
    case "pop": case "kinetic": {
      const keyed = SCALES.filter((p) => el.keyframes.some((k) => k.property === p));
      const uneven = (el.style.scale_x ?? 1) !== (el.style.scale_y ?? 1);
      const props = keyed.length ? keyed : uneven ? ["scale_x", "scale_y"] : ["scale"];
      ops = motion === "pop"
        ? [...props.flatMap((p) => set(p, [0, (v) => v * 0.5, "easeOut"], [0.65, (v) => v * 1.06, "ease"], [1, (v) => v, "linear"])), ...fadeIn(0.5)]
        : props.flatMap((p) => set(p, [0, (v) => v, "easeOut"], [0.15, (v) => v * 1.14, "ease"], [0.45, (v) => v, "easeOut"], [0.6, (v) => v * 1.08, "ease"], [1, (v) => v, "linear"]));
    }
  }
  return { ops, from, to };
}

/** Motions the layer's keyframes amount to, whoever wrote them: read from the shape of each curve, not its timing. */
export function activeMotions(el: HfElement): Set<Motion> {
  const curve = (...props: string[]): number[] => {
    const property = props.find((p) => el.keyframes.some((k) => k.property === p));
    return property ? keysOf(el, property).map((k) => (typeof k.value === "number" ? k.value : k.value[0] ?? 0)) : [];
  };
  const on = new Set<Motion>(), scale = curve(...SCALES), x = curve("x"), y = curve("y"), opacity = curve("opacity");
  if (scale.length > 3 && scale[0]! < scale[1]! && scale[0] === scale.at(-1)) on.add("kinetic");
  else if (scale.length > 1 && scale[0]! < scale[1]!) on.add("pop");
  if (y.length > 1 && y[0]! > y[1]!) on.add("slide-up");
  if (x.length > 1 && x[0]! > x[1]!) on.add("slide-left");
  if (opacity.length > 1) {
    if (opacity[0]! < 0.01 && !on.size) on.add("fade-in");
    if (opacity.at(-1)! < 0.01 && opacity.at(-2)! > 0.01) on.add("fade-out");
  }
  return on;
}

let stopPreview: (() => void) | null = null;
/** Plays `from`..`to` once, then puts the playhead back. Any other seek, edit of the range or pause ends it. */
function previewRange(store: Store, from: number, to: number): void {
  stopPreview?.();
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const back = store.s.time, frame = 1 / (store.s.doc?.fps ?? 30);
  store.seek(from);
  store.set({ playing: true });
  const off = store.on(["time", "playing"], () => {
    const { time, playing } = store.s;
    if (playing && time >= from - frame && time < to) return;
    stopPreview?.();
    // Paused by the user: leave the playhead where they stopped it.
    if (playing) { store.set({ playing: false }); store.seek(back); }
  });
  stopPreview = () => { off(); stopPreview = null; };
}

/** Animates every editable selected layer, then plays the result once. */
export async function applyMotion(store: Store, motion: Motion, seconds: number): Promise<void> {
  const { doc } = store.s, els = editable(store);
  if (!doc) return;
  if (!els.length) return store.hint("Unlock the layer to animate it");
  const parts = els.map((el) => motionOps(doc, el, motion, seconds));
  const label = MOTIONS.find((m) => m.id === motion)!.label;
  if (!(await store.patch(parts.flatMap((p) => p.ops), undefined, label))) return;
  previewRange(store, Math.min(...parts.map((p) => p.from)), Math.min(Math.max(...parts.map((p) => p.to)), doc.duration - 1 / doc.fps));
}

/** Drops every transform key and keeps the look at the playhead. */
export function clearMotion(store: Store, el: HfElement): void {
  const { time } = store.s;
  const ops = transformSpecs(el).flatMap((spec): PatchOp[] => {
    const keys = rowKeys(el, spec);
    if (!keys.length) return [];
    return [...new Set(keys.map((k) => k.property))].flatMap((property) => {
      const v = valueAt(el, property, time);
      const gone = keys.filter((k) => k.property === property).map((k): PatchOp => ({ op: "remove_keyframe", element_id: el.id, property, time: k.time }));
      return [...gone, ...(typeof v === "number" ? staticOps(el, property, round(v)) : [])];
    });
  });
  if (ops.length) void store.patch(ops, undefined, "Clear animation");
}

