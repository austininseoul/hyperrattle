// Output checks shared by both runners: a run that exits 0 counts only if it did the work.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { comparePng, ffmpeg, pngSize } from "./images.mjs";
import { probeVideo } from "./measure.mjs";
import { makeTempDir, removeTempDir } from "./processes.mjs";
import { frameCount } from "./suite.mjs";

/**
 * Lowest PSNR between a rendered frame and the same engine's still of that time. H.264 4:2:0 scores
 * 41-47 dB for upstream on this suite, 42 and 35 dB for the RattleFX showcases, and a black frame
 * under 8 dB. 30 dB leaves 5 dB for another encoder.
 */
const MIN_FRAME_PSNR_DB = 30;

/** Throws when the image is one flat color or fully transparent. */
function assertNotBlank(file) {
  const { width, height } = pngSize(file);
  const r = spawnSync("ffmpeg", ["-v", "error", "-i", file, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"], {
    maxBuffer: 1 << 28,
  });
  if (r.status !== 0 || r.stdout.length !== width * height * 4)
    throw new Error(`cannot decode ${file}: ${r.error?.message ?? (r.stderr.toString().trim() || `${r.stdout.length} bytes`)}`);
  const px = r.stdout;
  const min = [255, 255, 255, 255];
  const max = [0, 0, 0, 0];
  for (let i = 0; i < px.length; i++) {
    const c = i & 3;
    if (px[i] < min[c]) min[c] = px[i];
    if (px[i] > max[c]) max[c] = px[i];
  }
  // 2 levels of tolerance: H.264 can dither a flat color by one level.
  if (max[3] === 0 || [0, 1, 2].every((c) => max[c] - min[c] <= 2))
    throw new Error(`blank frame: every pixel is about rgba(${min.join(",")})`);
}

export function checkStill(file, comp, scale = 1) {
  if (!fs.existsSync(file)) throw new Error(`no PNG written at ${file}`);
  const size = pngSize(file);
  const want = [comp.width, comp.height].map((n) => Math.round(n * scale));
  if (size.width !== want[0] || size.height !== want[1])
    throw new Error(`PNG is ${size.width}x${size.height}, expected ${want.join("x")}`);
  assertNotBlank(file);
}

/** `snapshot --output` takes a directory and chooses the file name itself. */
export function onlyPng(dir) {
  const files = fs.existsSync(dir) ? fs.readdirSync(dir).filter((f) => f.endsWith(".png")) : [];
  if (files.length !== 1) throw new Error(`expected 1 PNG in ${dir}, found ${files.length}`);
  return path.join(dir, files[0]);
}

/**
 * Checks size, rate, length and content of a render and returns its ffprobe summary.
 * `stills` are [{ time, file }] captured by the same engine; a time without one must be non-blank.
 */
export function checkVideo(file, comp, { times, stills, frames = frameCount(comp) }) {
  if (!fs.existsSync(file)) throw new Error(`no MP4 written at ${file}`);
  const video = probeVideo(file);
  const want = { width: comp.width, height: comp.height, fps: comp.fps, frames, duration: frames / comp.fps };
  const tolerance = { fps: 0.01, duration: 0.5 / comp.fps };
  for (const [key, value] of Object.entries(want)) {
    if (!(Math.abs(video[key] - value) <= (tolerance[key] ?? 0)))
      throw new Error(`video ${key} is ${video[key]}, expected ${value}`);
  }

  let shots = times
    .map((time) => ({ index: Math.round(time * comp.fps), still: stills.find((s) => s.time === time)?.file }))
    .filter((s) => s.index < frames)
    .sort((a, b) => a.index - b.index);
  if (!shots.length) shots = [{ index: Math.floor(frames / 2) }]; // Partial render that ends before every time.
  const dir = makeTempDir("hr-bench-");
  try {
    const select = shots.map((s) => `eq(n,${s.index})`).join("+");
    ffmpeg(["-i", path.resolve(file), "-vf", `select='${select}'`, "-fps_mode", "passthrough", path.join(dir, "%d.png")]);
    shots.forEach(({ index, still }, i) => {
      const png = path.join(dir, `${i + 1}.png`);
      try {
        assertNotBlank(png);
        if (!still) return;
        const { identical, psnrDb } = comparePng(png, still);
        if (!identical && psnrDb < MIN_FRAME_PSNR_DB)
          throw new Error(`${psnrDb.toFixed(1)} dB against the engine's own still, need ${MIN_FRAME_PSNR_DB} dB`);
      } catch (e) {
        throw new Error(`video frame ${index}: ${e.message}`);
      }
    });
  } finally {
    removeTempDir(dir);
  }
  return video;
}

/** Parses a `lint --json` or `check --json` report; returns its counts, throws unless it is clean of errors. */
export function checkReport(run) {
  let report;
  try {
    report = JSON.parse(run.stdout);
  } catch {
    throw new Error(`no JSON report on stdout: ${JSON.stringify(run.stdout.trim().slice(0, 300))}`);
  }
  // `lint` has its counts at the top level, `check` one set per section (lint, runtime, craft, ...).
  const count = (key) => {
    const sections = Object.values(report ?? {}).map((s) => s?.[key]).filter(Number.isInteger);
    if (!sections.length && !Number.isInteger(report?.[key])) throw new Error(`report has no ${key}`);
    return Math.max(report[key] ?? 0, sections.reduce((a, b) => a + b, 0));
  };
  const counts = { errorCount: count("errorCount"), warningCount: count("warningCount") };
  if (report.ok !== true || counts.errorCount > 0)
    throw new Error(`report has ok=${report.ok}, errorCount=${counts.errorCount}`);
  return counts;
}
