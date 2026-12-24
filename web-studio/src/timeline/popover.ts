import { h } from "../core/dom";

let close: (() => void) | null = null;
export const closePopover = (): void => close?.();

/** One floating menu at a time; closes on Escape, an outside press, or window blur. */
export function popover(x: number, y: number, content: HTMLElement): void {
  closePopover();
  const back = document.activeElement;
  const node = h("div", { class: "tl-pop" }, content);
  document.body.append(node);
  const r = node.getBoundingClientRect();
  node.style.left = `${Math.max(4, Math.min(x, innerWidth - r.width - 4))}px`;
  node.style.top = `${Math.max(4, Math.min(y, innerHeight - r.height - 4))}px`;
  const outside = (e: PointerEvent) => { if (!node.contains(e.target as Node)) closePopover(); };
  const key = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); closePopover(); return; }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    e.stopImmediatePropagation();
    const items = [...node.querySelectorAll("button")], i = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(i + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus();
  };
  close = () => {
    close = null;
    window.removeEventListener("pointerdown", outside, true);
    window.removeEventListener("keydown", key, true);
    window.removeEventListener("blur", closePopover);
    node.remove();
    if (back instanceof HTMLElement && back.isConnected) back.focus({ preventScroll: true });
  };
  window.addEventListener("pointerdown", outside, true);
  window.addEventListener("keydown", key, true);
  window.addEventListener("blur", closePopover);
  node.querySelector("button")?.focus({ preventScroll: true });
}
