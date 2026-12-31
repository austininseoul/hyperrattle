// Open compositions, one tab each. The engine holds the one on screen; leaving a tab keeps its HTML here.
import { h, icon, type IconName } from "../core/dom";
import type { Store } from "../core/store";
import { demos } from "../demos/index";
import { BLANK_HTML, filePicker, type OpenDocument } from "./files";
import "./tabs.css";

let serial = 0;
/** Opens `html` in its own tab, or goes to the tab that already has this title. */
export async function openSequence(store: Store, title: string, html: string, reload = true): Promise<boolean> {
  await store.idle();
  const kept = keep(store), old = kept.find((q) => q.title === title);
  store.set({ error: null });
  await store.load(old && !reload ? old.html : html);
  // A rejected document leaves the previous one open, so the tabs must not change either.
  if (store.s.error !== null) return false;
  const doc = store.s.doc!, seq = { id: old?.id ?? ++serial, title, html: store.s.html, portrait: doc.height > doc.width };
  store.set({ sequences: old ? kept.map((q) => (q.id === old.id ? seq : q)) : [...kept, seq], sequence: seq.id });
  document.title = `${title} - HyperRattle`;
  return true;
}
const keep = (store: Store) => store.s.sequences.map((q) => (q.id === store.s.sequence ? { ...q, html: store.s.html } : q));

async function show(store: Store, id: number): Promise<void> {
  if (id === store.s.sequence) return;
  const next = store.s.sequences.find((q) => q.id === id);
  if (next) await openSequence(store, next.title, next.html, false);
}
async function close(store: Store, id: number): Promise<void> {
  const list = store.s.sequences, at = list.findIndex((q) => q.id === id);
  if (list.length < 2) return;
  if (id === store.s.sequence) await show(store, (list[at + 1] ?? list[at - 1]!).id);
  store.set({ sequences: store.s.sequences.filter((q) => q.id !== id) });
}

export function sequenceTabs(store: Store, open: OpenDocument): HTMLElement {
  const strip = h("div", { class: "seq-strip", role: "tablist", "aria-label": "Open compositions" });
  const pick = filePicker(store, open);
  // A real select, so that it works with the keyboard and with assistive tools.
  const add = h("select", { class: "seq-add", "aria-label": "Open composition", title: "New or open", "data-testid": "demo-select" },
    h("option", { value: "", hidden: true }, "+"), h("option", { value: "new" }, "New composition"), h("option", { value: "file" }, "Open HTML file..."),
    h("optgroup", { label: "Examples" }, ...demos.map((d) => h("option", { value: d.id }, d.name))));
  /** The picker names the example on screen, so assistive tools can read it; the plus icon covers it. */
  const mark = () => { const title = store.s.sequences.find((q) => q.id === store.s.sequence)?.title; add.value = demos.find((d) => d.name === title)?.id ?? ""; };
  add.addEventListener("change", () => {
    const demo = demos.find((d) => d.id === add.value), what = add.value;
    mark();
    if (demo) void open(demo.name, demo.html);
    else if (what === "file") pick();
    else {
      let title = "Untitled";
      for (let n = 2; store.s.sequences.some((q) => q.title === title); n++) title = `Untitled ${n}`;
      void open(title, BLANK_HTML);
    }
  });
  const tool = (name: IconName, label: string, run: () => void, testid?: string) => h("button", { class: "seq-tool", type: "button", title: label, "aria-label": label, "data-testid": testid, onclick: run }, icon(name, 15));
  const undo = tool("undo", "Undo (Ctrl+Z)", () => void store.undo()), redo = tool("redo", "Redo (Ctrl+Shift+Z)", () => void store.redo());
  const code = tool("code", "HTML, frame.md and activity", () => store.set({ drawerOpen: !store.s.drawerOpen }), "html-drawer-toggle");
  const theme = tool("sun", "Light theme", () => { const next = store.s.theme === "dark" ? "light" : "dark"; localStorage.setItem("hr.theme", next); store.set({ theme: next }); }, "theme-toggle");
  const live = h("i", { class: "seq-live" });

  const paint = () => {
    mark();
    const { sequences, sequence, doc } = store.s;
    strip.replaceChildren(...sequences.map((q) => {
      const on = q.id === sequence, tall = on && doc ? doc.height > doc.width : q.portrait;
      const tab = h("div", { class: "seq-tab", role: "tab", tabindex: "0", "aria-selected": String(on), title: q.title, onclick: () => void show(store, q.id), onauxclick: (e: MouseEvent) => { if (e.button === 1) void close(store, q.id); },
        onkeydown: (e: KeyboardEvent) => { if (e.key === "Enter") void show(store, q.id); } },
        h("i", { class: tall ? "seq-shape tall" : "seq-shape" }), h("span", null, q.title));
      if (sequences.length > 1) tab.append(h("button", { type: "button", title: "Close tab", "aria-label": `Close ${q.title}`, onclick: (e: MouseEvent) => { e.stopPropagation(); void close(store, q.id); } }, icon("close", 13)));
      return tab;
    }));
    strip.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  };
  const sync = () => {
    const { canUndo, canRedo, drawerOpen, theme: now, connected } = store.s;
    undo.disabled = !canUndo;
    redo.disabled = !canRedo;
    code.setAttribute("aria-pressed", String(drawerOpen));
    document.documentElement.dataset.theme = now;
    theme.replaceChildren(icon(now === "dark" ? "sun" : "moon", 15));
    theme.title = now === "dark" ? "Light theme" : "Dark theme";
    theme.setAttribute("aria-label", theme.title);
    live.classList.toggle("on", connected);
    live.title = connected ? "Connected to hyperframes-server" : "Running in this browser only";
  };
  let shape = "";
  store.on(["sequences", "sequence"], paint);
  store.on(["doc"], () => { const d = store.s.doc, next = d ? `${d.height > d.width}` : ""; if (next !== shape) { shape = next; paint(); } });
  store.on(["canUndo", "canRedo", "drawerOpen", "theme", "connected"], sync);
  paint();
  sync();
  return h("div", { class: "seq" }, strip, h("div", { class: "seq-more" }, add, icon("plus", 14)), h("div", { class: "seq-tools" }, live, undo, redo, code, theme));
}
