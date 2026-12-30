// The left panel: files and folders of media, the elements to insert, and the effects.
import { h, icon } from "../core/dom";
import { insertMedia } from "../core/insert";
import { allFolders, allMedia, importMedia, loadSound, onMedia, removeMedia, setFolders, soundOf, type MediaItem } from "../core/media";
import type { SoundPlayer } from "../core/sound";
import type { Rail, Store } from "../core/store";
import { thumbnail } from "../core/footage";
import type { HfElement } from "../core/types";
import { mountEffects } from "../effects/index";
import { elementsPanel } from "../elements/index";
import { dragged } from "../timeline/index";
import { menu } from "../timeline/keys";
import "./library.css";

const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
const VIEW = "hr.library-view";

export function mountLibrary(root: HTMLElement, store: Store, player: SoundPlayer, pickImage: () => void): void {
  let list = localStorage.getItem(VIEW) === "list", picked: string | null = null;
  const tabs = h("div", { class: "lib-tabs", role: "tablist", "aria-label": "Library" });
  const search = h("input", { class: "lib-search", type: "search", placeholder: "Search everything", "aria-label": "Search everything", spellcheck: "false" });
  const asList = h("button", { type: "button", title: "List", "aria-label": "Show as list", onclick: () => view(true) }, icon("list", 15));
  const asGrid = h("button", { type: "button", title: "Grid", "aria-label": "Show as grid", onclick: () => view(false) }, icon("grid3", 15));
  const crumb = h("div", { class: "lib-crumb" }), grid = h("div", { class: "lib-grid" }), empty = h("div", { class: "lib-empty" });
  const media = h("div", { class: "lib-page", role: "tabpanel" },
    h("div", { class: "lib-bar" }, h("label", { class: "lib-find" }, icon("search", 15), search), h("div", { class: "lib-view" }, asList, asGrid)), h("div", { class: "lib-scroll" }, crumb, grid, empty));
  const create = h("div", { class: "lib-page", role: "tabpanel", id: "rail-create" }, elementsPanel(store, pickImage));
  const browse = h("div", { class: "lib-page", role: "tabpanel", id: "rail-browse" });
  root.append(h("div", { class: "lib" }, tabs, media, create, browse));
  mountEffects(browse, store, "effects");

  const input = h("input", { type: "file", multiple: true, hidden: true, accept: "audio/*,video/*,image/*", "aria-label": "Import media" });
  input.addEventListener("change", () => { const files = [...(input.files ?? [])]; input.value = ""; void bringIn(files); });
  root.append(input);
  async function bringIn(files: File[]): Promise<void> {
    for (const f of files) {
      try { picked = (await importMedia(f, store.s.folder)).src; } catch (e) { store.set({ error: e instanceof Error ? e.message : String(e) }); }
    }
  }
  root.addEventListener("dragover", (e) => { if (e.dataTransfer?.types.includes("Files") && store.s.rail === "library") { e.preventDefault(); root.classList.add("drop-target"); } });
  root.addEventListener("dragleave", () => root.classList.remove("drop-target"));
  root.addEventListener("drop", (e) => {
    root.classList.remove("drop-target");
    const files = [...(e.dataTransfer?.files ?? [])].filter((f) => /^(audio|video|image)\//.test(f.type));
    if (!files.length || store.s.rail !== "library") return;
    e.preventDefault();
    void bringIn(files);
  });

  function view(next: boolean): void {
    list = next;
    localStorage.setItem(VIEW, next ? "list" : "grid");
    paint();
  }

  // ---- tabs ----
  function paintTabs(): void {
    const { rail, folder } = store.s;
    const tab = (label: string, on: boolean, go: () => void, extra: Record<string, unknown> = {}, close?: () => void) => {
      const b = h("button", { class: "lib-tab", type: "button", role: "tab", "aria-selected": String(on), onclick: go, ...extra }, label);
      if (on && close) b.append(h("span", { class: "lib-x", role: "button", title: `Close ${label}`, "aria-label": `Close ${label}`, onclick: (e: MouseEvent) => { e.stopPropagation(); close(); } }, icon("close", 11)));
      return b;
    };
    const go = (r: Rail, f = "") => () => store.set({ rail: r, folder: f });
    const add = h("button", { class: "lib-add", type: "button", title: "New folder", "aria-label": "New folder", onclick: () => nameFolder(add) }, icon("plus", 15));
    tabs.replaceChildren(tab("Files", rail === "library" && !folder, go("library")), h("i", { class: "lib-rule" }),
      ...allFolders().map((f) => tab(f, rail === "library" && folder === f, go("library", f), {}, () => {
        // Closing a tab puts its files back under Files; nothing is deleted.
        store.set({ folder: "" });
        setFolders(allFolders().filter((x) => x !== f));
      })), add, h("span", { class: "lib-gap" }),
      tab("Elements", rail === "elements", go("elements"), { "data-testid": "elements-tab" }), tab("Effects", rail === "effects", go("effects"), { "data-testid": "effects-tab" }));
  }
  function nameFolder(at: HTMLElement): void {
    const field = h("input", { class: "lib-name", type: "text", "aria-label": "Folder name", placeholder: "Folder", spellcheck: "false" });
    let live = true;
    const done = (save: boolean) => {
      if (!live) return;
      live = false;
      const name = field.value.trim();
      if (save && name) { setFolders([...allFolders(), name]); store.set({ rail: "library", folder: name }); } else paintTabs();
    };
    field.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Enter") done(true); else if (e.key === "Escape") done(false); });
    field.addEventListener("blur", () => done(true));
    at.replaceWith(field);
    field.focus();
  }

  // ---- tiles ----
  function drawWave(canvas: HTMLCanvasElement, item: MediaItem): boolean {
    // Drawn in device pixels, so neighbouring bars leave no seams.
    const sound = soundOf(item.src), g = canvas.getContext("2d")!, dpr = Math.max(1, devicePixelRatio), w = Math.round(canvas.clientWidth * dpr), ht = Math.round(canvas.clientHeight * dpr), u = (v: number) => Math.round(v * dpr);
    if (!w) return false;
    canvas.width = w; canvas.height = ht;
    g.fillStyle = getComputedStyle(canvas).color;
    const base = ht - u(14), left = u(9), wide = w - u(18), tall = ht - u(24);
    g.fillRect(left, base, wide, u(1));
    if (!sound) return false;
    let top = 0;
    for (const v of sound.peak) top = Math.max(top, v);
    for (let x = 0; x < wide; x++) {
      const a = Math.floor((x / wide) * sound.peak.length), b = Math.max(a + 1, Math.floor(((x + 1) / wide) * sound.peak.length));
      let v = 0;
      for (let i = a; i < b; i++) v = Math.max(v, sound.peak[i]!);
      const y = Math.round((v / (top || 1)) * tall);
      g.fillRect(left + x, base - y, 1, y);
    }
    return true;
  }
  const seen = new IntersectionObserver((entries) => {
    for (const e of entries) if (e.isIntersecting) { const paintIt = waits.get(e.target); if (paintIt?.()) { waits.delete(e.target); seen.unobserve(e.target); } }
  });
  const waits = new Map<Element, () => boolean>();
  function art(item: MediaItem): HTMLElement {
    const box = h("span", { class: "lib-art" });
    if (item.kind === "audio") {
      const c = h("canvas", { "aria-hidden": "true" });
      box.append(c);
      waits.set(c, () => drawWave(c, item));
      seen.observe(c);
    } else if (item.kind === "image") box.append(h("img", { src: item.url, alt: "", loading: "lazy", draggable: "false" }));
    else {
      const c = h("canvas", { "aria-hidden": "true" }), film = icon("film", 22);
      box.append(film, c);
      const paintIt = (): boolean => {
        const pic = thumbnail({ kind: "video", src: item.src } as HfElement, Math.min(1, item.duration / 2), () => paintIt());
        if (!pic) return false;
        film.remove();
        c.width = pic.width; c.height = pic.height;
        c.getContext("2d")!.drawImage(pic, 0, 0);
        return true;
      };
      paintIt();
    }
    if (item.duration) box.append(h("span", { class: "lib-time" }, clock(item.duration)));
    return box;
  }
  function tile(item: MediaItem): HTMLElement {
    const el = h("button", {
      class: "lib-item", type: "button", draggable: "true", title: `${item.name}\nClick to play, double-click to add at the playhead, or drag to a track`, "aria-pressed": String(picked === item.src), "data-src": item.src,
      onclick: () => {
        picked = item.src;
        for (const n of grid.children) n.setAttribute("aria-pressed", String(n === el));
        if (item.kind === "audio") void player.audition(item.src);
      },
      ondblclick: () => void insertMedia(store, item),
      onkeydown: (e: KeyboardEvent) => { if (e.key === "Enter") { e.preventDefault(); void insertMedia(store, item); } },
      ondragstart: (e: DragEvent) => { dragged.src = item.src; e.dataTransfer!.setData("text/plain", item.name); e.dataTransfer!.effectAllowed = "copy"; if (item.kind === "audio") void loadSound(item.src); },
      ondragend: () => { dragged.src = null; },
      oncontextmenu: (e: MouseEvent) => {
        e.preventDefault();
        menu(e.clientX, e.clientY, [["Add at playhead", "Enter", () => void insertMedia(store, item)], ...(item.builtin ? [] : [null, ["Remove from library", "", () => void removeMedia(item)] as [string, string, () => void]])]);
      },
    }, art(item), h("span", { class: "lib-label" }, item.name));
    return el;
  }

  let shown = "";
  function paint(): void {
    const { folder } = store.s, q = search.value.trim().toLowerCase(), known = new Set(allFolders());
    const items = allMedia().filter((m) => (q ? m.name.toLowerCase().includes(q) : folder ? m.folder === folder : !m.folder || !known.has(m.folder)));
    asList.setAttribute("aria-pressed", String(list));
    asGrid.setAttribute("aria-pressed", String(!list));
    grid.classList.toggle("as-list", list);
    crumb.replaceChildren(folder && !q ? h("button", { type: "button", title: "All files", "aria-label": "All files", onclick: () => store.set({ folder: "" }) }, icon("prev", 13)) : h("span"),
      h("span", null, q ? `${items.length} found` : folder || "Files"), h("button", { class: "lib-import", type: "button", title: "Import sound, pictures or video", onclick: () => input.click() }, icon("plus", 12), "Import"));
    const key = `${folder}|${q}|${list}|${items.map((i) => i.url).join()}`;
    if (key !== shown) {
      shown = key;
      waits.clear();
      seen.disconnect();
      const folders = folder || q ? [] : allFolders().map((f) => h("button", { class: "lib-item", type: "button", title: `Open ${f}`, onclick: () => store.set({ folder: f }) },
        h("span", { class: "lib-art" }, icon("folder", 24), h("span", { class: "lib-time" }, String(allMedia().filter((m) => m.folder === f).length))), h("span", { class: "lib-label" }, f)));
      grid.replaceChildren(...folders, ...items.map(tile));
      empty.hidden = items.length > 0 || folders.length > 0;
      empty.textContent = q ? "Nothing with that name." : `${folder || "This folder"} is empty. Import files, or drop them here.`;
    } else for (const [c, run] of waits) if (run()) { waits.delete(c); seen.unobserve(c); }
  }

  const sync = () => {
    const { rail } = store.s;
    media.hidden = rail !== "library";
    create.hidden = rail !== "elements";
    browse.hidden = rail !== "effects";
    paintTabs();
    paint();
  };
  search.addEventListener("input", paint);
  search.addEventListener("keydown", (e) => e.stopPropagation());
  store.on(["rail", "folder"], sync);
  let raf = 0;
  onMedia(() => { raf ||= requestAnimationFrame(() => { raf = 0; paintTabs(); paint(); }); });
  sync();
}
