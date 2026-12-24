import { flag } from "../core/store";
import type { Store, Tool } from "../core/store";
import type { HfElement, PatchOp } from "../core/types";
import { sample } from "../inspector/anim";

const TOOLS: Record<string, Tool> = { v: "select", h: "hand", z: "zoom", t: "text", q: "shape" };
const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

/** Controls that take no text, so shortcuts keep working while they hold focus. */
const isTyping = (t: EventTarget | null): boolean =>
  t instanceof HTMLElement && (t.isContentEditable
    || t.closest("input:not([type=range], [type=checkbox], [type=radio], [type=color]), textarea, select, dialog, [aria-modal='true']") !== null);

/** Moves one axis from its value in `el`; an animated axis gets a key at `time` instead. */
function moveOp(el: HfElement, axis: "x" | "y", by: number, time: number): PatchOp {
  const at = sample(el.keyframes, axis, time);
  if (typeof at !== "number") return { op: "set_transform", element_id: el.id, [axis]: el.rect[axis] + by };
  const same = el.keyframes.find((k) => k.property === axis && Math.abs(k.time - time) < 1e-3);
  return { op: "add_keyframe", element_id: el.id, keyframe: { property: axis, time: same?.time ?? time, value: at + by, easing: same?.easing ?? "linear" } };
}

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
  if (el.keyframes.length > 0) node.setAttribute("data-keyframes", JSON.stringify(el.keyframes));
  return node.outerHTML;
}

export function installKeys(store: Store): void {
  const selected = () => store.s.doc?.elements.filter((e) => store.s.selection.includes(e.id) && !flag(e, "data-locked")) ?? [];

  // Offsets accumulate from the first press, because key repeat outruns the engine's replies.
  let nudge: { key: string; ids: string; x: number; y: number; axes: Set<"x" | "y">; time: number; from: HfElement[] } | null = null;
  let gestures = 0;
  const nudgeBy = (dx: number, dy: number) => {
    const ids = store.s.selection.join(" ");
    if (nudge?.ids !== ids) {
      nudge = { key: `nudge-${++gestures}`, ids, x: 0, y: 0, axes: new Set(), time: store.s.time, from: selected() };
    }
    const n = nudge;
    n.x += dx;
    n.y += dy;
    n.axes.add(dx ? "x" : "y");
    const ops = n.from.flatMap((el) => [...n.axes].map((axis) => moveOp(el, axis, n[axis], n.time)));
    if (ops.length) void store.patch(ops, n.key);
  };
  addEventListener("keyup", (e) => { if (e.key in ARROWS) nudge = null; });
  addEventListener("blur", () => { nudge = null; });

  const duplicate = async () => {
    const taken = new Set(store.s.doc?.elements.map((e) => e.id));
    const ids: string[] = [];
    const ops: PatchOp[] = [];
    for (const el of selected()) {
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
  };

  const step = (frames: number) => {
    const fps = store.s.doc?.fps ?? 30;
    store.set({ playing: false });
    store.seek(store.s.time + frames / fps);
  };

  // A select keeps focus after its menu closes and would swallow the next shortcut.
  addEventListener("change", (e) => { if (e.target instanceof HTMLSelectElement) e.target.blur(); });

  addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || isTyping(e.target) || document.querySelector("dialog[open], [aria-modal='true']")) return;
    const { s } = store;
    if (!s.doc) return;
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;

    if (e.ctrlKey || e.metaKey) {
      if (e.altKey) return;
      if (key === "z") void (e.shiftKey ? store.redo() : store.undo());
      else if (key === "d" && !e.shiftKey) void duplicate();
      else return;
      e.preventDefault();
      return;
    }
    if (e.altKey) return;

    const arrow = ARROWS[key];
    if (arrow) {
      if (e.target instanceof HTMLInputElement && e.target.type === "range") return;
      const by = e.shiftKey ? 10 : 1;
      if (s.selection.length) nudgeBy(arrow[0] * by, arrow[1] * by);
      else if (arrow[0]) step(arrow[0] * by);
      else return;
    } else if (key === " ") {
      // Keyboard focus on a button keeps its native activation.
      if (e.target instanceof HTMLElement && e.target.matches("button:focus-visible, [role='button']:focus-visible, input:is([type=checkbox], [type=radio], [type=color]):focus-visible")) return;
      if (!e.repeat) store.set({ playing: !s.playing });
    } else if (key === "Home") store.seek(0);
    else if (key === "End") store.seek(s.doc.duration);
    else if (key === "PageUp") step(e.shiftKey ? -10 : -1);
    else if (key === "PageDown") step(e.shiftKey ? 10 : 1);
    else if (key === "Delete" || key === "Backspace") {
      const ops = selected().map((el): PatchOp => ({ op: "delete_element", element_id: el.id }));
      if (!ops.length) return;
      void store.patch(ops, undefined, ops.length === 1 ? "Delete layer" : `Delete ${ops.length} layers`);
    } else if (e.shiftKey) return;
    else if (key === "b") {
      const end = s.workArea[1];
      store.set({ workArea: [s.time, end > s.time ? end : s.doc.duration] });
    } else if (key === "n") {
      const end = Math.min(s.doc.duration, s.time + 1 / s.doc.fps);
      store.set({ workArea: [s.workArea[0] < end ? s.workArea[0] : 0, end] });
    } else if (TOOLS[key]) store.set({ tool: TOOLS[key] });
    else return;
    e.preventDefault();
  });
}
