import type { Store } from "../core/store";
import type { Frame } from "../core/types";
import { isAbort } from "./client";

const BUDGET_BYTES = 384 * 1024 * 1024;
const SCALES = [1, 0.5, 0.25] as const;
const SCRUB_BUDGET_MS = 33;
/** Above this full-size cost a paused frame shows a preview first. */
const PROGRESSIVE_MS = 80;
const IDLE_MS = 450;

interface Job { frame: number; scale: number; bypass: boolean; target: boolean }

/** Decides what to render next, caches it, and runs the playback clock. */
export class FrameScheduler {
  /** Insertion order is LRU order. */
  private cache = new Map<string, Frame>();
  private bytes = 0;
  private failed = new Set<string>();
  /** Smoothed render time per scale. */
  private cost = new Map<number, number>();
  /** Preview scale of the current drag or playback: only ever drops, so resolution never flickers. */
  private gestureScale: number | null = null;
  private busy = false;
  private touched = performance.now();
  private idleTimer = 0;
  private cachedRaf = 0;
  private renderError: string | null = null;
  private revision = -1;
  private raf = 0;
  private clock = { origin: 0, frame: 0, time: NaN };

  constructor(private store: Store, private mayPrefetch: () => boolean = () => true) {
    store.on(["doc", "revision"], () => this.onDocument());
    store.on(["time", "scrubbing", "quality", "compare", "workArea"], () => this.wake());
    store.on(["playing"], () => this.onPlaying());
    const touch = () => { this.touched = performance.now(); };
    for (const type of ["pointerdown", "keydown", "wheel"]) addEventListener(type, touch, { capture: true, passive: true });
    document.addEventListener("visibilitychange", () => this.wake());
    this.onDocument();
  }

  private get fps(): number { return Math.max(1, this.store.s.doc?.fps ?? 30); }
  private get current(): number { return Math.round(this.store.s.time * this.fps); }
  private get full(): number { return this.store.s.quality || 1; }
  private get interactive(): boolean { return this.store.s.playing || this.store.s.scrubbing; }

  private key(frame: number, scale: number, bypass: boolean, revision = this.store.s.revision): string {
    return `${revision}|${frame}|${scale}|${bypass ? 1 : 0}`;
  }
  /** Sharpest cached version of a frame. */
  private lookup(frame: number, bypass: boolean): Frame | null {
    for (const scale of SCALES) {
      const key = this.key(frame, scale, bypass);
      const hit = this.cache.get(key);
      if (!hit) continue;
      this.cache.delete(key);
      this.cache.set(key, hit);
      return hit;
    }
    return null;
  }
  private ready(frame: number, bypass: boolean, minScale: number): boolean {
    return SCALES.some((s) => s >= minScale && (this.cache.has(this.key(frame, s, bypass)) || this.failed.has(this.key(frame, s, bypass))));
  }

  private onDocument(): void {
    const { revision, doc } = this.store.s;
    // A new document under an unchanged revision invalidates everything too.
    for (const [key, f] of this.cache) {
      if (f.revision === revision && revision !== this.revision) continue;
      this.cache.delete(key);
      this.bytes -= f.pixels.byteLength;
    }
    this.revision = revision;
    this.failed.clear();
    this.publishCached();
    if (doc) this.wake();
  }

  private onPlaying(): void {
    cancelAnimationFrame(this.raf);
    if (this.store.s.playing && this.store.s.doc) {
      this.clock.time = NaN;
      this.raf = requestAnimationFrame(this.tick);
    }
    this.wake();
  }

  /** Inclusive first frame and frame count of the work area. */
  private area(): [number, number] {
    const { doc, workArea } = this.store.s;
    const total = Math.max(1, Math.round((doc?.duration ?? 0) * this.fps));
    const first = Math.min(total - 1, Math.max(0, Math.round(workArea[0] * this.fps)));
    const end = Math.min(total, Math.round(workArea[1] * this.fps));
    return end > first ? [first, end - first] : [0, total];
  }
  private wrap(frame: number): number {
    const [first, count] = this.area();
    return first + ((((frame - first) % count) + count) % count);
  }

