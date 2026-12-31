import type { EditResult, EffectSpec, EngineClient, Frame, HfDocument, HfElement, PatchOp, PresetSpec } from "./types";

export type Tool = "select" | "hand" | "zoom" | "text" | "shape";
/** Tab of the left panel. `library` shows media: the files, or one folder. */
export type Rail = "library" | "elements" | "effects";
/** An open composition. The one on screen lives in the engine; the others wait here as HTML. */
export interface Sequence { id: number; title: string; html: string; portrait: boolean }
export interface AgentEvent { id: number; at: number; source: "local" | "agent" | "server"; title: string; detail: string }

export interface State {
  doc: HfDocument | null;
  /** Increments when another document is opened; edits, undo and redo keep it. */
  docId: number;
  html: string;
  revision: number;
  canUndo: boolean;
  canRedo: boolean;
  time: number;
  playing: boolean;
  /** True while the pointer drags the CTI or a layer: frames render at preview scale. */
  scrubbing: boolean;
  selection: string[];
  tool: Tool;
  /** 0 = automatic. */
  quality: 0 | 1 | 0.5 | 0.25;
  /** Latest rendered frame, and its effects-off twin while `compare` is on. */
  frame: Frame | null;
  bypassFrame: Frame | null;
  compare: boolean;
  /** Frame indices cached for the current revision (the RAM bar). */
  cached: ReadonlySet<number>;
  workArea: [number, number];
  snapping: boolean;
  safeAreas: boolean;
  graphOpen: boolean;
  drawerOpen: boolean;
  rail: Rail;
  /** Folder shown by the library; empty shows every file. */
  folder: string;
  side: "properties" | "presets";
  sequences: Sequence[];
  sequence: number;
  /** Sound off, for the whole studio. */
  muted: boolean;
  loop: boolean;
  /** Thirds over the picture. */
  thirds: boolean;
  /** Increments when the selected keyframes change; they are shared by the timeline and the graph. */
  keysRev: number;
  /** Increments to ask the inspector to focus the main field of the selected layer. */
  inspect: number;
  theme: "dark" | "light";
  effects: EffectSpec[];
  presets: PresetSpec[];
  connected: boolean;
  feed: AgentEvent[];
  status: string;
  error: string | null;
}

type Key = keyof State;

/** Single source of truth. Panels read `store.s`, subscribe with `on`, and edit only through actions. */
export class Store {
  readonly s: State = {
    doc: null, docId: 0, html: "", revision: 0, canUndo: false, canRedo: false, time: 0, playing: false,
    scrubbing: false, selection: [], tool: "select", quality: 0, frame: null, bypassFrame: null,
    compare: false, cached: new Set(), workArea: [0, 0], snapping: true, safeAreas: false,
    graphOpen: true, drawerOpen: false, rail: "library", folder: "SFX", side: "properties", sequences: [], sequence: 0, muted: false, loop: false, thirds: false, keysRev: 0, inspect: 0, theme: "dark", effects: [], presets: [], connected: false,
    feed: [], status: "Starting engine", error: null,
  };
  private subs = new Map<Key, Set<() => void>>();
  private queued = new Set<() => void>();
  private chain: Promise<unknown> = Promise.resolve();
  /** Status text left by the last command that could not write everything. */
  private notice: string | null = null;
  private hintTimer = 0;

  constructor(readonly engine: EngineClient) {}

  /** Runs `fn` once per microtask flush when any listed key changed. Returns an unsubscribe. */
  on(keys: Key[], fn: () => void): () => void {
    for (const k of keys) {
      let set = this.subs.get(k);
      if (!set) this.subs.set(k, (set = new Set()));
      set.add(fn);
    }
    return () => keys.forEach((k) => this.subs.get(k)?.delete(fn));
  }

  set(patch: Partial<State>): void {
    for (const k of Object.keys(patch) as Key[]) {
      if (Object.is(this.s[k], patch[k])) continue;
      (this.s as unknown as Record<string, unknown>)[k] = patch[k];
      this.subs.get(k)?.forEach((fn) => {
        if (this.queued.size === 0) queueMicrotask(() => this.flush());
        this.queued.add(fn);
      });
    }
  }

  private flush(): void {
    const fns = [...this.queued];
    this.queued.clear();
    for (const fn of fns) fn();
  }

  /** Edits run in order, so a slow recompile can never apply results out of sequence. */
  private edit(run: () => Promise<EditResult> | null, label?: string, opened = false): Promise<EditResult | null> {
    const next = this.chain.then(async () => {
      try {
        const r = await run();
        if (!r) return null;
        this.accept(r, opened);
        const lost = r.unsynced ?? [];
        if (label) this.log("local", lost.length ? `${label}: not saved to HTML` : label, lost.join("; "));
        if (lost.length) {
          this.notice = `${label ?? "Command"}: ${lost.length} ${lost.length === 1 ? "change" : "changes"} not saved to HTML`;
          this.set({ status: this.notice });
        } else if (this.notice !== null) {
          if (this.s.status === this.notice) this.set({ status: "Ready" });
          this.notice = null;
        }
        return r;
      } catch (e) {
        this.set({ error: e instanceof Error ? e.message : String(e) });
        return null;
      }
    });
    this.chain = next;
    return next;
  }

  private accept(r: EditResult, opened = false): void {
    const ids = new Set(r.document.elements.map((e) => e.id));
    const selection = this.s.selection.filter((id) => ids.has(id));
    this.set({
      doc: r.document, html: r.html, revision: r.revision, canUndo: r.can_undo, canRedo: r.can_redo, error: null,
      ...(opened ? { docId: this.s.docId + 1 } : {}),
      ...(selection.length !== this.s.selection.length ? { selection } : {}),
    });
  }

