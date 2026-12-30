// Plays the sound clips in step with the playhead, and mixes them to one buffer for export. Both use the same graph.
import { sample } from "../timeline/model";
import { loadSound, onMedia, soundOf } from "./media";
import { flag, type Store } from "./store";
import type { HfDocument, HfElement } from "./types";

const attr = (el: HfElement, name: string, fallback = 0): number => {
  const v = Number.parseFloat(el.style.css_raw[name] ?? "");
  return Number.isFinite(v) ? v : fallback;
};
export const fadeIn = (el: HfElement): number => Math.max(0, attr(el, "data-fade-in"));
export const fadeOut = (el: HfElement): number => Math.max(0, attr(el, "data-fade-out"));
export const panOf = (el: HfElement): number => Math.min(1, Math.max(-1, attr(el, "data-pan")));
/** Low, middle and high gain in dB, or null without an equaliser. */
export function eqOf(el: HfElement): [number, number, number] | null {
  const v = (el.style.css_raw["data-eq"] ?? "").split(",").map(Number);
  return v.length === 3 && v.every(Number.isFinite) ? (v as [number, number, number]) : null;
}
export const toDb = (gain: number): number => (gain <= 1e-4 ? -80 : 20 * Math.log10(gain));
export const fromDb = (db: number): number => (db <= -80 ? 0 : 10 ** (db / 20));

/** Clips that sound: not muted, and only the soloed ones when any clip is. */
export function audible(doc: HfDocument): HfElement[] {
  const clips = doc.elements.filter((e) => e.kind === "audio" && e.src), solo = clips.some((e) => flag(e, "data-audio-solo"));
  return clips.filter((e) => !flag(e, "data-muted") && !flag(e, "data-hidden") && (!solo || flag(e, "data-audio-solo")));
}

/** Gain at `t` composition seconds: level or its keyframes, times the fades. */
function gainAt(el: HfElement, t: number): number {
  const keys = el.keyframes.filter((k) => k.property === "volume").sort((a, b) => a.time - b.time);
  const level = keys.length ? sample(keys, t) : el.volume, into = t - el.start, left = el.start + el.duration - t, a = fadeIn(el), b = fadeOut(el);
  return Math.max(0, typeof level === "number" ? level : 1) * (a ? Math.min(1, Math.max(0, into / a)) : 1) * (b ? Math.min(1, Math.max(0, left / b)) : 1);
}

/** Schedules composition time `from`..`to` so that `from` sounds at `at` on the clock of `ctx`. */
function schedule(ctx: BaseAudioContext, out: AudioNode, doc: HfDocument, from: number, to: number, at: number): AudioBufferSourceNode[] {
  const nodes: AudioBufferSourceNode[] = [];
  for (const el of audible(doc)) {
    const sound = soundOf(el.src!), a = Math.max(from, el.start), b = Math.min(to, el.start + el.duration), rate = el.playback_rate || 1;
    if (!sound || b - a < 1e-3) continue;
    const node = ctx.createBufferSource(), gain = ctx.createGain(), when = (t: number) => at + t - from;
    node.buffer = sound.buffer;
    node.playbackRate.value = rate;
    const keyed = el.keyframes.filter((k) => k.property === "volume").length > 1;
    const marks = new Set([a, b, el.start + fadeIn(el), el.start + el.duration - fadeOut(el)]);
    if (keyed) for (let t = a; t < b; t += 1 / 30) marks.add(t);
    const times = [...marks].filter((t) => t >= a && t <= b).sort((x, y) => x - y);
    gain.gain.setValueAtTime(gainAt(el, a), when(a));
    for (const t of times.slice(1)) gain.gain.linearRampToValueAtTime(gainAt(el, t), when(t));
    let last: AudioNode = node;
    const eq = eqOf(el);
    if (eq) for (const [i, [type, hz]] of ([["lowshelf", 180], ["peaking", 1200], ["highshelf", 5000]] as const).entries()) {
      const f = ctx.createBiquadFilter();
      f.type = type; f.frequency.value = hz; f.gain.value = eq[i]!;
      last = last.connect(f);
    }
    last = last.connect(gain);
    const pan = panOf(el);
    if (pan) { const p = ctx.createStereoPanner(); p.pan.value = pan; last = last.connect(p); }
    last.connect(out);
    node.start(when(a), Math.max(0, (a - el.start) * rate + el.trim_start), (b - a) * rate);
    nodes.push(node);
  }
  return nodes;
}

