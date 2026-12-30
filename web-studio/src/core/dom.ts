type Child = Node | string | null | undefined | false;
type Props = Record<string, unknown>;

/** `h("button", { class: "btn", onclick: fn, "aria-label": "Play" }, icon("play"))` */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props?: Props | null, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props ?? {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v as EventListener);
    else if (k === "value" || k === "checked") (el as unknown as Props)[k] = v;
    else el.setAttribute(k, v === true ? "" : String(v));
  }
  for (const c of children) if (c) el.append(c);
  return el;
}

const NS = "http://www.w3.org/2000/svg";
// 16x16 grid, 1.35 stroke. Entries prefixed "!" are filled.
const ICONS = {
  play: "!M5 3.2v9.6L12.8 8z", pause: "!M4.5 3.5h2.4v9H4.5zM9.1 3.5h2.4v9H9.1z",
  start: "M4 3.5v9M12 3.8 6.5 8l5.5 4.2z", end: "M12 3.5v9M4 3.8 9.5 8 4 12.2z",
  prev: "M10 3.5 5.5 8l4.5 4.5", next: "M6 3.5 10.5 8 6 12.5",
  eye: "M1.5 8S4 3.7 8 3.7 14.5 8 14.5 8 12 12.3 8 12.3 1.5 8 1.5 8zM8 10a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
  eyeOff: "M2 8s2.3 4.3 6 4.3c1 0 1.900-.3 2.700-.7M14 8s-2.300-4.300-6-4.300c-1 0-1.900.3-2.700.7M3 3l10 10",
  lock: "M4 7.200h8v5.800H4zM5.700 7.200V5.300a2.300 2.300 0 0 1 4.600 0v1.900",
  unlock: "M4 7.200h8v5.800H4zM5.700 7.200V5.300a2.300 2.300 0 0 1 4.400-.9",
  solo: "M8 11.500a3.500 3.500 0 1 0 0-7 3.500 3.500 0 0 0 0 7z", cube: "M8 1.800 13.500 5v6L8 14.200 2.500 11V5zM2.500 5 8 8.200 13.500 5M8 8.200v6",
  chevronDown: "M4 6l4 4 4-4", chevronRight: "M6 4l4 4-4 4", close: "M4 4l8 8M12 4l-8 8", plus: "M8 3v10M3 8h10",
  minus: "M3 8h10", trash: "M3 4.500h10M6.300 4.500V3h3.400v1.500M4.500 4.500l.6 8.500h5.800l.6-8.500", copy: "M5.500 5.500h7v7h-7zM10.500 5.500v-2h-7v7h2",
  undo: "M5.500 3 2.500 6l3 3M2.500 6h7a3.500 3.500 0 0 1 0 7H6", redo: "M10.500 3l3 3-3 3M13.500 6h-7a3.500 3.500 0 0 0 0 7H10",
  search: "M7 11.500a4.500 4.500 0 1 0 0-9 4.500 4.500 0 0 0 0 9zM10.300 10.300l3.200 3.200", download: "M8 2.500v8M4.800 7.500 8 10.700l3.200-3.200M3 13.300h10",
  cursor: "M4 2.500l8.500 5-3.700 1-1.900 3.600z", hand: "M5 8V4.300a1 1 0 0 1 2 0V7M7 7V3.300a1 1 0 0 1 2 0V7M9 7V4a1 1 0 0 1 2 0v5.500c0 2.500-1.300 4-3.500 4-1.800 0-2.700-.9-3.500-2.500L2.800 9a1 1 0 0 1 1.700-1L5 8.700",
  zoom: "M7 11.500a4.500 4.500 0 1 0 0-9 4.500 4.500 0 0 0 0 9zM10.300 10.300l3.200 3.200M7 5v4M5 7h4", text: "M3.500 4.500v-1.500h9v1.500M8 3v10M6.300 13h3.400",
  rect: "M2.500 4h11v8h-11z", graph: "M2.500 13V3M2.500 13h11M4 11c4 0 3-7 8.500-7", key: "!M8 3.500 12.500 8 8 12.500 3.500 8z",
  keyOutline: "M8 3.500 12.500 8 8 12.500 3.500 8z", split: "M8 2v12M2.500 5h3v6h-3M13.500 5h-3v6h3", magnet: "M4 3v5a4 4 0 0 0 8 0V3M4 5.500h2.300M9.700 5.500H12M6.300 3v5a1.700 1.700 0 0 0 3.400 0V3",
  safe: "M2 3h12v10H2zM4.500 5.300h7v5.400h-7z", compare: "M8 2v12M2.500 4h11v8h-11z", fx: "M7.500 3C5.500 2.500 5.500 4 5.300 5.500L4 13M3.500 7h4M8.500 7l4.500 6M13 7l-4.500 6",
  layers: "M8 2.500 14 6 8 9.500 2 6zM2.500 9 8 12.200 13.500 9", camera: "M2.500 5h7.500v6H2.500zM10 7.300 13.500 5v6L10 8.700", light: "M8 10.500a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM8 1.500v1M8 12.500v1M2.500 7.500h1M12.500 7.500h1",
  image: "M2.500 3.500h11v9h-11zM2.500 10.500l3-3 3 3 1.800-1.800 3.200 3M10.300 6.500h.1", audio: "M6 12.500V4l6-1.300v8.500M6 12.500a1.700 1.700 0 1 1-3.400 0 1.700 1.700 0 0 1 3.400 0zM12 11.200a1.700 1.700 0 1 1-3.400 0 1.700 1.700 0 0 1 3.400 0z",
  code: "M5.500 4.500 2 8l3.500 3.500M10.500 4.500 14 8l-3.500 3.500", sun: "M8 10.700a2.700 2.700 0 1 0 0-5.400 2.700 2.700 0 0 0 0 5.400zM8 1.500V3M8 13v1.500M1.500 8H3M13 8h1.500M3.400 3.400l1 1M11.600 11.600l1 1M3.400 12.600l1-1M11.600 4.400l1-1",
  moon: "M12.800 9.500A5.300 5.300 0 0 1 6.500 3.200 5.300 5.300 0 1 0 12.800 9.500z", check: "M3.500 8.300 6.700 11.500 12.500 5", warning: "M8 2.500 14.500 13.500h-13zM8 6.500v3.300M8 11.700v.1",
  fit: "M2.500 6V3h3M13.500 6V3h-3M2.500 10v3h3M13.500 10v3h-3", more: "M3.500 8h.1M8 8h.1M12.500 8h.1", loop: "M4 11.500 2.500 10 4 8.500M2.500 10h8.500a2.500 2.500 0 0 0 2.500-2.500M12 4.500 13.500 6 12 7.500M13.500 6H5a2.500 2.500 0 0 0-2.500 2.500",
  expr: "M6 3H5a1.500 1.500 0 0 0-1.500 1.500v2L2.500 8l1 1.500v2A1.500 1.500 0 0 0 5 13h1M10 3h1a1.500 1.500 0 0 1 1.500 1.500v2l1 1.500-1 1.500v2A1.500 1.500 0 0 1 11 13h-1",
  link: "M6.700 9.300a2.500 2.500 0 0 0 3.500 0l2.300-2.300a2.500 2.500 0 0 0-3.500-3.500l-.7.7M9.300 6.700a2.500 2.500 0 0 0-3.500 0L3.500 9a2.500 2.500 0 0 0 3.500 3.500l.7-.7",
  file: "M4 2.500h5l3 3v8H4zM9 2.500v3h3", folder: "M2.500 4h4l1.500 1.500h5.500v7h-11z", circle: "M8 13.500a5.500 5.500 0 1 0 0-11 5.500 5.500 0 0 0 0 11z",
  card: "M4.500 3.500h7a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2z", bar: "M2.500 8h11",
  prevFrame: "!M11 3.2v9.6L3.200 8z",
  curve: "M4.200 12c4.600 0 3-8 7.600-8M4.200 12a1.200 1.200 0 1 1-2.400 0 1.200 1.200 0 0 1 2.400 0zM14.200 4a1.200 1.200 0 1 1-2.400 0 1.200 1.200 0 0 1 2.400 0z",
  spark: "M8 2v3.200M8 10.800V14M2 8h3.200M10.800 8H14M3.800 3.800 6 6M10 10l2.200 2.200M12.200 3.800 10 6M6 10l-2.200 2.200",
  focus: "M8 13.500a5.500 5.500 0 1 0 0-11 5.500 5.500 0 0 0 0 11zM8 10.300a2.300 2.300 0 1 0 0-4.600 2.300 2.300 0 0 0 0 4.600z",
  tone: "M8 13.500a5.500 5.500 0 1 0 0-11 5.500 5.500 0 0 0 0 11zM8 2.500v11M8 5.500h4.500M8 8h5.500M8 10.500h4.500",
  wave: "M1.500 8c1.600-4.500 3.300-4.500 4.900 0s3.300 4.500 4.900 0c.8-2.200 1.600-3.300 3.200-3.300", grid: "M2.500 2.500h11v11h-11zM2.500 8h11M8 2.500v11",
  dots: "M4 4h.1M8 4h.1M12 4h.1M4 8h.1M8 8h.1M12 8h.1M4 12h.1M8 12h.1M12 12h.1", clock: "M8 13.500a5.500 5.500 0 1 0 0-11 5.500 5.500 0 0 0 0 11zM8 5v3.200l2.200 1.300",
  centerH: "M8 2v12M3.500 5.500h9v5h-9z", centerV: "M2 8h12M5.500 3.500h5v9h-5z",
  alignLeft: "M2.500 4h11M2.500 8h7M2.500 12h9", alignCenter: "M2.500 4h11M4.500 8h7M3.500 12h9", alignRight: "M2.500 4h11M6.500 8h7M4.500 12h9", alignJustify: "M2.500 4h11M2.500 8h11M2.500 12h11",
  playLine: "M5 3.300v9.400L12.600 8z", pauseLine: "M5.500 3.500v9M10.500 3.500v9", toStart: "M3.500 3.500v9M12.500 3.500 6 8l6.500 4.500z", toEnd: "M12.500 3.500v9M3.500 3.500 10 8l-6.500 4.500z",
  stepBack: "M10 4 5.300 8l4.700 4z", stepNext: "M6 4l4.700 4L6 12z", volume: "M2.500 6.300h2L7.700 3.500v9L4.500 9.700h-2zM10 6.200a2.600 2.600 0 0 1 0 3.600M12 4.300a5.300 5.300 0 0 1 0 7.400",
  volumeOff: "M2.500 6.300h2L7.700 3.500v9L4.500 9.700h-2zM10.300 6.300l3.400 3.400M13.700 6.300l-3.400 3.400", move: "M8 1.700v12.600M1.700 8h12.600M6.200 3.500 8 1.700l1.800 1.800M6.200 12.500 8 14.300l1.800-1.800M3.500 6.200 1.700 8l1.800 1.800M12.500 6.200 14.300 8l-1.800 1.800",
  grid3: "M2.500 2.500h11v11h-11zM2.500 6.200h11M2.500 9.800h11M6.200 2.500v11M9.800 2.500v11", list: "M2.500 4h11M2.500 8h11M2.500 12h11", pencil: "M3 13l.8-3.200L10.600 3a1.400 1.400 0 0 1 2 0l.4.4a1.400 1.400 0 0 1 0 2L6.200 12.200z",
  film: "M2.500 3.500h11v9h-11zM5 3.500v9M11 3.500v9M2.500 8h11M2.500 5.800H5M2.500 10.200H5M11 5.800h2.500M11 10.200h2.500", reset: "M3 3.500v3.200h3.200M3.300 6.500A5.200 5.200 0 1 1 2.900 9.300",
  fadeIn: "M2.500 12.500h11v-9z", fadeOut: "M13.500 12.500h-11v-9z", pan: "M1.800 8h12.400M4.300 5.500 1.800 8l2.500 2.500M11.700 5.500 14.200 8l-2.500 2.500", speed: "M2.800 11.500a5.800 5.800 0 1 1 10.400 0M8 9.500l2.700-3.700",
  rotate: "M13 3.500v3.200H9.800M12.700 6.500a5.200 5.200 0 1 0 .4 2.800", opacity: "M8 2.500c2.300 2.600 3.800 4.600 3.800 6.700a3.800 3.800 0 0 1-7.600 0C4.200 7.100 5.700 5.100 8 2.500z", scale: "M6.500 9.500 2.800 13.200M2.800 10v3.200H6M9.500 6.500l3.700-3.700M13.200 6V2.800H10",
} as const;
export type IconName = keyof typeof ICONS;

