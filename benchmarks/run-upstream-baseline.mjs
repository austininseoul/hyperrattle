#!/usr/bin/env node
// Measures real upstream HyperFrames, driven as a black box, on the suite compositions.
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { parseArgs } from "node:util";
import {
  BASE_ENV, CLI, COLD_ENV_NOTE, COMPOSITIONS_DIR, RESULTS_DIR, SCHEMA_VERSION, SCRATCH_DIR, UPSTREAM_RENDER_FLAG,
  coldEnv, frameCount, framesDir, saveFrame, selectCompositions, warmEnv, writeJson,
} from "./lib/suite.mjs";
import { checkReport, checkStill, checkVideo, onlyPng } from "./lib/checks.mjs";
import { gitCommit, hardware, measure, runOnce } from "./lib/measure.mjs";
import { alive, cmdline, endRun, processTree, runProcesses, sleep, startRun, stopProcesses } from "./lib/processes.mjs";

const DEFAULT_OUT = path.join(RESULTS_DIR, "upstream-baseline.json");
const HELP = `Usage: node benchmarks/run-upstream-baseline.mjs [options]
  --upstream <dir>    upstream HyperFrames checkout (env HYPERFRAMES_UPSTREAM, default /root/ref/hyperframes)
  --trials <n>        timed trials for every command and render (overrides defaults for --runs and --render-runs)
  --runs <n>          timed runs for version/lint/check/snapshot (default: --trials or 5)
  --render-runs <n>   timed runs for render (default: --trials or 3)
  --warmup <n>        discarded warmup runs for non-render commands (default 1)
  --no-tree-pss       skip the separate untimed tree-PSS render pass
  --only <ids>        comma-separated composition ids or number prefixes; requires --out
  --out <file>        result JSON (default benchmarks/results/upstream-baseline.json)
  --frames-dir <dir>  directory for saved reference PNG frames
  --dry-run           check prerequisites and print the command plan; writes nothing
  --help`;

const positiveInt = (name, value) => {
  const n = Number(value);
  if (!Number.isInteger(n) || n < 1) throw new Error(`${name} must be a positive integer, got "${value}"`);
  return n;
};

const nonNegInt = (name, value) => {
  const n = Number(value);
  if (!Number.isInteger(n) || n < 0) throw new Error(`${name} must be a non-negative integer, got "${value}"`);
  return n;
};

function parseOptions() {
  const { values } = parseArgs({
    options: {
      upstream: { type: "string", default: process.env.HYPERFRAMES_UPSTREAM || "/root/ref/hyperframes" },
      trials: { type: "string" },
      runs: { type: "string" },
      "render-runs": { type: "string" },
      warmup: { type: "string", default: "1" },
      "no-tree-pss": { type: "boolean", default: false },
      only: { type: "string" },
      out: { type: "string" },
      "frames-dir": { type: "string" },
      "dry-run": { type: "boolean", default: false },
      help: { type: "boolean", default: false },
    },
  });
  if (values.help) return { help: true };
  const out = path.resolve(values.out ?? DEFAULT_OUT);
  if (values.only !== undefined && (!values.out || out === DEFAULT_OUT)) {
    throw new Error("--only is a partial run: pass --out with a file other than the default results file");
  }
  const compositions = selectCompositions(values.only);
  if (!compositions.length) throw new Error("no compositions selected");
  const trials = values.trials !== undefined ? positiveInt("--trials", values.trials) : null;
  const runs = values.runs !== undefined ? positiveInt("--runs", values.runs) : (trials ?? 5);
  const renderRuns = values["render-runs"] !== undefined ? positiveInt("--render-runs", values["render-runs"]) : (trials ?? 3);
  return {
    upstream: path.resolve(values.upstream),
    trials,
    runs,
    renderRuns,
    warmup: nonNegInt("--warmup", values.warmup),
    noTreePss: values["no-tree-pss"],
    out,
    framesDir: values["frames-dir"] ? path.resolve(values["frames-dir"]) : framesDir(out, DEFAULT_OUT),
    dryRun: values["dry-run"],
    compositions,
  };
}

