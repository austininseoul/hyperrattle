#!/usr/bin/env node
// Captures screenshot and video proofs of web-studio. Every file is written only after its guard passed.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { chromium } from "@playwright/test";
import { CONTROLS, DEMOS, control, find } from "./lib/contract.mjs";
import { readCanvas, waitForStableCanvas } from "./lib/pixels.mjs";
import { openStudio } from "./lib/server.mjs";

const E2E_DIR = path.dirname(fileURLToPath(import.meta.url));
const VIEWPORT = { width: 1440, height: 900 };
const SCALE = 2;
const TIMEOUT = 15_000;
const SHOTS = [
  ["01-workspace", `workspace with "${DEMOS[0]}"`],
  ["02-scene-3d", `"${DEMOS[1]}" demo`],
  ["03-effects-inspector", "effects search for Glow, effect applied"],
  ["04-graph-editor", "graph editor with keyframe handles"],
  ["05-live-html-sync", "live HTML updated by an inspector X edit"],
  ["06-light-theme", "light theme"],
  ["07-player", "player.html"],
];
const VIDEO_FILES = ["walkthrough.webm", "walkthrough.mp4"];

const HELP = `Usage: node capture-proofs.mjs [options]

  --url <url>         use a studio that is already running
  --dir <dir>         studio directory to serve
  --server-cmd <cmd>  command that starts the studio server
  --out <dir>         output directory (default: e2e/.out/proofs)
  --no-video          skip the walkthrough recording
  --dry-run           check ffmpeg and chromium, list planned shots; no studio needed
  --help

Screenshots are ${VIEWPORT.width}x${VIEWPORT.height} at deviceScaleFactor ${SCALE}, so ${VIEWPORT.width * SCALE}x${VIEWPORT.height * SCALE} PNG.`;

function run(cmd, args) {
  const r = spawnSync(cmd, args, { maxBuffer: 1 << 28 });
  if (r.error) throw new Error(`${cmd}: ${r.error.message}`);
  if (r.status !== 0) throw new Error(`${cmd} exited ${r.status}: ${r.stderr.toString().trim().slice(-2000)}`);
  return r.stdout;
}

function checkTools() {
  const ffmpeg = run("ffmpeg", ["-version"]).toString().split("\n")[0];
  if (!/\blibx264\b/.test(run("ffmpeg", ["-hide_banner", "-encoders"]).toString())) throw new Error("ffmpeg has no libx264 encoder");
  run("ffprobe", ["-version"]);
  return ffmpeg;
}

/** Mean luma (0..255) of a PNG. */
function luma(png) {
  const r = spawnSync("ffmpeg", ["-v", "error", "-i", "pipe:0", "-vf", "scale=1:1:flags=area", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"], { input: png });
  if (r.status !== 0 || r.stdout.length !== 1) throw new Error(`cannot measure screenshot luma: ${r.stderr}`);
  return r.stdout[0];
}

function assert(ok, message) {
  if (!ok) throw new Error(message);
}

async function until(page, check, message) {
  const deadline = Date.now() + TIMEOUT;
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() > deadline) throw new Error(typeof message === "function" ? message() : message);
    await page.waitForTimeout(100);
  }
}

const isBlank = (c) => !(c.width > 0 && c.height > 0 && c.opaqueRatio > 0 && c.uniqueColors >= 4 && c.variance > 0);

/** An applied change must still be there after a moment: a studio that reverts it must not be proven. */
async function assertKept(page, canvas, state, what) {
  await page.waitForTimeout(1000);
  assert((await readCanvas(canvas)).hash === state.hash, `${what} did not persist until the screenshot`);
}

/** Stable, non-blank canvas reading; with `previous`, also waits until it differs from that reading. */
async function canvasState(page, canvas, previous) {
  let last;
  const describe = () =>
    !last || isBlank(last)
      ? `canvas is blank (${JSON.stringify(last)})`
      : "canvas did not change";
  await canvas.waitFor({ state: "visible", timeout: TIMEOUT });
  await until(page, async () => {
    last = await readCanvas(canvas);
    return !isBlank(last) && last.hash !== previous?.hash;
  }, describe);
  await waitForStableCanvas(canvas);
  last = await readCanvas(canvas);
  assert(!isBlank(last) && last.hash !== previous?.hash, describe());
  return last;
}