  /** Frames the CTI has moved past `frame`, going around the loop. */
  private behind(frame: number): number {
    const [, count] = this.area();
    return (((this.current - frame) % count) + count) % count;
  }

  /** The frame is a function of elapsed time, so slow renders skip frames and never delay the clock. */
  private tick = (now: number): void => {
    const { s } = this.store;
    if (!s.playing) return;
    this.raf = requestAnimationFrame(this.tick);
    if (s.time !== this.clock.time) {
      // First tick, or the user moved the CTI during playback.
      const [first, count] = this.area();
      const at = this.current;
      const outside = at < first || at >= first + count || (Number.isNaN(this.clock.time) && at === first + count - 1);
      this.clock = { origin: now, frame: outside ? first : at, time: s.time };
    }
    const frame = this.wrap(this.clock.frame + Math.floor(((now - this.clock.origin) * this.fps) / 1000 + 1e-6));
    const time = frame / this.fps;
    this.clock.time = time;
    if (time !== s.time) this.store.set({ time });
  };

  private wake(): void {
    this.touched = performance.now();
    if (!this.interactive) this.gestureScale = null;
    this.present();
    void this.pump();
  }

  /** Shows the cached frame at the CTI, if there is one. */
  private present(): boolean {
    const { s } = this.store;
    if (!s.doc) return false;
    const frame = this.lookup(this.current, false);
    if (frame) this.store.set({ frame });
    const bypassFrame = s.compare ? this.lookup(this.current, true) : null;
    if (bypassFrame || !s.compare) this.store.set({ bypassFrame });
    return frame !== null;
  }

  /** Expected milliseconds at a scale, from the nearest measurements. */
  private estimate(scale: number): number | null {
    const own = this.cost.get(scale);
    const smaller = scale > 0.25 ? this.cost.get(scale / 2) : undefined;
    // Cost grows at most with pixel count, which also lets a stale slow reading recover.
    const bound = smaller === undefined ? Infinity : smaller * 4;
    if (own !== undefined) return Math.min(own, bound);
    if (bound !== Infinity) return bound;
    const larger = scale < 1 ? this.estimateLarger(scale * 2) : null;
    return larger === null ? null : larger * 0.35;
  }
  private estimateLarger(scale: number): number | null {
    return this.cost.get(scale) ?? (scale < 1 ? this.estimateLarger(scale * 2) : null);
  }

  private previewScale(): number {
    if (this.store.s.quality) return this.store.s.quality;
    const budget = this.store.s.playing ? Math.max(SCRUB_BUDGET_MS, 1000 / this.fps) : SCRUB_BUDGET_MS;
    const pick = (this.estimate(0.5) ?? 0) <= budget ? 0.5 : 0.25;
    if (!this.interactive) return pick;
    return (this.gestureScale = Math.min(this.gestureScale ?? 1, pick));
  }

