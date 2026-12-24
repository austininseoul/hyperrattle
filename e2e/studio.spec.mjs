import fs from "node:fs/promises";
import { test as base, expect } from "@playwright/test";
import { ASSET, CONTROLS, DEMOS, control, find, parseTimecode } from "./lib/contract.mjs";
import {
  decodeVideo, keepWebglPixels, pictureDistance, readCanvas, waitForCanvasChange, waitForStableCanvas,
} from "./lib/pixels.mjs";

const [LAUNCH, CARDS, SOCIAL] = DEMOS;
const ENGINE_TIMEOUT = 45_000;
const EXPORT_TIMEOUT = 150_000;
const PREVIEW_FRACTIONS = [1, 1 / 2, 1 / 4];

const test = base.extend({
  consoleErrors: async ({}, use) => use([]),
  /** Every WebSocket opened and every frame sent since the page was created. */
  socketUse: async ({}, use) => use([]),
  page: async ({ page, consoleErrors, socketUse }, use) => {
    if (!process.env.STUDIO_URL) throw new Error("STUDIO_URL is not set; start the tests with `node run.mjs`");
    const pageErrors = [];
    page.on("pageerror", (e) => pageErrors.push(e.stack ?? String(e)));
    page.on("crash", () => pageErrors.push("page crashed"));
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(`${m.text()} (${m.location().url})`);
    });
    page.on("websocket", (socket) => {
      socketUse.push(`WebSocket ${socket.url()}`);
      socket.on("framesent", () => socketUse.push(`WebSocket message to ${socket.url()}`));
    });
    await keepWebglPixels(page);
    await use(page);
    expect(pageErrors, "uncaught page errors").toEqual([]);
  },
});

// ---------------------------------------------------------------- studio helpers

async function openStudioPage(page) {
  await page.goto("./");
  const state = await page.waitForFunction(
    () => {
      if (document.querySelector('[data-engine-status="error"]')) return "error";
      const ready = window.__HYPERRATTLE_READY__ === true || document.querySelector('[data-engine-status="ready"]');
      return ready ? "ready" : false;
    },
    null,
    { timeout: ENGINE_TIMEOUT },
  );
  expect(await state.jsonValue(), "engine status").toBe("ready");
  return control(page, "canvas");
}

const isDrawn = (r) => r.variance > 1 && r.uniqueColors > 2;

/** The settled frame, which may be blank (a clip can start in black); see `settledFrame`. */
async function stillFrame(canvas, previousHash) {
  if (previousHash) await waitForCanvasChange(canvas, previousHash);
  return waitForStableCanvas(canvas);
}

/** The settled, non-blank frame; with `previousHash`, one that comes after a change from it. */
async function settledFrame(canvas, previousHash) {
  if (previousHash) await waitForCanvasChange(canvas, previousHash);
  await expect.poll(async () => isDrawn(await readCanvas(canvas)), { message: "canvas is blank" }).toBe(true);
  const frame = await waitForStableCanvas(canvas);
  expect(isDrawn(frame), `canvas is blank: ${JSON.stringify(frame)}`).toBe(true);
  return frame;
}

/** Every visible match of the first selector that has one, with its text and the element id it states. */
async function visibleAll(page, name) {
  for (const selector of CONTROLS[name]) {
    const all = page.locator(selector);
    const shown = await all.evaluateAll((els) =>
      els.flatMap((el, index) => {
        if (!el.getClientRects().length || !el.checkVisibility({ visibilityProperty: true })) return [];
        const text = [el.innerText ?? el.textContent, el.getAttribute("aria-label"), el.title].filter(Boolean);
        return [{ index, text: text.join(" ").trim(), id: el.dataset.elementId ?? el.dataset.layerId }];
      }),
    );
    if (shown.length) return shown.map(({ index, ...row }) => ({ target: all.nth(index), ...row }));
  }
  return [];
}

const sourceText = (locator) => locator.evaluate((el) => ("value" in el ? el.value : el.textContent));

