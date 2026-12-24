// Keyframe-aware reads and writes for one element, captured by id so a late blur never edits the new selection.
import { h, icon } from "../core/dom";
import { easingPoints, type Store } from "../core/store";
import type { HfElement, HfKeyframe, PatchOp } from "../core/types";
import { evaluateElement } from "../viewport/evaluate";
import type { Syncs } from "./fields";

type Value = number | number[];

/** Value of one keyframed property at `time`; undefined when the property has no keys. */
export function sample(keys: HfKeyframe[], property: string, time: number): Value | undefined {
  const ks = keys.filter((k) => k.property === property).sort((a, b) => a.time - b.time);
  if (!ks.length) return undefined;
  let i = 0;
  while (i + 1 < ks.length && ks[i + 1]!.time <= time) i++;
  const a = ks[i]!, b = ks[i + 1];
  if (!b || time <= a.time) return a.value;
  const p = easingPoints(a.easing);
  if (!p) return a.value;
  const x = (time - a.time) / (b.time - a.time);
  const bez = (t: number, c1: number, c2: number) => 3 * (1 - t) ** 2 * t * c1 + 3 * (1 - t) * t * t * c2 + t ** 3;
  let lo = 0, hi = 1;
  for (let n = 0; n < 30; n++) {
    const mid = (lo + hi) / 2;
    if (bez(mid, p[0], p[2]) < x) lo = mid; else hi = mid;
  }
  const u = bez(lo, p[1], p[3]);
  const mix = (from: number, to: number) => from + (to - from) * u;
  const bv = b.value;
  if (typeof a.value === "number") return typeof bv === "number" ? mix(a.value, bv) : a.value;
  return Array.isArray(bv) ? a.value.map((v, j) => mix(v, bv[j] ?? v)) : a.value;
}

export type Channel = "x" | "y" | "z" | "scale_x" | "scale_y" | "rotation" | "rotation_x" | "rotation_y" | "opacity";

export class Target {
  constructor(readonly store: Store, readonly id: string) {}
  private last: HfElement | null = null;
  /** The element; falls back to its last known state once deleted so pending syncs stay harmless. */
  get el(): HfElement {
    this.last = this.store.s.doc?.elements.find((e) => e.id === this.id) ?? this.last;
    return this.last!;
  }
  patch(ops: PatchOp | PatchOp[], coalesce?: string, label?: string): void {
    if (this.store.s.doc?.elements.some((e) => e.id === this.id)) void this.store.patch(ops, coalesce, label);
  }
  css(name: string): string { return this.el.style.css_raw[name] ?? ""; }
  style(property: string, value: string, coalesce?: string): void {
    this.patch({ op: "set_style", element_id: this.id, property, value }, coalesce, `Set ${property}`);
  }

  /** Keyframe property actually stored for a channel (`scale` drives both scale axes). */
  private prop(c: string): string {
    const ks = this.el.keyframes;
    return c.startsWith("scale_") && !ks.some((k) => k.property === c) && ks.some((k) => k.property === "scale") ? "scale" : c;
  }
  animated(c: string): boolean { return this.el.keyframes.some((k) => k.property === this.prop(c)); }
  keyOp(property: string, value: Value): PatchOp {
    return { op: "add_keyframe", element_id: this.id, keyframe: { property: this.prop(property), time: this.store.s.time, value, easing: this.easingAt(this.prop(property)) } };
  }
  /** A rewritten or inserted key keeps the easing of the segment it sits in. */
  private easingAt(property: string): string {
    const before = this.el.keyframes.filter((k) => k.property === property && k.time <= this.store.s.time + 1e-6);
    return before.sort((a, b) => b.time - a.time)[0]?.easing ?? "linear";
  }

  read(c: Channel): number {
    const el = this.el, time = this.store.s.time;
    if (c === "z" || c === "rotation_x" || c === "rotation_y") {
      const k = sample(el.keyframes, c, time);
      if (typeof k === "number") return k;
      return c === "z" ? el.pos_z : el.rot_xyz[c === "rotation_x" ? 0 : 1];
    }
    const v = evaluateElement(el, time);
    return c === "scale_x" ? v.scaleX : c === "scale_y" ? v.scaleY : v[c];
  }
  private staticOp(c: Channel, v: number): PatchOp {
    const data = c === "z" ? "data-pos-z" : c === "rotation_x" ? "data-rot-x" : c === "rotation_y" ? "data-rot-y" : null;
    return data
      ? { op: "set_style", element_id: this.id, property: data, value: String(v) }
      : { op: "set_transform", element_id: this.id, [c]: v };
  }
  write(values: [Channel, number][], coalesce: string): void {
    this.patch(values.map(([c, v]) => (this.animated(c) ? this.keyOp(c, v) : this.staticOp(c, v))), coalesce, "Transform");
  }

  /** Stopwatch over one or more properties: on keys the current values, off removes all keys and keeps them. */
  stopwatch(syncs: Syncs, label: string, props: () => string[], current: (p: string) => Value, fix: (p: string, v: Value) => PatchOp): HTMLButtonElement {
    const on = () => props().some((p) => this.animated(p));
    const btn = h("button", {
      class: "ibtn i-btn i-watch", type: "button", "aria-label": `Animate ${label}`, title: `Animate ${label}`,
      onclick: () => {
        const ops: PatchOp[] = [];
        if (!on()) for (const p of props()) ops.push(this.keyOp(p, current(p)));
        else {
          const done = new Set<string>();
          for (const p of props()) {
            const value = current(p), stored = this.prop(p);
            if (!done.has(stored)) {
              for (const k of this.el.keyframes) if (k.property === stored) ops.push({ op: "remove_keyframe", element_id: this.id, property: stored, time: k.time });
              done.add(stored);
            }
            ops.push(fix(p, value));
          }
        }
        this.patch(ops, undefined, `${on() ? "Stop animating" : "Animate"} ${label}`);
      },
    });
    let state: boolean | undefined;
    const sync = () => {
      const v = on();
      if (v === state) return;
      state = v;
      btn.setAttribute("aria-pressed", String(v));
      btn.replaceChildren(icon(v ? "key" : "keyOutline", 12));
    };
    sync();
    syncs.push(sync);
    return btn;
  }
  channelWatch(syncs: Syncs, label: string, channels: () => Channel[]): HTMLButtonElement {
    return this.stopwatch(syncs, label, channels, (p) => this.read(p as Channel), (p, v) => this.staticOp(p as Channel, v as number));
  }
}