  private next(): Job | null {
    const { s } = this.store;
    if (!s.doc || document.hidden) return null;
    const preview = this.previewScale();
    const sides = s.compare ? [false, true] : [false];
    const at = this.current;

    if (s.playing) {
      // Aim where the clock will be when the render lands, then fill in behind it.
      const lead = Math.ceil(((this.estimate(preview) ?? 0) * this.fps * sides.length) / 1000);
      const [, count] = this.area();
      for (let i = 0; i < count; i++) {
        const frame = this.wrap(at + lead + i);
        for (const bypass of sides) if (!this.ready(frame, bypass, 0)) {
          return this.fits(preview) || i <= lead + 1 ? { frame, scale: preview, bypass, target: true } : null;
        }
      }
      return null;
    }

    for (const bypass of sides) {
      if (s.scrubbing) {
        if (!this.ready(at, bypass, 0)) return { frame: at, scale: preview, bypass, target: true };
      } else if (!this.ready(at, bypass, this.full)) {
        // When the same paused timestamp is already on screen at full resolution, render the updated
        // frame directly at full resolution so single-click edits never flash a coarse 1/4-res blur.
        const keepSharp = !bypass && s.frame !== null
          && Math.round(s.frame.time * this.fps) === at
          && s.frame.width >= Math.round(s.doc.width * this.full) - 1;
        const first = !keepSharp && preview < this.full && !this.ready(at, bypass, 0) && (this.estimate(this.full) ?? 0) > PROGRESSIVE_MS;
        return { frame: at, scale: first ? preview : this.full, bypass, target: true };
      }
    }
    if (s.scrubbing) return null;

    // Idle: fill the RAM bar from the CTI forward, never evicting to make room.
    const [, count] = this.area();
    if (!this.fits(preview)) return null;
    for (let i = 0; i < count; i++) {
      const frame = this.wrap(at + i);
      if (this.ready(frame, false, 0)) continue;
      const wait = this.touched + IDLE_MS - performance.now();
      if (wait > 0 || !this.mayPrefetch()) {
        clearTimeout(this.idleTimer);
        this.idleTimer = window.setTimeout(() => void this.pump(), wait > 0 ? wait : 500);
        return null;
      }
      return { frame, scale: preview, bypass: false, target: false };
    }
    return null;
  }

  private fits(scale: number): boolean {
    const doc = this.store.s.doc!;
    return this.bytes + doc.width * doc.height * scale * scale * 4 <= BUDGET_BYTES;
  }

  private async pump(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      for (let job = this.next(); job; job = this.next()) await this.run(job);
    } finally {
      this.busy = false;
    }
  }

  private async run(job: Job): Promise<void> {
    const { store } = this;
    const revision = store.s.revision;
    let frame: Frame;
    try {
      frame = await store.engine.render({
        time: job.frame / this.fps, scale: job.scale, draft: job.scale < this.full, bypass: job.bypass,
      });
    } catch (e) {
      if (isAbort(e)) return;
      this.failed.add(this.key(job.frame, job.scale, job.bypass, revision));
      this.renderError = e instanceof Error ? e.message : String(e);
      store.set({ error: this.renderError });
      return;
    }
    if (this.renderError !== null) {
      if (store.s.error === this.renderError) store.set({ error: null });
      this.renderError = null;
    }
    const before = this.cost.get(job.scale);
    this.cost.set(job.scale, before === undefined ? frame.ms : before * 0.7 + frame.ms * 0.3);

    // An edit that landed meanwhile makes this frame old: worth showing mid-drag, not worth keeping.
    if (frame.revision >= store.s.revision) {
      const key = this.key(job.frame, job.scale, job.bypass, frame.revision);
      this.bytes += frame.pixels.byteLength - (this.cache.get(key)?.pixels.byteLength ?? 0);
      this.cache.delete(key);
      this.cache.set(key, frame);
      for (const [old, f] of this.cache) {
        if (this.bytes <= BUDGET_BYTES) break;
        this.cache.delete(old);
        this.bytes -= f.pixels.byteLength;
      }
      this.publishCached();
    }
    if (!job.target) return;
    const shown = this.present();
    // Playback shows late frames, never early ones: those wait in the cache for the clock.
    const late = !store.s.playing || this.behind(job.frame) < this.area()[1] / 2;
    if (!shown && late) store.set(job.bypass ? { bypassFrame: frame } : { frame });
  }

  private publishCached(): void {
    if (this.cachedRaf) return;
    this.cachedRaf = requestAnimationFrame(() => {
      this.cachedRaf = 0;
      const cached = new Set<number>();
      for (const f of this.cache.values()) if (f.revision === this.store.s.revision) cached.add(Math.round(f.time * this.fps));
      this.store.set({ cached });
    });
  }
}