/** HTML from the drawer, once it differs from `previous` (null if it never does). Restores the drawer. */
async function readHtml(page, previous = "", timeout = 5000) {
  const toggled = !(await find(page, "htmlSource"));
  if (toggled) await (await control(page, "htmlToggle")).click();
  const source = await control(page, "htmlSource");
  const deadline = Date.now() + timeout;
  let html = await sourceText(source);
  while ((html === previous || !html.trim()) && Date.now() < deadline) {
    await page.waitForTimeout(50);
    html = await sourceText(source);
  }
  if (toggled) await (await control(page, "htmlToggle")).click();
  return html === previous || !html.trim() ? null : html;
}

async function requireHtml(page) {
  const html = await readHtml(page);
  expect(html, "HTML drawer is empty").not.toBeNull();
  return html;
}

/** The parsed composition: root size, timing, and every element with its attributes, styles and own text. */
function parseHtml(page, html) {
  return page.evaluate((source) => {
    const doc = new DOMParser().parseFromString(source, "text/html");
    const root = doc.querySelector("[data-width][data-height]");
    if (!root) throw new Error("the HTML drawer has no element with data-width and data-height");
    const ends = [...doc.querySelectorAll("[data-duration]")].map(
      (el) => (parseFloat(el.dataset.start) || 0) + parseFloat(el.dataset.duration),
    );
    const elements = [...doc.querySelectorAll("*")].map((el) => ({
      id: el.id,
      name: `<${el.localName}${el.id ? ` id="${el.id}"` : ""}>`,
      attributes: Object.fromEntries([...el.attributes].filter((a) => a.name !== "style").map((a) => [a.name, a.value])),
      style: Object.fromEntries([...(el.style ?? [])].map((p) => [p, el.style.getPropertyValue(p)])),
      text: [...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.data.trim()).join(""),
    }));
    return {
      width: +root.dataset.width,
      height: +root.dataset.height,
      fps: +root.dataset.fps || 30,
      duration: parseFloat(root.dataset.duration) || Math.max(0, ...ends.filter(Number.isFinite)),
      elements,
    };
  }, html);
}

const readComposition = async (page) => parseHtml(page, await requireHtml(page));

function expectPreviewSize({ width, height }, comp, what) {
  const allowed = PREVIEW_FRACTIONS.map((f) => `${comp.width * f}x${comp.height * f}`);
  expect(allowed, `${what} size against the composition's ${comp.width}x${comp.height}`).toContain(`${width}x${height}`);
}

/** Selects a demo and gives its composition. */
async function selectDemo(page, label) {
  const canvas = await control(page, "canvas");
  const select = await control(page, "demoSelect");
  const native = await select.evaluate((el) => el instanceof HTMLSelectElement);
  const current = () => select.evaluate((el) => (el.selectedOptions ? el.selectedOptions[0]?.text ?? "" : el.innerText));
  if ((await current()).includes(label)) return readComposition(page);

  const before = await stillFrame(canvas);
  const oldHtml = await requireHtml(page);
  if (native) {
    const labels = await select.evaluate((el) => [...el.options].map((o) => o.label));
    const index = labels.findIndex((l) => l.includes(label));
    expect(index, `demo "${label}" in ${JSON.stringify(labels)}`).toBeGreaterThanOrEqual(0);
    await select.selectOption({ index });
  } else {
    await select.click();
    const option = page.getByRole("option", { name: label }).or(page.getByRole("menuitem", { name: label }));
    await option.first().click();
  }
  await expect.poll(current, { message: "selected demo" }).toContain(label);
  const html = await readHtml(page, oldHtml);
  expect(html, `HTML drawer did not change after selecting "${label}"`).not.toBeNull();
  await stillFrame(canvas, isDrawn(before) ? before.hash : undefined); // two demos can both start in black
  return parseHtml(page, html);
}

const readTimecode = async (page, fps) => parseTimecode(await sourceText(await control(page, "timecode")), fps);

