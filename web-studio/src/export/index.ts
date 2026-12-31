import { h, icon, numberField } from "../core/dom";
import { timecode, type Store } from "../core/store";
import type { ExportFormat } from "../core/types";
import { download, fileStem } from "./download";
import "./export.css";

/** `frames`: a sequence over a range; `sound`: the mix over a range; `still`: the current frame; `doc`: the document itself. */
type Shape = "frames" | "sound" | "still" | "doc";
/** `minSide`: set for video, whose encoders take even sizes of at least this many pixels a side. */
const FORMATS: { id: ExportFormat; label: string; ext: string; shape: Shape; text: string; minSide?: number }[] = [
  { id: "mp4", label: "MP4 H.264", ext: "mp4", shape: "frames", text: "With sound", minSide: 2 },
  { id: "webm", label: "WebM AV1", ext: "webm", shape: "frames", text: "Small, for the web", minSide: 16 },
  { id: "av1", label: "MP4 AV1", ext: "mp4", shape: "frames", text: "Smaller, slower", minSide: 16 },
  { id: "gif", label: "GIF", ext: "gif", shape: "frames", text: "Short loops" },
  { id: "wav", label: "WAV", ext: "wav", shape: "sound", text: "Sound mix only" },
  { id: "png", label: "PNG", ext: "png", shape: "still", text: "Current frame" },
  { id: "jpeg", label: "JPEG", ext: "jpg", shape: "still", text: "Current frame" },
  { id: "exr", label: "OpenEXR", ext: "exr", shape: "still", text: "Frame, for grading" },
  { id: "lottie", label: "dotLottie", ext: "lottie", shape: "doc", text: "Vector animation" },
  { id: "ecproj", label: "ecproj", ext: "ecproj", shape: "doc", text: "Project file" },
  { id: "html", label: "HTML", ext: "html", shape: "doc", text: "Editable source" },
];

const bytes = (n: number) => (n < 1024 ? `${n} B` : n < 1 << 20 ? `${(n / 1024).toFixed(1)} KB` : `${(n / (1 << 20)).toFixed(1)} MB`);
const duration = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

let open: HTMLDialogElement | null = null;

