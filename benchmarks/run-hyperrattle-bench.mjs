#!/usr/bin/env node
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { parseArgs } from "node:util";
import { checkReport, checkStill, checkVideo, onlyPng } from "./lib/checks.mjs";
import { gitCommit, hardware, measure, runOnce, summarize } from "./lib/measure.mjs";
import { endRun, startRun } from "./lib/processes.mjs";
import {
  BASE_ENV, CLI, COLD_ENV_NOTE, COMPOSITIONS_DIR, REPO_DIR, RESULTS_DIR, SCHEMA_VERSION, SCRATCH_DIR, SHOWCASES,
  coldEnv, frameCount, framesDir, saveFrame, selectCompositions, writeJson,
} from "./lib/suite.mjs";

/** Every argv this benchmark uses. The ones compared with upstream come from CLI. */
const ARGV = {
  hyperframes: {
    ...CLI,
    snapshot: (dir, time, scale, outDir) => [...CLI.snapshot(dir, time, outDir), ...scaleFlag(scale)],
    mcp: (dir) => ["mcp", "--project", dir, "--read-root", dir],
  },
  // Used with `hyperframes` first, then with rattlefx-cli if `hyperframes` has no `showcase` command.
  showcase: {
    build: (id, project) => ["showcase", id, "--out", project],
    still: (id, project, time, scale, png) =>
      ["showcase", id, "--out", project, "--render", png, "--time", String(time), ...scaleFlag(scale)],
    limit: (project, seconds, out) =>
      ["exec", project, "comp.setWorkArea", "--params", JSON.stringify({ start: 0, duration: seconds }), "--out", out],
    render: (project, out) => ["render", project, "--out", out, "--format", "h264"],
    mcp: (project) => ["mcp", "--project", project, "--read-root", path.dirname(project)],
  },
};
const scaleFlag = (scale) => (scale === 1 ? [] : ["--scale", String(scale)]);

const SCALES = { full: 1, half: 0.5, quarter: 0.25 };
const RENDER_TIMEOUT_MS = 60 * 60_000;
const MCP_TIMEOUT_MS = 120_000;
/** A second request counts as a cache hit only if re-rendering after a purge is this much slower. */
const MIN_HIT_SPEEDUP = 2;
/** Discarded first run of every command except renders; the upstream runner does the same. */
const WARMUP = 1;
const SETTLED_HITS = 5;
const WORK_DIR = path.join(SCRATCH_DIR, "hyperrattle");
const DEFAULT_OUT = path.join(RESULTS_DIR, "hyperrattle.json");

const HELP = `Usage: node benchmarks/run-hyperrattle-bench.mjs [options]

  --bin <path>           hyperframes binary (default: $HYPERRATTLE_BIN or target/release/hyperframes)
  --engine-bin <path>    rattlefx-cli, the showcase fallback (default: target/release/rattlefx-cli)
  --trials <n>           timed trials for every command and render (overrides defaults for --runs and --render-runs)
  --runs <n>             timed repetitions per command (default: --trials or 5)
  --render-runs <n>      timed repetitions per MP4 render (default: --trials or 3)
  --warmup <n>           discarded warmup runs for non-render commands (default 1)
  --no-tree-pss          skip the separate untimed tree-PSS render pass
  --only <ids>           comma-separated composition or showcase ids; requires --out
  --showcase-frames <n>  render only the first n frames of each showcase MP4 (default: all); requires --out
  --out <file>           result JSON (default benchmarks/results/hyperrattle.json)
  --frames-dir <dir>     directory for saved reference PNG frames
  --dry-run              print the commands without running them
  --help

Exit codes: 0 all measured, 1 something failed, 2 bad usage, 3 nothing failed but something is unsupported.`;

class UsageError extends Error {}

