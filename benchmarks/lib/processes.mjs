import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function readProc(pid, name) {
  try {
    return fs.readFileSync(`/proc/${pid}/${name}`, "utf8");
  } catch {
    return ""; // Exited, or not ours to read.
  }
}

const pids = () => fs.readdirSync("/proc").filter((p) => /^\d+$/.test(p)).map(Number);
export const alive = (pid) => readProc(pid, "cmdline") !== "";
export const cmdline = (pid) => readProc(pid, "cmdline");

/** Processes started by this run, identified by its private XDG_RUNTIME_DIR. */
export const runProcesses = (runtimeDir) =>
  pids().filter((pid) => readProc(pid, "environ").split("\0").includes(`XDG_RUNTIME_DIR=${runtimeDir}`));

/** `roots` and their descendants, with each one's CPU ticks and command line. */
export function processTree(...roots) {
  const stats = pids().map((pid) => {
    const stat = readProc(pid, "stat");
    const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
    return { pid, ppid: Number(f[1]), ticks: Number(f[11]) + Number(f[12]) };
  });
  const tree = stats.filter((s) => roots.includes(s.pid));
  for (let i = 0; i < tree.length; i++) {
    tree.push(...stats.filter((s) => s.ppid === tree[i].pid && !tree.includes(s)));
  }
  return tree.map((s) => ({ ...s, cmdline: cmdline(s.pid) }));
}

/**
 * Stops everything this run started and waits until it is gone. Process groups are not enough: Chrome
 * and warm servers lead their own. Chrome also overwrites the environment of its children, so
 * descendants are collected too, and rescanned because a dying client can still start a server.
 */
export async function stopProcesses(runtimeDir) {
  const seen = new Set();
  for (let i = 0; i < 100; i++) {
    const found = processTree(...runProcesses(runtimeDir)).map((p) => p.pid);
    const live = [...new Set([...seen, ...found])].filter(alive);
    if (!live.length) return;
    for (const pid of live) {
      const signal = i >= 30 ? "SIGKILL" : seen.has(pid) ? 0 : "SIGTERM";
      seen.add(pid);
      try {
        process.kill(pid, signal);
      } catch {
        // Exited in between.
      }
    }
    await sleep(100);
  }
  throw new Error(`processes still running: ${[...seen].filter(alive).join(", ")}`);
}

const tempDirs = new Set();
let stopping = false;
export const isStopping = () => stopping;

export function makeTempDir(prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  tempDirs.add(dir);
  return dir;
}

export function removeTempDir(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  tempDirs.delete(dir);
}

/**
 * Creates this run's private socket directory and makes signals stop the run's processes.
 * It lives in tmpdir because a Unix socket path is limited to about 107 bytes.
 */
export function startRun() {
  const runtimeDir = makeTempDir("hfw-");
  const stop = (signal) => {
    if (stopping) return;
    stopping = true;
    stopProcesses(runtimeDir)
      .catch((e) => console.error(e.message))
      .finally(() => {
        for (const dir of tempDirs) removeTempDir(dir);
        process.exit(128 + os.constants.signals[signal]);
      });
  };
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, stop);
  return runtimeDir;
}

export async function endRun(runtimeDir) {
  await stopProcesses(runtimeDir);
  removeTempDir(runtimeDir);
}
