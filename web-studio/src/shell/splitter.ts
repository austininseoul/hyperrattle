import { h } from "../core/dom";

export interface SplitterOpts {
  label: string;
  /** CSS variable on `host`, and the localStorage key suffix. */
  name: string;
  axis: "x" | "y";
  /** 1 when dragging right/down grows the panel, -1 when it shrinks it. */
  direction: 1 | -1;
  initial: number;
  min: number;
  max: () => number;
}

export function splitter(host: HTMLElement, o: SplitterOpts): HTMLElement {
  const key = `hr.size.${o.name}`;
  const stored = Number(localStorage.getItem(key) ?? NaN);
  let wanted = stored > 0 ? stored : o.initial;
  let raf = 0;
  const el = h("div", {
    class: `splitter splitter-${o.axis}`, role: "separator", tabindex: "0", "aria-label": o.label,
    "aria-orientation": o.axis === "x" ? "vertical" : "horizontal", "aria-valuemin": o.min,
  });
  const size = () => Math.round(Math.max(o.min, Math.min(o.max(), wanted)));
  const apply = () => {
    raf = 0;
    host.style.setProperty(`--${o.name}`, `${size()}px`);
    el.setAttribute("aria-valuenow", String(size()));
    el.setAttribute("aria-valuemax", String(Math.round(Math.max(o.min, o.max()))));
  };
  const schedule = () => { raf ||= requestAnimationFrame(apply); };
  const commit = (v: number) => {
    wanted = v;
    wanted = size();
    localStorage.setItem(key, String(wanted));
    schedule();
  };

  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    el.classList.add("active");
    const at = (p: PointerEvent) => (o.axis === "x" ? p.clientX : p.clientY);
    const from = at(e), base = size();
    const move = (m: PointerEvent) => { wanted = base + (at(m) - from) * o.direction; schedule(); };
    const end = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("lostpointercapture", end);
      el.classList.remove("active");
      commit(wanted);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("lostpointercapture", end);
  });
  el.addEventListener("dblclick", () => commit(o.initial));
  el.addEventListener("keydown", (e) => {
    const [less, more] = o.axis === "x" ? ["ArrowLeft", "ArrowRight"] : ["ArrowUp", "ArrowDown"];
    if (e.key !== less && e.key !== more) return;
    e.preventDefault();
    e.stopPropagation();
    commit(size() + (e.key === more ? 1 : -1) * o.direction * (e.shiftKey ? 40 : 8));
  });
  addEventListener("resize", schedule);
  apply();
  return el;
}