/** Moves the playhead to `time`, checks the timecode, and gives the settled frame. */
async function scrubTo(page, comp, time) {
  const frame = 1 / comp.fps + 1e-6;
  const canvas = await control(page, "canvas");
  const scrubber = await control(page, "scrubber");
  expect(comp.duration, `composition is too short to scrub to ${time}s`).toBeGreaterThanOrEqual(time);
  const before = await stillFrame(canvas);
  const moves = !(Math.abs((await readTimecode(page, comp.fps)) - time) <= frame);

  const range = await scrubber.evaluate((el) =>
    el instanceof HTMLInputElement && el.type === "range"
      ? { min: +(el.min || 0), max: +(el.max || 100), step: el.step === "any" ? 0 : +(el.step || 1) }
      : null,
  );
  if (range) {
    let offset = (time / comp.duration) * (range.max - range.min);
    if (range.step) offset = Math.round(offset / range.step) * range.step;
    await scrubber.fill(String(+(range.min + offset).toFixed(6)));
  } else {
    const grip = await scrubber.boundingBox();
    const track = await scrubber.evaluate((el) => {
      while (el.getBoundingClientRect().width < 64 && el.parentElement) el = el.parentElement;
      const { x, width } = el.getBoundingClientRect();
      return { x, width };
    });
    const x = track.x + Math.min(Math.max((time / comp.duration) * track.width, 0.5), track.width - 0.5);
    const y = grip.y + grip.height / 2;
    await page.mouse.move(grip.x + grip.width / 2, y);
    await page.mouse.down();
    await page.mouse.move(x, y, { steps: 4 });
    await page.mouse.up();
  }
  await expect
    .poll(async () => Math.abs((await readTimecode(page, comp.fps)) - time), { message: `timecode distance from ${time}s` })
    .toBeLessThanOrEqual(frame);
  return (time > 0 ? settledFrame : stillFrame)(canvas, moves ? before.hash : undefined);
}

/** Opens Launch Intro at a time when its layers are on screen. */
async function openEditableDemo(page) {
  const canvas = await openStudioPage(page);
  const comp = await selectDemo(page, LAUNCH);
  await scrubTo(page, comp, 1.25);
  return { canvas, comp };
}

// ---------------------------------------------------------------- edit checks

const DRAG_FRACTION = 0.12;
const POSITION = /^(left|right|top|bottom|transform|translate|--hf-studio-offset-[xy])$/;
/** What upstream's studio adds to an element next to its offset. */
const POSITION_MARK = /^data-hf-studio-(path-offset|original-translate|original-inline-translate|edit-at)$/;
const TIMING = ["id", "data-start", "data-duration", "data-track-index"];

/** Checks that exactly one element moved and nothing else changed; gives its styles before and after. */
function expectOnlyOneMoved(before, after) {
  expect(after.elements.length, "element count").toBe(before.elements.length);
  const timing = (comp) => comp.elements.map((e) => TIMING.map((a) => e.attributes[a] ?? null));
  expect(timing(after), `${TIMING.join("/")} of every element`).toEqual(timing(before));

  const without = (pattern, values) => Object.fromEntries(Object.entries(values).filter(([key]) => !pattern.test(key)));
  const withoutPosition = (comp) =>
    comp.elements.map((e) => ({
      ...e,
      attributes: without(POSITION_MARK, e.attributes),
      style: without(POSITION, e.style),
    }));
  expect(withoutPosition(after), "everything except position styles").toEqual(withoutPosition(before));

  const moved = before.elements.flatMap((e, i) =>
    JSON.stringify(e.style) === JSON.stringify(after.elements[i].style)
      ? []
      : [{ id: e.id, name: e.name, before: e.style, after: after.elements[i].style }],
  );
  expect(moved.map((m) => m.name), "elements whose position changed").toHaveLength(1);
  return moved[0];
}

/** Inline horizontal offset in px: `left` plus the x of `translate` and of the transform functions. */
function inlineX(style) {
  const px = (text) => parseFloat(text) || 0;
  const offset = /var\(--hf-studio-offset-x\b/.test(style.translate) ? style["--hf-studio-offset-x"] : style.translate;
  let x = px(style.left) + px(offset);
  for (const [, fn, args] of (style.transform ?? "").matchAll(/(translateX|translate3d|translate|matrix)\(([^)]*)\)/g)) {
    x += px(args.split(",")[fn === "matrix" ? 4 : 0]);
  }
  return x;
}

