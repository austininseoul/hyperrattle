// Effects and presets browser, shown in the left drawer. Rows are built once per catalogue; searching only toggles `hidden`.
import { defaultTarget } from "../core/actions";
import { h, icon, type IconName } from "../core/dom";
import type { Store } from "../core/store";
import { score } from "./search";
import "./effects.css";

interface Item { id: string; name: string; category: string; description: string }
interface Row { item: Item; el: HTMLButtonElement }
interface Group { name: string; el: HTMLElement; head: HTMLButtonElement; list: HTMLElement; count: HTMLElement; rows: Row[]; open: boolean }
type Tab = "effects" | "presets";

/** First match wins; the engine names categories the way After Effects does. */
const GLYPHS: [RegExp, IconName][] = [
  [/recent/i, "clock"], [/blur|sharp/i, "focus"], [/colou?r|grade|look/i, "tone"], [/distort|warp/i, "wave"], [/generat/i, "grid"], [/noise|grain/i, "dots"],
  [/perspective|3d/i, "cube"], [/simulat|particle/i, "spark"], [/time/i, "clock"], [/transition/i, "split"], [/key|matte/i, "safe"], [/text/i, "text"], [/motion|anim/i, "curve"], [/styl/i, "sun"],
];
const glyph = (category: string): IconName => GLYPHS.find(([re]) => re.test(category))?.[1] ?? "fx";

/** Miniature of what a preset does, from its name: three stages of the move, or one treated sample. */
function presetArt(item: Item): HTMLElement {
  const name = `${item.name} ${item.id}`.toLowerCase();
  const kind = /typ(e|ing)|word|letter|decod|scrambl/.test(name) ? "type" : /blur|dream|soft/.test(name) ? "blur" : /glow|neon|bloom|light/.test(name) ? "glow"
    : /spin|rotat|flip|swing/.test(name) ? "spin" : /pop|scale|zoom|bounce|punch|elastic|pulse/.test(name) ? "grow" : /rise|slide|up|drift|drop|fly|push|kinetic/.test(name) ? "move"
    : /grade|cinema|film|colou?r|tone|look|vhs|retro/.test(name) ? "tone" : /fade|dissolve/.test(name) ? "fade" : "move";
  const sample = ["type", "blur", "glow"].includes(kind);
  return h("span", { class: `pre-art pre-${kind}` }, ...(sample ? [h("b", null, "Aa")] : [h("i", null), h("i", null), h("i", null)]));
}

const RECENT_KEY = "hyperrattle.recent-effects";
const RECENT_MAX = 6;

function loadRecent(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").slice(0, RECENT_MAX) : [];
  } catch {
    return []; // Storage blocked or corrupt: recents are a convenience only.
  }
}

