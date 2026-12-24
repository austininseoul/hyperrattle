// Effects and presets browser. Rows are built once per catalogue; searching only toggles `hidden`.
import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
import { score } from "./search";
import "./effects.css";

interface Item { id: string; name: string; category: string; description: string }
interface Row { item: Item; el: HTMLButtonElement }
interface Group { name: string; el: HTMLElement; head: HTMLButtonElement; list: HTMLElement; count: HTMLElement; rows: Row[]; open: boolean }
type Tab = "effects" | "presets";

const RECENT_KEY = "hyperrattle.recent-effects";
const RECENT_MAX = 8;

function loadRecent(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").slice(0, RECENT_MAX) : [];
  } catch {
    return []; // Storage blocked or corrupt: recents are a convenience only.
  }
}

export function mountEffects(root: HTMLElement, store: Store): void {
  let tab: Tab = "effects";
  let groups: Group[] = [];
  let active: Row | null = null;
  let recent = loadRecent();
  const closed = new Set<string>();

  const search = h("input", { class: "field fx-search", type: "search", placeholder: "Search", "aria-label": "Search effects and presets", title: "Search (Ctrl+F or /)", spellcheck: "false" });
  const tabButton = (t: Tab, label: string) =>
    h("button", { class: "fx-tab", type: "button", role: "tab", "aria-selected": String(t === tab), onclick: () => { tab = t; for (const [k, b] of tabs) b.setAttribute("aria-selected", String(k === t)); build(); } }, label);
  const tabs: [Tab, HTMLButtonElement][] = [["effects", tabButton("effects", "Effects")], ["presets", tabButton("presets", "Presets")]];
  const hint = h("div", { class: "fx-hint" }, "Select a layer to apply");
  const list = h("div", { class: "fx-list" });
  const panel = h("div", { class: "fx" },
    h("div", { class: "fx-tabs", role: "tablist" }, ...tabs.map(([, b]) => b)),
    h("div", { class: "fx-top" }, icon("search", 14), search), hint, list);
  root.append(panel);

  function apply(item: Item): void {
    const ids = store.s.selection;
    if (!ids.length) return;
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

  function makeRow(item: Item): Row {
    const row: Row = {
      item,
      el: h("button", { class: "fx-row", type: "button", tabindex: "-1", title: item.description || item.name, "aria-disabled": String(!store.selected) }, item.name),
    };
    row.el.addEventListener("click", () => { setActive(row); apply(item); });
    return row;
  }

  function makeGroup(name: string, rows: Row[]): Group {
    const count = h("span", { class: "fx-count" }, String(rows.length));
    const head = h("button", { class: "fx-cat", type: "button" });
    const box = h("div", null, ...rows.map((r) => r.el));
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
    g.head.replaceChildren(icon(open ? "chevronDown" : "chevronRight", 12), h("span", null, g.name), g.count);
    g.head.setAttribute("aria-expanded", String(open));
    g.list.hidden = !open;
  }

  const catalogue = (): Item[] => (tab === "effects" ? store.s.effects : store.s.presets);

  function build(): void {
    const byCategory = new Map<string, Item[]>();
    for (const item of catalogue()) {
      const items = byCategory.get(item.category);
      if (items) items.push(item); else byCategory.set(item.category, [item]);
    }
    groups = [...byCategory].map(([name, items]) => makeGroup(name, items.map(makeRow)));
    active = null;
    list.replaceChildren(...groups.map((g) => g.el));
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
        const g = makeGroup("Recently used", items.map(makeRow));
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
  }

  function filter(pickBest: boolean): void {
    const q = search.value.trim();
    let best: Row | null = null;
    let bestScore = -Infinity;
    for (const g of groups) {
      let n = 0;
      const duplicate = g.name === "Recently used" && q !== "";
      for (const r of g.rows) {
        const s = duplicate ? null : score(q, [r.item.name, r.item.id, r.item.category]);
        r.el.hidden = s === null;
        if (s === null) continue;
        n++;
        if (s > bestScore) { best = r; bestScore = s; }
      }
      g.el.hidden = n === 0;
      g.count.textContent = String(n);
      // A query opens every matching group; clearing it restores the user's folding.
      if (g.list.hidden === (q !== "" || g.open)) paintGroup(g, q !== "" || g.open);
    }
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
    search.focus();
    search.select();
  });

  function enable(): void {
    const off = !store.selected;
    hint.hidden = !off;
    for (const g of groups) for (const r of g.rows) r.el.setAttribute("aria-disabled", String(off));
  }

  store.on(["effects", "presets"], build);
  store.on(["selection", "doc"], () => { if (hint.hidden === !store.selected) enable(); });
  build();
  enable();
}
