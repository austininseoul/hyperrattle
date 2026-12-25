/**
 * `<hyperframes-player>`: plays a HyperFrames HTML composition with the wasm engine.
 *
 * Attributes: `src` `html` `autoplay` `loop` `controls` `muted` `poster` `time` `scale` (`auto` or 0..1].
 * Events (all `CustomEvent`): loadedmetadata play pause timeupdate seeking seeked ended error.
 * The clock follows wall time; when rendering is slower than the frame rate, frames are dropped.
 */
import { createEngine } from "../engine/client";
import { h, icon } from "../core/dom";
import type { EngineClient, Frame, HfDocument } from "../core/types";

const CACHE_BYTES = 96 * 1024 * 1024;
const TIMEUPDATE_MS = 250;
const OBSERVED = ["src", "html", "autoplay", "loop", "controls", "muted", "poster", "time", "scale"] as const;

const STYLE = `
:host {
  --hfp-bg: #000; --hfp-bar: #0e1016; --hfp-text: #f5f7fb; --hfp-muted: #8e96ab;
  --hfp-accent: #335cff; --hfp-on: #8fa8ff; --hfp-track: #2f3546; --hfp-cached: #5d79c9; --hfp-hover: rgb(255 255 255 / 8%);
  display: flex; flex-direction: column; min-width: 0; background: var(--hfp-bg); color: var(--hfp-text);
  font: 12px/16px "Instrument Sans", system-ui, sans-serif; user-select: none;
}
:host([hidden]) { display: none; }
:host(:focus-visible) { outline: 1.5px solid var(--hfp-accent); outline-offset: 1px; }
.stage { position: relative; flex: 1 1 auto; min-height: 0; aspect-ratio: 16 / 9; overflow: hidden; }
canvas.frame, img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
[hidden] { display: none !important; }
.error { position: absolute; inset: 0; display: grid; place-items: center; padding: 12px; text-align: center; background: var(--hfp-bg); }
.bar { display: flex; align-items: center; gap: 6px; height: 32px; padding: 0 6px; background: var(--hfp-bar); }
button { display: grid; place-items: center; flex: none; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 5px; background: none; color: inherit; cursor: pointer; }
button:hover { background: var(--hfp-hover); }
button[aria-pressed="true"] { color: var(--hfp-on); }
button:focus-visible, .scrub:focus-visible { outline: 1.5px solid var(--hfp-accent); }
.scrub { position: relative; flex: 1; min-width: 40px; height: 24px; margin: 0 4px; cursor: pointer; touch-action: none; }
.track { position: absolute; inset: 10px 0; background: var(--hfp-track); overflow: hidden; }
.fill { position: absolute; inset: 0; background: var(--hfp-accent); transform-origin: left; transform: scaleX(0); }
.cached { position: absolute; left: 0; top: 15px; width: 100%; height: 2px; }
.knob { position: absolute; left: 0; top: 6px; width: 2px; height: 12px; margin-left: -1px; background: var(--hfp-text); }
.time { flex: none; font: 11px/16px "JetBrains Mono", ui-monospace, monospace; font-variant-numeric: tabular-nums; white-space: pre; }
.total { color: var(--hfp-muted); }
@media (max-width: 420px) { .total { display: none; } }
`;

interface Entry { image: ImageData; draft: boolean }