export function icon(name: IconName, size = 16): SVGSVGElement {
  const d = ICONS[name];
  const fill = d.startsWith("!");
  const svg = document.createElementNS(NS, "svg");
  for (const [k, v] of Object.entries({ viewBox: "0 0 16 16", width: size, height: size, "aria-hidden": "true", class: "icon" })) svg.setAttribute(k, String(v));
  const p = document.createElementNS(NS, "path");
  for (const [k, v] of Object.entries({
    d: fill ? d.slice(1) : d, fill: fill ? "currentColor" : "none",
    ...(fill ? {} : { stroke: "currentColor", "stroke-width": 1.35, "stroke-linecap": "round", "stroke-linejoin": "round" }),
  })) p.setAttribute(k, String(v));
  svg.append(p);
  return svg;
}

/** The aperture mark: six blades, alternating cobalt and its highlight. */
export function brandMark(size: number): SVGSVGElement {
  const blades = ["M48.89 5.34L84.9 26.13L64.92 48.04L57.87 33.6z", "M85.4 27.44L85.4 69.02L56.42 62.67L65.41 49.35z", "M84.51 70.1L48.5 90.89L39.51 62.63L55.54 63.75z",
    "M47.11 90.66L11.1 69.87L31.08 47.96L38.13 62.4z", "M10.6 68.56L10.6 26.98L39.58 33.33L30.59 46.65z", "M11.49 25.9L47.5 5.11L56.49 33.37L40.46 32.25z"];
  const svg = document.createElementNS(NS, "svg");
  for (const [k, v] of Object.entries({ viewBox: "0 0 96 96", width: size, height: size, role: "img", "aria-label": "HyperRattle", class: "mark" })) svg.setAttribute(k, String(v));
  blades.forEach((d, i) => {
    const p = document.createElementNS(NS, "path");
    p.setAttribute("d", d);
    p.setAttribute("fill", i % 2 ? "#8FA8FF" : "#335CFF");
    svg.append(p);
  });
  return svg;
}

