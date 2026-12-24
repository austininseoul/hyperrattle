#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { isDeepStrictEqual, parseArgs } from "node:util";
import { DIFF_GAIN, comparePng, contactSheet } from "./lib/images.mjs";
import {
  BENCH_DIR, COMPOSITIONS, REPO_DIR, RESULTS_DIR, SCHEMA_VERSION, UPSTREAM_RENDER_FLAG, repoRelative, writeJson,
} from "./lib/suite.mjs";

const USAGE = `Usage: node benchmarks/compare.mjs [options]

Compares the upstream HyperFrames and HyperRattle benchmark results and writes
comparison.json, SUMMARY.md and contact-sheet.png.

  --upstream <file>     upstream results (default benchmarks/results/upstream-baseline.json)
  --hyperrattle <file>  HyperRattle results (default benchmarks/results/hyperrattle.json)
  --out-dir <dir>       output directory (default benchmarks/results)
  --run                 run both runner scripts first (they write the default result files)
  --dry-run             print SUMMARY.md to stdout; run no runners and write no files
  --help                this text

Exit codes: 0 complete, 3 pending (some composition has no measured render and frames on both
sides; files are still written), 1 error.`;

const RUNNERS = [
  { script: "run-upstream-baseline.mjs", result: "upstream-baseline.json" },
  { script: "run-hyperrattle-bench.mjs", result: "hyperrattle.json" },
];
const SPEC_KEYS = ["width", "height", "fps", "duration", "frames"];
const METRICS = [
  { key: "lint", label: "lint", up: (c) => c.lint, hr: (c) => c.lint },
  { key: "check", label: "check", up: (c) => c.check, hr: (c) => c.check },
  { key: "snapshotCold", label: "snapshot: upstream cold vs HR full", up: (c) => c.snapshot?.cold, hr: (c) => c.snapshot?.full },
  { key: "snapshotWarm", label: "snapshot: upstream warm vs HR full", up: (c) => c.snapshot?.warm, hr: (c) => c.snapshot?.full },
  { key: "render", label: "render (wall)", up: (c) => c.render, hr: (c) => c.render },
];
const HR_ONLY = ["half", "quarter", "ramCacheHit"];

const isOk = (stat) => stat?.status === "ok" && Number.isFinite(stat.median) && stat.median > 0;

function whyNotOk(stat) {
  if (!stat) return "not measured";
  if (stat.status === "ok") return "ok status without a positive median";
  return `${stat.status}: ${stat.reason ?? "no reason recorded"}`;
}

/** A render counts only when its video matches the composition; otherwise the work was not the same. */
function renderDefect(render, spec) {
  if (!isOk(render)) return whyNotOk(render);
  const out = render.output;
  if (!out) return "render has no probed output video";
  for (const key of ["width", "height", "frames", "fps"]) {
    if (!(Math.abs(out[key] - spec[key]) < 0.01)) return `output ${key} is ${out[key]}, composition needs ${spec[key]}`;
  }
  return null;
}

function hardwareDifferences(up, hr) {
  return ["cpu", "cores", "ramBytes"].flatMap((key) => {
    const a = up.hardware?.[key];
    const b = hr.hardware?.[key];
    return a !== undefined && a === b ? [] : [`hardware ${key}: upstream ${a ?? "unknown"}, hyperrattle ${b ?? "unknown"}`];
  });
}

function specDifferences(up, hr, ids) {
  return ids.flatMap((id) => {
    const a = up.compositions?.[id];
    const b = hr.compositions?.[id];
    if (!a || !b) return [];
    const spec = (c) => SPEC_KEYS.map((k) => c[k]);
    return isDeepStrictEqual(spec(a), spec(b))
      ? []
      : [`composition ${id} spec (${SPEC_KEYS.join("/")}): upstream ${spec(a).join("/")}, hyperrattle ${spec(b).join("/")}`];
  });
}

/** The recorded subcommand and flags, without the binary and with paths blanked. */
function flags(stat) {
  if (!Array.isArray(stat.command)) return "not recorded";
  const args = stat.command.map(String);
  const start = args.findIndex((a) => ["--version", "lint", "check", "snapshot", "render"].includes(a));
  return args.slice(start).map((a) => (a.includes("/") ? "<path>" : a)).join(" ");
}