function capture(cmd, args) {
  const r = spawnSync(cmd, args, { encoding: "utf8", env: { ...process.env, ...BASE_ENV }, timeout: 60_000 });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed: ${r.error?.message ?? r.stderr.trim()}`);
  return r.stdout.trim();
}

function checkComposition(c) {
  const file = path.join(COMPOSITIONS_DIR, c.id, "index.html");
  if (!fs.existsSync(file)) throw new Error(`missing composition ${file}`);
  const root = /<[a-z]+\b[^>]*\bdata-composition-id=[^>]*>/i.exec(fs.readFileSync(file, "utf8"))?.[0];
  if (!root) throw new Error(`${file}: no element with data-composition-id`);
  for (const key of ["width", "height", "duration"]) {
    const found = new RegExp(`\\bdata-${key}=["']([\\d.]+)["']`).exec(root)?.[1];
    // Upstream can derive duration from the timeline, so only width/height are mandatory here.
    if (found === undefined && key === "duration") continue;
    if (Number(found) !== c[key]) throw new Error(`${file}: data-${key}=${found}, suite says ${c[key]}`);
  }
}

function prerequisites(opts) {
  const bin = path.join(opts.upstream, "packages/cli/bin/hyperframes.mjs");
  for (const file of [bin, path.join(opts.upstream, "packages/cli/dist/cli.js"), "/usr/bin/time"]) {
    if (!fs.existsSync(file)) throw new Error(`missing prerequisite ${file}`);
  }
  capture("ffmpeg", ["-version"]);
  capture("ffprobe", ["-version"]);
  const version = capture(process.execPath, [bin, "--version"]);
  const browserPath = capture(process.execPath, [bin, "browser", "path"]).split("\n").at(-1);
  const browser = { path: browserPath, version: capture(browserPath, ["--version"]) };
  opts.compositions.forEach(checkComposition);
  return { bin, version, browser };
}

function commandsFor(bin, c, work) {
  const stage = path.join(work, c.id);
  return {
    stage,
    lint: [bin, ...CLI.lint(stage)],
    check: [bin, ...CLI.check(stage)],
    snapshot: (time, output) => [bin, ...CLI.snapshot(stage, time, output)],
    render: (output) => [bin, ...CLI.render(stage, output), UPSTREAM_RENDER_FLAG],
    snapshotDir: path.join(work, `${c.id}-snapshot`),
    mp4: path.join(work, `${c.id}.mp4`),
    sampleMp4: path.join(work, `${c.id}-sampled.mp4`),
  };
}

function printPlan(opts, pre) {
  const work = path.join(SCRATCH_DIR, "upstream");
  const show = (label, args) => console.log(`${label.padEnd(16)} ${[process.execPath, ...args].join(" ")}`);
  console.log(`upstream ${pre.version} (${opts.upstream})\nbrowser  ${pre.browser.version} (${pre.browser.path})`);
  console.log(`env      ${Object.entries(BASE_ENV).map(([k, v]) => `${k}=${v}`).join(" ")}; CI unset; private XDG_RUNTIME_DIR`);
  console.log(`cold     HYPERFRAMES_NO_WARM_CHECK=1 (every command except snapshot.warm)\nout      ${opts.out}\n`);
  show(`version x${opts.runs}`, [pre.bin, "--version"]);
  for (const c of opts.compositions) {
    const cmd = commandsFor(pre.bin, c, work);
    console.log(`\n# ${c.id}: copy ${path.join(COMPOSITIONS_DIR, c.id)} -> ${cmd.stage}`);
    show(`lint x${opts.runs}`, cmd.lint);
    show(`check x${opts.runs}`, cmd.check);
    show(`snap cold x${opts.runs}`, cmd.snapshot(c.times[0], cmd.snapshotDir));
    show(`snap warm x${opts.runs}`, cmd.snapshot(c.times[0], cmd.snapshotDir));
    show(`render x${opts.renderRuns}`, cmd.render(cmd.mp4));
    if (!opts.noTreePss) show("tree PSS x1", cmd.render(cmd.sampleMp4));
    for (const t of c.times) show(`ref t=${t}`, cmd.snapshot(t, cmd.snapshotDir));
  }
}

const warmServers = (runtimeDir) => runProcesses(runtimeDir).filter((pid) => cmdline(pid).includes("warmCheck.js"));

/**
 * A warm server listens before its browser is up. It counts as ready once it owns a renderer
 * process and the whole tree has stopped using CPU (prelaunch and code warm-up finished).
 */
async function waitWarmServer(runtimeDir) {
  const deadline = Date.now() + 60_000;
  let last = { pid: 0, ticks: 0 };
  while (Date.now() < deadline) {
    const servers = warmServers(runtimeDir);
    if (servers.length === 1) {
      const tree = processTree(servers[0]);
      const ticks = tree.reduce((sum, p) => sum + p.ticks, 0);
      const renderer = tree.some((p) => p.cmdline.includes("--type=renderer"));
      if (renderer && last.pid === servers[0] && ticks - last.ticks <= 2) return servers[0];
      last = { pid: servers[0], ticks };
    }
    await sleep(1000);
  }
  throw new Error("no ready warm server within 60 s");
}

