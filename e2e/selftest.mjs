#!/usr/bin/env node
/**
 * Tests the E2E suite itself: studio.spec.mjs must pass on fixtures/reference-studio (a reference
 * double, not HyperRattle), and must fail on each fault in its faults.js, in the mapped test.
 */
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, stripVTControlCharacters } from "node:util";
import { FAULTS } from "./fixtures/reference-studio/faults.js";

const E2E_DIR = path.dirname(fileURLToPath(import.meta.url));
const FIXTURE_DIR = path.join(E2E_DIR, "fixtures", "reference-studio");
const SPEC = "studio.spec.mjs";
const SPEC_TESTS = 8;
const POOL = 4;
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".mp4": "video/mp4" };

/** An error of the harness, not a verdict of the spec: such a failure does not count as a catch. */
const HARNESS_ERROR = /net::ERR_|browserType\.launch|Executable doesn't exist|spawn \S+ ENOENT|(Reference|Syntax)Error:|ERR_MODULE_NOT_FOUND/;

const USAGE = `Usage: node selftest.mjs [--only <fault>] [--help]

Runs ${SPEC} on the reference double without a fault (all ${SPEC_TESTS} tests must pass), then the mapped
test once per fault (it must fail). Exits 1 on any miss.

  --only <fault>  check one fault (the run without a fault still happens)
  --help          show this text

Faults:
${Object.entries(FAULTS).map(([name, f]) => `  ${name.padEnd(22)}test ${f.test}: ${f.breaks}`).join("\n")}`;

/** Serves the fixture on a free port, with the fault injected into every HTML response. */
async function serveFixture(fault) {
  let pages = 0;
  const server = http.createServer(async (req, res) => {
    const { pathname } = new URL(req.url, "http://localhost");
    if (req.method === "POST" && pathname === "/api/export") {
      // Only the export-via-server fault calls this: it sends the file back.
      res.writeHead(200, { "content-type": req.headers["content-type"] ?? "application/octet-stream" });
      req.pipe(res);
      return;
    }
    const file = path.join(FIXTURE_DIR, pathname === "/" ? "index.html" : path.basename(pathname));
    try {
      let body = await readFile(file);
      if (file.endsWith(".html")) {
        pages++;
        if (fault) body = body.toString().replace("<head>", `<head><script>window.__FAULT__=${JSON.stringify(fault)}</script>`);
      }
      res.writeHead(200, { "content-type": TYPES[path.extname(file)], "cache-control": "no-store" });
      res.end(body);
    } catch {
      res.writeHead(404).end();
    }
  });
  // Only the export-via-websocket fault connects; what it sends is not read.
  server.on("upgrade", (req, socket) => {
    const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.on("error", () => {}).resume();
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  });
  await new Promise((resolve, reject) => server.once("error", reject).listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    pages: () => pages,
    close: () => { server.closeAllConnections(); server.close(); },
  };
}

const flatten = (suite) => [
  ...(suite.specs ?? []).map((spec) => {
    const results = spec.tests.flatMap((t) => t.results);
    const last = results.at(-1);
    return {
      number: Number(/^\W*(\d+)\b/.exec(spec.title)?.[1]),
      title: spec.title,
      status: last?.status ?? "not run",
      errors: (last?.errors ?? []).map((e) => stripVTControlCharacters(e.message ?? String(e.value))),
    };
  }),
  ...(suite.suites ?? []).flatMap(flatten),
];

