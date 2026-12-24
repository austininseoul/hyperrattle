import { h, icon, numberField } from "../core/dom";
import { timecode, type Store } from "../core/store";
import type { ExportFormat } from "../core/types";
import { download, fileStem } from "./download";
import "./export.css";

/** `frames`: a sequence over a range; `still`: the current frame; `doc`: the document itself. */
type Shape = "frames" | "still" | "doc";
/** `minSide`: set for video, whose encoders take even sizes of at least this many pixels a side. */
const FORMATS: { id: ExportFormat; label: string; ext: string; shape: Shape; minSide?: number; note?: string }[] = [
  { id: "mp4", label: "MP4 H.264", ext: "mp4", shape: "frames", minSide: 2 },
  { id: "av1", label: "MP4 AV1", ext: "mp4", shape: "frames", minSide: 16, note: "Slower to encode" },
  { id: "webm", label: "WebM AV1", ext: "webm", shape: "frames", minSide: 16, note: "Slower to encode" },
  { id: "gif", label: "GIF", ext: "gif", shape: "frames" },
  { id: "png", label: "PNG frame", ext: "png", shape: "still" },
  { id: "jpeg", label: "JPEG frame", ext: "jpg", shape: "still" },
  { id: "exr", label: "OpenEXR frame", ext: "exr", shape: "still" },
  { id: "lottie", label: "dotLottie", ext: "lottie", shape: "doc" },
  { id: "ecproj", label: ".ecproj project", ext: "ecproj", shape: "doc" },
  { id: "html", label: "HTML", ext: "html", shape: "doc" },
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

  const select = (label: string, options: [string, string][], value: string) => {
    const el = h("select", { class: "select", "aria-label": label }, ...options.map(([v, text]) => h("option", { value: v }, text)));
    el.value = value;
    return el;
  };
  const row = (label: string, ...children: (Node | string)[]) => h("div", { class: "ex-row" }, h("span", { class: "ex-label" }, label), ...children);

  const format = select("Format", FORMATS.map((f) => [f.id, f.label]), "mp4");
  const scale = select("Resolution", [["0.25", "25%"], ["0.5", "50%"], ["1", "100%"]], "1");
  const fpsValues = [...new Set([doc.fps, 12, 15, 24, 25, 30, 50, 60])].sort((a, b) => a - b);
  const fps = select("Frame rate", fpsValues.map((v) => [String(v), `${v} fps`]), String(doc.fps));
  const hasWork = store.s.workArea[1] > store.s.workArea[0];
  const range = select("Range", [...(hasWork ? [["work", "Work area"] as [string, string]] : []), ["full", "Full"], ["custom", "Custom"]], hasWork ? "work" : "full");
  let [from, to] = hasWork ? store.s.workArea : [0, doc.duration];
  const bound = (label: string, value: number, set: (v: number) => void) =>
    numberField({ label, value, min: 0, max: doc.duration, step: 1 / doc.fps, precision: 3, unit: "s", onInput: (v) => { set(v); sync(); } });
  const startField = bound("Range start", from, (v) => { from = v; });
  const endField = bound("Range end", to, (v) => { to = v; });
  const server = h("input", { type: "checkbox" });

  const size = h("span", { class: "ex-meta mono" });
  const note = h("span", { class: "ex-meta" });
  const frameInfo = h("span", { class: "mono" }, timecode(time, doc.fps));
  const scaleRow = row("Resolution", scale, size);
  const fpsRow = row("Frame rate", fps);
  const rangeRow = row("Range", range);
  const customRow = row("", h("span", { class: "ex-pair" }, startField.el, endField.el));
  const stillRow = row("Current frame", frameInfo);
  const serverRow = h("label", { class: "ex-row" }, h("span", { class: "ex-label" }), h("span", { class: "ex-check" }, server, "Render on server"));
  const fields = h("fieldset", { class: "ex-fields" }, row("Format", format, note), scaleRow, fpsRow, rangeRow, customRow, stillRow, serverRow);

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
  const x = h("button", { class: "ibtn", type: "button", "aria-label": "Close", title: "Close (Esc)" }, icon("close"));
  const dialog = h("dialog", { class: "ex", "aria-labelledby": "ex-title" },
    h("header", { class: "ex-head" }, h("h2", { id: "ex-title" }, "Export"), x),
    fields, h("div", { class: "ex-status" }, progress, message), warnings,
    h("footer", { class: "ex-foot" }, cancel, go));

  const current = () => FORMATS.find((f) => f.id === format.value)!;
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
  const sync = () => {
    const f = current();
    for (const [i, { label, minSide }] of FORMATS.entries()) {
      const option = format.options[i]!;
      option.disabled = tooSmall(minSide);
      option.textContent = option.disabled ? `${label} (min ${minSide} px)` : label;
    }
    note.textContent = f.note ?? "";
    size.textContent = dims().join(" × ");
    scaleRow.hidden = f.shape === "doc";
    fpsRow.hidden = rangeRow.hidden = f.shape !== "frames";
    customRow.hidden = f.shape !== "frames" || range.value !== "custom";
    stillRow.hidden = f.shape !== "still";
    serverRow.hidden = !store.s.connected;
    const invalid = f.shape === "frames" && range.value === "custom" && !(to > from);
    const reason = tooSmall(f.minSide) ? `${f.label} needs at least ${f.minSide} px a side`
      : invalid ? "End must be after start" : "";
    go.disabled = abort !== null || reason !== "";
    if (!abort) {
      message.textContent = reason;
      message.classList.toggle("error", reason !== "");
      warnings.hidden = true;
    }
  };

  const busy = (on: boolean) => {
    fields.disabled = on;
    x.disabled = on;
    go.disabled = on;
    cancel.textContent = on ? "Cancel" : "Close";
  };

  const run = async () => {
    const f = current();
    const [w, ht] = dims();
    let start = 0, end = doc.duration;
    if (f.shape === "still") { start = time; end = time + 1 / doc.fps; }
    else if (f.shape === "frames" && range.value !== "full") [start, end] = range.value === "work" ? store.s.workArea : [from, to];
    const req = {
      format: f.id,
      fps: f.shape === "frames" ? Number(fps.value) : doc.fps,
      scale: f.shape === "doc" ? 1 : Number(scale.value),
      start, end,
      time: f.shape === "still" ? time : start,
    };
    const name = `${fileStem(doc.composition_id)}-${w}x${ht}.${f.ext}`;
    const remote = store.s.connected && server.checked;
    const controller = new AbortController();
    abort = controller;
    busy(true);
    message.textContent = "";
    message.classList.remove("error");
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
      message.textContent = `${name} · ${bytes(length)}`;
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

  for (const el of [format, scale, fps, range]) el.addEventListener("change", () => {
    if (el === range && range.value === "custom") { startField.set(from); endField.set(to); }
    progress.hidden = true;
    sync();
  });
  go.addEventListener("click", () => { void run(); cancel.focus(); });
  cancel.addEventListener("click", () => (abort ? abort.abort() : dialog.close()));
  x.addEventListener("click", () => dialog.close());
  dialog.addEventListener("cancel", (e) => { if (abort) e.preventDefault(); });
  dialog.addEventListener("keydown", (e) => {
    e.stopPropagation(); // Studio shortcuts must not act behind the modal.
    if (e.key === "Escape" && abort) e.preventDefault();
    if (e.key !== "Tab") return;
    const items = [...dialog.querySelectorAll<HTMLElement>("button, select, input, summary, ul[tabindex]")].filter((el) => !el.matches(":disabled") && el.checkVisibility());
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
  format.focus();
}