/** Drags on the canvas until the drawer's HTML changes. Gives that HTML and the frame before the drag. */
async function dragLayerOnCanvas(page, canvas, html) {
  await control(page, "layer");
  const layers = (await visibleAll(page, "layer")).length;
  const spots = [[0.5, 0.5], [0.5, 0.35], [0.5, 0.65], [0.3, 0.5], [0.7, 0.5], [0.3, 0.75], [0.3, 0.25]];
  for (let i = 0; i < Math.min(layers, 3); i++) {
    await (await visibleAll(page, "layer"))[i].target.click();
    for (const [fx, fy] of spots) {
      const before = await settledFrame(canvas);
      const box = await canvas.boundingBox();
      const x = box.x + box.width * fx;
      const y = box.y + box.height * fy;
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + box.width * DRAG_FRACTION, y, { steps: 8 });
      await page.mouse.up();
      const edited = await readHtml(page, html, 500);
      if (edited) return { edited, before };
    }
  }
  throw new Error(`dragging at ${spots.length} canvas points, on up to 3 selected layers, never changed the HTML drawer`);
}

/** Whether a layer row names the element with this id. */
const rowNames = (row, id) =>
  Boolean(id) && (row.id === id || row.text.split("\n").some((line) => line.trim().toLowerCase() === id.toLowerCase()));

/**
 * Selects the layer of element `id` and gives its X field. If no row names it, takes the layer that is
 * selected already, or the first one that shows the field; `selected` is the row that was clicked, if any.
 */
async function openInspectorX(page, id) {
  const rows = await visibleAll(page, "layer");
  const own = rows.find((row) => rowNames(row, id));
  for (const selected of [own ?? null, ...rows]) {
    if (selected) await selected.target.click();
    const field = await find(page, "inspectorX");
    if (field) return { field, selected };
  }
  return { field: await control(page, "inspectorX"), selected: null };
}

/** The number in a field that may show a `px` unit; NaN if it holds anything else. */
const readPx = async (field) => Number((await field.inputValue()).trim().replace(/\s*px$/i, "") || NaN);

// ---------------------------------------------------------------- export checks

const PNG_MAGIC = Buffer.from("89504e470d0a1a0a", "hex");
const PNG_IEND = Buffer.from("0000000049454e44ae426082", "hex");

function pngSize(bytes) {
  expect(bytes.subarray(0, 8).equals(PNG_MAGIC), "PNG magic").toBe(true);
  expect(bytes.toString("latin1", 12, 16), "first PNG chunk").toBe("IHDR");
  expect(bytes.subarray(-12).equals(PNG_IEND), "PNG ends with IEND").toBe(true);
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
}

/** Clicks an export control; gives the downloaded bytes, and the requests that point to a server's help. */
async function exportFile(page, name, socketUse) {
  const suspicious = [];
  const socketsBefore = socketUse.length;
  const onRequest = (request) => {
    const { protocol, pathname } = new URL(request.url());
    if (protocol === "blob:" || protocol === "data:") return;
    const asset = ASSET.test(pathname) && !/\/api\//.test(pathname);
    if (request.method() !== "GET" || !asset) suspicious.push(`${request.method()} ${request.url()}`);
  };
  page.context().on("request", onRequest);
  try {
    if (!(await find(page, name))) await (await control(page, "exportMenu")).click();
    const button = await control(page, name);
    const [download] = await Promise.all([page.waitForEvent("download", { timeout: EXPORT_TIMEOUT }), button.click()]);
    expect(await download.failure(), `${name} download`).toBeNull();
    expect(download.url(), `${name} must be made in the page`).toMatch(/^(blob|data):/);
    const path = await download.path();
    suspicious.push(...socketUse.slice(socketsBefore));
    return { path, bytes: await fs.readFile(path), file: download.suggestedFilename(), suspicious };
  } finally {
    page.context().off("request", onRequest);
  }
}