/** All visible matches of the first selector of a control that has any. */
async function findAll(page, name, hasText) {
  for (const selector of CONTROLS[name]) {
    let all = page.locator(selector);
    if (hasText) all = all.filter({ hasText });
    const visible = [];
    for (let i = 0, n = await all.count(); i < n; i++) if (await all.nth(i).isVisible()) visible.push(all.nth(i));
    if (visible.length) return visible;
  }
  return [];
}

/** Input actions; when `paced`, the pointer glides to the target and pauses like a person. */
function driver(page, paced) {
  const pause = async (ms) => paced && page.waitForTimeout(ms);
  const glide = async (locator) => {
    if (!paced) return;
    await locator.scrollIntoViewIfNeeded();
    const box = await locator.boundingBox();
    if (box) await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 16 });
    await pause(150);
  };
  return {
    paced,
    pause,
    async click(locator) {
      await glide(locator);
      await locator.click();
      await pause(250);
    },
    async type(locator, text) {
      await glide(locator);
      await locator.fill("");
      if (paced) await locator.pressSequentially(text, { delay: 160 });
      else await locator.fill(text);
    },
    async select(label) {
      const select = await control(page, "demoSelect");
      await glide(select);
      if (await select.evaluate((el) => el.tagName === "SELECT")) await select.selectOption({ label });
      else {
        await select.click();
        await page.getByRole("option", { name: label }).click();
      }
      await pause(500);
    },
    /** Pointer scrub across the timeline, from and to are fractions of its width. */
    async scrub(from, to) {
      const box = await (await control(page, "scrubber")).boundingBox();
      const y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width * from, y, { steps: paced ? 16 : 1 });
      await page.mouse.down();
      const steps = paced ? 30 : 1;
      for (let i = 1; i <= steps; i++) {
        await page.mouse.move(box.x + box.width * (from + ((to - from) * i) / steps), y);
        await pause(35);
      }
      await page.mouse.up();
    },
  };
}

async function openPage(page, url) {
  const response = await page.goto(url, { waitUntil: "load" });
  assert(!response || response.ok(), `${url} answered ${response?.status()}`);
}

async function waitForEngine(page) {
  const status = await until(
    page,
    () =>
      page.evaluate(() => {
        if (document.querySelector('[data-engine-status="error"]')) return "error";
        return window.__HYPERRATTLE_READY__ === true || document.querySelector('[data-engine-status="ready"]') ? "ready" : "";
      }),
    "engine never reported ready",
  );
  assert(status === "ready", "engine reported an error");
}

const textOf = (locator) => locator.evaluate((el) => (typeof el.value === "string" ? el.value : el.textContent));

async function playStudio(page, ui) {
  const timecode = await control(page, "timecode");
  const before = await textOf(timecode);
  await ui.click(await control(page, "play"));
  await ui.pause(1800);
  await until(page, async () => (await textOf(timecode)) !== before, "playback did not advance the timecode");
  await ui.click(await control(page, "play"));
}

/**
 * Walks every proof state in order. `step(name)` names the state for error reports; `proof(time)` is
 * called once the state's guards passed.
 */