function timecode(seconds: number, fps: number): string {
  const rate = Math.max(1, Math.round(fps));
  const total = Math.floor(seconds * rate + 1e-6);
  const s = Math.floor(total / rate);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(Math.floor(s / 60))}:${two(s % 60)}:${two(total % rate)}`;
}

const message = (e: unknown): string =>
  e instanceof Error ? e.message : typeof e === "object" && e && "message" in e ? String(e.message) : String(e);

export class HyperframesPlayerElement extends HTMLElement {
  static get observedAttributes(): readonly string[] { return OBSERVED; }

  #engine: EngineClient | null = null;
  #doc: HfDocument | null = null;
  /** Bumped on every (re)load and disposal; async work from an older generation is discarded. */
  #generation = 0;
  #loadQueued = false;
  #ready!: Promise<void>;
  #resolveReady!: () => void;
  #rejectReady!: (e: Error) => void;
  #readySettled = false;
  /** Why the current source could not be loaded; `play()` rejects with it. */
  #loadError: Error | null = null;

  #time = 0;
  #paused = true;
  #ended = false;
  #rate = 1;
  #playToken = 0;
  #seekPending = false;
  #scrubbing = false;
  #visible = true;

  #raf = 0;
  #clock: number | null = null;
  #lastTimeupdate = 0;

  #cache = new Map<number, Entry>();
  #cacheDirty = true;
  #scale = 1;
  /** Frame index and quality currently on the canvas. */
  #drawn: Entry | null = null;
  #inflight = false;
  #failedFrame = -1;

  #resize: ResizeObserver | null = null;
  #intersection: IntersectionObserver | null = null;

  #stage: HTMLDivElement;
  #canvas: HTMLCanvasElement;
  #poster: HTMLImageElement;
  #errorBox: HTMLDivElement;
  #bar: HTMLDivElement;
  #playButton: HTMLButtonElement;
  #loopButton: HTMLButtonElement;
  #scrub: HTMLDivElement;
  #fill: HTMLDivElement;
  #knob: HTMLDivElement;
  #cachedCanvas: HTMLCanvasElement;
  #current: HTMLSpanElement;
  #total: HTMLSpanElement;

  constructor() {
    super();
    this.#newReady();
    const root = this.attachShadow({ mode: "open" });
    const style = h("style");
    style.textContent = STYLE;
    this.#canvas = h("canvas", { class: "frame", part: "canvas" });
    this.#poster = h("img", { alt: "", hidden: true });
    this.#errorBox = h("div", { class: "error", role: "alert", hidden: true });
    this.#stage = h("div", { class: "stage", part: "stage", onclick: () => { if (this.controls) this.#toggle(); } },
      this.#canvas, this.#poster, this.#errorBox);

    this.#playButton = h("button", { type: "button", onclick: () => this.#toggle() });
    this.#loopButton = h("button", { type: "button", "aria-label": "Loop", title: "Loop (L)", onclick: () => { this.loop = !this.loop; } }, icon("loop"));
    const fullscreen = h("button", { type: "button", "aria-label": "Fullscreen", title: "Fullscreen (F)", onclick: () => this.#fullscreen() }, icon("fit"));
    this.#fill = h("div", { class: "fill" });
    this.#knob = h("div", { class: "knob" });
    this.#cachedCanvas = h("canvas", { class: "cached", width: 600, height: 2 });
    this.#scrub = h("div", { class: "scrub", role: "slider", tabindex: 0, "aria-label": "Seek", "aria-valuemin": 0, "aria-valuemax": 0, "aria-valuenow": 0 },
      h("div", { class: "track" }, this.#fill), this.#cachedCanvas, this.#knob);
    this.#current = h("span");
    this.#total = h("span", { class: "total" });
    this.#bar = h("div", { class: "bar", part: "controls", hidden: true },
      this.#playButton, this.#scrub, h("span", { class: "time" }, this.#current, this.#total), this.#loopButton, fullscreen);
    root.append(style, this.#stage, this.#bar);

    this.#scrub.addEventListener("pointerdown", (e) => this.#startScrub(e));
    this.addEventListener("keydown", (e) => this.#key(e));
    this.#syncButtons();
  }

  // ---- public API ----

  get ready(): Promise<void> { return this.#ready; }
  get duration(): number { return this.#doc?.duration ?? NaN; }
  get videoWidth(): number { return this.#doc?.width ?? 0; }
  get videoHeight(): number { return this.#doc?.height ?? 0; }
  get paused(): boolean { return this.#paused; }
  get ended(): boolean { return this.#ended; }
  get currentTime(): number { return this.#time; }
  set currentTime(t: number) { this.seek(t); }

  get playbackRate(): number { return this.#rate; }
  set playbackRate(r: number) { if (Number.isFinite(r)) this.#rate = r; }

  get loop(): boolean { return this.hasAttribute("loop"); }
  set loop(v: boolean) { this.toggleAttribute("loop", v); }
  get autoplay(): boolean { return this.hasAttribute("autoplay"); }
  set autoplay(v: boolean) { this.toggleAttribute("autoplay", v); }
  get controls(): boolean { return this.hasAttribute("controls"); }
  set controls(v: boolean) { this.toggleAttribute("controls", v); }
  /** Accepted for media-element compatibility; the player renders picture only. */
  get muted(): boolean { return this.hasAttribute("muted"); }
  set muted(v: boolean) { this.toggleAttribute("muted", v); }
  get src(): string { return this.getAttribute("src") ?? ""; }
  set src(v: string) { this.setAttribute("src", v); }
  get html(): string { return this.getAttribute("html") ?? ""; }
  set html(v: string) { this.setAttribute("html", v); }
  get poster(): string { return this.getAttribute("poster") ?? ""; }
  set poster(v: string) { this.setAttribute("poster", v); }

  async play(): Promise<void> {
    if (this.#loadError) throw this.#loadError;
    if (this.#paused) {
      this.#rewindIfAtEnd();
      this.#paused = false;
      this.#clock = null;
      this.#poster.hidden = true;
      this.#syncButtons();
      this.#emit("play");
    }
    const token = this.#playToken;
    await this.#ready;
    if (token !== this.#playToken) throw new DOMException("play() was interrupted by pause()", "AbortError");
    this.#invalidate();
  }

  pause(): void {
    if (this.#paused) return;
    this.#playToken++;
    this.#paused = true;
    this.#clock = null;
    this.#syncButtons();
    this.#emit("timeupdate");
    this.#emit("pause");
    this.#invalidate();
  }

  /** Seconds, clamped to the composition. Before metadata arrives the value is kept and applied on load. */
  seek(t: number): void {
    if (!Number.isFinite(t)) return;
    this.#time = Math.max(0, this.#doc ? Math.min(t, this.#doc.duration) : t);
    this.#ended = false;
    if (!this.#doc) return;
    this.#clock = null;
    this.#seekPending = true;
    this.#failedFrame = -1;
    this.#poster.hidden = true;
    this.#emit("seeking");
    this.#emit("timeupdate");
    this.#invalidate();
  }

  /** As `HTMLMediaElement`: playing from the end position (the start, in reverse) restarts. */
  #rewindIfAtEnd(): void {
    const doc = this.#doc;
    if (!doc) return;
    if (this.#rate < 0 ? this.#time <= 0 : this.#time >= doc.duration) this.seek(this.#rate < 0 ? doc.duration : 0);
  }

  // ---- lifecycle ----

  connectedCallback(): void {
    // Properties set before the element was upgraded shadow the accessors; replay them.
    for (const key of ["src", "html", "poster", "loop", "autoplay", "controls", "muted", "playbackRate", "currentTime"] as const) {
      if (!Object.prototype.hasOwnProperty.call(this, key)) continue;
      const self = this as unknown as Record<string, unknown>;
      const value = self[key];
      delete self[key];
      self[key] = value;
    }
    if (!this.hasAttribute("tabindex")) this.tabIndex = 0;
    this.#resize ??= new ResizeObserver(() => { this.#updateScale(); this.#cacheDirty = true; this.#invalidate(); });
    this.#resize.observe(this.#stage);
    this.#intersection ??= new IntersectionObserver((entries) => {
      this.#visible = entries[entries.length - 1]?.isIntersecting ?? true;
      this.#invalidate();
    });
    this.#intersection.observe(this);
    if (!this.#engine) this.#queueLoad();
  }

  disconnectedCallback(): void {
    // Moving an element disconnects and reconnects it synchronously; only tear down if it stays out.
    queueMicrotask(() => {
      if (this.isConnected) return;
      this.pause();
      this.#resize?.disconnect();
      this.#intersection?.disconnect();
      this.#visible = true;
      this.#dispose();
    });
  }

  attributeChangedCallback(name: (typeof OBSERVED)[number], old: string | null, value: string | null): void {
    if (name === "src" || name === "html") {
      if (old === value) return;
      this.pause();
      this.#time = Number(this.getAttribute("time")) || 0;
      this.#ended = false;
      this.#dispose();
      if (this.isConnected) this.#queueLoad();
    } else if (name === "time") {
      if (value !== null && value.trim() !== "") this.seek(Number(value));
    } else if (name === "scale") {
      this.#updateScale();
      this.#invalidate();
    } else if (name === "poster") {
      if (value) this.#poster.src = value;
      this.#poster.hidden = !value || !this.#paused || this.#time > 0;
    } else if (name === "autoplay") {
      if (value !== null && this.#doc) this.#autoplay();
    } else {
      this.#syncButtons();
    }
  }

  // ---- loading ----

  #newReady(): void {
    this.#readySettled = false;
    this.#loadError = null;
    this.#ready = new Promise<void>((resolve, reject) => { this.#resolveReady = resolve; this.#rejectReady = reject; });
    // Failures are also reported by the `error` event; nobody is forced to await `ready`.
    this.#ready.catch(() => {});
  }

  #dispose(): void {
    this.#generation++;
    this.#engine?.dispose();
    this.#engine = null;
    this.#doc = null;
    this.#cache.clear();
    this.#cacheDirty = true;
    this.#drawn = null;
    this.#inflight = false;
    this.#failedFrame = -1;
    this.#seekPending = false;
    cancelAnimationFrame(this.#raf);
    this.#raf = 0;
    this.#clock = null;
    this.#canvas.width = this.#canvas.width; // clears the previous composition
    if (this.#readySettled) this.#newReady();
  }

  /** Coalesces `src` + `html` set in the same task into one load. */
  #queueLoad(): void {
    if (this.#loadQueued) return;
    this.#loadQueued = true;
    queueMicrotask(() => {
      this.#loadQueued = false;
      if (this.isConnected) void this.#load();
    });
  }

  async #load(): Promise<void> {
    const inline = this.getAttribute("html");
    const src = this.getAttribute("src");
    if (!inline && !src) return;
    this.#dispose();
    const generation = this.#generation;
    this.#errorBox.hidden = true;
    this.#poster.hidden = !this.poster || !this.#paused || this.#time > 0;
    try {
      let html = inline;
      // Relative assets resolve against the composition: its final URL, or this document for `html`.
      let base = document.baseURI;
      if (!html) {
        const response = await fetch(new URL(src!, this.baseURI));
        if (!response.ok) throw new Error(`Could not load ${src}: HTTP ${response.status}`);
        base = response.url;
        html = await response.text();
      }
      if (generation !== this.#generation) return;
      const engine = createEngine();
      this.#engine = engine;
      const { document: doc } = await engine.load(html, base);
      if (generation !== this.#generation) return;
      const fatal = doc.diagnostics.find((d) => d.severity === "error");
      if (!(doc.width > 0 && doc.height > 0 && doc.duration > 0 && doc.fps > 0)) {
        throw new Error(fatal?.message ?? "Composition has no size or duration");
      }
      this.#doc = doc;
      this.#time = Math.min(this.#time, doc.duration);
      this.#stage.style.aspectRatio = `${doc.width} / ${doc.height}`;
      this.#scrub.setAttribute("aria-valuemax", String(doc.duration));
      this.#total.textContent = ` / ${timecode(doc.duration, doc.fps)}`;
      this.#updateScale();
      this.#readySettled = true;
      this.#resolveReady();
      // `play()` may have been called, or a position set, before the duration was known.
      if (!this.#paused) this.#rewindIfAtEnd();
      this.#emit("loadedmetadata");
      this.#invalidate();
      if (this.autoplay) this.#autoplay();
    } catch (e) {
      if (generation === this.#generation) this.#fail(e);
    }
  }

  #autoplay(): void {
    // Rejects only when pause() or a new source interrupts, which is intentional.
    this.play().catch(() => {});
  }

  #fail(e: unknown): void {
    const text = message(e);
    this.#errorBox.textContent = text;
    this.#errorBox.hidden = false;
    if (!this.#readySettled) {
      this.#readySettled = true;
      this.#loadError = new Error(text);
      this.#rejectReady(this.#loadError);
      // Nothing can be rendered without a document, so the worker is not kept.
      this.#engine?.dispose();
      this.#engine = null;
    }
    this.pause();
    this.dispatchEvent(new CustomEvent("error", { detail: { message: text } }));
  }

  // ---- clock and rendering ----

  #emit(type: string): void {
    this.dispatchEvent(new CustomEvent(type, { detail: { currentTime: this.#time } }));
  }

  #invalidate(): void {
    if (!this.#raf && this.#doc) this.#raf = requestAnimationFrame((now) => this.#tick(now));
  }

  #tick(now: number): void {
    this.#raf = 0;
    const doc = this.#doc;
    if (!doc) return;
    if (!this.#paused && !this.#scrubbing) {
      if (this.#clock !== null) this.#advance(((now - this.#clock) / 1000) * this.#rate, doc.duration);
      this.#clock = this.#paused ? null : now;
      if (!this.#paused && now - this.#lastTimeupdate >= TIMEUPDATE_MS) {
        this.#lastTimeupdate = now;
        this.#emit("timeupdate");
      }
    }
    this.#pump();
    this.#paintControls(doc);
    if (!this.#paused && !this.#scrubbing) this.#invalidate();
  }

  #advance(delta: number, duration: number): void {
    const next = this.#time + delta;
    if (next >= 0 && next < duration) this.#time = next;
    else if (this.loop) this.#time = ((next % duration) + duration) % duration;
    else {
      this.#time = next < 0 ? 0 : duration;
      this.#ended = true;
      this.pause();
      this.#emit("ended");
    }
  }

  #frameIndex(doc: HfDocument): number {
    const last = Math.max(0, Math.ceil(doc.duration * doc.fps - 1e-6) - 1);
    return Math.min(last, Math.floor(this.#time * doc.fps + 1e-6));
  }

  #updateScale(): void {
    const doc = this.#doc;
    if (!doc) return;
    let scale = Number(this.getAttribute("scale"));
    if (!(scale > 0)) {
      const { clientWidth: w, clientHeight: h } = this.#stage;
      if (!w || !h) return;
      const fit = Math.min(w / doc.width, h / doc.height) * devicePixelRatio;
      // Eighth steps so that small resizes keep the cache.
      scale = Math.ceil(fit * 8) / 8;
    }
    scale = Math.min(1, Math.max(0.05, scale));
    if (scale === this.#scale) return;
    this.#scale = scale;
    this.#cache.clear();
    this.#cacheDirty = true;
    this.#drawn = null;
    this.#failedFrame = -1;
  }

  /** Shows the frame for the current time, requesting it if needed. At most one render is in flight. */
  #pump(): void {
    const doc = this.#doc;
    if (!doc) return;
    if (!this.#visible) return this.#settleSeek();
    const index = this.#frameIndex(doc);
    const draft = this.#scrubbing;
    const hit = this.#cache.get(index);
    if (hit && (draft || !hit.draft)) {
      this.#cache.delete(index);
      this.#cache.set(index, hit);
      this.#draw(hit);
      this.#settleSeek();
    } else if (!this.#inflight && index !== this.#failedFrame) {
      void this.#render(index, draft, doc.fps);
    }
  }

  async #render(index: number, draft: boolean, fps: number): Promise<void> {
    const engine = this.#engine;
    if (!engine) return;
    const generation = this.#generation;
    const scale = this.#scale;
    this.#inflight = true;
    let frame: Frame;
    try {
      frame = await engine.render({ time: index / fps, scale, draft });
    } catch (e) {
      if (generation !== this.#generation) return;
      this.#inflight = false;
      this.#failedFrame = index;
      this.#fail(e);
      return;
    }
    if (generation !== this.#generation) return;
    this.#inflight = false;
    if (scale === this.#scale) {
      const { pixels, width, height } = frame;
      const image = new ImageData(new Uint8ClampedArray(pixels.buffer as ArrayBuffer, pixels.byteOffset, pixels.byteLength), width, height);
      const entry = { image, draft };
      this.#cache.delete(index);
      this.#cache.set(index, entry);
      const capacity = Math.max(2, Math.floor(CACHE_BYTES / pixels.byteLength));
      for (const key of this.#cache.keys()) {
        if (this.#cache.size <= capacity) break;
        this.#cache.delete(key);
      }
      this.#cacheDirty = true;
      // A late frame is still shown: dropping it would freeze the picture on slow renders.
      if (this.#visible) this.#draw(entry);
    }
    this.#invalidate();
  }

  #draw(entry: Entry): void {
    if (this.#drawn === entry) return;
    const { image } = entry;
    if (this.#canvas.width !== image.width || this.#canvas.height !== image.height) {
      this.#canvas.width = image.width;
      this.#canvas.height = image.height;
    }
    this.#canvas.getContext("2d")?.putImageData(image, 0, 0);
    this.#errorBox.hidden = true;
    this.#drawn = entry;
  }

  #settleSeek(): void {
    if (!this.#seekPending) return;
    this.#seekPending = false;
    this.#emit("seeked");
  }

  // ---- controls ----

  #syncButtons(): void {
    this.#bar.hidden = !this.controls;
    const label = this.#paused ? "Play" : "Pause";
    this.#playButton.setAttribute("aria-label", label);
    this.#playButton.title = `${label} (Space)`;
    this.#playButton.replaceChildren(icon(this.#paused ? "play" : "pause"));
    this.#loopButton.setAttribute("aria-pressed", String(this.loop));
  }

  #paintControls(doc: HfDocument): void {
    if (!this.controls) return;
    const progress = this.#time / doc.duration;
    this.#fill.style.transform = `scaleX(${progress})`;
    this.#knob.style.left = `${progress * 100}%`;
    const code = timecode(this.#time, doc.fps);
    if (this.#current.textContent !== code) {
      this.#current.textContent = code;
      this.#scrub.setAttribute("aria-valuenow", this.#time.toFixed(3));
      this.#scrub.setAttribute("aria-valuetext", `${code} of ${timecode(doc.duration, doc.fps)}`);
    }
    if (!this.#cacheDirty) return;
    this.#cacheDirty = false;
    const ctx = this.#cachedCanvas.getContext("2d");
    if (!ctx) return;
    const { width, height } = this.#cachedCanvas;
    ctx.clearRect(0, 0, width, height);
    ctx.fillStyle = getComputedStyle(this).getPropertyValue("--hfp-cached").trim();
    const span = width / (doc.duration * doc.fps);
    for (const index of this.#cache.keys()) ctx.fillRect(index * span, 0, Math.max(1, span + 0.5), height);
  }

  #toggle(): void {
    if (this.#paused) this.play().catch(() => {});
    else this.pause();
  }

  #fullscreen(): void {
    const done = document.fullscreenElement === this ? document.exitFullscreen() : this.requestFullscreen();
    done.catch((e: unknown) => this.dispatchEvent(new CustomEvent("error", { detail: { message: message(e) } })));
  }

  #startScrub(e: PointerEvent): void {
    if (e.button !== 0 || !this.#doc) return;
    e.preventDefault();
    this.#scrub.focus();
    this.#scrub.setPointerCapture(e.pointerId);
    this.#scrubbing = true;
    const rect = this.#scrub.getBoundingClientRect();
    const move = (m: PointerEvent) => this.seek(((m.clientX - rect.left) / rect.width) * this.duration);
    const up = () => {
      this.#scrub.removeEventListener("pointermove", move);
      this.#scrub.removeEventListener("lostpointercapture", up);
      this.#scrubbing = false;
      this.#clock = null;
      this.#invalidate();
    };
    this.#scrub.addEventListener("pointermove", move);
    this.#scrub.addEventListener("lostpointercapture", up);
    move(e);
  }

  #key(e: KeyboardEvent): void {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const onButton = e.composedPath()[0] instanceof HTMLButtonElement;
    const frame = this.#doc ? 1 / this.#doc.fps : 0;
    const step = e.shiftKey ? 1 : frame;
    switch (e.key) {
      case " ":
        if (onButton) return;
        this.#toggle();
        break;
      case "k": this.#toggle(); break;
      case "l": this.loop = !this.loop; break;
      case "f": this.#fullscreen(); break;
      case "ArrowLeft": case "ArrowDown": this.pause(); this.seek(this.#time - step); break;
      case "ArrowRight": case "ArrowUp": this.pause(); this.seek(this.#time + step); break;
      case "Home": this.seek(0); break;
      case "End": this.seek(this.duration - frame); break;
      default: return;
    }
    e.preventDefault();
  }
}

if (!customElements.get("hyperframes-player")) customElements.define("hyperframes-player", HyperframesPlayerElement);

declare global {
  interface HTMLElementTagNameMap { "hyperframes-player": HyperframesPlayerElement }
}