/** Different flags are different work (another snapshot time, a cached check), however they are labelled. */
function flagDifference(upStat, hrStat) {
  const up = flags(upStat);
  const hr = flags(hrStat);
  // The one permitted difference; see UPSTREAM_RENDER_FLAG.
  const like = up.startsWith("render ") ? up.replace(` ${UPSTREAM_RENDER_FLAG}`, "") : up;
  if (like === hr && hr !== "not recorded") return undefined;
  return `flags differ (upstream \`${up}\`, hyperrattle \`${hr}\`)`;
}

function metricRow(upStat, hrStat, { refusal, upDefect, hrDefect }) {
  const upOk = !upDefect && isOk(upStat);
  const hrOk = !hrDefect && isOk(hrStat);
  const reasons = [];
  if (!upOk) reasons.push(`upstream ${upDefect ?? whyNotOk(upStat)}`);
  if (!hrOk) reasons.push(`hyperrattle ${hrDefect ?? whyNotOk(hrStat)}`);
  if (refusal) reasons.push(refusal);
  const differentFlags = upOk && hrOk ? flagDifference(upStat, hrStat) : undefined;
  if (differentFlags) reasons.push(differentFlags);
  const value = (stat, ok, key) => (ok ? (stat[key] ?? null) : null);
  const row = {
    upstreamMs: value(upStat, upOk, "median"),
    hyperrattleMs: value(hrStat, hrOk, "median"),
    speedup: reasons.length ? null : upStat.median / hrStat.median,
    ...(reasons.length ? { reason: reasons.join("; ") } : {}),
    upstreamN: value(upStat, upOk, "n"),
    hyperrattleN: value(hrStat, hrOk, "n"),
  };
  for (const key of ["maxRssKb", "treePeakPssKb"]) {
    const name = key[0].toUpperCase() + key.slice(1);
    row[`upstream${name}`] = value(upStat, upOk, key);
    row[`hyperrattle${name}`] = value(hrStat, hrOk, key);
  }
  return row;
}

function renderDetails(stat, defect) {
  if (defect) return { effectiveFps: null, realtimeFactor: null, fileBytes: null };
  return { effectiveFps: stat.effectiveFps ?? null, realtimeFactor: stat.realtimeFactor ?? null, fileBytes: stat.output.bytes };
}

function frameSide(result, composition, time) {
  if (!result) return { note: "not available: no results file" };
  const frame = composition?.referenceFrames?.find((f) => f.time.toFixed(2) === time.toFixed(2));
  if (!frame) return { note: "not available" };
  const file = path.resolve(REPO_DIR, frame.path);
  if (!fs.existsSync(file)) return { note: "listed frame file is missing", error: `listed frame file is missing: ${frame.path}` };
  return { path: file };
}

function buildComparison(up, hr) {
  const ids = [...new Set([...COMPOSITIONS.map((c) => c.id), ...Object.keys(up.compositions ?? {}), ...Object.keys(hr?.compositions ?? {})])];
  const differences = hr ? [...hardwareDifferences(up, hr), ...specDifferences(up, hr, ids)] : [];
  const comparable = Boolean(hr) && differences.length === 0;
  const refusal = hr && !comparable ? "not comparable (hardware or composition spec differs)" : undefined;

  const comparison = {
    schemaVersion: SCHEMA_VERSION,
    generatedAt: new Date().toISOString(),
    status: "complete",
    comparable,
    differences,
    startup: {},
    compositions: {},
  };
  let hrRenders = 0;
  const sheetRows = [];
  const errors = [];
  const pending = [];

  for (const id of ids) {
    const suite = COMPOSITIONS.find((c) => c.id === id);
    const a = up.compositions?.[id];
    const b = hr?.compositions?.[id];
    const spec = suite ?? a ?? b;
    const upDefect = renderDefect(a?.render, a ?? spec);
    const hrDefect = renderDefect(b?.render, b ?? spec);

    const metrics = {};
    for (const m of METRICS) {
      const defects = m.key === "render" ? { upDefect, hrDefect } : {};
      metrics[m.key] = metricRow(a && m.up(a), b && m.hr(b), { refusal, ...defects });
    }
    Object.assign(metrics.render, {
      upstream: renderDetails(a?.render, upDefect),
      hyperrattle: renderDetails(b?.render, hrDefect),
    });
    if (upDefect) pending.push(`${id}: upstream render ${upDefect}`);
    if (hrDefect) pending.push(`${id}: hyperrattle render ${hrDefect}`);
    else hrRenders++;

    const listed = [a, b].flatMap((c) => c?.referenceFrames?.map((f) => f.time) ?? []);
    const times = [...new Map([...(suite?.times ?? []), ...listed].map((t) => [t.toFixed(2), t])).values()].sort((x, y) => x - y);
    const visual = times.map((time) => {
      const upstream = frameSide(up, a, time);
      const hyperrattle = frameSide(hr, b, time);
      sheetRows.push({ label: `${id} t=${time.toFixed(2)}s`, upstream, hyperrattle });
      const none = (reason) => ({ time, psnrDb: null, ssim: null, reason });
      for (const [engine, side] of [["upstream", upstream], ["hyperrattle", hyperrattle]]) {
        if (side.error) errors.push(`${id} t=${time}: ${engine} ${side.error}`);
      }
      if (!upstream.path || !hyperrattle.path) {
        const reason = [!upstream.path && `upstream ${upstream.note}`, !hyperrattle.path && `hyperrattle ${hyperrattle.note}`]
          .filter(Boolean)
          .join("; ");
        pending.push(`${id} t=${time}: ${reason}`);
        return none(reason);
      }
      try {
        return { time, ...comparePng(upstream.path, hyperrattle.path) };
      } catch (e) {
        errors.push(`${id} t=${time}: ${e.message}`);
        return none(e.message);
      }
    });

    comparison.compositions[id] = { metrics, visual };
  }

  // A binary that only prints its version starts fast because it does nothing else.
  const notWorking = hr && !hrRenders ? "hyperrattle has no valid render of any composition, so its startup time is not comparable" : undefined;
  comparison.startup.version = metricRow(up.startup?.version, hr?.startup?.version, { refusal: refusal ?? notWorking });

  if (errors.length) comparison.status = "error";
  else if (pending.length) comparison.status = "pending";
  comparison.errors = errors;
  return { comparison, sheetRows, ids };
}