/** Every sound of the range as one stereo buffer. */
export async function mixdown(doc: HfDocument, from: number, to: number, sampleRate = 48000): Promise<AudioBuffer> {
  await Promise.all([...new Set(audible(doc).map((e) => e.src!))].map(loadSound));
  const ctx = new OfflineAudioContext(2, Math.max(1, Math.round((to - from) * sampleRate)), sampleRate);
  schedule(ctx, ctx.destination, doc, from, to, 0);
  return ctx.startRendering();
}

export function wav(buffer: AudioBuffer): Uint8Array<ArrayBuffer> {
  const n = buffer.length, ch = buffer.numberOfChannels, out = new DataView(new ArrayBuffer(44 + n * ch * 2));
  const text = (at: number, s: string) => [...s].forEach((c, i) => out.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF"); out.setUint32(4, 36 + n * ch * 2, true); text(8, "WAVEfmt "); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, ch, true);
  out.setUint32(24, buffer.sampleRate, true); out.setUint32(28, buffer.sampleRate * ch * 2, true); out.setUint16(32, ch * 2, true); out.setUint16(34, 16, true); text(36, "data"); out.setUint32(40, n * ch * 2, true);
  for (let c = 0; c < ch; c++) { const d = buffer.getChannelData(c); for (let i = 0; i < n; i++) out.setInt16(44 + (i * ch + c) * 2, Math.max(-1, Math.min(1, d[i]!)) * 32767, true); }
  return new Uint8Array(out.buffer);
}

export class SoundPlayer {
  private ctx: AudioContext | null = null;
  private master: GainNode | null = null;
  private nodes: AudioBufferSourceNode[] = [];
  /** Composition time and clock time where the current schedule began. */
  private from = 0;
  private at = 0;
  private trial: AudioBufferSourceNode | null = null;

  constructor(private readonly store: Store) {
    store.on(["playing"], () => (store.s.playing ? this.start() : this.stop()));
    store.on(["time"], () => {
      if (!store.s.playing || !this.ctx) return;
      const clock = this.from + this.ctx.currentTime - this.at;
      // The playhead looped or was moved. Small gaps are the frame grid.
      if (Math.abs(store.s.time - clock) > 0.12) this.start();
    });
    store.on(["doc"], () => {
      for (const e of store.s.doc?.elements ?? []) if (e.kind === "audio" && e.src) soundOf(e.src);
      if (store.s.playing) this.start();
    });
    store.on(["muted"], () => { if (this.master) this.master.gain.value = store.s.muted ? 0 : 1; });
    onMedia(() => { if (store.s.playing) this.start(); });
  }
  private open(): AudioContext {
    if (!this.ctx) {
      this.ctx = new AudioContext({ latencyHint: "interactive" });
      this.master = this.ctx.createGain();
      this.master.gain.value = this.store.s.muted ? 0 : 1;
      this.master.connect(this.ctx.destination);
    }
    if (this.ctx.state === "suspended") void this.ctx.resume();
    return this.ctx;
  }
  private start(): void {
    const { doc, time } = this.store.s;
    this.stop();
    if (!doc || !audible(doc).length) return;
    const ctx = this.open();
    this.from = time;
    this.at = ctx.currentTime;
    this.nodes = schedule(ctx, this.master!, doc, time, doc.duration, this.at);
  }
  private stop(): void {
    for (const n of this.nodes) { try { n.stop(); } catch { /* never started */ } n.disconnect(); }
    this.nodes = [];
  }
  /** Plays one library sound by itself; a second call with the same sound stops it. */
  async audition(src: string): Promise<void> {
    const was = this.trial?.buffer;
    try { this.trial?.stop(); } catch { /* already ended */ }
    this.trial = null;
    const sound = await loadSound(src);
    if (!sound || sound.buffer === was) return;
    const ctx = this.open(), node = ctx.createBufferSource();
    node.buffer = sound.buffer;
    node.connect(this.master!);
    node.onended = () => { if (this.trial === node) this.trial = null; };
    node.start();
    this.trial = node;
  }
}
