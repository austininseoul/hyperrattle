/**
 * E2E reference double - not HyperRattle. It checks the E2E suite, never the product.
 *
 * The live HTML text is the only document state; the picture is re-derived from it on every change.
 */
import { activeFault } from "./faults.js";
import {
  DEMOS, EFFECTS, FADE_FROM, FADE_IN,
  addEffect, drawScene, hitTest, parseScene, patchPosition, stripTiming,
} from "./scene.js";

const FPS = 30;
const fault = activeFault();
const ui = (id) => document.querySelector(`[data-testid="${id}"]`);
const canvas = ui("viewport-canvas");
const scrubber = ui("timeline-scrubber");
const source = ui("html-source");
const inspectorX = ui("inspector-x");

let demo, html, scene, time, selectedId;
let playing = false;
/** Positions that the drag-no-html fault keeps out of the HTML. */
let unsaved = {};

const selected = () => scene.elements.find((e) => e.id === selectedId);

function timecode(seconds) {
  const frames = Math.floor(seconds * FPS + 1e-6);
  const s = Math.floor(frames / FPS);
  return [s / 3600, (s / 60) % 60, s % 60, frames % FPS]
    .map((n) => String(Math.floor(n)).padStart(2, "0")).join(":");
}

function draw() {
  if (fault === "blank-canvas") {
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = "#000";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
  } else {
    drawScene(canvas, scene, fault === "scrub-static" ? 0 : time);
  }
  ui("timecode").value = timecode(fault === "timecode-frozen" ? 0 : time);
}

function drawPanels() {
  document.querySelector(".layers").replaceChildren(...scene.elements.map((e) => {
    const row = document.createElement("li");
    row.dataset.testid = "layer-row";
    row.dataset.elementId = e.id;
    row.setAttribute("aria-selected", String(e.id === selectedId));
    row.textContent = e.id;
    row.onclick = () => select(e.id);
    return row;
  }));
  document.querySelector(".selected").textContent = selectedId ?? "Nothing selected";
  inspectorX.value = selected()?.left ?? "";
  drawGraph();
}

function drawGraph() {
  const svg = ui("graph-canvas");
  svg.replaceChildren();
  const e = selected();
  if (!e) return;
  const end = Math.min(e.start + e.duration, scene.duration);
  const points = [[e.start, FADE_FROM], [e.start + FADE_IN, 1], [end, 1]]
    .map(([t, v]) => [20 + (t / scene.duration) * 960, 105 - v * 90]);
  const add = (tag, attributes) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [k, v] of Object.entries(attributes)) node.setAttribute(k, v);
    svg.append(node);
  };
  add("polyline", { points: points.join(" "), fill: "none", stroke: "var(--accent)", "stroke-width": 2 });
  if (fault === "graph-count-only") svg.dataset.keyframeCount = points.length;
  if (fault === "graph-no-handles" || fault === "graph-count-only") return;
  for (const [cx, cy] of points) add("circle", { "data-testid": "keyframe-handle", cx, cy, r: 6, fill: "var(--accent)" });
}

function setHtml(next) {
  html = next;
  if (source.value !== html) source.value = html;
  scene = parseScene(html);
  for (const e of scene.elements) Object.assign(e, unsaved[e.id]);
  if (!selected()) selectedId = scene.elements[0]?.id;
  scrubber.max = scene.duration;
  draw();
  drawPanels();
}

function select(id) {
  selectedId = id;
  drawPanels();
}

function move(id, left, top) {
  if (fault === "drag-no-html") {
    unsaved[id] = { left, top };
    return setHtml(html);
  }
  const moved = patchPosition(html, id, left, top);
  setHtml(fault === "html-loses-timing" ? stripTiming(moved, id) : moved);
}

function seek(seconds) {
  time = seconds;
  scrubber.value = seconds;
  draw();
}

function loadDemo(index) {
  demo = DEMOS[index];
  canvas.width = fault === "wrong-dimensions" ? 1280 : demo.width;
  canvas.height = fault === "wrong-dimensions" ? 720 : demo.height;
  time = 0;
  scrubber.value = 0;
  selectedId = undefined;
  unsaved = {};
  setHtml(fault === "demo-static" ? DEMOS[0].html : demo.html);
}

const demoSelect = ui("demo-select");
demoSelect.append(...DEMOS.map((d, i) => new Option(d.label, i)));
demoSelect.onchange = () => loadDemo(Number(demoSelect.value));

scrubber.oninput = () => seek(Number(scrubber.value));
source.oninput = () => setHtml(source.value);
inspectorX.oninput = () => {
  const e = fault === "inspector-wrong-layer" ? scene.elements.find((other) => other !== selected()) : selected();
  if (e && inspectorX.value !== "") move(e.id, Number(inspectorX.value), e.top);
};

function setPlaying(on) {
  playing = on;
  ui("play-toggle").textContent = on ? "Pause" : "Play";
  if (!on) return;
  if (time >= scene.duration) seek(0);
  const origin = performance.now() - time * 1000;
  requestAnimationFrame(function tick(now) {
    if (!playing) return;
    seek(Math.min(scene.duration, Math.max(0, (now - origin) / 1000)));
    if (time >= scene.duration) setPlaying(false);
    else requestAnimationFrame(tick);
  });
}
ui("play-toggle").onclick = () => setPlaying(!playing);