  async load(html: string): Promise<void> {
    this.set({ playing: false });
    const r = await this.edit(() => this.engine.load(html), undefined, true);
    if (r) this.set({ time: 0, selection: [], workArea: [0, r.document.duration] });
  }
  patch(ops: PatchOp | PatchOp[], coalesce?: string, label?: string) {
    return this.edit(() => this.engine.patch(Array.isArray(ops) ? ops : [ops], coalesce), label);
  }
  /** Whole-document text belongs to the document it was written for: dropped when another one opens first. */
  setHtml(html: string, coalesce?: string): Promise<EditResult | null> {
    const { docId } = this.s;
    return this.edit(() => (this.s.docId === docId ? this.engine.setHtml(html, coalesce) : null));
  }
  /** Resolves once every edit requested so far has been applied. */
  async idle(): Promise<void> { await this.chain; }
  /** Error text for an expression, or null when it is valid. Adds no undo step. */
  validateExpression(code: string, layer: string, path: string): Promise<string | null> {
    const next = this.chain.then(async () => {
      try {
        const r = await this.engine.exec("expr.validate", { code, layer, path, time: this.s.time });
        if (r.revision !== this.s.revision) this.accept(r);
        const v = r.result as { valid?: boolean; error?: string | null } | undefined;
        return v?.valid === false ? v.error || "Invalid expression" : null;
      } catch (e) {
        return e instanceof Error ? e.message : String(e);
      }
    });
    this.chain = next;
    return next;
  }
  exec(id: string, params: unknown = {}) { return this.edit(() => this.engine.exec(id, params), id); }
  applyPreset(elementId: string, presetId: string) { return this.edit(() => this.engine.applyPreset(elementId, presetId), `Preset ${presetId}`); }
  undo() { return this.edit(() => this.engine.undo()); }
  redo() { return this.edit(() => this.engine.redo()); }

  log(source: AgentEvent["source"], title: string, detail: string): void {
    const id = (this.s.feed[0]?.id ?? 0) + 1;
    this.set({ feed: [{ id, at: Date.now(), source, title, detail }, ...this.s.feed].slice(0, 200) });
  }

  /** Short-lived status text: why a shortcut did nothing, or what a click acted on. */
  hint(text: string): void {
    clearTimeout(this.hintTimer);
    this.set({ status: text });
    this.hintTimer = window.setTimeout(() => { if (this.s.status === text) this.set({ status: "Ready" }); }, 5000);
  }

  get selected(): HfElement | null {
    const id = this.s.selection[0];
    return this.s.doc?.elements.find((e) => e.id === id) ?? null;
  }
  /** Clamps and snaps to the frame grid. */
  seek(time: number): void {
    const d = this.s.doc;
    if (!d) return;
    const last = Math.max(0, Math.round(d.duration * d.fps) - 1);
    this.set({ time: Math.min(last, Math.max(0, Math.round(time * d.fps))) / d.fps });
  }
  /** Exact source of an element (`html_span` counts UTF-8 bytes, not UTF-16 units). */
  elementHtml(el: HfElement): string {
    return new TextDecoder().decode(new TextEncoder().encode(this.s.html).slice(...el.html_span));
  }
}

/** `HH:MM:SS:FF` */
export function timecode(time: number, fps: number): string {
  const rate = Math.max(1, Math.round(fps));
  const f = Math.max(0, Math.round(time * fps));
  const p = (n: number) => String(n).padStart(2, "0");
  const s = Math.floor(f / rate);
  return `${p(Math.floor(s / 3600))}:${p(Math.floor(s / 60) % 60)}:${p(s % 60)}:${p(f % rate)}`;
}

export const LABEL_COLORS = [
  "#666666", "#b53838", "#e4d84c", "#a9cbc7", "#e5bcc9", "#a9a9ca", "#e7c19e", "#b3c7b3", "#677de0",
  "#4aa44c", "#8e2c9a", "#e8920d", "#7f452a", "#f46dd6", "#3fa2a5", "#a89677", "#1e401e",
];
const KIND_LABEL: Record<HfElement["kind"], number> = {
  video: 3, image: 3, text: 14, audio: 7, shape: 8, svg: 8, lottie: 10, composition: 15,
  camera: 4, light: 6, adjustment: 5, null: 1,
};
export const labelOf = (e: HfElement): number => {
  const v = Number(e.style.css_raw["data-label"] ?? NaN);
  return Number.isInteger(v) && v >= 0 && v <= 16 ? v : KIND_LABEL[e.kind];
};
export const flag = (e: HfElement, attr: string): boolean => {
  const v = e.style.css_raw[attr];
  return v !== undefined && v !== "false";
};

const EASE: Record<string, [number, number, number, number]> = {
  linear: [0, 0, 1, 1], ease: [0.333, 0, 0.667, 1], easeIn: [0.42, 0, 1, 1], easeOut: [0, 0, 0.58, 1],
};
/** Control points for an easing string, or null for hold. */
export function easingPoints(easing: string): [number, number, number, number] | null {
  if (easing === "hold") return null;
  const m = /cubic-bezier\(([^)]+)\)/.exec(easing);
  if (m) {
    const n = m[1]!.split(",").map(Number);
    if (n.length === 4 && n.every(Number.isFinite)) return n as [number, number, number, number];
  }
  return EASE[easing] ?? EASE.linear!;
}