function options() {
  let v;
  try {
    v = parseArgs({
      options: {
        bin: { type: "string" }, "engine-bin": { type: "string" },
        trials: { type: "string" }, runs: { type: "string" },
        "render-runs": { type: "string" }, warmup: { type: "string" },
        "no-tree-pss": { type: "boolean" },
        only: { type: "string" }, "showcase-frames": { type: "string" },
        out: { type: "string" }, "frames-dir": { type: "string" },
        "dry-run": { type: "boolean" }, help: { type: "boolean" },
      },
    }).values;
  } catch (e) {
    throw new UsageError(e.message);
  }
  if (v.help) return { help: true };
  const count = (name, fallback) => {
    if (v[name] === undefined) return fallback;
    if (!/^[1-9]\d*$/.test(v[name])) throw new UsageError(`--${name} needs a positive integer`);
    return Number(v[name]);
  };
  const nonNeg = (name, fallback) => {
    if (v[name] === undefined) return fallback;
    if (!/^\d+$/.test(v[name])) throw new UsageError(`--${name} needs a non-negative integer`);
    return Number(v[name]);
  };
  const out = path.resolve(v.out ?? DEFAULT_OUT);
  if ((v.only !== undefined || v["showcase-frames"]) && (!v.out || out === DEFAULT_OUT))
    throw new UsageError("--only and --showcase-frames give a partial result; pass --out with a file other than the default");
  const release = path.join(REPO_DIR, "target", "release");
  const trials = count("trials", null);
  return {
    bin: path.resolve(v.bin ?? (process.env.HYPERRATTLE_BIN || path.join(release, "hyperframes"))),
    engineBin: path.resolve(v["engine-bin"] ?? path.join(release, "rattlefx-cli")),
    trials,
    runs: count("runs", trials ?? 5),
    renderRuns: count("render-runs", trials ?? 3),
    warmup: nonNeg("warmup", WARMUP),
    noTreePss: v["no-tree-pss"] ?? false,
    showcaseFrames: count("showcase-frames", null),
    out,
    frames: v["frames-dir"] ? path.resolve(v["frames-dir"]) : framesDir(out, DEFAULT_OUT),
    dryRun: v["dry-run"] ?? false,
    only: v.only ?? null,
    ...select(v.only),
  };
}

function select(only) {
  if (only === undefined) return { compositions: selectCompositions(), showcases: SHOWCASES };
  const ids = only.split(",").map((s) => s.trim()).filter(Boolean);
  if (!ids.length) throw new UsageError("--only needs at least one id");
  const isShowcase = (id) => SHOWCASES.some((s) => s.id === id);
  const compositionIds = ids.filter((id) => !isShowcase(id));
  try {
    return {
      compositions: compositionIds.length ? selectCompositions(compositionIds.join(",")) : [],
      showcases: SHOWCASES.filter((s) => ids.includes(s.id)),
    };
  } catch (e) {
    throw new UsageError(e.message);
  }
}

// --- running -------------------------------------------------------------------------------------

const NO_COMMAND =
  /(unknown|unrecognized|invalid|unexpected) (sub-?command|command|option|flag|argument)|not (yet )?(implemented|supported)/i;

/** Text the binary prints for `--version`; a command that prints only this did nothing. */
let versionBanner = null;
/** The upstream runner's environment for cold runs; set once the run has its private directory. */
let runEnv;

function missingCommand(code, output) {
  const text = output.trim();
  if (code === 0 && text === versionBanner) return `exit 0 but printed only the version banner: ${JSON.stringify(text)}`;
  if (code !== 0 && NO_COMMAND.test(text)) return `exit ${code}: ${text.slice(-500)}`;
  return null;
}

/** measure() that reports a command the binary does not have as "unsupported" instead of "failed". */
async function timed(cmd, args, { verify, ...opts }) {
  let evidence = null;
  const stat = await measure(cmd, args, {
    env: runEnv,
    ...opts,
    verify: (r) => {
      evidence = missingCommand(r.code, r.stdout + r.stderr);
      if (evidence) throw new Error(evidence);
      return verify?.(r);
    },
  });
  if (stat.status !== "failed") return stat;
  if (stat.exitCode) evidence = missingCommand(stat.exitCode, stat.reason);
  return evidence ? { status: "unsupported", reason: evidence, command: stat.command, exitCode: stat.exitCode } : stat;
}

const remove = (p) => fs.rmSync(p, { recursive: true, force: true });

