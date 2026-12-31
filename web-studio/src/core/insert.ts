// Puts library items on the timeline.
import { round } from "../timeline/model";
import { round2, zIndex } from "../viewport/geometry";
import { loadSound, mediaBySrc, type MediaItem } from "./media";
import type { Store } from "./store";
import { isFree, placeOn, tracksOf, type Track } from "./tracks";
import type { HfDocument, PatchOp } from "./types";

/** Seconds a still stays on screen. */
const STILL = 3;

function freshId(store: Store, doc: HfDocument, name: string): string {
  const stem = name.replace(/\.[^.]+$/, "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "clip";
  let n = 1;
  while (store.s.html.includes(`"${stem}-${n}"`) || doc.elements.some((e) => e.id === `${stem}-${n}`)) n++;
  return `${stem}-${n}`;
}
/** The first track of this kind with room, else null. */
const roomy = (doc: HfDocument, item: MediaItem, start: number, end: number): Track | null =>
  item.kind !== "audio" ? null : tracksOf(doc).find((t) => t.audio && t.role === (item.duration > 20 ? "music" : "sfx") && isFree(t, start, end)) ?? null;

export async function insertMedia(store: Store, item: MediaItem, time = store.s.time, wanted: Track | null = null): Promise<void> {
  const doc = store.s.doc;
  if (!doc) return;
  const start = round(Math.max(0, Math.round(time * doc.fps) / doc.fps)), whole = item.duration || STILL;
  // Footage makes the composition longer when it has to; a sound ends with it.
  const duration = round(item.kind === "video" ? whole : Math.max(1 / doc.fps, Math.min(whole, Math.max(1, doc.duration - start))));
  const end = start + duration, track = wanted && isFree(wanted, start, end) ? wanted : roomy(doc, item, start, end);
  const next = Math.max(-1, ...tracksOf(doc).map((t) => t.index)) + 1, ops: PatchOp[] = [];
  let index = next;
  if (track) { const at = placeOn(doc, track); index = at.index; ops.push(...at.ops); }

  const id = freshId(store, doc, item.name), el = document.createElement(item.kind === "audio" ? "audio" : item.kind === "video" ? "video" : "img");
  const set = (values: Record<string, string | number>) => { for (const [k, v] of Object.entries(values)) el.setAttribute(k, String(v)); };
  set({ id, "data-name": item.name, "data-kind": item.kind, "data-start": start, "data-duration": duration, "data-track-index": index, src: item.src });
  if (item.kind === "audio") set({ "data-volume": 1 });
  else {
    // Footage fills the frame, a picture fits into it.
    const k = item.kind === "video" ? Math.max(doc.width / item.width, doc.height / item.height) : Math.min((doc.width * 0.7) / item.width, (doc.height * 0.7) / item.height);
    const w = item.width * k, ht = item.height * k, z = track?.clips.length ? Math.max(...track.clips.map(zIndex)) : Math.max(0, ...doc.elements.map(zIndex)) + 1;
    set({ style: `position:absolute;left:${round2((doc.width - w) / 2)}px;top:${round2((doc.height - ht) / 2)}px;width:${round2(w)}px;height:${round2(ht)}px;z-index:${z};` });
  }
  ops.push({ op: "add_element", html_snippet: el.outerHTML });

  // The sound of a video is a clip of its own, on its own track.
  if (item.kind === "video") {
    store.hint(`Reading the sound of ${item.name}`);
    if (await loadSound(item.src)) {
      const sound = document.createElement("audio"), home = tracksOf(doc).find((t) => t.audio && t.role === "sync" && isFree(t, start, end));
      const values = { id: `${id}-sound`, "data-name": item.name, "data-kind": "audio", "data-start": start, "data-duration": duration, "data-track-index": home && !ops.length ? home.index : Math.max(next, index) + 1, "data-volume": 1, src: item.src };
      for (const [k, v] of Object.entries(values)) sound.setAttribute(k, String(v));
      ops.push({ op: "add_element", html_snippet: sound.outerHTML });
      if (!home) ops.push({ op: "set_variable", name: "--hr-tracks", value: JSON.stringify([...(JSON.parse(doc.variables["--hr-tracks"] ?? "[]") as unknown[]), [Number(values["data-track-index"]), "Camera sound", "a"]]) });
    }
    if (end > doc.duration) ops.push({ op: "set_composition_meta", duration: round(end) });
  }
  if (store.s.doc !== doc) return void store.hint("The composition changed meanwhile. Add the clip again.");
  if (await store.patch(ops, undefined, `Add ${item.name}`)) {
    if (end > doc.duration && item.kind === "video") store.set({ workArea: [0, round(end)] });
    store.set({ selection: [id], status: "Ready" });
  }
}

/** Media the composition names but this browser does not have. */
export const missingMedia = (doc: HfDocument): string[] => [...new Set(doc.elements.flatMap((e) => (e.src?.startsWith("media/") && !mediaBySrc(e.src) ? [e.src] : [])))];
