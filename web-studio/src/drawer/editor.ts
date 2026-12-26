import { h, icon } from "../core/dom";
import type { Store } from "../core/store";
import { download, fileStem } from "../export/download";
import { tokenize, type Token } from "./highlight";

const LINE = 18;
const PAD = 6;
const FLASH_MS = 900;
const lf = (s: string) => s.replace(/\r\n?/g, "\n");

/** UTF-16 range of a UTF-8 byte span, in the LF-normalised text a textarea holds. */
export function spanToIndices(html: string, [start, end]: [number, number]): [number, number] {
  const bytes = new TextEncoder().encode(html);
  const at = (n: number) => lf(new TextDecoder().decode(bytes.subarray(0, n))).length;
  return [at(start), at(end)];
}

export function mountEditor(root: HTMLElement, store: Store): () => void {
  const area = h("textarea", { class: "ed-input", wrap: "off", spellcheck: "false", autocomplete: "off", autocapitalize: "off", "aria-label": "Composition HTML", "data-testid": "html-source" });
  const code = h("pre", { class: "ed-hl", "aria-hidden": "true" });
  const gutter = h("div", { class: "ed-lines" });
  const message = h("span", { class: "ed-msg", role: "status" });
  const revert = h("button", { class: "btn ed-revert", hidden: true, title: "Discard editor text and load the document" }, "Revert");
  const reveal = h("button", { class: "ibtn", "aria-label": "Reveal selected element", title: "Reveal selected element", disabled: true }, icon("search"));
  const copy = h("button", { class: "ibtn", "aria-label": "Copy HTML", title: "Copy HTML" }, icon("copy"));
  const save = h("button", { class: "ibtn", "aria-label": "Save .html", title: "Save .html" }, icon("download"));
  const gutterBox = h("div", { class: "ed-gutter", "aria-hidden": "true" }, gutter);
  root.append(
    h("div", { class: "dw-bar" }, message, revert, h("span", { class: "dw-gap" }), reveal, copy, save),
    h("div", { class: "ed-body" }, gutterBox, h("div", { class: "ed-view" }, code, area)),
  );

  let text = "";
  let starts: number[] = [0];
  let tokens: Token[] = [];
  let mark: [number, number] | null = null;
  let flash: { from: number; to: number; at: number } | null = null;
  /** The editor holds text the document has not accepted; it must never be overwritten. */
  let dirty = false;
  let sent = "";
  let timer = 0;
  let raf = 0;
  let error = "";
  let lastSelected = "";

  const lineOf = (i: number) => {
    let lo = 0, hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid]! <= i) lo = mid; else hi = mid - 1;
    }
    return lo;
  };

  const index = () => {
    text = area.value;
    starts = [0];
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) starts.push(i + 1);
    tokens = tokenize(text);
  };

  /** Builds DOM for the visible lines only. */
  const render = () => {
    raf = 0;
    const first = Math.max(0, Math.floor((area.scrollTop - PAD) / LINE));
    const last = Math.min(starts.length, first + Math.ceil(area.clientHeight / LINE) + 2);
    let lo = 0, hi = tokens.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (tokens[mid]!.to <= starts[first]!) lo = mid + 1; else hi = mid;
    }
    const lines: HTMLElement[] = [], numbers: HTMLElement[] = [];
    const age = flash ? performance.now() - flash.at : 0;
    if (flash && age > FLASH_MS) flash = null;
    let t = lo;
    for (let n = first; n < last; n++) {
      const a = starts[n]!, b = n + 1 < starts.length ? starts[n + 1]! - 1 : text.length;
      const row = h("div", { class: "ed-line" });
      const put = (from: number, to: number, cls: string) => {
        const cuts = [from, ...(mark ?? []).filter((m) => m > from && m < to), to];
        for (let k = 0; k + 1 < cuts.length; k++) {
          const x = cuts[k]!, y = cuts[k + 1]!;
          const marked = mark !== null && x >= mark[0] && y <= mark[1];
          const s = text.slice(x, y);
          row.append(cls || marked ? h("span", { class: `${cls}${marked ? " ed-mark" : ""}` }, s) : s);
        }
      };
      let pos = a;
      while (t < tokens.length && tokens[t]!.from < b) {
        const tok = tokens[t]!;
        const from = Math.max(tok.from, a), to = Math.min(tok.to, b);
        if (to > from) {
          if (from > pos) put(pos, from, "");
          put(from, to, `tk-${tok.cls}`);
          pos = to;
        }
        if (tok.to > b) break;
        t++;
      }
      if (b > pos) put(pos, b, "");
      const marked = mark !== null && mark[0] <= b && mark[1] > a;
      const num = h("div", { class: marked ? "ed-num marked" : "ed-num" }, String(n + 1));
      if (flash && n >= flash.from && n <= flash.to) {
        row.classList.add("flash");
        row.style.animationDelay = `${-age}ms`;
      }
      lines.push(row);
      numbers.push(num);
    }
    code.replaceChildren(...lines);
    gutter.replaceChildren(...numbers);
    gutterBox.style.width = `${String(starts.length).length + 2}ch`;
    position();
  };
  const position = () => {
    const first = Math.max(0, Math.floor((area.scrollTop - PAD) / LINE));
    const y = PAD + first * LINE - area.scrollTop;
    code.style.transform = `translate(${-area.scrollLeft}px, ${y}px)`;
    gutter.style.transform = `translateY(${y}px)`;
  };
  const schedule = () => { raf ||= requestAnimationFrame(render); };

  const status = () => {
    const diag = store.s.doc?.diagnostics.find((d) => d.severity === "error");
    const conflict = dirty && store.s.html !== sent && lf(store.s.html) !== area.value;
    const msg = error || (conflict ? "Document changed elsewhere" : dirty ? "" : diag?.message ?? "");
    message.textContent = msg;
    message.title = msg;
    message.classList.toggle("error", msg !== "");
    revert.hidden = !(dirty && (error || conflict));
  };

  const updateMark = () => {
    const el = store.selected;
    mark = el && !dirty ? spanToIndices(store.s.html, el.html_span) : null;
    reveal.disabled = !mark;
    schedule();
  };
  const revealMark = () => {
    if (!mark) return;
    area.scrollTop = Math.max(0, lineOf(mark[0]) * LINE - LINE * 2);
    area.scrollLeft = 0;
    schedule();
  };

  /** Loads the document text, keeping caret and scroll, and flashes what changed. */
  const adopt = (withFlash: boolean) => {
    const next = lf(store.s.html), prev = area.value;
    error = "";
    dirty = false;
    sent = store.s.html;
    if (next !== prev) {
      let p = 0;
      const max = Math.min(prev.length, next.length);
      while (p < max && prev[p] === next[p]) p++;
      let s = 0;
      while (s < max - p && prev[prev.length - 1 - s] === next[next.length - 1 - s]) s++;
      const move = (i: number) => (i <= p ? i : i >= prev.length - s ? i + next.length - prev.length : next.length - s);
      const { selectionStart, selectionEnd, scrollTop, scrollLeft } = area;
      area.value = next;
      area.setSelectionRange(move(selectionStart), move(selectionEnd));
      area.scrollTop = scrollTop;
      area.scrollLeft = scrollLeft;
      index();
      if (withFlash && prev) {
        flash = { from: lineOf(p), to: lineOf(Math.max(p, next.length - s - 1)), at: performance.now() };
      }
    }
    updateMark();
    status();
  };

  const send = async () => {
    timer = 0;
    const value = area.value;
    sent = value;
    const { docId } = store.s;
    const result = await store.setHtml(value, "html-editor");
    if (area.value !== value || store.s.docId !== docId) return;
    if (result) {
      dirty = false;
      error = "";
      sent = store.s.html;
      updateMark();
    } else {
      error = store.s.error ?? "Could not parse HTML";
    }
    status();
  };

  area.addEventListener("input", () => {
    dirty = true;
    error = "";
    flash = null;
    mark = null;
    reveal.disabled = true;
    index();
    schedule();
    status();
    clearTimeout(timer);
    timer = window.setTimeout(send, 120);
  });
  area.addEventListener("scroll", () => { position(); schedule(); });
  area.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();
    const history = mod && (key === "z" || key === "y");
    if (!mod || history) e.stopPropagation();
    if (history && !dirty) {
      e.preventDefault();
      void (key === "y" || e.shiftKey ? store.redo() : store.undo());
    } else if (e.key === "Tab" && !mod && !e.altKey) {
      e.preventDefault();
      indent(e.shiftKey);
    } else if (e.key === "Escape") area.blur();
  });

  /** Goes through `insertText` so the textarea's own undo stack stays intact. */
  const insert = (s: string) => {
    if (document.execCommand(s ? "insertText" : "delete", false, s)) return;
    area.setRangeText(s, area.selectionStart, area.selectionEnd, "end");
    area.dispatchEvent(new Event("input"));
  };
  const indent = (out: boolean) => {
    const { selectionStart: a, selectionEnd: b, value } = area;
    if (!out && !value.slice(a, b).includes("\n")) return insert("  ");
    const from = value.lastIndexOf("\n", a - 1) + 1;
    const end = value.indexOf("\n", b > a && value[b - 1] === "\n" ? b - 1 : b);
    const to = end < 0 ? value.length : end;
    const old = value.slice(from, to);
    const next = old.split("\n").map((l) => (out ? l.replace(/^(\t| {1,2})/, "") : `  ${l}`)).join("\n");
    if (next === old) return;
    area.setSelectionRange(from, to);
    insert(next);
    if (a === b) {
      const caret = Math.max(from, a + next.length - old.length);
      area.setSelectionRange(caret, caret);
    } else area.setSelectionRange(from, from + next.length);
  };

  revert.addEventListener("click", () => { clearTimeout(timer); adopt(false); });
  reveal.addEventListener("click", revealMark);
  copy.addEventListener("click", () => {
    navigator.clipboard.writeText(area.value).catch(() => { message.textContent = "Clipboard unavailable"; });
  });
  save.addEventListener("click", () => download(area.value, `${fileStem(store.s.doc?.composition_id)}.html`, "text/html"));

  // Unaccepted text belongs to the document it was typed into, never to the next one.
  store.on(["docId"], () => { clearTimeout(timer); timer = 0; adopt(false); });
  store.on(["html"], () => {
    if (dirty) status();
    else adopt(true);
  });
  store.on(["doc", "selection"], () => {
    updateMark();
    status();
    const id = store.s.selection[0] ?? "";
    if (id !== lastSelected && document.activeElement !== area) revealMark();
    lastSelected = id;
  });
  new ResizeObserver(schedule).observe(area);
  adopt(false);
  index();
  schedule();
  return schedule;
}