/** { at, reason } of every failed or unsupported Stat in a result file, plus suite entries it never measured. */
function problems(engine, result) {
  if (!result) return [{ at: engine, reason: "no results file, nothing measured" }];
  const found = [];
  const walk = (node, trail) => {
    if (!node || typeof node !== "object") return;
    if (node.status === "failed" || node.status === "unsupported") {
      found.push({ at: `${engine} ${trail.join(".")}`, reason: whyNotOk(node) });
    } else {
      for (const [key, value] of Object.entries(node)) {
        // Missing reference frames are listed once, as frames that were not compared.
        if (key !== "referenceFrameErrors") walk(value, [...trail, key]);
      }
    }
  };
  walk({ startup: result.startup, compositions: result.compositions, snapshot: result.snapshot, showcases: result.showcases }, []);
  for (const { id } of COMPOSITIONS) {
    if (!result.compositions?.[id]) found.push({ at: `${engine} ${id}`, reason: "composition not in results" });
  }
  return found;
}

/** One bullet per distinct reason, naming everything it applies to. */
function problemList(found) {
  const byReason = new Map();
  for (const { at, reason } of found) byReason.set(reason, [...(byReason.get(reason) ?? []), at]);
  return [...byReason].map(([reason, ats]) => `- ${line(reason)}: ${ats.join(", ")}`).join("\n");
}

const line = (value) => String(value ?? "unknown").replace(/\s+/g, " ").replace(/\|/g, "\\|").slice(0, 300);
const table = (head, rows) =>
  [head, head.map(() => "---"), ...rows].map((row) => `| ${row.map(line).join(" | ")} |`).join("\n");
const ms = (v) => (v == null ? "n/a" : v < 1000 ? `${+v.toFixed(1)} ms` : `${(v / 1000).toFixed(2)} s`);
const mib = (kb) => (kb == null ? "n/a" : `${(kb / 1024).toFixed(0)} MiB`);
const num = (v, digits = 2) => (v == null ? "n/a" : v.toFixed(digits));
const times = (v) => (v == null ? "n/a" : `${v.toFixed(v < 0.1 ? 3 : 1)}x`);
const megabytes = (bytes) => (bytes == null ? "n/a" : `${(bytes / 1e6).toFixed(2)} MB`);
const timed = (value, n) => (value == null ? "n/a" : `${ms(value)} (n=${n ?? "?"})`);
const statCell = (stat) => (isOk(stat) ? timed(stat.median, stat.n) : (stat?.status ?? "not measured"));
const browser = (b) => (b && typeof b === "object" ? `${b.version} (${b.path})` : b);
const settings = (result) => JSON.stringify({ ...result?.settings, warmSnapshotProof: undefined });

