// The media library: built-in sounds, files brought in by the user (kept in IndexedDB) and decoded audio.
// Compositions name media by a short path (`sfx/tick.wav`, `media/take-1.mp4`), so the HTML stays small and portable.
import { SFX } from "./sfx";

export type MediaKind = "audio" | "image" | "video";
export interface MediaItem {
  id: string; folder: string; name: string; kind: MediaKind;
  /** Path written to the composition. */
  src: string;
  /** Where this browser reads it. */
  url: string;
  duration: number; width: number; height: number; builtin: boolean;
}
interface Stored { id: string; folder: string; name: string; kind: MediaKind; duration: number; width: number; height: number; blob: Blob }

/** Peak and average level per 1/RATE s, 0..1, plus the sound itself. */
export interface Sound { buffer: AudioBuffer; peak: Float32Array; mean: Float32Array }
export const RATE = 200;

const DB = "hyperrattle-media", STORE = "files", FOLDERS = "hr.folders";
const listeners = new Set<() => void>();
const items = new Map<string, MediaItem>();
const sounds = new Map<string, Sound | null>();
const loading = new Map<string, Promise<Sound | null>>();
let folders: string[] = [];

try {
  const saved: unknown = JSON.parse(localStorage.getItem(FOLDERS) ?? "null");
  folders = Array.isArray(saved) ? saved.filter((x): x is string => typeof x === "string") : ["SFX", "brolls"];
} catch { folders = ["SFX", "brolls"]; }

for (const [file, duration] of SFX) {
  const src = `sfx/${file}`;
  items.set(src, { id: src, folder: "SFX", name: file, kind: "audio", src, url: new URL(src, document.baseURI).href, duration, width: 0, height: 0, builtin: true });
}

/** Media of the example Short. */
const EXAMPLE: [file: string, kind: MediaKind, duration: number, width: number, height: number][] = [
  ["take-01.jpg", "image", 0, 1080, 1920], ["aperture.png", "image", 0, 560, 560], ["voice-take.wav", "audio", 22.367, 0, 0], ["slow-keys.wav", "audio", 22.857, 0, 0],
];
for (const [file, kind, duration, width, height] of EXAMPLE) {
  const src = `demo/${file}`;
  items.set(src, { id: src, folder: kind === "image" ? "brolls" : "", name: file, kind, src, url: new URL(src, document.baseURI).href, duration, width, height, builtin: true });
}

const changed = () => { for (const fn of listeners) fn(); };
/** Runs `fn` when the library or a decoded waveform changes. */
export const onMedia = (fn: () => void): void => { listeners.add(fn); };
export const allMedia = (): MediaItem[] => [...items.values()];
export const mediaBySrc = (src: string): MediaItem | undefined => items.get(src);
export const allFolders = (): readonly string[] => folders;
export const urlOf = (src: string): string => items.get(src)?.url ?? new URL(src, document.baseURI).href;

export function setFolders(next: string[]): void {
  folders = [...new Set(next.map((f) => f.trim()).filter(Boolean))];
  try { localStorage.setItem(FOLDERS, JSON.stringify(folders)); } catch { /* storage blocked: tabs last for this visit */ }
  changed();
}

const db = (): Promise<IDBDatabase> => new Promise((resolve, reject) => {
  const open = indexedDB.open(DB, 1);
  open.onupgradeneeded = () => open.result.createObjectStore(STORE, { keyPath: "id" });
  open.onsuccess = () => resolve(open.result);
  open.onerror = () => reject(open.error ?? new Error("Media storage is not available"));
});
async function transact(mode: IDBTransactionMode, run: (s: IDBObjectStore) => IDBRequest): Promise<unknown> {
  const base = await db();
  try {
    return await new Promise((resolve, reject) => {
      const t = base.transaction(STORE, mode), req = run(t.objectStore(STORE));
      t.oncomplete = () => resolve(req.result);
      t.onabort = t.onerror = () => reject(t.error ?? new Error("Media storage failed"));
    });
  } finally { base.close(); }
}

function register({ blob, ...rest }: Stored): MediaItem {
  const item: MediaItem = { ...rest, src: rest.id, url: URL.createObjectURL(blob), builtin: false };
  items.set(item.src, item);
  // A clip may have asked for this path before the file was back.
  sounds.delete(item.src);
  loading.delete(item.src);
  return item;
}

/** Brings back the files of earlier visits. */
export async function restoreMedia(): Promise<void> {
  try {
    for (const s of (await transact("readonly", (o) => o.getAll())) as Stored[]) register(s);
    changed();
  } catch { /* private windows have no storage: the library then lasts for this visit */ }
}

