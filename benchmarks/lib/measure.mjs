import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { isStopping, makeTempDir, removeTempDir } from "./processes.mjs";

const TIME_BIN = "/usr/bin/time";

export function summarize(samples) {
  const s = [...samples].sort((a, b) => a - b);
  const n = s.length;
  if (!n) throw new Error("summarize: no samples");
  const mean = s.reduce((a, b) => a + b, 0) / n;
  const median = n % 2 ? s[(n - 1) / 2] : (s[n / 2 - 1] + s[n / 2]) / 2;
  const stdev = n > 1 ? Math.sqrt(s.reduce((a, b) => a + (b - mean) ** 2, 0) / (n - 1)) : 0;
  const r = (x) => Math.round(x * 100) / 100;
  return { n, median: r(median), min: r(s[0]), max: r(s[n - 1]), mean: r(mean), stdev: r(stdev) };
}

/** Sum of PSS (KiB) over `root` and its live descendants. PSS does not count shared pages twice. */
function treePssKb(root) {
  const children = new Map();
  for (const pid of fs.readdirSync("/proc")) {
    if (!/^\d+$/.test(pid)) continue;
    try {
      const stat = fs.readFileSync(`/proc/${pid}/stat`, "utf8");
      const ppid = Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]);
      if (!children.has(ppid)) children.set(ppid, []);
      children.get(ppid).push(Number(pid));
    } catch {
      // The process exited between readdir and read.
    }
  }
  let total = 0;
  const queue = [root];
  while (queue.length) {
    const pid = queue.pop();
    queue.push(...(children.get(pid) ?? []));
    try {
      total += Number(/^Pss:\s+(\d+)/m.exec(fs.readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"))?.[1] ?? 0);
    } catch {
      // Same race as above.
    }
  }
  return total;
}

/**
 * Runs one process under `/usr/bin/time -v`.
 * `wallMs` is measured around spawn..exit with the monotonic clock.
 * `maxRssKb` is GNU time's "Maximum resident set size": the largest SINGLE process in the waited-for
 * tree, not the sum. `sampleTree` also polls the PSS sum of the whole tree; polling costs CPU, so
 * callers use it in a separate run whose wall time is discarded.
 * Once a signal is stopping the run, no process is started and no result is delivered.
 */
export function runOnce(cmd, args, { cwd, env, timeoutMs = 600_000, sampleTree = false } = {}) {
  return new Promise((resolve, reject) => {
    if (isStopping()) return;
    const dir = makeTempDir("hr-bench-");
    const timeFile = path.join(dir, "time.txt");
    const started = process.hrtime.bigint();
    const child = spawn(TIME_BIN, ["-v", "-o", timeFile, cmd, ...args], {
      cwd,
      env: { ...process.env, ...env },
      stdio: ["ignore", "pipe", "pipe"],
      detached: true,
    });
    let stdout = "";
    let stderr = "";
    let wallMs;
    let timedOut = false;
    let treePeakPssKb = 0;
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    const poll = sampleTree
      ? setInterval(() => (treePeakPssKb = Math.max(treePeakPssKb, treePssKb(child.pid))), 100)
      : undefined;
    const timer = setTimeout(() => {
      timedOut = true;
      try {
        process.kill(-child.pid, "SIGKILL");
      } catch {
        // Already gone.
      }
    }, timeoutMs);
    child.on("error", reject);
    child.on("exit", () => {
      wallMs = Number(process.hrtime.bigint() - started) / 1e6;
      clearInterval(poll);
      clearTimeout(timer);
    });
    child.on("close", (code, signal) => {
      if (isStopping()) return;
      const report = fs.existsSync(timeFile) ? fs.readFileSync(timeFile, "utf8") : "";
      removeTempDir(dir);
      const num = (re) => Number(re.exec(report)?.[1] ?? NaN);
      resolve({
        code,
        signal,
        timedOut,
        wallMs,
        maxRssKb: num(/Maximum resident set size \(kbytes\): (\d+)/),
        userSec: num(/User time \(seconds\): ([\d.]+)/),
        sysSec: num(/System time \(seconds\): ([\d.]+)/),
        ...(sampleTree ? { treePeakPssKb } : {}),
        stdout,
        stderr,
      });
    });
  });
}

const failure = (command, r) => ({
  status: "failed",
  command,
  exitCode: r.code,
  reason: r.timedOut ? "timeout" : (r.stderr.trim() || r.stdout.trim() || `exit ${r.code}`).slice(-2000),
});

/**
 * Repeats a command and returns a Stat:
 *   { status: "ok", unit: "ms", command, samples, n, median, min, max, mean, stdev, maxRssKb, cpuSec }
 *   { status: "failed", command, exitCode, reason }
 * `before(i)` runs untimed before each repetition; `verify(run, i)` throws to reject a run that
 * exited 0 without doing the work, and may return fields to record in the Stat (the last run's win).
 * `warmup` runs are executed and thrown away.
 */
export async function measure(cmd, args, { runs = 5, warmup = 0, before, verify, okCodes = [0], ...opts } = {}) {
  const command = [cmd, ...args];
  const kept = [];
  let details;
  for (let i = -warmup; i < runs; i++) {
    await before?.(i);
    const r = await runOnce(cmd, args, opts);
    if (r.timedOut || !okCodes.includes(r.code)) return failure(command, r);
    try {
      details = await verify?.(r, i);
    } catch (e) {
      return { status: "failed", command, exitCode: r.code, reason: `output check: ${e.message}` };
    }
    if (i >= 0) kept.push(r);
  }
  const samples = kept.map((r) => Math.round(r.wallMs * 100) / 100);
  return {
    status: "ok",
    unit: "ms",
    command,
    samples,
    ...summarize(samples),
    maxRssKb: Math.max(...kept.map((r) => r.maxRssKb)),
    cpuSec: summarize(kept.map((r) => r.userSec + r.sysSec)).median,
    ...details,
  };
}

const out = (cmd, args, opts) => {
  const r = spawnSync(cmd, args, { encoding: "utf8", ...opts });
  return r.status === 0 ? r.stdout.trim() : null;
};

export function hardware() {
  const lscpu = Object.fromEntries(
    (out("lscpu", [], { env: { ...process.env, LC_ALL: "C" } }) ?? "")
      .split("\n")
      .map((l) => l.split(/:\s+/))
      .filter((p) => p.length === 2)
      .map(([k, v]) => [k.trim(), v.trim()]),
  );
  return {
    cpu: lscpu["Model name"] ?? os.cpus()[0]?.model,
    cores: os.cpus().length,
    lscpu,
    ramBytes: os.totalmem(),
    os: `${os.type()} ${os.release()} ${os.arch()}`,
    node: process.version,
    rustc: out("rustc", ["--version"]),
    ffmpeg: out("ffmpeg", ["-version"])?.split("\n")[0] ?? null,
    loadAvg1m: os.loadavg()[0],
  };
}

export const gitCommit = (dir) => out("git", ["-C", dir, "rev-parse", "HEAD"]);

/** ffprobe summary of a video; throws when the file is not a decodable video. */
export function probeVideo(file) {
  const raw = out("ffprobe", [
    "-v", "error", "-count_frames", "-select_streams", "v:0",
    "-show_entries", "stream=codec_name,pix_fmt,width,height,r_frame_rate,nb_read_frames,duration",
    "-of", "json", file,
  ]);
  const s = raw && JSON.parse(raw).streams?.[0];
  if (!s) throw new Error(`no decodable video stream in ${file}`);
  const [a, b] = s.r_frame_rate.split("/").map(Number);
  return {
    codec: s.codec_name, pixFmt: s.pix_fmt, width: s.width, height: s.height,
    fps: a / (b || 1), frames: Number(s.nb_read_frames), duration: Number(s.duration),
    bytes: fs.statSync(file).size,
  };
}

/**
 * Combines multiple single- or multi-trial Stat objects of the same command into one Stat.
 * Preserves median, min, max, mean, stdev, peak maxRssKb, peak treePeakPssKb, and ffprobe output.
 */
export function mergeStats(stats, { comp, frames } = {}) {
  const valid = stats.filter(Boolean);
  if (!valid.length) return undefined;
  const failed = valid.find((s) => s.status === "failed");
  if (failed) return { ...failed, trials: valid.length };
  const unsupported = valid.find((s) => s.status === "unsupported");
  if (unsupported) return { ...unsupported, trials: valid.length };
  const bad = valid.find((s) => s.status !== "ok");
  if (bad) return { ...bad, trials: valid.length };

  const samples = valid.flatMap((s) => (Array.isArray(s.samples) && s.samples.length ? s.samples : [s.median]));
  const summary = summarize(samples);
  const rss = valid.map((s) => s.maxRssKb).filter(Number.isFinite);
  const pss = valid.map((s) => s.treePeakPssKb).filter(Number.isFinite);
  const cpu = valid.map((s) => s.cpuSec).filter(Number.isFinite);
  const last = valid.at(-1);
  const merged = {
    ...last,
    status: "ok",
    unit: last.unit ?? "ms",
    command: last.command,
    samples,
    ...summary,
    maxRssKb: rss.length ? Math.max(...rss) : null,
    ...(pss.length ? { treePeakPssKb: Math.max(...pss) } : {}),
    cpuSec: cpu.length ? summarize(cpu).median : null,
  };

  if (valid.some((s) => s.errorCount !== undefined)) {
    merged.errorCount = Math.max(...valid.map((s) => s.errorCount ?? 0));
    merged.warningCount = Math.max(...valid.map((s) => s.warningCount ?? 0));
  }

  const outputs = valid.map((s) => s.output).filter(Boolean);
  if (outputs.length) {
    const first = outputs[0];
    for (const out of outputs.slice(1)) {
      for (const k of ["width", "height", "frames"]) {
        if (out[k] !== first[k]) {
          return {
            status: "failed",
            command: last.command,
            exitCode: 0,
            reason: `ffprobe mismatch across trials: ${k} ${first[k]} vs ${out[k]}`,
          };
        }
      }
    }
    merged.output = outputs.at(-1);
  }

  if (comp && Number.isFinite(frames) && summary.median > 0) {
    const seconds = summary.median / 1000;
    merged.effectiveFps = Math.round((frames / seconds) * 100) / 100;
    merged.realtimeFactor = Math.round(((frames / comp.fps) / seconds) * 1000) / 1000;
  }
  return merged;
}
