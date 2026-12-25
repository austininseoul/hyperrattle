// Nothing selected: composition settings, CSS variables and lint diagnostics.
import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
import { colorField, num, row, textField, type Syncs } from "./fields";

const START_TAG = /<[a-zA-Z][\w-]*(?:\s+[^\s"'>/=]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+))?)*\s*\/?>/g;

/** Sets the inline background of the composition root, touching only its start tag. */
export function withRootBackground(html: string, color: string): string | null {
  // Comments are blanked (same length) so a commented-out root is never edited.
  const scan = html.replace(/<!--[\s\S]*?-->/g, (c) => " ".repeat(c.length));
  for (const m of scan.matchAll(START_TAG)) {
    if (!/\sdata-composition-id\s*=/.test(m[0])) continue;
    const style = /(\sstyle\s*=\s*)(?:"([^"]*)"|'([^']*)')/.exec(m[0]);
    const value = color.replace(/["'<>;]/g, "");
    const kept = (style?.[2] ?? style?.[3] ?? "").split(/;(?![^(]*\))/).map((d) => d.trim())
      .filter((d) => d && !/^background(-color)?\s*:/i.test(d));
    if (value) kept.push(`background: ${value}`);
    const quote = style?.[3] !== undefined ? "'" : '"';
    const attr = ` style=${quote}${kept.join("; ")}${quote}`;
    const tag = style
      ? m[0].slice(0, style.index) + attr + m[0].slice(style.index + style[0].length)
      : m[0].replace(/\s*\/?>$/, (end) => attr + end);
    return html.slice(0, m.index) + tag + html.slice(m.index + m[0].length);
  }
  return null;
}

export const compositionKey = (store: Store): string =>
  `${Object.keys(store.s.doc?.variables ?? {}).join("|")}#${JSON.stringify(store.s.doc?.diagnostics ?? [])}`;

const SIZES: [label: string, note: string, width: number, height: number][] = [
  ["16:9", "HD", 1920, 1080], ["9:16", "Reels", 1080, 1920], ["1:1", "Square", 1080, 1080], ["16:9", "4K UHD", 3840, 2160],
];
const BACKDROPS: [color: string, name: string][] = [
  ["#0d0e11", "Ink"], ["#20232b", "Graphite"], ["#ffffff", "White"], ["#f1ede4", "Paper"], ["#12305c", "Navy"], ["#335cff", "Blue"], ["#0f5b4c", "Pine"], ["#e8542f", "Vermilion"],
];

export function buildComposition(store: Store, syncs: Syncs): Node[] {
  const doc = () => store.s.doc!;
  const meta = (p: "width" | "height" | "fps" | "duration", label: string, unit: string, min: number, step = 1) =>
    num(store, syncs, {
      label, unit: unit || undefined, prefix: p === "width" ? "W" : p === "height" ? "H" : undefined, min, step, precision: p === "duration" || p === "fps" ? 3 : 0, get: () => doc()[p],
      put: (v, key) => void store.patch({ op: "set_composition_meta", [p]: v }, key, `Composition ${p}`),
    });
  const group = (title: string, ...children: Node[]) =>
    h("section", { class: "i-sec" }, h("h3", { class: "i-title" }, title), h("div", { class: "i-body" }, ...children));
  const setBackground = (v: string, key?: string) => {
    const html = withRootBackground(store.s.html, v);
    if (html !== null) void store.setHtml(html, key);
  };
  const sizes = SIZES.map(([ratio, note, width, height]) => {
    const long = Math.max(width, height);
    const b = h("button", {
      class: "i-size", type: "button", title: `${width} × ${height}. Layers keep their position and size.`,
      onclick: () => void store.patch({ op: "set_composition_meta", width, height }, undefined, `Resize to ${width} × ${height}`),
    }, h("span", { class: "i-ratio" }, h("i", { style: `width:${(24 * width) / long}px;height:${(24 * height) / long}px` })), h("strong", null, ratio), h("small", null, note));
    const sync = () => b.setAttribute("aria-pressed", String(doc().width === width && doc().height === height));
    sync();
    syncs.push(sync);
    return b;
  });
  const backdrops = BACKDROPS.map(([color, name]) =>
    h("button", { class: "i-chip", type: "button", style: `--c:${color}`, title: name, "aria-label": `${name} background`, onclick: () => setBackground(color) }));
  const tip = h("section", { class: "i-tip" }, h("strong", null, "Quick start"),
    ...[["Click a layer to edit it, or drag it on the canvas."], ["Double-click text on the canvas to retype it."], ["Split at the playhead", "S"], ["Play or pause", "Space"], ["Duplicate", "Ctrl+D"], ["Undo", "Ctrl+Z"]]
      .map(([text, key]) => h("div", null, h("span", null, text!), key ? h("kbd", null, key) : null)));
  const variables = Object.keys(doc().variables).map((name) =>
    row(name, textField(syncs, {
      label: name, mono: true, get: () => doc().variables[name] ?? "",
      put: (value) => void store.patch({ op: "set_variable", name, value }, undefined, `Set ${name}`),
    })));
  const diagnostics = doc().diagnostics.map((d) => {
    const item = h("button", {
      class: `i-diag ${d.severity}`, type: "button", title: `${d.code}: ${d.message}`, disabled: !d.element_id,
      onclick: () => store.set({ selection: [d.element_id!] }),
    }, icon(d.severity === "info" ? "code" : "warning", 12), h("span", null, d.message));
    return item;
  });
  return [
    group("Composition",
      h("div", { class: "i-sizes" }, ...sizes),
      row("Size", meta("width", "Width", "", 1), meta("height", "Height", "", 1)),
      row("Frame rate", meta("fps", "Frame rate", "fps", 1)),
      row("Duration", meta("duration", "Duration", "s", 0.001, 0.02)),
      row("Background", colorField(syncs, {
        label: "Composition background", get: () => doc().background,
        put: setBackground,
      })),
      h("div", { class: "i-chips" }, ...backdrops)),
    ...(variables.length ? [group("CSS variables", ...variables)] : []),
    group("Diagnostics", ...(diagnostics.length ? diagnostics : [h("div", { class: "i-empty ok" }, icon("check", 12), "No problems")])),
    tip,
  ];
}
