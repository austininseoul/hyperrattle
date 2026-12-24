import { h, icon } from "../core/dom";
import type { Store } from "../core/store";

export function statusbar(store: Store): HTMLElement {
  const status = h("span", { class: "st-status", role: "status" });
  const message = h("span", { class: "st-message" });
  const error = h("span", { class: "st-error", role: "alert", hidden: true }, icon("warning", 14), message,
    h("button", { class: "ibtn", type: "button", title: "Dismiss", "aria-label": "Dismiss error", onclick: () => store.set({ error: null }) }, icon("close", 12)));
  const issues = h("span", { class: "st-issues" });
  const cell = (cls: string, title: string) => h("span", { class: `mono ${cls}`, title });
  const cached = cell("st-cached", "Cached frames");
  const size = cell("st-size", "Rendered size");
  const scale = cell("st-scale", "Render scale");
  const ms = cell("st-ms", "Render time");

  const text = (el: HTMLElement, value: string) => { if (el.textContent !== value) el.textContent = value; };
  const syncState = () => {
    const { s } = store;
    text(status, s.status);
    error.hidden = s.error === null;
    text(message, s.error ?? "");
    message.title = s.error ?? "";
    const found = s.doc?.diagnostics.filter((d) => d.severity !== "info") ?? [];
    text(issues, found.length ? `${found.length} ${found.length === 1 ? "issue" : "issues"}` : "");
    issues.title = found.map((d) => d.message).join("\n");
  };
  const syncFrame = () => {
    const f = store.s.frame;
    text(size, f ? `${f.width} x ${f.height}` : "");
    text(scale, f ? `${Math.round(f.scale * 100)}%` : "");
    text(ms, f ? `${f.ms.toFixed(1)} ms` : "");
  };
  const syncCached = () => text(cached, `${store.s.cached.size} cached`);
  store.on(["status", "error", "doc"], syncState);
  store.on(["frame"], syncFrame);
  store.on(["cached"], syncCached);
  syncState();
  syncFrame();
  syncCached();
  return h("footer", { class: "statusbar" }, status, error, h("span", { class: "tspace" }), issues, cached, size, scale, ms);
}
