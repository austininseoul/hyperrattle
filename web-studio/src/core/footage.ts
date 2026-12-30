// Video frames for the engine. The engine draws pictures, so a video clip is a picture that is replaced before each render.
import { urlOf } from "./media";
import type { HfDocument, HfElement } from "./types";

const KEEP = 160;
const seekTo = (v: HTMLVideoElement, t: number): Promise<void> => new Promise((resolve, reject) => {
  if (Math.abs(v.currentTime - t) < 1e-4 && v.readyState >= 2) return resolve();
  const done = () => { v.removeEventListener("seeked", done); v.removeEventListener("error", bad); resolve(); };
  const bad = () => { v.removeEventListener("seeked", done); v.removeEventListener("error", bad); reject(new Error("Video could not be read")); };
  v.addEventListener("seeked", done);
  v.addEventListener("error", bad);
  v.currentTime = t;
});

/** One video file, read frame by frame. Reads run in order. */
class Reel {
  private readonly video = document.createElement("video");
  private readonly canvas = document.createElement("canvas");
  private readonly ready: Promise<void>;
  private chain: Promise<unknown> = Promise.resolve();
  constructor(readonly url: string) {
    const v = this.video;
    v.muted = true; v.preload = "auto"; v.playsInline = true;
    this.ready = new Promise((resolve, reject) => {
      v.addEventListener("loadeddata", () => resolve(), { once: true });
      v.addEventListener("error", () => reject(new Error("Video could not be read")), { once: true });
    });
    this.ready.catch(() => undefined);
    v.src = url;
  }
  /** Draws the picture at `t`, `height` pixels tall at most. */
  picture(t: number, height: number): Promise<HTMLCanvasElement> {
    const job = this.chain.then(async () => {
      const v = this.video, c = this.canvas;
      await this.ready;
      await seekTo(v, Math.min(Math.max(0, t), Math.max(0, v.duration - 1e-3)));
      const k = Math.min(1, height / v.videoHeight), w = Math.max(2, Math.round(v.videoWidth * k)), h = Math.max(2, Math.round(v.videoHeight * k));
      if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
      c.getContext("2d")!.drawImage(v, 0, 0, w, h);
      return c;
    });
    this.chain = job.catch(() => undefined);
    return job;
  }
}

const pool = (): ((src: string) => Reel) => {
  const reels = new Map<string, Reel>();
  return (src) => {
    const url = urlOf(src);
    let r = reels.get(src);
    if (r?.url !== url) reels.set(src, (r = new Reel(url)));
    return r!;
  };
};
const forFrames = pool(), forThumbs = pool();
const jpeg = (c: HTMLCanvasElement, q: number): Promise<Blob> => new Promise((resolve, reject) => c.toBlob((b) => (b ? resolve(b) : reject(new Error("Frame could not be encoded"))), "image/jpeg", q));

export interface Still { src: string; bytes: Uint8Array }
/** Hands out the frames a render needs and remembers what the engine already holds. */
export class Footage {
  private cache = new Map<string, Uint8Array>();
  private held = new Map<string, string>();
  async at(doc: HfDocument, time: number, scale: number): Promise<Still[]> {
    const live = doc.elements.filter((e) => e.kind === "video" && e.src && time >= e.start - 1e-6 && time < e.start + e.duration - 1e-6);
    const out: Still[] = [];
    for (const el of live) {
      const media = Math.max(0, (time - el.start) * (el.playback_rate || 1) + el.trim_start), height = Math.max(64, Math.round(el.rect.height * scale));
      const key = `${urlOf(el.src!)}|${Math.round(media * 1000)}|${height}`;
      if (this.held.get(el.src!) === key) continue;
      let bytes = this.cache.get(key);
      if (!bytes) {
        try {
          // Half a millisecond in, so rounding never lands on the frame before.
          bytes = new Uint8Array(await (await jpeg(await forFrames(el.src!).picture(media + 5e-4, height), 0.92)).arrayBuffer());
        } catch { continue; }
        this.cache.set(key, bytes);
        if (this.cache.size > KEEP) this.cache.delete(this.cache.keys().next().value!);
      }
      this.held.set(el.src!, key);
      out.push({ src: el.src!, bytes });
    }
    return out;
  }
}

// ---- filmstrips ----

const strips = new Map<string, ImageBitmap | null>();
/** A small picture of a clip at `t` media seconds, or null until it is there. `changed` runs when it arrives. */
export function thumbnail(el: HfElement, t: number, changed: () => void): ImageBitmap | null {
  const src = el.src;
  if (!src) return null;
  const at = el.kind === "video" ? Math.max(0, Math.round(t)) : 0, key = `${urlOf(src)}|${at}`, known = strips.get(key);
  if (known !== undefined) return known;
  strips.set(key, null);
  void (async () => {
    try {
      const picture = el.kind === "video" ? await forThumbs(src).picture(at, 72)
        : await (await fetch(urlOf(src))).blob();
      const full = await createImageBitmap(picture);
      strips.set(key, full.height > 160 ? await createImageBitmap(full, { resizeHeight: 144, resizeQuality: "high" }) : full);
      changed();
    } catch { /* the clip shows its name only */ }
  })();
  return null;
}
