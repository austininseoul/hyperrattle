// Hints, progress and errors. They appear over the stage and leave it clear the rest of the time.
import { h, icon } from "../core/dom";
import type { Store } from "../core/store";

export function notices(store: Store): HTMLElement {
  const status = h("div", { class: "notice", role: "status" });
  const message = h("span", null);
  const error = h("div", { class: "notice notice-error", role: "alert", hidden: true }, icon("warning", 15), message,
    h("button", { class: "ibtn", type: "button", title: "Dismiss", "aria-label": "Dismiss error", onclick: () => store.set({ error: null }) }, icon("close", 13)));
  const sync = () => {
    const { s } = store;
    if (status.textContent !== s.status) status.textContent = s.status;
    status.hidden = s.status === "Ready" || s.status === "";
    error.hidden = s.error === null;
    message.textContent = s.error ?? "";
  };
  store.on(["status", "error"], sync);
  sync();
  return h("div", { class: "notices" }, status, error);
}