const METRIC_HEAD = ["metric", "upstream", "HyperRattle", "speedup", "max RSS up / HR", "tree PSS up / HR", "why no speedup"];
const metricCells = (label, r) => [
  label,
  timed(r.upstreamMs, r.upstreamN),
  timed(r.hyperrattleMs, r.hyperrattleN),
  times(r.speedup),
  `${mib(r.upstreamMaxRssKb)} / ${mib(r.hyperrattleMaxRssKb)}`,
  `${mib(r.upstreamTreePeakPssKb)} / ${mib(r.hyperrattleTreePeakPssKb)}`,
  r.reason ?? "",
];

function summary(up, hr, comparison, ids) {
  const both = (f) => [f(up), hr ? f(hr) : "n/a"];
  const measured = ids.filter((id) => {
    const c = hr?.compositions?.[id];
    return c && !renderDefect(c.render, c);
  }).length;
  const out = ["# HyperFrames (upstream) vs HyperRattle", ""];

  if (!measured) {
    out.push("**HyperRattle is not measured yet.** The upstream baseline is below; there are no speedups.", "");
  } else if (comparison.status !== "complete") {
    out.push(
      `**Incomplete (${comparison.status}).** HyperRattle has a valid render for ${measured} of ${ids.length} compositions; see "Unsupported, failed, missing".`,
      "",
    );
  }
  if (hr && !comparison.comparable) {
    out.push("**Not comparable: all speedups refused.**", "", ...comparison.differences.map((d) => `- ${d}`), "");
  }

  const broken = [
    ...comparison.errors.map((reason) => ({ at: "ERROR", reason })),
    ...problems("upstream", up),
    ...problems("hyperrattle", hr),
  ];
  for (const id of ids) {
    for (const [engine, result] of [["upstream", up], ["hyperrattle", hr]]) {
      const c = result?.compositions?.[id];
      if (c && isOk(c.render) && renderDefect(c.render, c)) broken.push({ at: `${engine} ${id} render`, reason: renderDefect(c.render, c) });
    }
    const missing = comparison.compositions[id].visual.filter((v) => v.reason);
    if (hr && missing.length) broken.push({ at: `visual ${id}`, reason: `${missing.length} frame(s) not compared (${missing[0].reason})` });
  }
  out.push("## Unsupported, failed, missing", "", problemList(broken) || "None.", "");

  out.push("## Hardware and versions", "");
  out.push(
    table(
      ["", "upstream run", "HyperRattle run"],
      [
        ["CPU", ...both((r) => r.hardware?.cpu)],
        ["cores", ...both((r) => r.hardware?.cores)],
        ["RAM", ...both((r) => (r.hardware?.ramBytes ? `${(r.hardware.ramBytes / 2 ** 30).toFixed(1)} GiB` : "unknown"))],
        ["OS", ...both((r) => r.hardware?.os)],
        ["load avg (1 min)", ...both((r) => r.hardware?.loadAvg1m)],
        ["Rust", ...both((r) => r.hardware?.rustc)],
        ["Node", ...both((r) => r.hardware?.node)],
        ["ffmpeg", ...both((r) => r.hardware?.ffmpeg)],
        ["tool", ...both((r) => `${r.tool?.name} ${r.tool?.version}`)],
        ["commit", ...both((r) => r.tool?.commit)],
        ["browser / binary", browser(up.tool?.browser), hr ? hr.tool?.binary : "n/a"],
        ["generated", ...both((r) => r.generatedAt)],
      ],
    ),
    "",
  );

  out.push("## Startup", "", table(METRIC_HEAD, [metricCells("version", comparison.startup.version)]), "");

  out.push("## Compositions", "", "Times are medians. Speedup = upstream / HyperRattle; below 1.0x means HyperRattle is slower.", "");
  for (const id of ids) {
    const { metrics } = comparison.compositions[id];
    const spec = up.compositions?.[id] ?? hr?.compositions?.[id] ?? COMPOSITIONS.find((c) => c.id === id);
    const r = metrics.render;
    out.push(`### ${id} (${spec.width}x${spec.height}, ${spec.fps} fps, ${spec.duration} s)`, "");
    out.push(table(METRIC_HEAD, METRICS.map((m) => metricCells(m.label, metrics[m.key]))), "");
    out.push(
      table(
        ["render output", "upstream", "HyperRattle"],
        [
          ["effective fps", num(r.upstream.effectiveFps), num(r.hyperrattle.effectiveFps)],
          ["realtime factor", num(r.upstream.realtimeFactor), num(r.hyperrattle.realtimeFactor)],
          ["file size", megabytes(r.upstream.fileBytes), megabytes(r.hyperrattle.fileBytes)],
        ],
      ),
      "",
    );
  }

  out.push("## Visual comparison", "", `See contact-sheet.png (upstream, HyperRattle, absolute difference x${DIFF_GAIN}).`, "");
  out.push(
    table(
      ["composition", "time", "PSNR", "SSIM", "note"],
      ids.flatMap((id) =>
        comparison.compositions[id].visual.map((v) => [
          id,
          `${v.time.toFixed(2)} s`,
          v.identical ? "identical" : v.psnrDb == null ? "n/a" : `${v.psnrDb.toFixed(2)} dB`,
          num(v.ssim, 4),
          v.reason ?? "",
        ]),
      ),
    ),
    "",
  );

  out.push("## HyperRattle only (no upstream counterpart, no speedup)", "");
  const only = (label, snapshot, render) => [
    label,
    ...HR_ONLY.map((k) => statCell(snapshot?.[k])),
    statCell(snapshot?.full),
    statCell(render),
  ];
  const onlyHead = ["project", ...HR_ONLY.map((k) => `snapshot ${k}`), "snapshot full", "render"];
  if (!hr) {
    out.push("Not measured.", "");
  } else {
    // Composition renders are already in the like-for-like tables, so only their snapshots are listed.
    out.push(
      table(
        onlyHead.slice(0, -1),
        ids.map((id) => only(id, hr.compositions?.[id]?.snapshot).slice(0, -1)),
      ),
      "",
    );
    out.push("### RattleFX showcases", "");
    const showcases = Object.entries(hr.showcases ?? {});
    out.push(
      showcases.length
        ? table(
            ["showcase", "size / fps / s", "via", ...onlyHead.slice(1)],
            showcases.map(([id, s]) => {
              const [label, ...stats] = only(s.label ?? id, s.snapshot, s.render);
              const size = s.width ? `${s.width}x${s.height} / ${s.fps} / ${s.duration}` : "unknown (build failed)";
              if (s.render?.partial) stats[stats.length - 1] += `, first ${s.render.renderedFrames} of ${s.frames} frames only`;
              return [label, size, s.via, ...stats];
            }),
          )
        : "None measured.",
      "",
    );
  }

  out.push(
    "## Methodology",
    "",
    "- Each time is the median wall time of n runs of the command (process spawn to exit); n is shown per cell. Any discarded warm-up runs are listed in the run settings below.",
    "- upstream cold: snapshot with no background server to reuse, so browser startup is included. upstream warm: snapshot served by the already running background server. Both are compared against the same HyperRattle full-resolution snapshot.",
    `- Both engines are run with identical flags and environment; a speedup is refused when the recorded flags differ. The one exception is upstream's render ${UPSTREAM_RENDER_FLAG}, which does no work: it fails instead of waiting for another render of the same user.`,
    "- Every upstream snapshot also writes a contact-sheet.jpg next to the PNG; that is included in its time.",
    "- half, quarter and RAM-cache-hit snapshots do different work from any upstream command and get no speedup.",
    ...[...new Set(Object.values(hr?.compositions ?? {}).map((c) => c.snapshot?.ramCacheHit?.includes).filter(Boolean))].map(
      (text) => `- RAM cache hit measures: ${text}`,
    ),
    "- max RSS: GNU time's maximum resident set size, the largest single process in the tree (not a sum). A warm server that is not a child of the timed command is not included.",
    "- tree PSS: peak of the summed proportional set size of the timed process and its descendants, polled every 100 ms in a separate run; short spikes can be missed.",
    "- effective fps = frames / median render wall seconds.",
    `- PSNR and SSIM are computed by ffmpeg on RGB at native resolution (alpha composited over black). Different dimensions are an error, never rescaled. The contact sheet scales for display only and amplifies differences ${DIFF_GAIN}x.`,
    `- upstream run settings: \`${settings(up)}\``,
    `- HyperRattle run settings: \`${settings(hr)}\``,
    "",
  );
  return out.join("\n");
}