async function tour(page, ui, studioUrl, step, proof) {
  step("01-workspace");
  await openPage(page, studioUrl);
  await waitForEngine(page);
  await ui.pause(500);
  await ui.select(DEMOS[0]);
  for (const name of ["demoSelect", "timecode", "scrubber"]) await control(page, name);
  const canvas = await control(page, "canvas");
  // Start from another time, so that the scrub to 40% has to change the picture.
  await ui.scrub(0.4, 0.1);
  const start = await canvasState(page, canvas);
  await ui.scrub(0.1, 0.4);
  let state = await canvasState(page, canvas, start);
  await proof();
  if (ui.paced) {
    await playStudio(page, ui);
    await ui.scrub(0.7, 0.4);
    state = await canvasState(page, canvas);
  }

  step("02-scene-3d");
  await ui.select(DEMOS[1]);
  await ui.scrub(0.1, 0.4);
  state = await canvasState(page, canvas, state);
  await ui.pause(800);
  await proof();

  step("03-effects-inspector");
  await ui.click((await findAll(page, "layer"))[0] ?? (await control(page, "layer")));
  await ui.click(await control(page, "effectsTab"));
  const search = await control(page, "effectsSearch");
  await ui.type(search, "Glow");
  const glow = await until(
    page,
    async () => {
      const results = await findAll(page, "effectResult");
      let exact;
      for (const result of results) {
        if (!(await result.filter({ hasText: /glow/i }).count())) return null;
        if (!exact && (await result.filter({ hasText: /^\s*glow\b/i }).count())) exact = result;
      }
      return exact ?? results[0];
    },
    "effect search for Glow shows no result, or results that do not match it",
  );
  // Read here, not before the layer click: a selection outline must not count as the effect.
  const unapplied = await waitForStableCanvas(canvas);
  await ui.click(glow);
  state = await canvasState(page, canvas, unapplied);
  assert(await search.isVisible(), "effects search is not visible");
  await assertKept(page, canvas, state, "applied effect");
  await proof();

  step("04-graph-editor");
  assert(!(await find(page, "graphSurface")), "graph editor was already open before the toggle");
  await ui.click(await control(page, "graphToggle"));
  const surface = await control(page, "graphSurface");
  const keyframes = async () =>
    (await findAll(page, "graphHandle")).length || Number(await surface.getAttribute("data-keyframe-count"));
  // Only layers with animated properties have keyframes, so try the rows until one does.
  if (!(await keyframes())) {
    for (const row of await findAll(page, "layer")) {
      await ui.click(row);
      if (await keyframes()) break;
    }
  }
  await until(page, keyframes, "graph editor shows no keyframes for any layer");
  await canvasState(page, canvas);
  await ui.pause(1000);
  await proof();

  step("05-live-html-sync");
  await ui.click(await control(page, "graphToggle"));
  if (!(await find(page, "htmlSource"))) await ui.click(await control(page, "htmlToggle"));
  const source = await control(page, "htmlSource");
  const rows = await findAll(page, "layer");
  assert(rows.length, "no layer rows");
  let unedited;
  let html;
  let changed;
  // A layer that is not on screen at this time leaves the canvas unchanged; try the next one.
  for (const row of rows) {
    await ui.click(row);
    if (!(await find(page, "inspectorX"))) {
      const tab = page.getByRole("tab", { name: /propert|transform|inspector/i }).first();
      if (await tab.isVisible()) await ui.click(tab);
    }
    const x = await control(page, "inspectorX");
    const value = Number(await x.inputValue());
    assert(Number.isFinite(value), "inspector X is not a number");
    // Read after the layer is selected, so that only the edit can change the picture.
    unedited = await waitForStableCanvas(canvas);
    html = await textOf(source);
    await ui.type(x, String(Math.round(value + 160)));
    await x.press("Enter");
    await x.blur();
    await page.waitForTimeout(500);
    if ((await waitForStableCanvas(canvas)).hash !== unedited.hash) {
      changed = true;
      break;
    }
  }
  assert(changed, "no inspector X edit changed the canvas");
  state = await canvasState(page, canvas, unedited);
  await until(page, async () => (await textOf(source)) !== html, "live HTML did not change after the inspector edit");
  const edited = await textOf(source);
  assert(await source.isVisible(), "HTML source is not visible");
  await assertKept(page, canvas, state, "inspector edit");
  assert((await textOf(source)) === edited, "live HTML did not keep the inspector edit");
  await proof();

  step("06-light-theme");
  const meanLuma = async () => luma(await page.screenshot({ scale: "css" }));
  let before = await meanLuma();
  let after;
  const failure = () => `page did not turn light (mean luma ${before} -> ${after})`;
  await ui.click(await control(page, "themeToggle"));
  await until(page, async () => Math.abs((after = await meanLuma()) - before) > 40, failure);
  // The studio started light and is dark now: toggle back.
  if (after < before) {
    before = after;
    await ui.click(await control(page, "themeToggle"));
    await until(page, async () => (after = await meanLuma()) > before + 40, failure);
  }
  await canvasState(page, canvas);
  await ui.pause(1000);
  await proof();

  step("07-player");
  await openPage(page, new URL("player.html", studioUrl).href);
  const player = page.locator("hyperframes-player").first();
  await player.waitFor({ state: "visible", timeout: TIMEOUT });
  const playerCanvas = player.locator("canvas").first();
  await until(page, () => player.evaluate((el) => typeof el.seek === "function"), "player element has no seek()");
  await player.evaluate((el) => el.seek(0.25));
  const first = await canvasState(page, playerCanvas);
  await player.evaluate((el) => el.seek(1.5));
  await canvasState(page, playerCanvas, first);
  await proof();
  if (ui.paced) {
    const from = await player.evaluate((el) => (el.seek(0), el.play(), el.currentTime));
    await ui.pause(2000);
    assert((await player.evaluate((el) => el.currentTime)) > from, "player did not advance while playing");
    await player.evaluate((el) => el.pause());
    await ui.pause(800);
  }
}