// ---------------------------------------------------------------- tests

test("1. loads without errors and draws the composition at its exact size", async ({ page, consoleErrors }) => {
  const canvas = await openStudioPage(page);
  const frame = await settledFrame(canvas);
  expectPreviewSize(frame, await readComposition(page), "canvas");
  expect(consoleErrors, "console errors").toEqual([]);
});

test("2. switching demos draws three different compositions, and Social Vertical is portrait", async ({ page }) => {
  await openStudioPage(page);
  const hashes = [];
  for (const label of [LAUNCH, CARDS, SOCIAL]) {
    const comp = await selectDemo(page, label);
    const frame = await scrubTo(page, comp, Math.min(1.25, comp.duration / 2));
    expectPreviewSize(frame, comp, `${label} canvas`);
    if (label === SOCIAL) expect(frame.height, "Social Vertical height").toBeGreaterThan(frame.width);
    hashes.push(frame.hash);
  }
  expect(new Set(hashes).size, `distinct frames in ${hashes}`).toBe(3);
});

test("3. scrubbing moves the timecode and draws the same frame for the same time", async ({ page }) => {
  await openStudioPage(page);
  const comp = await selectDemo(page, LAUNCH);
  const hashes = [];
  for (const time of [0, 1.25, 2.5]) hashes.push((await scrubTo(page, comp, time)).hash);
  expect(new Set(hashes).size, `distinct frames in ${hashes}`).toBe(3);
  expect((await scrubTo(page, comp, 1.25)).hash, "second frame at 1.25s").toBe(hashes[1]);
});

test("4. canvas drag and inspector X each move one element in the HTML and on the canvas", async ({ page }) => {
  const { canvas, comp } = await openEditableDemo(page);
  const original = await requireHtml(page);

  const drag = await dragLayerOnCanvas(page, canvas, original);
  const afterDrag = await parseHtml(page, drag.edited);
  const dragged = expectOnlyOneMoved(await parseHtml(page, original), afterDrag);
  const distance = DRAG_FRACTION * comp.width;
  const wentBy = inlineX(dragged.after) - inlineX(dragged.before);
  expect(Math.abs(wentBy - distance), `${dragged.name} went ${wentBy}px in x; the pointer went ${distance}px`).toBeLessThan(distance / 3);
  await settledFrame(canvas, drag.before.hash);

  const { field, selected } = await openInspectorX(page, dragged.id);
  const oldX = await readPx(field);
  expect(oldX, "inspector X is a number").not.toBeNaN();
  const newX = Math.round(oldX) + 83;
  const before = await settledFrame(canvas);
  const html = await requireHtml(page);
  await field.fill(String(newX));
  await field.press("Enter");
  const edited = await readHtml(page, html);
  expect(edited, "HTML drawer did not change after the inspector edit").not.toBeNull();
  const beforeTyping = await parseHtml(page, html);
  const typed = expectOnlyOneMoved(beforeTyping, await parseHtml(page, edited));
  const named = beforeTyping.elements.filter((e) => selected && rowNames(selected, e.id)).map((e) => e.name);
  if (named.length) expect(named, "element of the selected layer, against the one that X moved").toContain(typed.name);
  await expect
    .poll(async () => Math.abs((await readPx(field)) - newX), { message: `distance of the selected layer's X from ${newX}` })
    .toBeLessThan(0.5);

  // Inspector X may be the inline offset itself, or be measured from another origin.
  const [from, to] = [inlineX(typed.before), inlineX(typed.after)];
  const reflected = Math.abs(to - newX) < 0.5 || Math.abs(to - from - (newX - oldX)) < 0.5;
  expect(reflected, `X ${oldX} -> ${newX}, but inline x of ${typed.name} went ${from} -> ${to}`).toBe(true);
  await settledFrame(canvas, before.hash);
});