function load(file, engine) {
  let result;
  try {
    result = JSON.parse(fs.readFileSync(file, "utf8"));
  } catch (e) {
    throw new Error(`cannot read ${engine} results ${file}: ${e.message}`);
  }
  if (result?.engine !== engine || result.schemaVersion !== SCHEMA_VERSION) {
    throw new Error(`${file}: expected engine "${engine}" schemaVersion ${SCHEMA_VERSION}, got "${result?.engine}" ${result?.schemaVersion}`);
  }
  validate(result, file);
  return result;
}

const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

function validate(result, file) {
  const need = (ok, at, what) => {
    if (!ok) throw new Error(`${file}: ${at} must be ${what}`);
  };
  for (const group of ["compositions", "showcases"]) {
    if (result[group] === undefined) continue;
    need(isObject(result[group]), group, "an object");
    for (const [id, entry] of Object.entries(result[group])) {
      const at = `${group}.${id}`;
      need(isObject(entry), at, "an object");
      const frames = entry.referenceFrames ?? [];
      need(Array.isArray(frames), `${at}.referenceFrames`, "an array");
      frames.forEach((f, i) => {
        need(Number.isFinite(f?.time), `${at}.referenceFrames[${i}].time`, "a number");
        need(typeof f.path === "string", `${at}.referenceFrames[${i}].path`, "a string");
      });
    }
  }
}

