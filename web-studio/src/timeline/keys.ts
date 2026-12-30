// The selected keyframes, shared by the timeline and the graph editor, and the menu for them.
import { h } from "../core/dom";
import type { Store } from "../core/store";
import { deleteKeyOps, easingOps, selectedKeys, type View } from "./model";
import { closePopover, popover } from "./popover";

let keys = new Set<string>();
/** View state whose `keys` are the shared ones. */
export function makeView(): View {
  return {
    open: new Set(), closed: new Set(), reveal: new Map(), focus: null, pps: 100, scrollX: 0, scrollY: 0, clips: new Map(), keyShift: 0, drop: null,
    get keys() { return keys; },
    set keys(next) { keys = next; },
  };
}
export const announceKeys = (store: Store): void => store.set({ keysRev: store.s.keysRev + 1 });

export const EASINGS: [id: string, label: string, key: string, path: string][] = [
  ["linear", "Linear", "", "M3 13 13 3"],
  ["ease", "Easy Ease", "F9", "M3 13c5 0 5-10 10-10"],
  ["easeIn", "Ease In", "Shift+F9", "M3 13c6 0 9-4 10-10"],
  ["easeOut", "Ease Out", "Ctrl+Shift+F9", "M3 13C4 7 7 3 13 3"],
  ["hold", "Hold", "", "M3 13h7V3h3"],
];
export function setEasing(store: Store, easing: string): void {
  const refs = selectedKeys(store.s.doc, keys);
  if (refs.length) void store.patch(easingOps(refs, easing), undefined, "Keyframe easing");
}
export function deleteKeys(store: Store): void {
  const refs = selectedKeys(store.s.doc, keys);
  if (refs.length) void store.patch(deleteKeyOps(refs), undefined, "Delete keyframes").then(() => { keys = new Set(); announceKeys(store); });
}

export type MenuItem = [label: string, key: string, run: () => void] | null;
/** A menu at the pointer; null draws a rule. */
export function menu(x: number, y: number, items: MenuItem[]): void {
  popover(x, y, h("div", { class: "tl-menu", role: "menu" }, ...items.map((item) => (item
    ? h("button", { type: "button", role: "menuitem", onclick: () => { closePopover(); item[2](); } }, h("span", null, item[0]), h("kbd", null, item[1]))
    : h("hr")))));
}
export const keyMenu = (store: Store, x: number, y: number): void =>
  menu(x, y, [...EASINGS.map(([id, label, key]): MenuItem => [label, key, () => setEasing(store, id)]), null, ["Delete", "Del", () => deleteKeys(store)]]);