function snapshotPng(dir, composition) {
  const file = onlyPng(dir);
  checkStill(file, composition);
  return file;
}

const failed = (command, reason, exitCode = null) => ({ status: "failed", command, exitCode, reason });
const rm = (p) => fs.rmSync(p, { recursive: true, force: true });

async function measureWarm(args, c, cmd, { runs, env, runtimeDir, cold }) {
  const command = [process.execPath, ...args];
  if (cold.status !== "ok") return { stat: failed(command, "snapshot.cold failed; no baseline to prove warm serving against") };
  const proof = [];
  let server;
  try {
    // The priming run is served cold and leaves a server behind, as every served run does.
    rm(cmd.snapshotDir);
    const prime = await runOnce(process.execPath, args, { env });
    if (prime.code !== 0) return { stat: failed(command, `priming run: ${prime.stderr.slice(-2000)}`, prime.code) };
    const stat = await measure(process.execPath, args, {
      runs,
      env,
      before: async () => {
        server = await waitWarmServer(runtimeDir);
        rm(cmd.snapshotDir);
      },
      verify: async (run) => {
        snapshotPng(cmd.snapshotDir, c);
        for (let i = 0; i < 50 && alive(server); i++) await sleep(100);
        const clientCpuSec = Math.round((run.userSec + run.sysSec) * 100) / 100;
        proof.push({ serverPid: server, serverExited: !alive(server), clientMaxRssKb: run.maxRssKb, clientCpuSec });
        // A server serves one run and exits. It also exits when it declines, but then the client
        // does the whole cold run itself, which its peak RSS and CPU time would show.
        if (alive(server)) throw new Error(`warm server ${server} did not take the run`);
        if (!(run.maxRssKb < cold.maxRssKb / 2 && clientCpuSec < cold.cpuSec / 2)) {
          throw new Error(`run was not served warm: client ${run.maxRssKb} KiB / ${clientCpuSec} s CPU, cold ${cold.maxRssKb} KiB / ${cold.cpuSec} s`);
        }
      },
    });
    return { stat, proof };
  } catch (e) {
    return { stat: failed(command, e.message), proof };
  } finally {
    await stopProcesses(runtimeDir);
    rm(cmd.snapshotDir);
  }
}

/** Captures the still of every `times` entry; returns [{ time, file }] of the valid ones. */
async function captureFrames(c, cmd, { env, frames, failures }) {
  const stills = [];
  for (const time of c.times) {
    rm(cmd.snapshotDir);
    try {
      const run = await runOnce(process.execPath, cmd.snapshot(time, cmd.snapshotDir), { env });
      if (run.code !== 0) throw new Error(run.stderr.slice(-2000));
      stills.push({ time, file: saveFrame(snapshotPng(cmd.snapshotDir, c), frames, "upstream", c.id, time) });
    } catch (e) {
      failures.push(`${c.id} reference frame t=${time}: ${e.message}`);
    }
  }
  return stills;
}

function stageComposition(c, stage) {
  rm(stage);
  fs.cpSync(path.join(COMPOSITIONS_DIR, c.id), stage, {
    recursive: true,
    filter: (src) => !["renders", ".hyperframes"].includes(path.basename(src)),
  });
}

