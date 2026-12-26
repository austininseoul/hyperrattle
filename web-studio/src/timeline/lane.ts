// The bar lane under the tracks: the waveform of the composition's audio layers, or, in a composition
// without sound, how much its keyframes move at each moment.
import type { Store } from "../core/store";
import type { HfDocument, HfElement } from "../core/types";
import type { Surface } from "./axis";
import { keysOf, sample } from "./model";

export const LANE = 40;
const RATE = 100;

export class BarLane {
  private doc: HfDocument | null = null;
  private motion = new Float32Array(0);
  private readonly peaks = new Map<string, Float32Array | null>();
  constructor(private readonly store: Store, private readonly changed: () => void) {}

  private get audio(): HfElement[] { return this.store.s.doc?.elements.filter((e) => e.kind === "audio" && e.src) ?? []; }
  get label(): string { return this.audio.length ? "Audio" : "Motion"; }

  /** Peak per 1/RATE s of a sound, decoded once per source. */
  private load(src: string): Float32Array | null {
    const known = this.peaks.get(src);
    if (known !== undefined) return known;
    this.peaks.set(src, null);
    void (async () => {
      try {
        const bytes = await (await fetch(new URL(src, document.baseURI))).arrayBuffer();
        const sound = await new OfflineAudioContext(1, 1, 22050).decodeAudioData(bytes);
        const data = sound.getChannelData(0), step = sound.sampleRate / RATE, out = new Float32Array(Math.ceil(data.length / step));
        for (let i = 0; i < data.length; i++) { const at = Math.floor(i / step), v = Math.abs(data[i]!); if (v > out[at]!) out[at] = v; }
        this.peaks.set(src, out);
        this.changed();
      } catch { /* The engine reports missing and unreadable media. */ }
    })();
    return null;
  }

  private measure(doc: HfDocument): void {
    this.doc = doc;
    const n = Math.max(1, Math.min(1200, Math.ceil(doc.duration * 30))), out = (this.motion = new Float32Array(n));
    for (const el of doc.elements) for (const prop of new Set(el.keyframes.map((k) => k.property))) {
      const keys = keysOf(el, prop), first = (v: number | number[]) => (typeof v === "number" ? v : v[0] ?? 0);
      const values = keys.map((k) => first(k.value)), range = Math.max(...values) - Math.min(...values);
      if (!range) continue;
      let last = first(sample(keys, 0));
      for (let i = 0; i < n; i++) { const v = first(sample(keys, ((i + 1) / n) * doc.duration)); out[i]! += Math.abs(v - last) / range; last = v; }
    }
    const top = Math.max(...out);
    if (top) for (let i = 0; i < n; i++) out[i] = Math.sqrt(out[i]! / top);
  }

  private level(t: number, dt: number, audio: HfElement[]): number {
    let v = 0;
    if (!audio.length) {
      const n = this.motion.length, k = n / this.doc!.duration;
      for (let i = Math.floor(t * k), end = Math.max(i + 1, Math.floor((t + dt) * k)); i < end && i < n; i++) v = Math.max(v, this.motion[i]!);
      return v;
    }
    for (const el of audio) {
      if (t < el.start || t >= el.start + el.duration) continue;
      const data = this.load(el.src!), from = Math.floor(((t - el.start) * el.playback_rate + el.trim_start) * RATE);
      if (data) for (let i = from, end = from + Math.max(1, Math.ceil(dt * RATE)); i < end && i < data.length; i++) v = Math.max(v, data[i]! * el.volume);
    }
    return Math.min(1, v);
  }

  draw(s: Surface): void {
    const { doc } = this.store.s, { g, pal, w, h } = s;
    if (!doc) return;
    if (doc !== this.doc) this.measure(doc);
    const top = h - LANE, a = Math.max(0, s.x(0)), b = Math.min(w, s.x(doc.duration)), audio = this.audio, gap = 5;
    g.fillStyle = pal.lane;
    g.fillRect(0, top, w, LANE);
    g.fillStyle = pal["wave-bg"];
    g.beginPath();
    g.roundRect(a, top + 2, Math.max(0, b - a), LANE - 7, 4);
    g.fill();
    g.fillStyle = pal.wave;
    // Bars sit on a grid in time, so they stay put while the timeline scrolls.
    const dt = gap / this.pps(s), mid = top + 2 + (LANE - 7) / 2;
    g.beginPath();
    for (let i = Math.max(0, Math.floor(s.t(a) / dt)); i * dt < doc.duration; i++) {
      const x = s.x(i * dt) + 1.5;
      if (x > w) break;
      const high = Math.max(2, this.level(i * dt, dt, audio) * (LANE - 12));
      g.roundRect(x, mid - high / 2, 2, high, 1);
    }
    g.fill();
  }
  private pps(s: Surface): number { return s.x(1) - s.x(0); }
}