/** Runs the tour in a fresh context; page errors and console errors fail it. */
async function session(browser, contextOptions, label, studioUrl, { paced, onProof, onPage }) {
  // Dark, so that a studio that follows the system theme starts dark and can be toggled to light.
  const context = await browser.newContext({ viewport: VIEWPORT, colorScheme: "dark", ...contextOptions });
  let current = "startup";
  try {
    context.setDefaultTimeout(TIMEOUT);
    if (paced) await context.addInitScript(showCursor);
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(`page error: ${e.message}`));
    page.on("console", (m) => m.type() === "error" && errors.push(`console error: ${m.text()} (${m.location().url})`));
    page.on("crash", () => errors.push("page crashed"));
    const assertClean = () => assert(!errors.length, errors.join("\n"));
    try {
      await tour(page, driver(page, paced), studioUrl, (name) => (current = name), async () => {
        assertClean();
        await onProof?.(page, current, assertClean);
      });
      assertClean();
    } catch (e) {
      const detail = errors.length && !e.message.includes(errors[0]) ? `\n${errors.join("\n")}` : "";
      throw new Error(`${label} ${current} failed: ${e.message}${detail}`);
    }
    onPage?.(page);
  } finally {
    await context.close();
  }
}

/** Recording-only pointer marker. It ignores pointer events, so it cannot affect the studio. */
function showCursor() {
  addEventListener("DOMContentLoaded", () => {
    const dot = document.createElement("div");
    dot.setAttribute("aria-hidden", "true");
    dot.style.cssText =
      "position:fixed;left:-40px;top:-40px;width:18px;height:18px;margin:-9px;border-radius:50%;background:rgba(255,180,0,.8);border:2px solid #222;pointer-events:none;z-index:2147483647";
    document.documentElement.append(dot);
    addEventListener("mousemove", (e) => Object.assign(dot.style, { left: `${e.clientX}px`, top: `${e.clientY}px` }), true);
  });
}

function probe(file) {
  const json = JSON.parse(
    run("ffprobe", [
      "-v", "error", "-count_frames", "-select_streams", "v:0",
      "-show_entries", "stream=codec_name,pix_fmt,width,height,r_frame_rate,nb_read_frames:format=duration",
      "-of", "json", file,
    ]).toString(),
  );
  const stream = json.streams?.[0];
  assert(stream, `no video stream in ${file}`);
  return { ...stream, duration: Number(json.format.duration) };
}

function assertMoving(file) {
  const w = 64;
  const h = 40;
  const raw = run("ffmpeg", ["-v", "error", "-i", file, "-vf", `fps=1,scale=${w}:${h}`, "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"]);
  const size = w * h;
  for (let at = size; at + size <= raw.length; at += size) {
    let diff = 0;
    for (let i = 0; i < size; i++) diff += Math.abs(raw[at + i] - raw[i]);
    if (diff / size > 1) return;
  }
  throw new Error(`${file}: all sampled frames are identical`);
}