const kindOf = (file: File): MediaKind | null => {
  if (file.type.startsWith("audio/") || /\.(wav|mp3|m4a|aac|ogg|flac)$/i.test(file.name)) return "audio";
  if (file.type.startsWith("video/") || /\.(mp4|mov|webm|m4v)$/i.test(file.name)) return "video";
  return file.type.startsWith("image/") ? "image" : null;
};
export const isMedia = (file: File): boolean => kindOf(file) !== null;

function probe(url: string, kind: MediaKind): Promise<{ duration: number; width: number; height: number }> {
  return new Promise((resolve, reject) => {
    const fail = () => reject(new Error("This browser cannot read the file"));
    if (kind === "image") {
      const img = new Image();
      img.onload = () => resolve({ duration: 0, width: img.naturalWidth, height: img.naturalHeight });
      img.onerror = fail;
      img.src = url;
      return;
    }
    const el = document.createElement(kind);
    el.preload = "metadata";
    el.onloadedmetadata = () => {
      const v = el instanceof HTMLVideoElement ? el : null;
      resolve({ duration: Number.isFinite(el.duration) ? el.duration : 0, width: v?.videoWidth ?? 0, height: v?.videoHeight ?? 0 });
    };
    el.onerror = fail;
    el.src = url;
  });
}

export async function importMedia(file: File, folder = ""): Promise<MediaItem> {
  const kind = kindOf(file);
  if (!kind) throw new Error(`${file.name} is not a sound, picture or video`);
  const url = URL.createObjectURL(file);
  let facts;
  try { facts = await probe(url, kind); } catch (e) { throw new Error(`${file.name}: ${e instanceof Error ? e.message : String(e)}`); } finally { URL.revokeObjectURL(url); }
  const dot = file.name.lastIndexOf("."), stem = file.name.slice(0, dot < 0 ? undefined : dot).replace(/[^\w .-]+/g, "-"), ext = dot < 0 ? "" : file.name.slice(dot);
  let id = `media/${stem}${ext}`;
  for (let n = 2; items.has(id); n++) id = `media/${stem}-${n}${ext}`;
  const stored: Stored = { id, folder, name: id.slice(6), kind, ...facts, blob: file };
  const item = register(stored);
  changed();
  try { await transact("readwrite", (o) => o.put(stored)); } catch { /* kept for this visit only */ }
  return item;
}

export async function removeMedia(item: MediaItem): Promise<void> {
  items.delete(item.src);
  URL.revokeObjectURL(item.url);
  changed();
  try { await transact("readwrite", (o) => o.delete(item.id)); } catch { /* was never stored */ }
}

function measure(buffer: AudioBuffer): Sound {
  const n = Math.ceil(buffer.duration * RATE), peak = new Float32Array(n), mean = new Float32Array(n), step = buffer.sampleRate / RATE;
  for (let c = 0; c < buffer.numberOfChannels; c++) {
    const data = buffer.getChannelData(c);
    for (let i = 0; i < n; i++) {
      let top = 0, sum = 0;
      const from = Math.floor(i * step), to = Math.min(data.length, Math.floor((i + 1) * step));
      for (let k = from; k < to; k++) { const v = Math.abs(data[k]!); sum += v; if (v > top) top = v; }
      if (top > peak[i]!) peak[i] = top;
      const m = to > from ? sum / (to - from) : 0;
      if (m > mean[i]!) mean[i] = m;
    }
  }
  return { buffer, peak, mean };
}

/** Decodes a sound once. Resolves to null when the file is missing or has no sound. */
export function loadSound(src: string): Promise<Sound | null> {
  let job = loading.get(src);
  if (!job) {
    job = (async () => {
      let sound: Sound | null = null;
      try {
        const res = await fetch(urlOf(src));
        if (res.ok && !res.headers.get("content-type")?.startsWith("text/html")) {
          sound = measure(await new OfflineAudioContext(2, 1, 48000).decodeAudioData(await res.arrayBuffer()));
        }
      } catch { /* shown as a clip without a waveform */ }
      if (loading.get(src) === job) { sounds.set(src, sound); changed(); }
      return sound;
    })();
    loading.set(src, job);
  }
  return job;
}
/** The decoded sound, or null while it loads or when there is none. Starts loading on first use. */
export function soundOf(src: string): Sound | null {
  if (!loading.has(src)) void loadSound(src);
  return sounds.get(src) ?? null;
}
