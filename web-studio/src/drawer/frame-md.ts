import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
import type { HfDocument } from "../core/types";
import { download } from "../export/download";

const COLOR = /#[0-9a-fA-F]{8}\b|#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3,4}\b|(?:rgba?|hsla?)\([^)]*\)/g;
const q = (s: string) => JSON.stringify(s);
/** Code-unit order: `localeCompare` would vary between machines. */
const byKey = <T>(a: [string, T], b: [string, T]) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0);
const sorted = <T>(m: Iterable<[string, T]>) => [...m].sort(byKey);

/** Design spec of a composition: normative YAML frontmatter plus a short factual body. */
export function frameMd(doc: HfDocument): string {
  const colors = new Map<string, Set<string>>();
  const type = new Map<string, { family: string; size: number | null; weight: number | null; users: string[] }>();
  const addColors = (value: string, user: string) => {
    for (const c of value.match(COLOR) ?? []) {
      const key = c.toLowerCase();
      let users = colors.get(key);
      if (!users) colors.set(key, (users = new Set()));
      users.add(user);
    }
  };
  addColors(doc.background, "background");
  for (const e of doc.elements) {
    for (const [prop, value] of Object.entries(e.style.css_raw)) if (!prop.startsWith("data-")) addColors(value, e.id);
    addColors(`${e.style.color ?? ""} ${e.style.background ?? ""}`, e.id);
    if (e.kind !== "text") continue;
    const { font_family: family, font_size: size, font_weight: weight } = e.style;
    if (!family && size === null) continue;
    const key = [family ?? "inherit", size ?? "auto", weight ?? 400].join("|");
    const entry = type.get(key) ?? { family: family ?? "inherit", size, weight, users: [] };
    entry.users.push(e.id);
    type.set(key, entry);
  }
  const palette = sorted(colors);
  const styles = sorted(type);
  const map = (title: string, entries: [string, string][]) =>
    entries.length ? [`${title}:`, ...entries.map(([k, v]) => `  ${q(k)}: ${v}`)] : [`${title}: {}`];
  const lines = [
    "---",
    `name: ${q(doc.composition_id)}`,
    `frame: { width: ${doc.width}, height: ${doc.height}, fps: ${doc.fps}, duration: ${doc.duration} }`,
    ...map("colors", palette.map(([c], i) => [`color-${i + 1}`, q(c)])),
    ...map("typography", styles.map(([, t], i) => [`type-${i + 1}`,
      `{ fontFamily: ${q(t.family)}${t.size === null ? "" : `, px: ${t.size}`}, weight: ${t.weight ?? 400} }`])),
    ...map("tokens", sorted(Object.entries(doc.frame_tokens)).map(([k, v]) => [k, q(v)])),
    ...map("variables", sorted(Object.entries(doc.variables)).map(([k, v]) => [k, q(v)])),
    "---",
    "",
    `# ${doc.composition_id}`,
    "",
    `${doc.width}×${doc.height}, ${doc.fps} fps, ${doc.duration} s. Background \`${doc.background}\`.`,
  ];
  if (palette.length) lines.push("", "## Colors", "", ...palette.map(([c, users], i) => `- color-${i + 1} \`${c}\`: ${[...users].join(", ")}`));
  if (styles.length) lines.push("", "## Typography", "", ...styles.map(([, t], i) => `- type-${i + 1} ${t.family}: ${t.users.join(", ")}`));
  return `${lines.join("\n")}\n`;
}

export function mountFrameMd(root: HTMLElement, store: Store): void {
  const vars = h("div", { class: "fm-vars" });
  const out = h("pre", { class: "fm-out", tabindex: "0", "aria-label": "frame.md" });
  const copy = h("button", { class: "ibtn", "aria-label": "Copy frame.md", title: "Copy frame.md" }, icon("copy"));
  const save = h("button", { class: "ibtn", "aria-label": "Download frame.md", title: "Download frame.md" }, icon("download"));
  root.append(h("div", { class: "dw-bar" }, h("span", { class: "dw-gap" }), copy, save), h("div", { class: "dw-scroll" }, vars, out));
  copy.addEventListener("click", () => void navigator.clipboard.writeText(out.textContent ?? "").catch(() => store.set({ error: "Clipboard unavailable" })));
  save.addEventListener("click", () => download(out.textContent ?? "", "frame.md", "text/markdown"));

  const rows = new Map<string, { row: HTMLElement; input: HTMLInputElement; swatch: HTMLElement }>();
  const update = () => {
    const doc = store.s.doc;
    out.textContent = doc ? frameMd(doc) : "";
    copy.disabled = save.disabled = !doc;
    const entries = sorted(Object.entries(doc?.variables ?? {}));
    // Rows are reused so a focused field survives recompiles.
    for (const [name, r] of rows) if (!entries.some(([n]) => n === name)) { r.row.remove(); rows.delete(name); }
    for (const [name, value] of entries) {
      let r = rows.get(name);
      if (!r) {
        const input = h("input", { class: "field mono", "aria-label": `Variable ${name}`, spellcheck: "false" });
        const swatch = h("span", { class: "fm-swatch" });
        input.addEventListener("change", () => void store.patch({ op: "set_variable", name, value: input.value }, undefined, `Set ${name}`));
        input.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Enter") input.blur(); });
        r = { row: h("label", { class: "fm-var" }, h("span", { class: "fm-name", title: name }, name), swatch, input), input, swatch };
        rows.set(name, r);
        vars.append(r.row);
      }
      if (document.activeElement !== r.input) r.input.value = value;
      const color = CSS.supports("color", value);
      // "" rather than "visible", which would show through the hidden drawer pane.
      r.swatch.style.visibility = color ? "" : "hidden";
      r.swatch.style.background = color ? value : "";
    }
  };
  store.on(["doc"], update);
  update();
}
