import { deleteSelection, duplicateSelection, editable } from "../core/actions";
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

export function installKeys(store: Store): void {
  // Offsets accumulate from the first press, because key repeat outruns the engine's replies.
  let nudge: { key: string; ids: string; x: number; y: number; axes: Set<"x" | "y">; time: number; from: HfElement[] } | null = null;
  let gestures = 0;
  const nudgeBy = (dx: number, dy: number) => {
    const ids = store.s.selection.join(" ");
    if (nudge?.ids !== ids) {
      nudge = { key: `nudge-${++gestures}`, ids, x: 0, y: 0, axes: new Set(), time: store.s.time, from: editable(store).filter((el) => el.kind !== "audio") };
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

  const step = (frames: number) => {
    const fps = store.s.doc?.fps ?? 30;
    store.set({ playing: false });
    store.seek(store.s.time + frames / fps);
  };

  // A select keeps focus after its menu closes and would swallow the next shortcut.
  addEventListener("change", (e) => { if (e.target instanceof HTMLSelectElement) e.target.blur(); });

  // The same goes for a button that was clicked or dragged: Space belongs to playback. Buttons reached with Tab keep it.
  const letGo = () => { const a = document.activeElement; if (a instanceof HTMLButtonElement && !a.closest("dialog, .tl-pop")) a.blur(); };
  addEventListener("click", (e) => { if (e.detail > 0) letGo(); });
  addEventListener("dragend", letGo);

  addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || isTyping(e.target) || document.querySelector("dialog[open], [aria-modal='true']")) return;
    const { s } = store;
    if (!s.doc) return;
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;

    if (e.ctrlKey || e.metaKey) {
      if (e.altKey) return;
      if (key === "z") void (e.shiftKey ? store.redo() : store.undo());
      else if (key === "d" && !e.shiftKey) void duplicateSelection(store);
      else return;
      e.preventDefault();
      return;
    }
    if (e.altKey) return;

    const arrow = ARROWS[key];
    if (arrow) {
      if (e.target instanceof HTMLInputElement && e.target.type === "range") return;
      const by = e.shiftKey ? 10 : 1;
      if (editable(store).some((el) => el.kind !== "audio")) nudgeBy(arrow[0] * by, arrow[1] * by);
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
      if (!deleteSelection(store)) return;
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