test("5. effect search narrows to Glow, and applying it changes the frame", async ({ page }) => {
  const { canvas } = await openEditableDemo(page);
  const openSearch = async () => {
    if (!(await find(page, "effectsSearch"))) await (await control(page, "effectsTab")).click();
    return control(page, "effectsSearch");
  };
  const layers = await visibleAll(page, "layer");
  expect(layers.length, "layer rows").toBeGreaterThan(0);

  await (await openSearch()).fill("");
  await expect.poll(async () => (await visibleAll(page, "effectResult")).length, { message: "effects listed" }).toBeGreaterThan(1);
  const total = (await visibleAll(page, "effectResult")).length;

  const search = async () => {
    await (await openSearch()).fill("Glow");
    await expect
      .poll(
        async () => {
          const names = (await visibleAll(page, "effectResult")).map((r) => r.text);
          return names.length > 0 && names.length < total && names.every((n) => /glow/i.test(n)) ? "narrowed" : names;
        },
        { message: `results for "Glow", out of ${total} effects` },
      )
      .toBe("narrowed");
    const results = await visibleAll(page, "effectResult");
    return (results.find((r) => /^glow\b/i.test(r.text)) ?? results[0]).target;
  };
  await search();

  // Glow can leave a flat background layer as it was, so try a few layers.
  for (const { target: layer } of layers.slice(0, 3)) {
    if (await layer.isVisible()) await layer.click();
    const effect = await search();
    const before = await settledFrame(canvas);
    for (const apply of [() => effect.click(), () => effect.dblclick()]) {
      await apply();
      const changed = await waitForCanvasChange(canvas, before.hash, 3000).catch(() => null);
      if (!changed) continue;
      expect((await settledFrame(canvas)).hash, "settled frame with Glow").not.toBe(before.hash);
      return;
    }
  }
  throw new Error("applying Glow by click and double-click, on up to 3 layers, never changed the canvas");
});

test("6. graph editor opens with a curve and keyframe handles, and closes", async ({ page }) => {
  await openEditableDemo(page);
  const toggle = await control(page, "graphToggle");
  const isOpen = async () => (await find(page, "graphSurface")) !== null;
  if (await isOpen()) {
    await toggle.click();
    await expect.poll(isOpen, { message: "graph editor open before the test" }).toBe(false);
  }
  await toggle.click();
  const surface = await control(page, "graphSurface");

  const handles = async () => {
    const stated = await surface.evaluate((el) => (el instanceof HTMLCanvasElement ? Number(el.dataset.keyframeCount) : 0));
    return stated || (await visibleAll(page, "graphHandle")).length;
  };
  const enough = (timeout) =>
    expect.poll(handles, { message: "keyframe handles", timeout }).toBeGreaterThanOrEqual(2).then(() => true, () => false);
  let found = await enough(2000);
  for (const { target } of found ? [] : await visibleAll(page, "layer")) {
    await target.click();
    if ((found = await enough(1000))) break;
  }
  expect(await handles(), "keyframe handles, after selecting each layer").toBeGreaterThanOrEqual(2);

  const hasCurve = async () => {
    if (await surface.evaluate((el) => el instanceof HTMLCanvasElement)) return (await readCanvas(surface)).variance > 0;
    return surface.evaluate((svg) =>
      [...svg.querySelectorAll("path, polyline, line")].some((shape) => shape.checkVisibility() && shape.getTotalLength() > 0),
    );
  };
  await expect.poll(hasCurve, { message: "graph surface has a curve" }).toBe(true);

  await toggle.click();
  await expect.poll(isOpen, { message: "graph editor open after closing it" }).toBe(false);
});

