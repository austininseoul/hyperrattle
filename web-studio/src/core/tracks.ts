// Tracks: several clips on one row. A track is a `data-track-index`; its name lives in the `--hr-tracks` variable of the
// composition, so an empty track, its name and the notes travel with the HTML. Mute, solo, lock and hide are attributes on
// the clips themselves.
import { flag, type Store } from "./store";
import type { HfDocument, HfElement, PatchOp } from "./types";
import { paintOrder } from "../viewport/geometry";

export type Role = "graphics" | "camera" | "sync" | "voice" | "sfx" | "music";
export interface Track {
  key: string;
  index: number;
  /** False for a row made only to show clips that overlap on one index; writing to it renumbers the tracks first. */
  real: boolean;
  audio: boolean;
  name: string;
  role: Role;
  /** By start time. */
  clips: HfElement[];
}

const TRACKS = "--hr-tracks", NOTES = "--hr-notes";
type Named = [index: number, name: string, kind: "v" | "a"];

/** A CSS variable cannot hold these characters; as JSON escapes they survive the round trip. */
const pack = (v: unknown): string => JSON.stringify(v).replace(/[<{};]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
function unpack(doc: HfDocument, name: string): unknown[] {
  try {
    const v: unknown = JSON.parse(doc.variables[name] ?? "[]");
    return Array.isArray(v) ? v : [];
  } catch { return []; }
}
const names = (doc: HfDocument): Named[] =>
  unpack(doc, TRACKS).filter((v): v is Named => Array.isArray(v) && typeof v[0] === "number" && typeof v[1] === "string" && (v[2] === "v" || v[2] === "a"));
const namesOp = (list: Named[]): PatchOp => ({ op: "set_variable", name: TRACKS, value: pack(list) });

export const clipEnd = (e: HfElement): number => e.start + e.duration;
export const isAudio = (e: HfElement): boolean => e.kind === "audio";
export const isPicture = (e: HfElement): boolean => e.kind === "video" || e.kind === "image";

function audioRole(text: string): Role {
  if (/voice|vocal|narrat|dialog|speech|\bvo\b/i.test(text)) return "voice";
  if (/music|song|beat|instrumental|score/i.test(text)) return "music";
  return /camera|sync|scratch/i.test(text) ? "sync" : "sfx";
}

let memo: { doc: HfDocument; tracks: Track[] } | null = null;

/** Picture tracks front first, then sound tracks. */
export function tracksOf(doc: HfDocument | null): Track[] {
  if (!doc) return [];
  if (memo?.doc === doc) return memo.tracks;
  const named = names(doc), rows: (Track & { rank: number })[] = [];
  const make = (index: number, audio: boolean, rank: number, real: boolean): Track & { rank: number } => {
    const row = { key: `${audio ? "a" : "v"}${index}${real ? "" : `~${rank}`}`, index, real, audio, name: "", role: "graphics" as Role, clips: [] as HfElement[], rank };
    rows.push(row);
    return row;
  };
  for (const [index, , kind] of named) if (!rows.some((r) => r.index === index)) make(index, kind === "a", -1, true);
  paintOrder(doc.elements).forEach((el, rank) => {
    const audio = isAudio(el), placed = el.style.css_raw["data-track-index"] !== undefined;
    const free = (r: Track) => r.clips.every((c) => el.start >= clipEnd(c) - 1e-4 || clipEnd(el) <= c.start + 1e-4);
    // Layers written without a track each get their own row, as in a layer list.
    const row = placed ? rows.find((r) => r.index === el.track_index && r.audio === audio && free(r)) : undefined;
    (row ?? make(el.track_index, audio, rank, placed && !rows.some((r) => r.index === el.track_index && r.real))).clips.push(el);
  });
  const lowest = (r: { rank: number; index: number }) => r.index * 1e5 + Math.max(0, r.rank);
  const tracks: Track[] = [...rows.filter((r) => !r.audio).sort((a, b) => lowest(b) - lowest(a)), ...rows.filter((r) => r.audio).sort((a, b) => lowest(a) - lowest(b))];
  const used = new Map<string, number>();
  for (const t of tracks) {
    t.clips.sort((a, b) => a.start - b.start);
    const given = t.real ? named.find(([i]) => i === t.index)?.[1] : undefined, only = t.clips.length === 1 ? t.clips[0]! : null;
    t.role = t.audio ? audioRole(`${given ?? ""} ${t.clips.slice(0, 3).map((c) => c.name).join(" ")}`) : t.clips.some(isPicture) ? "camera" : "graphics";
    if (given) { t.name = given; continue; }
    if (only) { t.name = only.name || only.id; continue; }
    const base = { graphics: "Graphics", camera: "Camera", sync: "Camera sound", voice: "Voice", sfx: "Sounds", music: "Music" }[t.role];
    const n = (used.get(base) ?? 0) + 1;
    used.set(base, n);
    t.name = n === 1 ? base : `${base} ${n}`;
  }
  memo = { doc, tracks };
  return tracks;
}
export const trackOf = (doc: HfDocument, el: HfElement): Track | undefined => tracksOf(doc).find((t) => t.clips.some((c) => c.id === el.id));

/** Numbers every row as it is shown, so that a clip can be put on any of them. */
function settle(doc: HfDocument): { ops: PatchOp[]; at: Map<string, number>; list: Named[] } {
  const tracks = tracksOf(doc), at = new Map<string, number>(), ops: PatchOp[] = [];
  if (tracks.every((t) => t.real)) {
    for (const t of tracks) at.set(t.key, t.index);
    return { ops, at, list: names(doc) };
  }
  const order = [...tracks.filter((t) => !t.audio).reverse(), ...tracks.filter((t) => t.audio)];
  order.forEach((t, i) => {
    at.set(t.key, i);
    for (const c of t.clips) ops.push({ op: "set_timing", element_id: c.id, track_index: i });
  });
  return { ops, at, list: order.map((t, i): Named => [i, t.name, t.audio ? "a" : "v"]) };
}

export function renameTrack(store: Store, track: Track, name: string): void {
  const doc = store.s.doc;
  if (!doc || !name.trim()) return;
  const { ops, at, list } = settle(doc), index = at.get(track.key)!;
  void store.patch([...ops, namesOp([...list.filter(([i]) => i !== index), [index, name.trim(), track.audio ? "a" : "v"]])], undefined, "Rename track");
}
/** Adds an empty track in front of the pictures, or below the sounds. */
export async function addTrack(store: Store, audio: boolean, name?: string): Promise<number | null> {
  const doc = store.s.doc;
  if (!doc) return null;
  const { ops, at, list } = settle(doc), index = Math.max(-1, ...at.values(), ...list.map(([i]) => i)) + 1;
  const stem = name ?? (audio ? "Sounds" : "Graphics"), taken = new Set(tracksOf(doc).map((t) => t.name));
  let label = stem;
  for (let n = 2; taken.has(label); n++) label = `${stem} ${n}`;
  await store.patch([...ops, namesOp([...list, [index, label, audio ? "a" : "v"]])], undefined, `Add track ${label}`);
  return index;
}
export function deleteTrack(store: Store, track: Track): void {
  const doc = store.s.doc;
  if (!doc) return;
  void store.patch([...track.clips.map((c): PatchOp => ({ op: "delete_element", element_id: c.id })), namesOp(names(doc).filter(([i]) => !track.real || i !== track.index))], undefined, "Delete track");
}

/** True when `[start, end)` on the track holds no clip besides `ids`. */
export const isFree = (track: Track, start: number, end: number, ids: ReadonlySet<string> = new Set()): boolean =>
  track.clips.every((c) => ids.has(c.id) || start >= clipEnd(c) - 1e-4 || end <= c.start + 1e-4);

/** Puts clips on other tracks. `extra` are the timing edits of the same gesture. */
export function moveToTrack(store: Store, moves: { el: HfElement; track: Track }[], extra: PatchOp[]): Promise<unknown> {
  const doc = store.s.doc!, { ops, at } = settle(doc), target = new Map(moves.map((m) => [m.el.id, m.track]));
  const out = [...ops, ...extra, ...moves.map((m): PatchOp => ({ op: "set_timing", element_id: m.el.id, track_index: at.get(m.track.key)! }))];
  const tracks = tracksOf(doc), rank = new Map(tracks.filter((t) => !t.audio).reverse().map((t, i) => [t.key, i + 1]));
  // The front track also paints in front.
  if (moves.some((m) => !m.track.audio)) {
    for (const t of tracks) for (const c of t.audio ? [] : t.clips) {
      const z = String(rank.get((target.get(c.id) ?? t).key)!);
      if (c.style.css_raw["z-index"] !== z) out.push({ op: "set_style", element_id: c.id, property: "z-index", value: z });
    }
  }
  return store.patch(out, undefined, "Move to track");
}
/** Index to write for a new clip on `track`, with the edits that make the number true. */
export function placeOn(doc: HfDocument, track: Track): { index: number; ops: PatchOp[] } {
  const { ops, at } = settle(doc);
  return { index: at.get(track.key)!, ops };
}

export type TrackFlag = "data-muted" | "data-audio-solo" | "data-locked" | "data-hidden";
export const trackFlag = (t: Track, name: TrackFlag): boolean => t.clips.length > 0 && t.clips.every((c) => flag(c, name));
export function toggleTrack(store: Store, t: Track, name: TrackFlag): void {
  if (!t.clips.length) return store.hint(`${t.name} has no clips yet`);
  const on = !trackFlag(t, name);
  void store.patch(t.clips.map((c): PatchOp => ({ op: "set_style", element_id: c.id, property: name, value: on ? "true" : "" })), undefined, `${t.name}: ${on ? "" : "un"}${name.replace("data-", "").replace("audio-", "")}`);
}

// ---- notes ----

export interface Note { time: number; text: string; done: boolean }
export const notesOf = (doc: HfDocument | null): Note[] => (doc ? unpack(doc, NOTES) : []).flatMap((v) =>
  (Array.isArray(v) && typeof v[0] === "number" && typeof v[1] === "string" ? [{ time: v[0], text: v[1], done: v[2] === 1 }] : [])).sort((a, b) => a.time - b.time);
/** Notes are part of the composition, so an agent that reads the HTML reads them too. */
export const saveNotes = (store: Store, notes: Note[], label: string): Promise<unknown> =>
  store.patch({ op: "set_variable", name: NOTES, value: pack(notes.map((n) => (n.done ? [n.time, n.text, 1] : [n.time, n.text]))) }, undefined, label);
/** Variables the studio keeps for itself. */
export const isPrivate = (name: string): boolean => name === TRACKS || name === NOTES;
