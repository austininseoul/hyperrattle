import { h, icon } from "../core/dom";
import type { Store } from "../core/store";

const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour12: false });

export function mountActivity(root: HTMLElement, store: Store): void {
  const link = h("span", { class: "ac-link" });
  const rev = h("span", { class: "ac-rev mono" });
  const list = h("ol", { class: "ac-list" });
  const empty = h("p", { class: "ac-empty" }, "No activity yet");
  const options = h("datalist", { id: "ac-commands" });
  const id = h("input", { class: "field mono ac-id", list: "ac-commands", placeholder: "Command", "aria-label": "Command id", spellcheck: "false", autocomplete: "off" });
  const params = h("input", { class: "field mono ac-params", placeholder: "{}", "aria-label": "Command parameters (JSON)", spellcheck: "false", autocomplete: "off" });
  const run = h("button", { class: "ibtn", type: "submit", "aria-label": "Run command", title: "Run command (Enter)" }, icon("play"));
  const result = h("output", { class: "ac-result mono" });
  const form = h("form", { class: "ac-run" }, id, params, run, options, result);
  root.append(h("div", { class: "dw-bar" }, link, h("span", { class: "dw-gap" }), rev), h("div", { class: "dw-scroll" }, empty, list), form);

  let loaded = false;
  const loadCommands = async () => {
    if (loaded) return;
    loaded = true;
    try {
      const commands = await store.engine.commands();
      options.replaceChildren(...commands.map((c) => h("option", { value: c.id }, c.label)));
    } catch {
      loaded = false; // Engine not ready: retried on the next focus or document change.
    }
  };
  id.addEventListener("focus", () => void loadCommands());
  form.addEventListener("keydown", (e) => e.stopPropagation());
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const command = id.value.trim();
    if (!command) return;
    const fail = (message: string) => { result.textContent = message; result.classList.add("error"); };
    let value: unknown;
    try {
      value = JSON.parse(params.value.trim() || "{}");
    } catch (err) {
      return fail(`Parameters: ${(err as Error).message}`);
    }
    run.disabled = true;
    const r = await store.exec(command, value);
    run.disabled = false;
    if (!r) return fail(store.s.error ?? "Command failed");
    result.classList.remove("error");
    const done = r.result === undefined || r.result === null ? "Done" : JSON.stringify(r.result);
    const lost = r.unsynced ?? [];
    if (lost.length) fail(`Not saved to HTML: ${lost.join("; ")}\n${done}`);
    else result.textContent = done;
  });

  const feed = () => {
    empty.hidden = store.s.feed.length > 0;
    list.replaceChildren(...store.s.feed.map((ev) =>
      h("li", { class: "ac-item" },
        h("time", { class: "mono" }, clock(ev.at)),
        h("span", { class: `ac-source ${ev.source}` }, ev.source),
        h("span", { class: "ac-title", title: ev.title }, ev.title),
        ev.detail ? h("span", { class: "ac-detail", title: ev.detail }, ev.detail) : null)));
  };
  const state = () => {
    link.textContent = store.s.connected ? "Server connected" : "Local engine";
    link.classList.toggle("on", store.s.connected);
    rev.textContent = `rev ${store.s.revision}`;
  };
  store.on(["feed"], feed);
  store.on(["connected", "revision"], state);
  store.on(["doc"], () => void loadCommands());
  feed();
  state();
}
