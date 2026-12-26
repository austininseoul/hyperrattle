/** Embed page (`player.html`): live players on the bundled demos, the snippet and the API table. */
import "./hyperframes-player";
import "./demo.css";
import { brandMark, h, icon } from "../core/dom";
import { demos } from "../demos";

const SHOWN = ["launch-intro", "data-chart", "particle-burst"];

const SNIPPET = `<script type="module" src="/hyperframes-player.js"></script>

<hyperframes-player src="/compositions/intro.html" controls loop autoplay></hyperframes-player>`;

const API: [string, [string, string][]][] = [
  ["Attributes", [
    ["src", "URL of a composition HTML file"],
    ["html", "Inline composition HTML; takes precedence over src"],
    ["autoplay", "Play once loaded"],
    ["loop", "Restart at the end"],
    ["controls", "Show the control bar"],
    ["muted", "Accepted; output is picture only"],
    ["poster", "Image shown until playback or seek"],
    ["time", "Seek position in seconds"],
    ["scale", "Render scale, 0.05 to 1, or auto (default)"],
  ]],
  ["Properties", [
    ["currentTime", "Seconds, settable"],
    ["duration", "Seconds; NaN before metadata"],
    ["paused, ended", "Read only"],
    ["loop", "Boolean, settable"],
    ["playbackRate", "Number; negative plays backwards"],
    ["videoWidth, videoHeight", "Composition size in px"],
    ["ready", "Promise resolved on metadata, rejected on load failure"],
  ]],
  ["Methods", [
    ["play()", "Returns a promise"],
    ["pause()", ""],
    ["seek(t)", "Seconds"],
  ]],
  ["Events", [
    ["loadedmetadata", "Size and duration known"],
    ["play, pause, ended", "Playback state"],
    ["timeupdate", "About 4 per second while playing, and on seek"],
    ["seeking, seeked", "Seek requested, frame shown"],
    ["error", "detail.message"],
  ]],
  ["Keyboard", [
    ["Space, K", "Play or pause"],
    ["Arrows", "Step one frame; Shift steps one second"],
    ["Home, End", "First or last frame"],
    ["L, F", "Loop, fullscreen"],
  ]],
];

function player(id: string): HTMLElement {
  const demo = demos.find((d) => d.id === id);
  if (!demo) throw new Error(`Unknown demo: ${id}`);
  const el = h("hyperframes-player", { controls: true, loop: true, autoplay: id === SHOWN[0] && !matchMedia("(prefers-reduced-motion: reduce)").matches, "aria-label": demo.name });
  const meta = h("span", { class: "meta mono" });
  el.addEventListener("loadedmetadata", () => { meta.textContent = `${el.videoWidth}×${el.videoHeight}  ${el.duration.toFixed(2)} s`; });
  el.html = demo.html;
  return h("figure", null, el, h("figcaption", null, h("span", null, demo.name), meta));
}

function themeButton(): HTMLButtonElement {
  const root = document.documentElement;
  const button = h("button", { class: "ibtn", type: "button" });
  const apply = (theme: "dark" | "light") => {
    root.dataset.theme = theme;
    const label = theme === "dark" ? "Light theme" : "Dark theme";
    button.setAttribute("aria-label", label);
    button.title = label;
    button.replaceChildren(icon(theme === "dark" ? "sun" : "moon"));
  };
  button.addEventListener("click", () => {
    const next = root.dataset.theme === "dark" ? "light" : "dark";
    localStorage.setItem("hr.theme", next);
    apply(next);
  });
  // Dark unless the stored choice, shared with the studio and applied by player.html, is light.
  apply(root.dataset.theme === "light" ? "light" : "dark");
  return button;
}

function snippet(): HTMLElement {
  const button = h("button", { class: "ibtn", type: "button", "aria-label": "Copy snippet", title: "Copy snippet" }, icon("copy"));
  const status = h("span", { class: "status", role: "status" });
  const code = h("code", null, SNIPPET);
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(SNIPPET);
      button.replaceChildren(icon("check"));
      status.textContent = "Copied";
    } catch {
      // Clipboard needs a secure context and permission; leave the text selected for a manual copy.
      getSelection()?.selectAllChildren(code);
      status.textContent = "Press Ctrl+C";
    }
    setTimeout(() => { button.replaceChildren(icon("copy")); status.textContent = ""; }, 1500);
  });
  return h("section", null,
    h("div", { class: "head" }, h("h2", null, "Embed"), status, button),
    h("pre", { class: "mono" }, code));
}

function api(): HTMLElement {
  const table = h("table", null);
  for (const [group, rows] of API) {
    table.append(h("tbody", null,
      h("tr", null, h("th", { colspan: 2, scope: "colgroup" }, group)),
      ...rows.map(([name, text]) => h("tr", null, h("td", { class: "mono" }, name), h("td", null, text)))));
  }
  return h("section", null, h("div", { class: "head" }, h("h2", null, "API")), table);
}

const [first, ...rest] = SHOWN.map(player);
document.body.append(
  h("header", null, brandMark(26), h("h1", null, "HyperRattle Player"), h("a", { class: "btn", href: "./" }, "Open studio"), themeButton()),
  h("main", null,
    h("div", { class: "intro" }, h("p", { class: "lead" }, "Play compositions on any page with one element."), h("p", null, "The ", h("code", { class: "mono" }, "<hyperframes-player>"), " element renders in the browser and is controlled like a video.")),
    h("div", { class: "players" }, first, h("div", { class: "pair" }, ...rest)), snippet(), api()),
);