/** Runs the spec (or only test `number`) against a fresh fixture server. */
async function runSpec(fault, number) {
  const server = await serveFixture(fault);
  const tmp = await mkdtemp(path.join(os.tmpdir(), "e2e-selftest-"));
  const report = path.join(tmp, "report.json");
  try {
    const args = ["playwright", "test", SPEC, ...(number ? ["--grep", `(^|\\s)${number}\\. `] : []), "--reporter=json", "--retries=0", `--output=${path.join(tmp, "out")}`];
    const child = spawn("npx", args, {
      cwd: E2E_DIR,
      env: { ...process.env, STUDIO_URL: server.url, PLAYWRIGHT_JSON_OUTPUT_FILE: report },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let log = "";
    child.stdout.on("data", (d) => { log += d; });
    child.stderr.on("data", (d) => { log += d; });
    const exitCode = await new Promise((resolve, reject) => child.once("error", reject).once("close", resolve));
    const json = await readFile(report, "utf8").then(JSON.parse, () => null);
    if (!json) throw new Error(`playwright wrote no report (exit ${exitCode}):\n${log.trim()}`);
    const tests = json.suites.flatMap(flatten);
    if (!tests.length) throw new Error(`playwright ran no test:\n${json.errors.map((e) => e.message).join("\n")}`);
    return { tests, pages: server.pages() };
  } finally {
    server.close();
    await rm(tmp, { recursive: true, force: true });
  }
}

/** Runs one fault; `caught` needs a failure of the mapped test that is a verdict on the page. */
async function checkFault(fault, baseline) {
  const target = baseline.find((t) => t.number === FAULTS[fault].test);
  const { tests, pages } = await runSpec(fault, target.number);
  const hit = tests.find((t) => t.title === target.title);
  const message = hit?.errors.join("\n") ?? "";
  let miss = null;
  if (!hit) miss = "mapped test did not run";
  else if (pages === 0) miss = "test never loaded the faulty page";
  else if (hit.status === "passed") miss = "test passed";
  else if (hit.status !== "failed" && hit.status !== "timedOut") miss = `test was ${hit.status}`;
  else if (HARNESS_ERROR.test(message)) miss = "harness error";
  return { caught: !miss, detail: [miss, firstLine(message)].filter(Boolean).join(": ") };
}

function firstLine(message) {
  const line = message.split("\n").find((l) => l.trim()) ?? "";
  return line.replace(/^Error: /, "").slice(0, 110);
}

async function mapPool(items, size, worker) {
  const queue = [...items];
  await Promise.all(Array.from({ length: size }, async () => {
    while (queue.length) await worker(queue.shift());
  }));
}

async function main() {
  const { values } = parseArgs({ options: { only: { type: "string" }, help: { type: "boolean" } } });
  if (values.help) return console.log(USAGE);
  if (values.only !== undefined && !Object.hasOwn(FAULTS, values.only)) {
    throw new Error(`--only ${values.only}: unknown fault. One of: ${Object.keys(FAULTS).join(", ")}`);
  }

  const { tests: baseline } = await runSpec(null);
  console.log("No fault: every test must pass");
  for (const t of baseline) console.log(`  ${t.status.padEnd(9)}${t.title}`);
  const failed = baseline.filter((t) => t.status !== "passed");
  for (const t of failed) console.log(`\n${t.title}\n${t.errors.join("\n")}`);
  const numbers = baseline.map((t) => t.number).sort((a, b) => a - b).join();
  const expected = Array.from({ length: SPEC_TESTS }, (_, i) => i + 1).join();
  if (numbers !== expected) throw new Error(`${SPEC} must hold tests ${expected}, found ${numbers}`);
  if (failed.length) throw new Error(`${failed.length} test(s) fail on the reference double; faults not run`);

  const faults = values.only ? [values.only] : Object.keys(FAULTS);
  const results = {};
  await mapPool(faults, POOL, async (fault) => {
    results[fault] = await checkFault(fault, baseline).catch((e) => ({ caught: false, detail: e.message }));
  });

  console.log("\nFaults: the mapped test must fail");
  console.log(`  ${"fault".padEnd(22)}${"test".padEnd(6)}${"result".padEnd(8)}failure`);
  for (const fault of faults) {
    const { caught, detail } = results[fault];
    console.log(`  ${fault.padEnd(22)}${String(FAULTS[fault].test).padEnd(6)}${(caught ? "caught" : "MISSED").padEnd(8)}${detail}`);
  }
  const missed = faults.filter((f) => !results[f].caught);
  console.log(`\n${faults.length - missed.length}/${faults.length} faults caught`);
  if (missed.length) process.exitCode = 1;
}

main().catch((error) => {
  console.error(`selftest: ${error.message}`);
  process.exitCode = 1;
});
