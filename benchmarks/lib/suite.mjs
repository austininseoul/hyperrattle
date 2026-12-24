import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const BENCH_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
export const REPO_DIR = path.resolve(BENCH_DIR, "..");
export const COMPOSITIONS_DIR = path.join(BENCH_DIR, "compositions");
export const RESULTS_DIR = path.join(BENCH_DIR, "results");
/** Scratch output (MP4s, staged projects). Git-ignored. */
export const SCRATCH_DIR = path.join(BENCH_DIR, ".out");

export const SCHEMA_VERSION = 1;

/** `times` are the seconds at which reference PNGs are captured for the visual comparison. */
export const COMPOSITIONS = [
  { id: "01-title-card", width: 1920, height: 1080, fps: 30, duration: 3, times: [0.5, 1.5, 2.5] },
  { id: "02-lower-third", width: 1920, height: 1080, fps: 30, duration: 4, times: [0.75, 2, 3.25] },
  { id: "03-social-vertical", width: 1080, height: 1920, fps: 30, duration: 3, times: [0.5, 1.5, 2.5] },
  { id: "04-motion-shapes", width: 1920, height: 1080, fps: 30, duration: 3, times: [0.5, 1.5, 2.5] },
  { id: "05-heavy-timeline", width: 1920, height: 1080, fps: 30, duration: 3, times: [0.5, 1.5, 2.5] },
  { id: "06-uhd-4k", width: 3840, height: 2160, fps: 30, duration: 3, times: [0.5, 1.5, 2.5] },
];

/** RattleFX-only VFX/3D projects. They have no upstream equivalent, so they get no speedup ratio. */
export const SHOWCASES = [
  { id: "particles", label: "3D Particle Burst (Particle World + Light Burst + Glow)", time: 1.5 },
  { id: "3d", label: "3D Intersecting Cards + ray-traced soft shadows", time: 1.0 },
];

export const frameCount = (c) => Math.round(c.fps * c.duration);

/** The commands both engines are timed on. Sharing them keeps the work, and so the ratio, like for like. */
export const CLI = {
  version: () => ["--version"],
  lint: (dir) => ["lint", dir, "--json"],
  // --no-cache: check otherwise replays the stored result of the previous pass.
  check: (dir) => ["check", dir, "--no-cache", "--json"],
  snapshot: (dir, time, outDir) => ["snapshot", dir, "--at", String(time), "--no-end", "--output", outDir],
  render: (dir, out) => ["render", dir, "--output", out],
};

/**
 * The only flag upstream gets and HyperRattle does not. Upstream allows one render per user and would
 * otherwise wait, inside the timed run, for somebody else's render. It adds no work.
 */
export const UPSTREAM_RENDER_FLAG = "--no-wait";

export const BASE_ENV = {
  HYPERFRAMES_NO_TELEMETRY: "1",
  DO_NOT_TRACK: "1",
  HYPERFRAMES_NO_UPDATE_CHECK: "1",
  HYPERFRAMES_NO_AUTO_INSTALL: "1",
  HYPERFRAMES_SKIP_SKILLS: "1",
};
const NO_WARM = { HYPERFRAMES_NO_WARM_CHECK: "1" };
export const COLD_ENV_NOTE = "HYPERFRAMES_NO_WARM_CHECK=1: new CLI process and new browser every run";

/** Lets background servers run, but only ones private to this run. */
export const warmEnv = (runtimeDir) => ({
  ...BASE_ENV, XDG_RUNTIME_DIR: runtimeDir, CI: undefined, HYPERFRAMES_NO_WARM_CHECK: undefined,
});
export const coldEnv = (runtimeDir) => ({ ...warmEnv(runtimeDir), ...NO_WARM });

/** Removes the checkout location, so files in the repo are recorded relative to it. */
export const repoRelative = (text) => text.replaceAll(REPO_DIR + path.sep, "");

export function writeJson(file, value) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const relative = (_, v) => (typeof v === "string" ? repoRelative(v) : v);
  fs.writeFileSync(file, `${JSON.stringify(value, relative, 2)}\n`);
}

/** Frames belong to one result file, so a run with its own --out never touches the default ones. */
export const framesDir = (outFile, defaultOut) =>
  outFile === defaultOut ? path.join(RESULTS_DIR, "frames") : `${outFile.replace(/\.json$/, "")}-frames`;

/** Copies a validated PNG into place; an older frame stays until then. `engine` is "upstream" or "hyperrattle". */
export function saveFrame(png, dir, engine, id, time) {
  const file = path.join(dir, engine, id, `t${time.toFixed(2)}.png`);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.copyFileSync(png, `${file}.new`);
  fs.renameSync(`${file}.new`, file);
  return file;
}

/** `--only 01,03` / `--only 01-title-card` filter. Throws on a filter that matches nothing. */
export function selectCompositions(only) {
  if (!only) return COMPOSITIONS;
  const wanted = only.split(",").map((s) => s.trim()).filter(Boolean);
  const picked = COMPOSITIONS.filter((c) => wanted.some((w) => c.id === w || c.id.startsWith(`${w}-`)));
  if (picked.length !== wanted.length) throw new Error(`--only ${only}: unknown composition id`);
  return picked;
}
