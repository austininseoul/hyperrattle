// The bar under the picture: time, playback, view switches and notes.
import { h, icon, type IconName } from "../core/dom";
import { timecode, type Store } from "../core/store";
import { notesOf } from "../core/tracks";
import { parseTimecode } from "../timeline/model";
import { popover } from "../timeline/popover";
import { openAllNotes, openNote } from "./notes";
import "./transport.css";

/** `more` is the panel behind the arrow: tools, zoom, quality and the edits of the selected layer. */
export function transport(store: Store, more: HTMLElement): HTMLElement[] {
  const { s } = store, brief = (t: string) => t.replace(/^00:/, "");
  const button = (name: IconName, label: string, run: () => void, extra: Record<string, unknown> = {}) =>
    h("button", { class: "tp-btn", type: "button", "aria-label": label, title: label, onclick: run, ...extra }, icon(name, 15));
  const step = (frames: number) => () => { if (s.doc) { store.set({ playing: false }); store.seek(s.time + frames / s.doc.fps); } };

  // The field holds HH:MM:SS:FF; the hours only show while typing, or once there are any.
  const code = h("input", { class: "tp-code", type: "text", spellcheck: "false", "aria-label": "Timecode", title: "Click to type a time", "data-testid": "timecode" });
  const short = h("span", { class: "tp-short", "aria-hidden": "true" }), length = h("span", { class: "tp-length", title: "Duration" });
  code.addEventListener("focus", () => code.select());
  code.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter") { const t = parseTimecode(code.value, s.doc?.fps ?? 30); if (t !== null) store.seek(t); code.blur(); } else if (e.key === "Escape") code.blur();
  });
  code.addEventListener("blur", () => time());

  const play = button("playLine", "Play (Space)", () => store.set({ playing: !s.playing }), { "data-testid": "play-toggle" });
  const loop = button("loop", "Loop", () => store.set({ loop: !s.loop }));
  const sound = button("volume", "Sound", () => store.set({ muted: !s.muted }));
  const move = button("move", "Move and transform (V)", () => store.set({ tool: s.tool === "select" ? "hand" : "select" }));
  const thirds = button("grid3", "Thirds", () => store.set({ thirds: !s.thirds }));
  const menu = button("chevronDown", "View and tools", () => { const r = menu.getBoundingClientRect(); popover(r.left - 120, r.top - 8, more); const box = more.parentElement!; box.style.top = `${r.top - box.getBoundingClientRect().height - 6}px`; });
  const safe = button("safe", "Safe areas", () => store.set({ safeAreas: !s.safeAreas }));
  const count = h("b", null, "0");
  const all = h("button", { class: "tp-notes", type: "button", title: "All notes", onclick: () => openAllNotes(store, all) }, "All notes", count);
  const newNote = () => { const r = note.getBoundingClientRect(); openNote(store, s.time, r.left - 60, r.top - 176); };
  const note = h("button", { class: "tp-note", type: "button", title: "Leave a note at the playhead (F1)", onclick: newNote }, icon("pencil", 14), "Note", h("kbd", null, "F1"));
  addEventListener("keydown", (e) => { if (e.key === "F1" && !document.querySelector("dialog[open]")) { e.preventDefault(); newNote(); } });

  const time = () => {
    const fps = s.doc?.fps ?? 30, text = timecode(s.time, fps);
    if (document.activeElement !== code) code.value = text;
    short.textContent = brief(text);
    length.textContent = brief(timecode(s.doc?.duration ?? 0, fps));
  };
  const flags = () => {
    play.replaceChildren(icon(s.playing ? "pauseLine" : "playLine", 15));
    play.title = s.playing ? "Pause (Space)" : "Play (Space)";
    play.setAttribute("aria-label", play.title);
    sound.replaceChildren(icon(s.muted ? "volumeOff" : "volume", 15));
    sound.title = s.muted ? "Sound is off" : "Sound is on";
    for (const [el, on] of [[loop, s.loop], [thirds, s.thirds], [safe, s.safeAreas], [move, s.tool === "select"]] as const) el.setAttribute("aria-pressed", String(on));
  };
  const notes = () => { count.textContent = String(notesOf(s.doc).filter((n) => !n.done).length); };
  store.on(["time"], time);
  store.on(["doc"], () => { time(); notes(); });
  store.on(["playing", "loop", "muted", "thirds", "safeAreas", "tool"], flags);
  time(); flags(); notes();
  return [h("label", { class: "tp-time" }, short, code),
    h("div", { class: "tp-mid" }, button("toStart", "Start (Home)", () => store.seek(0)), button("stepBack", "Previous frame (Page Up)", step(-1)), play, button("stepNext", "Next frame (Page Down)", step(1)), button("toEnd", "End (End)", () => store.seek(s.doc?.duration ?? 0)),
      h("span", { class: "tp-space" }), loop, sound, h("span", { class: "tp-space" }), move, thirds, menu, safe),
    h("div", { class: "tp-right" }, all, note, length)];
}
