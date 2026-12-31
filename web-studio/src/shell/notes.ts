// Notes on the timeline: one line of text at a frame, for yourself or for the agent that edits the composition.
import { h, icon } from "../core/dom";
import { timecode, type Store } from "../core/store";
import { notesOf, saveNotes } from "../core/tracks";
import { closePopover, popover } from "../timeline/popover";
import "./notes.css";

const stamp = (store: Store, t: number) => timecode(t, store.s.doc?.fps ?? 30).replace(/^00:/, "");

/** Edits the note at `time`, or writes a new one there. */
export function openNote(store: Store, time: number, x: number, y: number): void {
  const doc = store.s.doc;
  if (!doc) return;
  store.set({ playing: false });
  const old = notesOf(doc).find((n) => Math.abs(n.time - time) < 0.5 / doc.fps), rest = () => notesOf(store.s.doc).filter((n) => n.time !== old?.time);
  const text = h("textarea", { class: "note-text", rows: "3", "aria-label": "Note", placeholder: "What should change here?" }, old?.text ?? "");
  const save = () => {
    const value = text.value.trim();
    closePopover();
    if (value && value !== old?.text) void saveNotes(store, [...rest(), { time: old?.time ?? time, text: value, done: old?.done ?? false }], old ? "Edit note" : "Add note");
  };
  text.addEventListener("keydown", (e) => {
    if (e.key === "Escape") return;
    e.stopPropagation();
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); save(); }
  });
  popover(x, y, h("div", { class: "note" }, h("div", { class: "note-head" }, h("span", null, stamp(store, old?.time ?? time)), h("span", null, "Enter to save")), text,
    h("div", { class: "note-foot" },
      old ? h("button", { class: "tbtn", type: "button", onclick: () => { closePopover(); void saveNotes(store, [...rest(), { ...old, done: !old.done }], old.done ? "Reopen note" : "Finish note"); } }, icon("check", 13), old.done ? "Reopen" : "Done") : null,
      old ? h("button", { class: "tbtn", type: "button", onclick: () => { closePopover(); void saveNotes(store, rest(), "Delete note"); } }, icon("trash", 13), "Delete") : null,
      h("span", { class: "note-gap" }), h("button", { class: "btn primary", type: "button", onclick: save }, "Save"))));
  text.focus();
  text.select();
}

export function openAllNotes(store: Store, anchor: HTMLElement): void {
  const doc = store.s.doc, notes = notesOf(doc), r = anchor.getBoundingClientRect();
  if (!doc) return;
  const copy = h("button", { class: "tbtn", type: "button", onclick: () => {
    void navigator.clipboard.writeText(notes.filter((n) => !n.done).map((n) => `${stamp(store, n.time)}  ${n.text}`).join("\n")).then(() => store.hint("Notes copied"), () => store.hint("The browser did not allow copying"));
    closePopover();
  } }, icon("copy", 13), "Copy open notes");
  const node = h("div", { class: "note-list" }, ...(notes.length ? notes.map((n) => h("button", { class: `note-row${n.done ? " done" : ""}`, type: "button", onclick: () => { closePopover(); store.seek(n.time); } },
    h("span", { class: "note-time" }, stamp(store, n.time)), h("span", null, n.text))) : [h("p", null, "No notes yet. Press F1 at any frame to leave one.")]), notes.length ? h("div", { class: "note-foot" }, copy) : null);
  popover(r.left, r.top - 8, node);
  // The list opens upwards from its button.
  const box = node.parentElement!, high = box.getBoundingClientRect().height;
  box.style.top = `${Math.max(4, r.top - high - 6)}px`;
}