export function openExport(store: Store): void {
  const doc = store.s.doc;
  if (!doc || open) return;
  store.set({ playing: false });
  const time = store.s.time;
  const restore = document.activeElement;
  let abort: AbortController | null = null;

  /** One choice out of a few, as a radio group. `value` is the current one. */
  const segment = (label: string, options: [string, string][], value: string) => {
    const inputs = options.map(([v]) => h("input", { type: "radio", name: `ex-${label}`, value: v, checked: v === value }));
    const el = h("div", { class: "ex-seg", role: "radiogroup", "aria-label": label }, ...options.map(([, text], i) => h("label", null, inputs[i]!, h("span", null, text))));
    el.addEventListener("change", (e) => { group.value = (e.target as HTMLInputElement).value; changed(); });
    const group = { el, value };
    return group;
  };
  const row = (label: string, ...children: (Node | string)[]) => h("div", { class: "ex-row" }, h("span", { class: "ex-label" }, label), ...children);

  let format: ExportFormat = "mp4";
  const cards = FORMATS.map((f) => {
    const input = h("input", { type: "radio", name: "ex-format", value: f.id, checked: f.id === format });
    const text = h("small", null, f.text);
    input.addEventListener("change", () => { format = f.id; changed(); });
    return { f, input, text, el: h("label", { class: "ex-card" }, input, h("strong", null, f.label), text) };
  });
  const scale = segment("Resolution", [["0.25", "25%"], ["0.5", "50%"], ["1", "100%"]], "1");
  const fpsValues = [...new Set([doc.fps, 24, 30, 60])].sort((a, b) => a - b);
  const fps = segment("Frame rate", fpsValues.map((v) => [String(v), String(Number(v.toFixed(3)))]), String(doc.fps));
  const hasWork = store.s.workArea[1] > store.s.workArea[0];
  const range = segment("Range", [...(hasWork ? [["work", "Work area"] as [string, string]] : []), ["full", "Full"], ["custom", "Custom"]], hasWork ? "work" : "full");
  let [from, to] = hasWork ? store.s.workArea : [0, doc.duration];
  const bound = (label: string, value: number, set: (v: number) => void) =>
    numberField({ label, value, min: 0, max: doc.duration, step: 1 / doc.fps, precision: 3, unit: "s", onInput: (v) => { set(v); sync(); } });
  const startField = bound("Range start", from, (v) => { from = v; });
  const endField = bound("Range end", to, (v) => { to = v; });
  const server = h("input", { type: "checkbox" });

  const spec = h("div", { class: "ex-spec mono", "aria-live": "polite" });
  const scaleRow = row("Resolution", scale.el);
  const fpsRow = row("Frame rate", fps.el);
  const rangeRow = row("Range", range.el);
  const customRow = row("", h("span", { class: "ex-pair" }, startField.el, endField.el));
  const serverRow = h("label", { class: "ex-row" }, h("span", { class: "ex-label" }), h("span", { class: "ex-check" }, server, "Render on server"));
  const fields = h("fieldset", { class: "ex-fields" },
    h("div", { class: "ex-cards", role: "radiogroup", "aria-label": "Format" }, ...cards.map((c) => c.el)),
    scaleRow, fpsRow, rangeRow, customRow, serverRow);

  const bar = h("progress", { "aria-label": "Export progress", max: "1", value: "0" });
  const counts = h("span");
  const times = h("span");
  const progress = h("div", { class: "ex-progress", hidden: true }, bar, h("div", { class: "ex-stats mono" }, counts, times));
  const message = h("div", { class: "ex-message", role: "status" });
  const warningCount = h("span");
  const warningList = h("ul", { tabindex: "0", "aria-label": "Export warnings" });
  const warnings = h("details", { class: "ex-warnings", hidden: true }, h("summary", null, icon("warning", 14), warningCount), warningList);
  const cancel = h("button", { class: "btn", type: "button" }, "Close");
  const go = h("button", { class: "btn primary", type: "button" }, "Export");
  // One click from the open dialog to a file, with the settings above.
  const quick = (id: ExportFormat, glyph: "image" | "play", label: string, title: string) =>
    h("button", { class: "btn", type: "button", title, "data-testid": `export-${id}`, onclick: () => { format = id; cards.find((c) => c.f.id === id)!.input.checked = true; changed(); if (!go.disabled) go.click(); } }, icon(glyph, 14), label);
  const quicks = [quick("png", "image", "Save PNG", "Save the current frame as PNG now"), quick("mp4", "play", "Save MP4", "Export an MP4 with these settings now")];
  const x = h("button", { class: "ibtn", type: "button", "aria-label": "Close", title: "Close (Esc)" }, icon("close"));
  const dialog = h("dialog", { class: "ex", "aria-labelledby": "ex-title" },
    h("header", { class: "ex-head" }, h("h2", { id: "ex-title" }, "Export"), x),
    fields, spec, h("div", { class: "ex-status" }, progress, message), warnings,
    h("footer", { class: "ex-foot" }, ...quicks, h("span", { class: "ex-gap" }), cancel, go));

  const current = () => FORMATS.find((f) => f.id === format)!;
  const scaled = (): [number, number] => {
    const s = current().shape === "doc" ? 1 : Number(scale.value);
    return [Math.max(1, Math.round(doc.width * s)), Math.max(1, Math.round(doc.height * s))];
  };
  const even = (n: number) => Math.max(2, Math.floor(n / 2) * 2);
  /** The size written to the file: the engine drops the odd last column or row of video. */
  const dims = (): [number, number] => {
    const [w, ht] = scaled();
    return current().minSide ? [even(w), even(ht)] : [w, ht];
  };
  const tooSmall = (minSide: number | undefined) => {
    const s = Number(scale.value);
    return minSide !== undefined && Math.min(Math.round(doc.width * s), Math.round(doc.height * s)) < minSide;
  };
  /** Seconds a frame export covers. */
  const bounds = (): [number, number] => (range.value === "full" ? [0, doc.duration] : range.value === "work" ? store.s.workArea : [from, to]);
  const sync = () => {
    const f = current();
    for (const { f: { text, minSide }, input, text: small } of cards) {
      input.disabled = tooSmall(minSide);
      small.textContent = input.disabled ? `Needs ${minSide} px a side` : text;
    }
    const ranged = f.shape === "frames" || f.shape === "sound";
    scaleRow.hidden = f.shape === "doc" || f.shape === "sound";
    fpsRow.hidden = f.shape !== "frames";
    rangeRow.hidden = !ranged;
    customRow.hidden = !ranged || range.value !== "custom";
    const [a, b] = bounds(), rate = Number(fps.value), length = Math.max(0, b - a);
    spec.textContent = f.shape === "sound" ? `48 kHz stereo · ${length.toFixed(1)}s` : [
      dims().join(" × "),
      ...(f.shape === "frames" ? [`${Number(rate.toFixed(3))} fps`, `${length.toFixed(1)}s`, `${Math.round(length * rate)} frames`]
        : f.shape === "still" ? [`frame at ${timecode(time, doc.fps)}`] : ["whole composition"]),
    ].join(" · ");
    serverRow.hidden = !store.s.connected || f.shape === "sound";
    const invalid = ranged && range.value === "custom" && !(to > from);
    const reason = tooSmall(f.minSide) ? `${f.label} needs at least ${f.minSide} px a side`
      : invalid ? "End must be after start" : "";
    go.disabled = abort !== null || reason !== "";
    if (!abort) {
      message.textContent = reason;
      message.classList.toggle("error", reason !== "");
      message.classList.remove("done");
      warnings.hidden = true;
    }
  };

  const busy = (on: boolean) => {
    fields.disabled = on;
    x.disabled = on;
    go.disabled = on;
    for (const b of quicks) b.disabled = on;
    cancel.textContent = on ? "Cancel" : "Close";
  };

  const run = async () => {
    const f = current();
    const [w, ht] = dims();
    let start = 0, end = doc.duration;
    if (f.shape === "still") { start = time; end = time + 1 / doc.fps; }
    else if (f.shape === "frames" || f.shape === "sound") [start, end] = bounds();
    const req = {
      format: f.id,
      fps: f.shape === "frames" ? Number(fps.value) : doc.fps,
      scale: f.shape === "doc" ? 1 : Number(scale.value),
      start, end,
      time: f.shape === "still" ? time : start,
    };
    const name = `${fileStem(doc.composition_id)}${f.shape === "sound" ? "" : `-${w}x${ht}`}.${f.ext}`;
    const remote = store.s.connected && server.checked && f.shape !== "sound";
    const controller = new AbortController();
    abort = controller;
    busy(true);
    message.textContent = "";
    message.classList.remove("error", "done");
    warnings.hidden = true;
    progress.hidden = false;
    bar.removeAttribute("value");
    counts.textContent = remote ? "Rendering on server" : "Preparing";

    const began = performance.now();
    let done = 0, total = 0, doneAt = began;
    /** Time and frame of the first report, so setup cost does not skew the rate. */
    let first: { at: number; done: number } | null = null;
    let raf = 0;
    const paint = () => {
      raf = 0;
      if (total > 0) {
        bar.max = total;
        bar.value = done;
        counts.textContent = `${done} / ${total} frames`;
      }
      const elapsed = (performance.now() - began) / 1000;
      let left = "";
      if (first && done > first.done && done < total) {
        const perFrame = (doneAt - first.at) / (done - first.done);
        const rest = Math.max(0, perFrame * (total - done) - (performance.now() - doneAt)) / 1000;
        left = ` · ${duration(Math.ceil(rest))} left`;
      }
      times.textContent = `${duration(elapsed)} elapsed${left}`;
    };
    const tick = window.setInterval(paint, 250);
    paint();
    try {
      let data: Blob | Uint8Array<ArrayBuffer>;
      let dropped: string[] = [];
      if (remote) {
        const res = await fetch("/api/export", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ html: store.s.html, format: req.format, fps: req.fps, scale: req.scale, start, end }),
          signal: controller.signal,
        });
        if (!res.ok) throw new Error((await res.text()) || `Server error ${res.status}`);
        data = await res.blob();
      } else {
        ({ bytes: data, warnings: dropped } = await store.engine.export(req, (d, t) => {
          first ??= { at: performance.now(), done: d };
          done = d;
          total = t;
          doneAt = performance.now();
          raf ||= requestAnimationFrame(paint);
        }, controller.signal));
      }
      controller.signal.throwIfAborted();
      const length = data instanceof Blob ? data.size : data.byteLength;
      download(data, name);
      done = total;
      paint();
      progress.hidden = true;
      message.classList.add("done");
      message.replaceChildren(icon("check", 14), `Saved ${name} · ${bytes(length)}`);
      if (dropped.length > 0) {
        const count = `${dropped.length} ${dropped.length === 1 ? "warning" : "warnings"}`;
        // Spoken with the status line; the visible count is the list's own heading.
        message.append(h("span", { class: "ex-spoken" }, `, ${count}`));
        warningCount.textContent = count;
        warningList.replaceChildren(...dropped.map((text) => h("li", null, text)));
        warnings.open = false;
        warnings.hidden = false;
      }
      store.log(remote ? "server" : "local", `Exported ${name}`, bytes(length));
    } catch (e) {
      progress.hidden = true;
      const cancelled = controller.signal.aborted;
      message.textContent = cancelled ? "Cancelled" : e instanceof Error ? e.message : String(e);
      message.classList.toggle("error", !cancelled);
    } finally {
      clearInterval(tick);
      cancelAnimationFrame(raf);
      abort = null;
      busy(false);
      if (dialog.open) go.focus();
    }
  };

  function changed(): void {
    startField.set(from);
    endField.set(to);
    progress.hidden = true;
    sync();
  }
  go.addEventListener("click", () => { void run(); cancel.focus(); });
  cancel.addEventListener("click", () => (abort ? abort.abort() : dialog.close()));
  x.addEventListener("click", () => dialog.close());
  dialog.addEventListener("cancel", (e) => { if (abort) e.preventDefault(); });
  dialog.addEventListener("keydown", (e) => {
    e.stopPropagation(); // Studio shortcuts must not act behind the modal.
    if (e.key === "Escape" && abort) e.preventDefault();
    if (e.key !== "Tab") return;
    const items = [...dialog.querySelectorAll<HTMLElement>("button, select, input, summary, ul[tabindex]")].filter((el) =>
      !el.matches(":disabled") && el.checkVisibility() && !(el instanceof HTMLInputElement && el.type === "radio" && !el.checked));
    const i = items.indexOf(document.activeElement as HTMLElement);
    const next = items[(i + (e.shiftKey ? -1 : 1) + items.length) % items.length];
    if (next) { e.preventDefault(); next.focus(); }
  });
  const unsubscribe = store.on(["connected"], sync);
  dialog.addEventListener("close", () => {
    abort?.abort();
    unsubscribe();
    dialog.remove();
    open = null;
    if (restore instanceof HTMLElement) restore.focus();
  });

  open = dialog;
  document.body.append(dialog);
  sync();
  dialog.showModal();
  cards[0]!.input.focus();
}