/** Returns false when a runner failed but still rewrote its results, which are then reported as is. */
function runRunners() {
  let clean = true;
  for (const { script, result } of RUNNERS) {
    const file = path.join(RESULTS_DIR, result);
    const mtime = () => fs.statSync(file, { throwIfNoEntry: false })?.mtimeMs;
    const before = mtime();
    const r = spawnSync(process.execPath, [path.join(BENCH_DIR, script)], { cwd: REPO_DIR, stdio: "inherit" });
    // 3 is "pending", not a failure.
    if (r.status === 0 || r.status === 3) continue;
    // Never compare against a previous run's file.
    if (mtime() === before) throw new Error(`${script} failed (exit ${r.status ?? r.signal}) without writing ${result}`);
    console.error(`compare: ${script} exited ${r.status ?? r.signal}`);
    clean = false;
  }
  return clean;
}

function main() {
  const { values } = parseArgs({
    options: {
      upstream: { type: "string" },
      hyperrattle: { type: "string" },
      "out-dir": { type: "string" },
      run: { type: "boolean" },
      "dry-run": { type: "boolean" },
      help: { type: "boolean" },
    },
  });
  if (values.help) {
    console.log(USAGE);
    return 0;
  }
  if (values.run && (values.upstream || values.hyperrattle)) {
    throw new Error("--run compares the files the runners write; it cannot be combined with --upstream/--hyperrattle");
  }
  const upstreamFile = path.resolve(values.upstream ?? path.join(RESULTS_DIR, RUNNERS[0].result));
  const hrFile = path.resolve(values.hyperrattle ?? path.join(RESULTS_DIR, RUNNERS[1].result));
  const outDir = path.resolve(values["out-dir"] ?? RESULTS_DIR);

  let runnersClean = true;
  if (values.run && values["dry-run"]) {
    for (const { script } of RUNNERS) console.error(`dry run: would run node ${path.join(BENCH_DIR, script)}`);
  } else if (values.run) {
    runnersClean = runRunners();
  }

  const up = load(upstreamFile, "upstream");
  const hr = fs.existsSync(hrFile) ? load(hrFile, "hyperrattle") : null;
  const { comparison, sheetRows, ids } = buildComparison(up, hr);
  const markdown = repoRelative(summary(up, hr, comparison, ids));

  if (values["dry-run"]) {
    console.log(markdown);
    console.error(`dry run: would write comparison.json, SUMMARY.md, contact-sheet.png to ${outDir}`);
  } else {
    fs.mkdirSync(outDir, { recursive: true });
    const sheet = path.join(outDir, "contact-sheet.png");
    // A sheet left over from an earlier run must not sit next to newer numbers if this one fails.
    fs.rmSync(sheet, { force: true });
    writeJson(path.join(outDir, "comparison.json"), comparison);
    fs.writeFileSync(path.join(outDir, "SUMMARY.md"), markdown);
    contactSheet(sheetRows, sheet);
    console.log(`compare: ${comparison.status}; wrote comparison.json, SUMMARY.md, contact-sheet.png to ${outDir}`);
  }
  for (const error of comparison.errors) console.error(`compare: ${error}`);
  if (comparison.status === "error" || !runnersClean) return 1;
  return comparison.status === "pending" ? 3 : 0;
}

try {
  process.exitCode = main();
} catch (e) {
  console.error(`compare: ${e.message}`);
  process.exitCode = 1;
}