/** `expected` is checkVideo's { times, stills, frames }. */
async function timedRender(cmd, args, out, comp, expected, runs, { noTreePss = false } = {}) {
  const opts = { timeoutMs: RENDER_TIMEOUT_MS };
  const stat = await timed(cmd, args, {
    ...opts, runs,
    before: () => remove(out),
    verify: () => ({ output: checkVideo(out, comp, expected) }),
  });
  if (stat.status !== "ok") return stat;
  const { frames } = expected;
  const seconds = stat.median / 1000;
  Object.assign(stat, {
    effectiveFps: Math.round((frames / seconds) * 100) / 100,
    realtimeFactor: Math.round((frames / comp.fps / seconds) * 1000) / 1000,
  });
  if (noTreePss) return stat;
  // Polling PSS slows the render down, so memory comes from an extra run whose time is not used.
  remove(out);
  const sampled = await runOnce(cmd, args, { ...opts, env: runEnv, sampleTree: true });
  try {
    if (sampled.code !== 0) throw new Error(`exit ${sampled.code}`);
    checkVideo(out, comp, expected);
    stat.treePeakPssKb = sampled.treePeakPssKb;
  } catch (e) {
    return { status: "failed", command: stat.command, exitCode: sampled.code, reason: `memory-sampling run: ${e.message}` };
  }
  return stat;
}

/** Newline-delimited JSON-RPC client for `<bin> mcp`. */
class McpClient {
  #pending = null;
  #nextId = 1;
  #stray = "";