export function mountEffects(root: HTMLElement, store: Store): void {
  let tab: Tab = store.s.rail === "presets" ? "presets" : "effects";
  /** Category picked with a chip; empty shows all. */
  let only = "";
  let groups: Group[] = [];
  let active: Row | null = null;
  let recent = loadRecent();
  const closed = new Set<string>();

  const search = h("input", { class: "field fx-search", type: "search", "data-testid": "effects-search", title: "Search (Ctrl+F or /)", spellcheck: "false" });
  /** The drawer shows this browser: open, and on one of its two tabs. */
  const shown = () => store.s.railOpen && store.s.rail !== "elements";
  const chips = h("div", { class: "fx-chips", role: "group", "aria-label": "Category" });
  const hint = h("div", { class: "fx-hint" });
  const list = h("div", { class: "fx-list" });
  const empty = h("div", { class: "fx-empty", hidden: true }, "No matches. Try another word or category.");
  const info = h("div", { class: "fx-info" });
  const panel = h("div", { class: "fx" }, h("div", { class: "fx-top" }, icon("search", 14), search), chips, hint, empty, list, info);
  root.append(panel);

  /** The selected layers, or the front visual layer, which then becomes the selection. */
  function targets(): string[] {
    if (store.s.selection.length) return store.s.selection;
    const el = defaultTarget(store);
    if (!el) { store.hint("Add a layer first, then apply an effect"); return []; }
    store.set({ selection: [el.id] });
    return [el.id];
  }

  function apply(item: Item): void {
    const picked = store.s.selection.length > 0, ids = targets();
    if (!ids.length) return;
    if (!picked) store.hint(`${item.name} applied to ${store.selected?.name ?? ids[0]}`);
    if (tab === "presets") {
      for (const id of ids) void store.applyPreset(id, item.id);
      return;
    }
    void store.patch(ids.map((id) => ({
      op: "add_effect", element_id: id, effect: { effect_id: item.id, display_name: item.name, enabled: true, params: {} },
    })), undefined, `Add ${item.name}`);
    recent = [item.id, ...recent.filter((id) => id !== item.id)].slice(0, RECENT_MAX);
    try { localStorage.setItem(RECENT_KEY, JSON.stringify(recent)); } catch { /* storage blocked */ }
    paintRecent();
  }

  function makeRow(item: Item, isRecent = false): Row {
    const row: Row = {
      item,
      el: h("button", {
        class: tab === "presets" ? "fx-row pre-card" : "fx-row", type: "button", tabindex: "-1",
        "data-testid": isRecent ? "recent-effect-item" : (tab === "effects" ? "effect-item" : "preset-item"),
        [tab === "effects" ? "data-effect-id" : "data-preset-id"]: item.id,
      }, tab === "presets" ? presetArt(item) : null, h("span", { class: "fx-name" }, item.name), icon("plus", 14)),
    };
    row.el.addEventListener("pointerenter", () => showInfo(item));
    row.el.addEventListener("click", () => { setActive(row); apply(item); });
    return row;
  }

  function makeGroup(name: string, rows: Row[]): Group {
    const count = h("span", { class: "fx-count" }, String(rows.length));
    const head = h("button", { class: "fx-cat", type: "button" });
    const box = h("div", { class: tab === "presets" ? "pre-grid" : null }, ...rows.map((r) => r.el));
    const g: Group = { name, el: h("div", { class: "fx-group" }, head, box), head, list: box, count, rows, open: !closed.has(`${tab}:${name}`) };
    head.addEventListener("click", () => {
      g.open = !g.open;
      if (g.open) closed.delete(`${tab}:${name}`); else closed.add(`${tab}:${name}`);
      paintGroup(g, g.open);
    });
    paintGroup(g, g.open);
    return g;
  }

  function paintGroup(g: Group, open: boolean): void {
    g.head.replaceChildren(h("span", { class: "fx-glyph" }, icon(glyph(g.name), 15)), h("span", null, g.name), g.count, icon(open ? "chevronDown" : "chevronRight", 12));
    g.head.setAttribute("aria-expanded", String(open));
    g.list.hidden = !open;
  }

  function showInfo(item: Item | null): void {
    const target = store.selected?.name ?? defaultTarget(store)?.name;
    info.replaceChildren(...(item ? [
      h("strong", null, item.name),
      h("span", null, item.description || item.category),
    ] : [h("span", null, target ? `Click to apply to ${target}` : "Add a layer to apply effects to")]));
  }
  list.addEventListener("pointerleave", () => showInfo(active?.item ?? null));

  function buildChips(): void {
    const chip = (name: string, label: string) =>
      h("button", { class: "pill", type: "button", "aria-pressed": String(only === name), onclick: () => { only = name; buildChips(); filter(false); list.scrollTop = 0; } }, label);
    const at = chips.scrollLeft;
    chips.replaceChildren(chip("", "All"), ...[...new Set(catalogue().map((i) => i.category))].map((c) => chip(c, c)));
    chips.scrollLeft = at;
  }

  const catalogue = (): Item[] => (tab === "effects" ? store.s.effects : store.s.presets);

  function build(): void {
    const byCategory = new Map<string, Item[]>();
    for (const item of catalogue()) {
      const items = byCategory.get(item.category);
      if (items) items.push(item); else byCategory.set(item.category, [item]);
    }
    groups = [...byCategory].map(([name, items]) => makeGroup(name, items.map((item) => makeRow(item))));
    active = null;
    only = "";
    const label = tab === "effects" ? "Search effects" : "Search presets";
    search.placeholder = label;
    search.setAttribute("aria-label", label);
    list.replaceChildren(...groups.map((g) => g.el));
    buildChips();
    paintRecent();
  }

  function paintRecent(): void {
    if (groups[0]?.name === "Recently used") {
      if (active && groups[0].rows.includes(active)) setActive(null);
      groups.shift()!.el.remove();
    }
    if (tab === "effects") {
      const items = recent.flatMap((id) => store.s.effects.find((e) => e.id === id) ?? []);
      if (items.length) {
        const g = makeGroup("Recently used", items.map((item) => makeRow(item, true)));
        groups.unshift(g);
        list.prepend(g.el);
      }
    }
    filter(false);
  }

  const visible = (): Row[] => groups.flatMap((g) => (g.el.hidden || g.list.hidden ? [] : g.rows.filter((r) => !r.el.hidden)));

  function setActive(row: Row | null): void {
    active?.el.classList.remove("active");
    active = row;
    row?.el.classList.add("active");
    row?.el.scrollIntoView({ block: "nearest" });
    showInfo(row?.item ?? null);
  }

  function filter(pickBest: boolean): void {
    const q = search.value.trim();
    let best: Row | null = null;
    let bestScore = -Infinity;
    // Once a name contains the words, matches on scattered letters or on the category are noise.
    const scores = new Map(groups.flatMap((g) => g.rows).map((r) => [r, score(q, [r.item.name, r.item.id, r.item.category])]));
    const terms = q.toLowerCase().split(/\s+/), named = (r: Row) => terms.every((t) => r.item.name.toLowerCase().includes(t));
    const byName = q !== "" && [...scores.keys()].some(named);
    for (const g of groups) {
      let n = 0;
      const recents = g.name === "Recently used", skip = recents ? q !== "" || only !== "" : only !== "" && g.name !== only;
      for (const r of g.rows) {
        const s = scores.get(r) ?? null;
        r.el.hidden = skip || s === null || (byName && !named(r));
        if (r.el.hidden || s === null) continue;
        n++;
        if (s > bestScore) { best = r; bestScore = s; }
      }
      g.el.hidden = n === 0;
      g.count.textContent = String(n);
      // A query opens every matching group; clearing it restores the user's folding.
      if (g.list.hidden === (q !== "" || g.open)) paintGroup(g, q !== "" || g.open);
    }
    empty.hidden = groups.some((g) => !g.el.hidden);
    if (pickBest) setActive(q ? best : null);
  }

  search.addEventListener("input", () => filter(true));
  search.addEventListener("search", () => filter(true));
  panel.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      const rows = visible();
      const at = active ? rows.indexOf(active) : -1;
      const next = e.key === "ArrowDown" ? Math.min(rows.length - 1, at + 1) : Math.max(0, at - 1);
      setActive(rows[next] ?? null);
    } else if (e.key === "Enter" && e.target === search) {
      e.preventDefault();
      e.stopPropagation();
      if (active && !active.el.hidden) apply(active.item);
    } else if (e.key === "Escape") {
      e.stopPropagation();
      if (search.value) { search.value = ""; filter(true); } else search.blur();
    } else if (e.target === search) e.stopPropagation();
  });
  window.addEventListener("keydown", (e) => {
    const t = e.target;
    const typing = t instanceof HTMLElement && (t.isContentEditable || t.matches("input, textarea, select"));
    const find = (e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "f";
    if (!find && !(e.key === "/" && !typing && !e.ctrlKey && !e.metaKey)) return;
    if (!panel.isConnected) return;
    e.preventDefault();
    store.set({ railOpen: true, ...(store.s.rail === "elements" ? { rail: "effects" as const } : {}) });
    // The panel becomes visible when the store has told its subscribers.
    queueMicrotask(() => { search.focus(); search.select(); });
  });

  function syncTarget(): void {
    const target = store.selected ? null : defaultTarget(store);
    hint.hidden = target === null;
    if (target) hint.textContent = `No layer selected. A click applies to ${target.name}.`;
    if (!active) showInfo(null);
  }
  store.on(["effects", "presets"], build);
  store.on(["rail"], () => {
    const { rail } = store.s;
    if (rail === "elements" || rail === tab) return;
    tab = rail;
    search.value = "";
    build();
  });
  store.on(["selection", "doc", "frame"], () => { if (shown() && !store.s.playing) syncTarget(); });
  store.on(["rail", "railOpen"], syncTarget);
  build();
  syncTarget();
}