export interface NumberOpts {
  label: string;
  value: number;
  /** Change per dragged pixel. Shift = x10, Alt = x0.1. */
  step?: number;
  min?: number;
  max?: number;
  precision?: number;
  unit?: string;
  /** Short caption drawn inside the field; it scrubs too. */
  prefix?: string;
  /** Sign before the number that says what it is. */
  glyph?: IconName;
  /** Always shows `precision` decimals. */
  fixed?: boolean;
  testid?: string;
  /** Turns the field into a slider-pill: the value fills it between these ends, and a drag follows the pointer. */
  range?: readonly [from: number, to: number];
  /** `coalesce` is stable for one drag, so the whole gesture is one undo step. */
  onInput: (value: number, coalesce: string) => void;
  onScrub?: (active: boolean) => void;
}
export interface NumberField { el: HTMLElement; set(value: number): void }

let gesture = 0;

/** After Effects style number: drag to scrub, click to type, arrows to nudge. */
export function numberField(o: NumberOpts): NumberField {
  const step = o.step ?? 1;
  const precision = o.precision ?? (step < 1 ? 2 : 1);
  let value = o.value;
  let dragging = false;
  const fmt = (v: number) => (o.fixed ? (Math.abs(v) < 1e-9 ? 0 : v).toFixed(precision) : String(Number(v.toFixed(precision))));
  const clamp = (v: number) => Math.min(o.max ?? Infinity, Math.max(o.min ?? -Infinity, v));
  const input = h("input", { class: "num-input", type: "text", inputmode: "decimal", spellcheck: "false", "aria-label": o.label, "data-testid": o.testid, value: fmt(value) });
  const el = h("span", { class: "num", title: o.prefix || o.glyph ? o.label : undefined }, o.glyph ? icon(o.glyph, 14) : null, o.prefix ? h("span", { class: "num-prefix" }, o.prefix) : null, input, o.unit ? h("span", { class: "num-unit" }, o.unit) : null);
  const { range } = o;
  if (range) el.classList.add("slider");
  const fill = () => { if (range) el.style.setProperty("--at", String(Math.min(1, Math.max(0, (value - range[0]) / (range[1] - range[0]))))); };
  const show = () => { input.value = fmt(value); };
  const commit = (v: number, key: string) => { value = Number(clamp(v).toFixed(precision)); show(); fill(); o.onInput(value, key); };

  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || (e.target as Element).closest("button") || (e.target === input && document.activeElement === input)) return;
    e.preventDefault();
    const x0 = e.clientX, v0 = value, key = `num-${++gesture}`, perPixel = range ? (range[1] - range[0]) / el.clientWidth : step;
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      const dx = m.clientX - x0;
      if (!dragging && Math.abs(dx) < 3) return;
      if (!dragging) { dragging = true; el.classList.add("scrubbing"); o.onScrub?.(true); }
      const v = v0 + dx * perPixel * (m.altKey ? 0.1 : m.shiftKey && !range ? 10 : 1);
      // A pill lands on whole steps; Alt gives the values in between.
      commit(range && !m.altKey ? Math.round(v / step) * step : v, key);
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      if (dragging) { dragging = false; el.classList.remove("scrubbing"); o.onScrub?.(false); }
      else { input.focus(); input.select(); }
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  });
  input.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter") input.blur();
    else if (e.key === "Escape") { show(); input.blur(); }
    else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      commit(value + (e.key === "ArrowUp" ? 1 : -1) * step * (e.shiftKey ? 10 : 1), "");
    }
  });
  input.addEventListener("blur", () => {
    const v = Number(input.value);
    if (input.value.trim() !== "" && Number.isFinite(v) && v !== Number(fmt(value))) commit(v, "");
    else show();
  });
  fill();
  return {
    el,
    set(v) { value = v; fill(); if (!dragging && document.activeElement !== input) show(); },
  };
}
