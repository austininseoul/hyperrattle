#!/usr/bin/env node
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { openStudio } from "./lib/server.mjs";

const HELP = `Usage: node run.mjs [--url U | --dir D | --server-cmd CMD] [--grep RE] [--headed] [--list]

Runs the studio browser tests. Without a source option: $STUDIO_URL, $STUDIO_DIR, then web-studio/dist
or web-studio in this repo.

  --url U           test a studio that already runs at U
  --dir D           serve the static studio in D
  --server-cmd CMD  start CMD in a shell and test it; CMD must listen on 127.0.0.1:$PORT
  --grep RE         run only tests whose title matches RE
  --headed          show the browser
  --list            list the tests; needs no studio
  --help            show this text`;

const E2E_DIR = path.dirname(fileURLToPath(import.meta.url));

function parse() {
  const { values } = parseArgs({
    options: {
      url: { type: "string" },
      dir: { type: "string" },
      "server-cmd": { type: "string" },
      grep: { type: "string" },
      headed: { type: "boolean" },
      list: { type: "boolean" },
      help: { type: "boolean", short: "h" },
    },
  });
  const sources = ["url", "dir", "server-cmd"].filter((k) => values[k] !== undefined);
  if (sources.length > 1) throw new Error(`use only one of --${sources.join(", --")}`);
  for (const k of sources) if (!values[k]) throw new Error(`--${k} needs a value`);
  return values;
}

function playwrightCli() {
  try {
    return createRequire(import.meta.url).resolve("@playwright/test/cli");
  } catch {
    throw new Error("@playwright/test is not installed; run `npm install` in e2e/");
  }
}

/** The running tests. They decide when to end on a signal, so the studio outlives the tests that use it. */
let tests = null;

function onSignal(signal) {
  if (tests) tests.kill(signal);
  else process.exit(128 + os.constants.signals[signal]); // the "exit" handler of server.mjs ends the server
}

async function runPlaywright(args, env) {
  tests = spawn(process.execPath, [playwrightCli(), "test", ...args], {
    cwd: E2E_DIR,
    env: { ...process.env, ...env },
    stdio: "inherit",
  });
  const [code] = await once(tests, "exit");
  tests = null;
  return code ?? 1;
}

async function main() {
  const opts = parse();
  if (opts.help) {
    console.log(HELP);
    return 0;
  }
  const args = [];
  if (opts.grep !== undefined) args.push("--grep", opts.grep);
  if (opts.headed) args.push("--headed");
  if (opts.list) return runPlaywright([...args, "--list"], {});

  const studio = await openStudio({ url: opts.url, dir: opts.dir, serverCmd: opts["server-cmd"] });
  try {
    console.log(`studio: ${studio.url}`);
    return await runPlaywright(args, { STUDIO_URL: studio.url });
  } finally {
    await studio.stop();
  }
}

for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, onSignal);
try {
  process.exitCode = await main();
} catch (e) {
  console.error(`e2e: ${e.message}`);
  process.exitCode = 1;
}