  constructor(cmd, args) {
    this.child = spawn(cmd, args, { env: { ...process.env, ...runEnv }, stdio: ["pipe", "pipe", "pipe"] });
    this.child.stdin.on("error", () => {}); // Reported through "close".
    this.child.stderr.on("data", (d) => (this.#stray += d));
    readline.createInterface({ input: this.child.stdout }).on("line", (line) => {
      const at = process.hrtime.bigint();
      let msg;
      try {
        msg = JSON.parse(line);
      } catch {
        this.#stray += `${line}\n`;
        return;
      }
      if (this.#pending && msg.id === this.#pending.id) this.#settle("resolve", { msg, at });
    });
    this.closed = new Promise((resolve) => {
      this.child.on("error", (e) => this.#end(null, e.message, resolve));
      this.child.on("close", (code) => this.#end(code, this.#stray, resolve));
    });
  }

  #end(code, output, resolve) {
    this.exit = { code, output };
    this.#settle("reject", this.#exitError());
    resolve();
  }

  #exitError() {
    const { code, output } = this.exit;
    return Object.assign(new Error(`mcp server exited (${code}): ${output.trim().slice(-500)}`), {
      unsupported: missingCommand(code, output),
    });
  }

  #settle(how, value) {
    const p = this.#pending;
    this.#pending = null;
    clearTimeout(p?.timer);
    p?.[how](value);
  }

  async request(method, params) {
    if (this.exit) throw this.#exitError();
    const id = this.#nextId++;
    const reply = new Promise((resolve, reject) => {
      const timer = setTimeout(() => this.#settle("reject", new Error(`mcp ${method}: timeout`)), MCP_TIMEOUT_MS);
      this.#pending = { id, resolve, reject, timer };
    });
    const line = `${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`;
    const started = process.hrtime.bigint();
    this.child.stdin.write(line);
    const { msg, at } = await reply;
    if (msg.error) throw new Error(`mcp ${method}: ${msg.error.message}`);
    return { result: msg.result, ms: Number(at - started) / 1e6 };
  }

  /** Runs an engine command; returns its JSON result and the round-trip time. */
  async command(command, params = {}) {
    const { result, ms } = await this.request("tools/call", { name: "command_run", arguments: { command, params } });
    const text = result.content?.find((c) => c.type === "text")?.text ?? "";
    if (result.isError) throw new Error(`mcp ${command}: ${text}`);
    return { value: JSON.parse(text), ms };
  }

  peakRssKb() {
    return Number(/^VmHWM:\s+(\d+)/m.exec(fs.readFileSync(`/proc/${this.child.pid}/status`, "utf8"))?.[1]);
  }

  async close() {
    this.child.stdin.end();
    const kill = setTimeout(() => this.child.kill("SIGKILL"), 5000);
    await this.closed;
    clearTimeout(kill);
  }
}

/**
 * Times the second request for the same frame in one engine process. `render.preview` is used because
 * it goes through StudioSession::render_current_frame, the RAM cache; the MCP render_frame and
 * render_preview TOOLS call render_frame_at and always re-render.
 */
async function ramCacheHit(cmd, args, comp, time, runs) {
  const command = [cmd, ...args];
  const client = new McpClient(cmd, args);
  try {
    await client.request("initialize", {
      protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "hyperrattle-bench", version: "1" },
    });
    const at = (await client.command("time.goto", { time })).value.time;
    if (at !== time) throw new Error(`time.goto ${time} moved to ${at}`);
    const preview = async () => {
      const { value, ms } = await client.command("render.preview");
      if (value.width !== comp.width || value.height !== comp.height || value.time !== time)
        throw new Error(`render.preview returned ${JSON.stringify(value)}`);
      return ms;
    };
    await preview(); // Process warm-up, so that `misses` below differ from hits only by the cache.
    const misses = [];
    const hits = [];
    const settled = [];
    for (let i = 0; i < runs; i++) {
      await client.command("edit.purgeImageCache");
      misses.push(await preview());
      hits.push(await preview());
      for (let k = 0; k < SETTLED_HITS; k++) settled.push(await preview());
    }
    const hit = summarize(hits);
    const miss = summarize(misses);
    const speedup = Math.round((miss.median / hit.median) * 10) / 10;
    if (!(speedup >= MIN_HIT_SPEEDUP))
      return {
        status: "unsupported", command,
        reason: `no proof of a cache hit: second request ${hit.median} ms, re-render after purge ${miss.median} ms`,
      };
    return {
      status: "ok", unit: "ms", command,
      samples: hits.map((x) => Math.round(x * 100) / 100),
      ...hit,
      maxRssKb: client.peakRssKb(),
      cpuSec: null,
      includes:
        "MCP stdio JSON-RPC round trip of command_run render.preview: project hash, cache lookup, copy of the " +
        "full-resolution float frame. No PNG encode, no pixel transfer, no process start.",
      proof: { missAfterPurge: miss, speedup, settledHit: summarize(settled) },
    };
  } catch (e) {
    return e.unsupported
      ? { status: "unsupported", reason: e.unsupported, command }
      : { status: "failed", command, exitCode: client.exit?.code ?? null, reason: e.message };
  } finally {
    await client.close();
  }
}

// --- suites --------------------------------------------------------------------------------------

/** Captures and saves the still of each time; `stills` are the valid ones, `fields` go in the result. */
async function captureFrames(dir, id, times, capture) {
  const stills = [];
  const errors = [];
  for (const time of times) {
    const { stat, png } = await capture(time);
    if (stat.status === "ok") stills.push({ time, file: saveFrame(png(), dir, "hyperrattle", id, time) });
    else errors.push({ time, ...stat });
  }
  const referenceFrames = stills.map(({ time, file }) => ({ time, path: file }));
  return { stills, fields: { referenceFrames, ...(errors.length ? { referenceFrameErrors: errors } : {}) } };
}

async function benchComposition(comp, opts) {
  const argv = ARGV.hyperframes;
  const frames = frameCount(comp);
  // Run on a copy: the CLI may write state or artifacts into the project directory.
  const dir = path.join(WORK_DIR, comp.id);
  remove(dir);
  fs.cpSync(path.join(COMPOSITIONS_DIR, comp.id), dir, { recursive: true });

  const snapshot = async (time, scale, runs, warmup) => {
    const outDir = path.join(WORK_DIR, `${comp.id}-snapshot`);
    const stat = await timed(opts.bin, argv.snapshot(dir, time, scale, outDir), {
      runs,
      warmup,
      before: () => remove(outDir),
      verify: () => checkStill(onlyPng(outDir), comp, scale),
    });
    return { stat, png: () => onlyPng(outDir) };
  };

  const { width, height, fps, duration } = comp;
  const result = { width, height, fps, duration, frames };
  result.lint = await timed(opts.bin, argv.lint(dir), { runs: opts.runs, warmup: opts.warmup, verify: checkReport });
  result.check = await timed(opts.bin, argv.check(dir), { runs: opts.runs, warmup: opts.warmup, verify: checkReport });
  const time = comp.times[0]; // Same instant as the upstream runner's timed snapshot.
  result.snapshot = { time };
  for (const [name, scale] of Object.entries(SCALES))
    result.snapshot[name] = (await snapshot(time, scale, opts.runs, opts.warmup)).stat;
  result.snapshot.ramCacheHit = await ramCacheHit(opts.bin, argv.mcp(dir), comp, time, opts.runs);
  const { stills, fields } = await captureFrames(opts.frames, comp.id, comp.times, (t) => snapshot(t, 1, 1, 0));
  Object.assign(result, fields);
  const mp4 = path.join(WORK_DIR, `${comp.id}.mp4`);
  const expected = { times: comp.times, stills, frames };
  result.render = await timedRender(opts.bin, argv.render(dir, mp4), mp4, comp, expected, opts.renderRuns, {
    noTreePss: opts.noTreePss,
  });
  return result;
}

function projectComp(file) {
  const project = JSON.parse(fs.readFileSync(file, "utf8"));
  const comps = project.items.flatMap((i) => (i.Comp ? [i.Comp] : []));
  const comp = comps.find((c) => c.id === project.active_comp_id) ?? (comps.length === 1 ? comps[0] : null);
  if (!comp) throw new Error(`${file}: cannot tell which of ${comps.length} compositions is active`);
  const { width, height, duration, frame_rate: rate } = comp;
  return { width, height, fps: rate.num / rate.den, duration };
}

async function benchShowcase(show, opts) {
  const argv = ARGV.showcase;
  const project = path.join(WORK_DIR, `showcase-${show.id}.ecproj`);
  let comp;
  const build = (cmd) =>
    timed(cmd, argv.build(show.id, project), {
      runs: 1,
      before: () => remove(project),
      verify: () => { comp = projectComp(project); },
    });

  let bin = opts.bin;
  let via = "hyperframes";
  let viaReason;
  let built = await build(bin);
  if (built.status === "unsupported") {
    viaReason = `hyperframes showcase: ${built.reason}`;
    bin = opts.engineBin;
    via = "rattlefx-cli";
    built = await build(bin);
  }
  const result = { label: show.label, via, ...(viaReason ? { viaReason } : {}) };
  if (built.status !== "ok") return { ...result, build: built };
  const frames = frameCount(comp);
  Object.assign(result, comp, { frames });

  const still = async (scale, runs, warmup) => {
    const png = path.join(WORK_DIR, `showcase-${show.id}.png`);
    const scratchProject = path.join(WORK_DIR, `showcase-${show.id}-still.ecproj`);
    const stat = await timed(bin, argv.still(show.id, scratchProject, show.time, scale, png), {
      runs,
      warmup,
      before: () => remove(png),
      verify: () => checkStill(png, comp, scale),
    });
    return { stat, png: () => png };
  };
  result.snapshot = { time: show.time };
  for (const [name, scale] of Object.entries(SCALES)) result.snapshot[name] = (await still(scale, opts.runs, opts.warmup)).stat;
  result.snapshot.ramCacheHit = await ramCacheHit(bin, argv.mcp(project), comp, show.time, opts.runs);

  let source = project;
  let rendered = frames;
  let limited = { status: "ok" };
  if (opts.showcaseFrames && opts.showcaseFrames < frames) {
    rendered = opts.showcaseFrames;
    source = path.join(WORK_DIR, `showcase-${show.id}-first${rendered}.ecproj`);
    limited = await timed(bin, argv.limit(project, rendered / comp.fps, source), {
      runs: 1,
      before: () => remove(source),
      verify: () => { projectComp(source); },
    });
  }
  const { stills, fields } = await captureFrames(opts.frames, show.id, [show.time], () => still(1, 1, 0));
  Object.assign(result, fields);
  const mp4 = path.join(WORK_DIR, `showcase-${show.id}.mp4`);
  result.render = limited.status === "ok"
    ? await timedRender(bin, argv.render(source, mp4), mp4, comp, { times: [show.time], stills, frames: rendered }, opts.renderRuns, {
        noTreePss: opts.noTreePss,
      })
    : limited;
  if (rendered !== frames) Object.assign(result.render, { partial: true, renderedFrames: rendered });
  return result;
}

// --- main ----------------------------------------------------------------------------------------

function printPlan(opts) {
  const show = (cmd, args) => console.log([cmd, ...args].join(" "));
  const hf = ARGV.hyperframes;
  console.log(`# runs=${opts.runs} renderRuns=${opts.renderRuns} warmup=${opts.warmup} trials=${opts.trials ?? "none"}`);
  show(opts.bin, hf.version());
  for (const c of opts.compositions) {
    const dir = path.join(WORK_DIR, c.id);
    show(opts.bin, hf.lint(dir));
    show(opts.bin, hf.check(dir));
    for (const s of Object.values(SCALES)) show(opts.bin, hf.snapshot(dir, c.times[0], s, `${dir}-snapshot`));
    show(opts.bin, hf.mcp(dir));
    show(opts.bin, hf.render(dir, `${dir}.mp4`));
  }
  for (const s of opts.showcases) {
    const base = path.join(WORK_DIR, `showcase-${s.id}`);
    console.log(`# showcase ${s.id}: falls back to ${opts.engineBin} if hyperframes has no showcase command`);
    show(opts.bin, ARGV.showcase.build(s.id, `${base}.ecproj`));
    for (const scale of Object.values(SCALES)) show(opts.bin, ARGV.showcase.still(s.id, `${base}-still.ecproj`, s.time, scale, `${base}.png`));
    show(opts.bin, ARGV.showcase.mcp(`${base}.ecproj`));
    show(opts.bin, ARGV.showcase.render(`${base}.ecproj`, `${base}.mp4`));
  }
}

/** Every Stat in the result that is not "ok", with its JSON path. */
function problems(node, at = "") {
  if (!node || typeof node !== "object") return [];
  if (node.status === "failed" || node.status === "unsupported") return [{ at, status: node.status, reason: node.reason }];
  return Object.entries(node).flatMap(([k, v]) => problems(v, at ? `${at}.${k}` : k));
}

async function main() {
  const opts = options();
  if (opts.help) return console.log(HELP);
  if (opts.dryRun) return printPlan(opts);

  const needed = [opts.bin, ...(opts.showcases.length ? [opts.engineBin] : [])];
  for (const f of needed) fs.accessSync(f, fs.constants.X_OK);
  for (const c of opts.compositions) fs.accessSync(path.join(COMPOSITIONS_DIR, c.id, "index.html"));
  fs.mkdirSync(WORK_DIR, { recursive: true });
  const runtimeDir = startRun();
  runEnv = coldEnv(runtimeDir);
  let result;
  try {
    result = await bench(opts);
  } finally {
    await endRun(runtimeDir);
  }

  writeJson(opts.out, result);
  console.log(`wrote ${opts.out}`);
  const bad = problems(result);
  for (const p of bad) console.error(`${p.status.toUpperCase()} ${p.at}: ${p.reason}`);
  if (bad.length) process.exitCode = bad.some((p) => p.status === "failed") ? 1 : 3;
}

async function bench(opts) {
  const hw = hardware(); // Before the first run, so loadAvg1m does not include this benchmark.
  let banner;
  const version = await measure(opts.bin, ARGV.hyperframes.version(), {
    runs: opts.runs,
    warmup: opts.warmup,
    env: runEnv,
    verify: (r) => {
      banner = (r.stdout + r.stderr).trim();
      if (!/\d+\.\d+\.\d+/.test(banner)) throw new Error(`no version number in ${JSON.stringify(banner)}`);
    },
  });
  versionBanner = version.status === "ok" ? banner : null;

  const sha256 = (f) => createHash("sha256").update(fs.readFileSync(f)).digest("hex");
  const result = {
    schemaVersion: SCHEMA_VERSION,
    engine: "hyperrattle",
    generatedAt: new Date().toISOString(),
    hardware: hw,
    tool: {
      name: "hyperframes (HyperRattle)",
      version: versionBanner,
      commit: gitCommit(REPO_DIR),
      binary: opts.bin,
      binarySha256: sha256(opts.bin),
      ...(opts.showcases.length ? { engineBinary: opts.engineBin, engineBinarySha256: sha256(opts.engineBin) } : {}),
    },
    settings: {
      trials: opts.trials,
      runs: opts.runs, renderRuns: opts.renderRuns, warmupRuns: opts.warmup, renderWarmupRuns: 0,
      noTreePss: opts.noTreePss,
      only: opts.only, showcaseFrames: opts.showcaseFrames,
      env: BASE_ENV,
      cold: COLD_ENV_NOTE,
    },
    startup: { version },
    compositions: {},
    showcases: {},
  };
  for (const c of opts.compositions) {
    console.error(`composition ${c.id}`);
    result.compositions[c.id] = await benchComposition(c, opts);
  }
  for (const s of opts.showcases) {
    console.error(`showcase ${s.id}`);
    result.showcases[s.id] = await benchShowcase(s, opts);
  }
  return result;
}

main().catch((e) => {
  console.error(`error: ${e.message}`);
  process.exitCode = e instanceof UsageError ? 2 : 1;
});