test("7. PNG and MP4 exports are valid files made in the page", async ({ page, socketUse }) => {
  test.setTimeout(2 * EXPORT_TIMEOUT + 90_000);
  const { canvas, comp } = await openEditableDemo(page);

  const png = await exportFile(page, "exportPng", socketUse);
  expect(png.file).toMatch(/\.png$/i);
  expect(png.bytes.length, "PNG bytes").toBeGreaterThan(1000);
  const size = pngSize(png.bytes);
  expectPreviewSize(size, comp, "PNG");
  const picture = await page.evaluateHandle(async (base64) => {
    const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
    const image = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
    const copy = document.createElement("canvas");
    [copy.width, copy.height] = [image.width, image.height];
    copy.getContext("2d").drawImage(image, 0, 0);
    return copy;
  }, png.bytes.toString("base64"));
  const decoded = await readCanvas(picture);
  expect(decoded, "decoded PNG size").toMatchObject(size);
  expect(isDrawn(decoded), "decoded PNG is not blank").toBe(true);
  // Leaves room for a selection outline and another resolution, not for another picture.
  const distance = await pictureDistance(canvas, picture);
  expect(distance.mean, "mean difference between PNG and canvas").toBeLessThan(8);
  expect(distance.max, "largest difference between PNG and canvas").toBeLessThan(48);

  const mp4 = await exportFile(page, "exportMp4", socketUse);
  expect(mp4.file).toMatch(/\.mp4$/i);
  expect(mp4.bytes.toString("latin1", 4, 8), "MP4 bytes 4..8").toBe("ftyp");
  const video = await decodeVideo(mp4.path);
  expectPreviewSize(video, comp, "MP4");
  expect(video.frames, "decoded MP4 frames").toBeGreaterThan(1);
  expect(video.duration, "MP4 duration").toBeGreaterThan(0);
  expect(video.variance, "luma variance of the most detailed MP4 frame").toBeGreaterThan(1);

  expect([...png.suspicious, ...mp4.suspicious], "server requests during export").toEqual([]);
});

test("8. player.html draws, seeks, plays and pauses", async ({ page }) => {
  await page.goto("./player.html");
  const player = page.locator("hyperframes-player").first();
  const canvas = page.locator("hyperframes-player canvas").first(); // CSS locators pierce open shadow roots
  await player.waitFor({ state: "attached" });
  await canvas.waitFor({ state: "visible", timeout: ENGINE_TIMEOUT });
  const state = () => player.evaluate((p) => ({ time: p.currentTime, paused: p.paused }));
  const time = async () => (await state()).time;
  const seek = async (t, previousHash) => {
    await player.evaluate((p, to) => void p.seek(to), t);
    await expect.poll(async () => Math.abs((await time()) - t), { message: `currentTime distance from ${t}s` }).toBeLessThan(1 / 24);
    return stillFrame(canvas, previousHash);
  };

  // The clip may start in black, so a drawn frame at 1 s shows that the engine runs. Until then it may drop seeks.
  const drawnAtOne = async () => {
    if (Math.abs((await time()) - 1) > 1 / 24) await player.evaluate((p) => (p.pause?.(), void p.seek?.(1)));
    return Math.abs((await time()) - 1) < 1 / 24 && isDrawn(await readCanvas(canvas));
  };
  await expect.poll(drawnAtOne, { message: "player canvas is drawn at 1s", timeout: ENGINE_TIMEOUT }).toBe(true);
  const atOne = await stillFrame(canvas);
  const atZero = await seek(0, atOne.hash);
  expect((await seek(1, atZero.hash)).hash, "second frame at 1s").toBe(atOne.hash);
  expect((await seek(0, atOne.hash)).hash, "second frame at 0s").toBe(atZero.hash);

  await player.evaluate((p) => void p.play());
  await expect.poll(time, { message: "currentTime while playing" }).toBeGreaterThan(0.1);
  expect((await state()).paused, "paused while playing").toBe(false);
  const playing = await waitForCanvasChange(canvas, atZero.hash);
  await waitForCanvasChange(canvas, playing.hash);

  const pausedAt = await player.evaluate((p) => {
    p.pause();
    return p.currentTime;
  });
  await expect.poll(async () => (await state()).paused, { message: "paused" }).toBe(true);
  // Measured from the pause: a player that ignores it would also hold still, but at the end of the clip.
  const frozen = await waitForStableCanvas(canvas, 1500);
  const frozenTime = await time();
  expect(Math.abs(frozenTime - pausedAt), `currentTime drift after pausing at ${pausedAt}s`).toBeLessThan(0.1);
  expect((await waitForStableCanvas(canvas)).hash, "frame while paused").toBe(frozen.hash);
  expect(await time(), "currentTime while paused").toBe(frozenTime);
});