async function main() {
  const { values: opt } = parseArgs({
    options: {
      url: { type: "string" },
      dir: { type: "string" },
      "server-cmd": { type: "string" },
      out: { type: "string" },
      "no-video": { type: "boolean" },
      "dry-run": { type: "boolean" },
      help: { type: "boolean" },
    },
  });
  if (opt.help) return console.log(HELP);
  const out = path.resolve(opt.out ?? path.join(E2E_DIR, ".out", "proofs"));
  // First of all: proofs of an earlier run must not survive a failed one, however early it fails.
  if (!opt["dry-run"]) {
    for (const file of [...SHOTS.map(([name]) => `${name}.png`), ...VIDEO_FILES, "manifest.json"]) {
      fs.rmSync(path.join(out, file), { force: true });
    }
  }
  const ffmpeg = checkTools();

  if (opt["dry-run"]) {
    const browser = await chromium.launch();
    console.log(`ffmpeg: ${ffmpeg}\nchromium: ${browser.version()}\nout: ${out}`);
    await browser.close();
    console.log(`screenshots (${VIEWPORT.width * SCALE}x${VIEWPORT.height * SCALE}):`);
    for (const [name, what] of SHOTS) console.log(`  ${name}.png  ${what}`);
    if (!opt["no-video"]) console.log(`video: ${VIDEO_FILES.join(", ")}`);
    return;
  }

  fs.mkdirSync(out, { recursive: true });
  const files = [];
  const record = (file, extra) => {
    const data = fs.readFileSync(path.join(out, file));
    files.push({ file, sha256: createHash("sha256").update(data).digest("hex"), bytes: data.length, ...extra });
    console.log(`wrote ${path.join(out, file)}`);
  };

  const studio = await openStudio({ url: opt.url, dir: opt.dir, serverCmd: opt["server-cmd"] });
  let browser;
  let chromiumVersion;
  try {
    browser = await chromium.launch();
    chromiumVersion = browser.version();
    await session(browser, { deviceScaleFactor: SCALE }, "proof", studio.url, {
      paced: false,
      async onProof(page, name, assertClean) {
        const png = await page.screenshot();
        assertClean();
        fs.writeFileSync(path.join(out, `${name}.png`), png);
        // Width and height are the first two fields of the PNG IHDR chunk.
        record(`${name}.png`, { width: png.readUInt32BE(16), height: png.readUInt32BE(20), url: page.url(), time: new Date().toISOString() });
      },
    });

    if (!opt["no-video"]) {
      const tmp = fs.mkdtempSync(path.join(out, ".video-"));
      try {
        let video;
        let url;
        await session(browser, { recordVideo: { dir: tmp, size: VIEWPORT } }, "walkthrough", studio.url, {
          paced: true,
          onPage: (page) => ((video = page.video()), (url = page.url())),
        });
        const time = new Date().toISOString();
        const webm = path.join(tmp, "walkthrough.webm");
        const mp4 = path.join(tmp, "walkthrough.mp4");
        await video.saveAs(webm);
        run("ffmpeg", [
          "-v", "error", "-y", "-i", webm, "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2",
          "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-an", mp4,
        ]);
        const probes = [probe(webm), probe(mp4)];
        assert(probes[1].duration > 10, `walkthrough.mp4 is only ${probes[1].duration} s long`);
        assertMoving(mp4);
        VIDEO_FILES.forEach((file, i) => {
          fs.renameSync(path.join(tmp, file), path.join(out, file));
          record(file, { width: probes[i].width, height: probes[i].height, url, time, ffprobe: probes[i] });
        });
      } finally {
        fs.rmSync(tmp, { recursive: true, force: true });
      }
    }
  } finally {
    await browser?.close();
    await studio.stop();
  }

  // Last, after the teardown: a failed run must not leave a manifest.
  const manifest = {
    generatedAt: new Date().toISOString(),
    studioUrl: studio.url,
    chromium: chromiumVersion,
    ffmpeg,
    viewport: VIEWPORT,
    deviceScaleFactor: SCALE,
    files,
  };
  fs.writeFileSync(path.join(out, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(`wrote ${path.join(out, "manifest.json")}`);
}

main().catch((e) => {
  console.error(e.message);
  process.exitCode = 1;
});