const canvasPoint = (event) => {
  const box = canvas.getBoundingClientRect();
  return {
    x: ((event.clientX - box.left) * canvas.width) / box.width,
    y: ((event.clientY - box.top) * canvas.height) / box.height,
  };
};
let drag = null;
canvas.onpointerdown = (event) => {
  const from = canvasPoint(event);
  const e = hitTest(scene, from.x, from.y, time) ?? selected();
  if (!e) return;
  select(e.id);
  drag = { id: e.id, from, left: e.left, top: e.top };
  canvas.setPointerCapture(event.pointerId);
};
canvas.onpointermove = (event) => {
  if (!drag) return;
  const to = canvasPoint(event);
  const dx = fault === "drag-wrong-way" ? -3 : to.x - drag.from.x;
  move(drag.id, Math.round(drag.left + dx), Math.round(drag.top + to.y - drag.from.y));
};
canvas.onpointerup = canvas.onpointercancel = () => { drag = null; };

for (const [button, panel] of [["html-drawer-toggle", "html-drawer"], ["graph-editor-toggle", "graph-editor"]]) {
  ui(button).onclick = () => {
    ui(panel).hidden = !ui(panel).hidden;
    ui(button).setAttribute("aria-expanded", String(!ui(panel).hidden));
  };
}

const tabs = ["inspector", "effects"];
for (const tab of tabs) {
  ui(`${tab}-tab`).onclick = () => {
    for (const other of tabs) {
      ui(`${other}-tab`).setAttribute("aria-selected", String(other === tab));
      document.querySelector(`[data-panel="${other}"]`).hidden = other !== tab;
    }
  };
}

const search = ui("effects-search");
search.oninput = () => {
  const query = fault === "search-unfiltered" ? "" : search.value.trim().toLowerCase();
  document.querySelector(".effects").replaceChildren(
    ...EFFECTS.filter((f) => f.name.toLowerCase().includes(query)).map((f) => {
      const item = document.createElement("button");
      item.dataset.testid = "effect-item";
      item.dataset.effectId = f.id;
      item.textContent = f.name;
      item.onclick = () => { if (fault !== "effect-noop") setHtml(addEffect(html, f.id)); };
      return item;
    }));
};
search.oninput();

ui("theme-toggle").onclick = () => {
  const root = document.documentElement;
  ui("theme-toggle").textContent = root.dataset.theme === "dark" ? "Dark theme" : "Light theme";
  root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark";
};

const menu = document.querySelector('[role="menu"]');
const setMenu = (open) => {
  menu.hidden = !open;
  ui("export-menu").setAttribute("aria-expanded", String(open));
};
// The menu stays open after an export, and the button never closes it, so a test may or may not
// reopen it between two exports.
ui("export-menu").onclick = () => setMenu(true);
document.addEventListener("pointerdown", (event) => { if (!event.target.closest(".export")) setMenu(false); });
document.addEventListener("keydown", (event) => { if (event.key === "Escape") setMenu(false); });

const socket = fault === "export-via-websocket" ? new WebSocket(location.origin.replace("http", "ws")) : null;

async function download(blob, extension) {
  socket?.send(`render ${extension}`);
  if (fault === "export-via-get") await fetch("render.php");
  if (fault === "export-via-server") {
    blob = await (await fetch("api/export", { method: "POST", body: blob })).blob();
  }
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = `${demo.id}.${extension}`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
}
ui("export-png").onclick = async () => {
  let picture = canvas;
  if (fault === "export-unrelated-png") {
    picture = document.createElement("canvas");
    [picture.width, picture.height] = [canvas.width, canvas.height];
    drawScene(picture, parseScene(DEMOS[1].html), time);
  }
  const png = await new Promise((resolve) => picture.toBlob(resolve, "image/png"));
  await download(fault === "export-bad-png" ? new Blob(["not a png"], { type: "image/png" }) : png, "png");
};
const randomBox = (type) => {
  const box = crypto.getRandomValues(new Uint8Array(5000));
  new DataView(box.buffer).setUint32(0, box.length);
  box.set(new TextEncoder().encode(type), 4);
  return box;
};
ui("export-mp4").onclick = async () => {
  const mp4 = demo.width > demo.height ? landscapeMp4 : portraitMp4;
  if (fault === "export-bad-mp4") await download(mp4.slice(0, 32), "mp4");
  else if (fault === "export-random-mp4") await download(new Blob([mp4.slice(0, 32), randomBox("moov"), randomBox("mdat")]), "mp4");
  else await download(mp4, "mp4");
};

// Loaded up front so that an export makes no network request.
const [landscapeMp4, portraitMp4] = await Promise.all(
  ["landscape.mp4", "portrait.mp4"].map(async (file) => {
    const response = await fetch(file);
    if (!response.ok) throw new Error(`${file}: HTTP ${response.status}`);
    return response.blob();
  }));

if (fault === "console-error") console.error("reference double: injected console error");
loadDemo(0);
const status = ui("engine-status");
status.dataset.engineStatus = "ready";
status.textContent = "ready";
window.__HYPERRATTLE_READY__ = true;