async function main() {
  const opts = parseOptions();
  if (opts.help) return console.log(HELP);
  const pre = prerequisites(opts);
  if (opts.dryRun) return printPlan(opts, pre);

  const work = path.join(SCRATCH_DIR, "upstream");
  rm(work);
  fs.mkdirSync(work, { recursive: true });
  const runtimeDir = startRun();
  const env = coldEnv(runtimeDir);
  const frames = opts.framesDir;

  const failures = [];
  const record = (name, stat) => {
    if (stat.status !== "ok") failures.push(`${name}: ${stat.reason}`);
    console.error(`${name}: ${stat.status === "ok" ? `median ${stat.median} ms [${stat.min}-${stat.max}] (n=${stat.n})` : "FAILED"}`);
    return stat;
  };
  const result = {
    schemaVersion: SCHEMA_VERSION,
    engine: "upstream",
    generatedAt: new Date().toISOString(),
    hardware: hardware(),
    tool: { name: "hyperframes", version: pre.version, commit: gitCommit(opts.upstream), browser: pre.browser },
    settings: {
      trials: opts.trials,
      runs: opts.runs,
      renderRuns: opts.renderRuns,
      warmupRuns: { version: opts.warmup, lint: opts.warmup, check: opts.warmup, snapshotCold: opts.warmup, snapshotWarm: "1 priming run", render: 0 },
      env: BASE_ENV,
      cold: COLD_ENV_NOTE,
      lint: "lint --json",
      check: "check --no-cache --json",
      snapshot: "snapshot --at <first reference time> --no-end; upstream also writes contact-sheet.jpg, which is part of its time",
      render:
        `render --output <mp4> ${UPSTREAM_RENDER_FLAG}; upstream defaults (quality looks, workers auto, composition fps, browser GPU auto). ` +
        `${UPSTREAM_RENDER_FLAG} is upstream only and does no work: it fails instead of waiting for another render of this user`,
      snapshotWarm:
        "upstream warm server (private XDG_RUNTIME_DIR, CI unset, piped stdio). Before each timed run: wait until the " +
        "server has a renderer and its process tree is CPU idle. Proof per run: that server PID exited (it served or " +
        "declined) and the client used under half the cold run's peak RSS and CPU time (so it was not declined).",
      warmSnapshotProof: {},
      treePeakPssKb: opts.noTreePss ? "skipped (--no-tree-pss)" : "separate untimed render, process tree PSS polled every 100 ms",
    },
    startup: {},
    compositions: {},
  };

  try {
    result.startup.version = record(
      "startup.version",
      await measure(process.execPath, [pre.bin, "--version"], {
        runs: opts.runs,
        warmup: opts.warmup,
        env,
        verify: (r) => {
          if (r.stdout.trim() !== pre.version) throw new Error(`unexpected version output ${r.stdout}`);
        },
      }),
    );

    for (const c of opts.compositions) {
      const cmd = commandsFor(pre.bin, c, work);
      stageComposition(c, cmd.stage);
      const timed = { runs: opts.runs, warmup: opts.warmup, env };
      const entry = (result.compositions[c.id] = {
        width: c.width, height: c.height, fps: c.fps, duration: c.duration, frames: frameCount(c),
      });
      entry.lint = record(`${c.id} lint`, await measure(process.execPath, cmd.lint, { ...timed, verify: checkReport }));
      entry.check = record(`${c.id} check`, await measure(process.execPath, cmd.check, { ...timed, verify: checkReport }));

      const snapshotArgs = cmd.snapshot(c.times[0], cmd.snapshotDir);
      const cold = await measure(process.execPath, snapshotArgs, {
        ...timed,
        before: () => rm(cmd.snapshotDir),
        verify: () => { snapshotPng(cmd.snapshotDir, c); },
      });
      record(`${c.id} snapshot.cold`, cold);
      const warm = await measureWarm(snapshotArgs, c, cmd, {
        runs: opts.runs, env: warmEnv(runtimeDir), runtimeDir, cold,
      });
      record(`${c.id} snapshot.warm`, warm.stat);
      result.settings.warmSnapshotProof[c.id] = warm.proof ?? [];
      entry.snapshot = { cold, warm: warm.stat };

      const stills = await captureFrames(c, cmd, { env, frames, failures });
      entry.referenceFrames = stills.map(({ time, file }) => ({ time, path: file }));
      const checkMp4 = (file) => checkVideo(file, c, { times: c.times, stills });

      const render = await measure(process.execPath, cmd.render(cmd.mp4), {
        runs: opts.renderRuns,
        env,
        timeoutMs: 1_800_000,
        before: () => rm(cmd.mp4),
        verify: () => ({ output: checkMp4(cmd.mp4) }),
      });
      if (render.status === "ok") {
        const seconds = render.median / 1000;
        render.effectiveFps = Math.round((frameCount(c) / seconds) * 100) / 100;
        render.realtimeFactor = Math.round((c.duration / seconds) * 1000) / 1000;
        if (!opts.noTreePss) {
          const sampled = await runOnce(process.execPath, cmd.render(cmd.sampleMp4), {
            env, timeoutMs: 1_800_000, sampleTree: true,
          });
          try {
            if (sampled.code !== 0) throw new Error(sampled.stderr.slice(-2000));
            checkMp4(cmd.sampleMp4);
            if (!sampled.treePeakPssKb) throw new Error("no PSS sample");
            render.treePeakPssKb = sampled.treePeakPssKb;
          } catch (e) {
            failures.push(`${c.id} render treePeakPssKb: ${e.message}`);
          }
        }
      }
      entry.render = record(`${c.id} render`, render);
    }
  } finally {
    await endRun(runtimeDir);
  }

  writeJson(opts.out, result);
  console.error(`wrote ${opts.out}`);
  if (failures.length) {
    console.error(`\n${failures.length} failed measurement(s):\n- ${failures.join("\n- ")}`);
    process.exitCode = 1;
  }
}

main().catch((e) => {
  console.error(`run-upstream-baseline: ${e.message}`);
  process.exitCode = 1;
});
