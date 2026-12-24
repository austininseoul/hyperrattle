import { spawn } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const HOST = "127.0.0.1";

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".map": "application/json; charset=utf-8",
  ".txt": "text/plain; charset=utf-8",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".gif": "image/gif",
  ".ico": "image/x-icon",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
  ".mp4": "video/mp4",
  ".webm": "video/webm",
  ".mp3": "audio/mpeg",
  ".wav": "audio/wav",
};

// SharedArrayBuffer (threaded WASM) needs a cross-origin isolated page.
const HEADERS = {
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp",
  "Cross-Origin-Resource-Policy": "same-origin",
  "Cache-Control": "no-store",
};

/** The file a request path names inside `root`, or null when it is missing or outside `root`. */
function resolveFile(root, requestUrl) {
  let pathname;
  try {
    pathname = decodeURIComponent(requestUrl.split(/[?#]/, 1)[0]);
  } catch {
    return null;
  }
  if (pathname.includes("\0")) return null;
  let file = path.join(root, pathname);
  if (file !== root && !file.startsWith(root + path.sep)) return null;
  if (fs.statSync(file, { throwIfNoEntry: false })?.isDirectory()) file = path.join(file, "index.html");
  return fs.statSync(file, { throwIfNoEntry: false })?.isFile() ? file : null;
}

/** Serves `dir` on a free loopback port. */
export async function startStatic(dir) {
  const root = path.resolve(dir);
  const server = http.createServer((req, res) => {
    if (req.method !== "GET" && req.method !== "HEAD") {
      res.writeHead(405, { ...HEADERS, Allow: "GET, HEAD" }).end();
      return;
    }
    const file = resolveFile(root, req.url);
    if (!file) {
      res.writeHead(404, { ...HEADERS, "Content-Type": MIME[".txt"] }).end("not found\n");
      return;
    }
    res.writeHead(200, {
      ...HEADERS,
      "Content-Type": MIME[path.extname(file).toLowerCase()] ?? "application/octet-stream",
      "Content-Length": fs.statSync(file).size,
    });
    if (req.method === "HEAD") res.end();
    else fs.createReadStream(file).on("error", () => res.destroy()).pipe(res);
  });
  server.listen(0, HOST);
  await once(server, "listening");
  return {
    url: `http://${HOST}:${server.address().port}/`,
    async stop() {
      if (!server.listening) return;
      const closed = once(server, "close");
      server.close();
      server.closeAllConnections();
      await closed;
    },
  };
}

async function freePort() {
  const probe = http.createServer().listen(0, HOST);
  await once(probe, "listening");
  const { port } = probe.address();
  probe.close();
  await once(probe, "close");
  return port;
}

/** Polls until `url` answers 2xx; `failed()` may return a reason to give up early. */
async function waitForHttp(url, timeout, failed = () => null) {
  const deadline = Date.now() + timeout;
  let last = "no response";
  for (;;) {
    const reason = failed();
    if (reason) throw new Error(reason);
    try {
      const res = await fetch(url, { signal: AbortSignal.timeout(5000) });
      await res.body?.cancel();
      if (res.ok) return;
      last = `HTTP ${res.status}`;
    } catch (e) {
      last = e.cause?.code ?? e.message;
    }
    if (Date.now() > deadline) throw new Error(`studio at ${url} is not reachable: ${last}`);
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** Runs `cmd` in a shell with $PORT set, and waits until it serves the studio. */
async function startCommand(cmd, timeout = 30_000) {
  const port = await freePort();
  const url = `http://${HOST}:${port}/`;
  // Detached: the shell and the server it starts form one process group that stop() can signal.
  const child = spawn(cmd, {
    shell: true,
    detached: true,
    env: { ...process.env, PORT: String(port) },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let log = "";
  const keep = (chunk) => (log = (log + chunk).slice(-4000));
  child.stdout.on("data", keep);
  child.stderr.on("data", keep);
  const exited = once(child, "exit");
  const signal = (name) => {
    try {
      process.kill(-child.pid, name);
    } catch (e) {
      if (e.code !== "ESRCH") throw e;
    }
  };
  const killNow = () => signal("SIGKILL");
  process.once("exit", killNow);

  const stop = async () => {
    signal("SIGTERM");
    const force = setTimeout(killNow, 3000);
    await exited;
    clearTimeout(force);
    process.off("exit", killNow);
  };
  try {
    await waitForHttp(url, timeout, () =>
      child.exitCode !== null || child.signalCode !== null
        ? `server command exited (${child.exitCode ?? child.signalCode}) before serving ${url}: ${cmd}`
        : null,
    );
  } catch (e) {
    await stop();
    throw new Error(log.trim() ? `${e.message}\n${log.trim()}` : e.message);
  }
  return { url, stop };
}

function findStudioDir(dir) {
  const candidates = dir
    ? [path.resolve(dir)]
    : [path.join(REPO_DIR, "web-studio", "dist"), path.join(REPO_DIR, "web-studio")];
  const found = candidates.find((d) => fs.existsSync(path.join(d, "index.html")));
  if (!found) throw new Error(`web-studio not found: no index.html in ${candidates.join(" or ")}`);
  return found;
}

/** The studio's directory with a trailing slash, so that relative URLs keep a sub path. */
function baseUrl(url) {
  const base = new URL(url);
  base.pathname = base.pathname.replace(/\/index\.html$/, "/").replace(/\/?$/, "/");
  base.search = base.hash = "";
  return base.href;
}

/**
 * Gives the URL of a running studio. Explicit arguments win over STUDIO_URL, then STUDIO_DIR, then the
 * repo's `web-studio/dist` or `web-studio`. `stop()` ends whatever this call started.
 */
export async function openStudio({ url, dir, serverCmd } = {}) {
  if (serverCmd) return startCommand(serverCmd);
  const running = url ?? (dir ? undefined : process.env.STUDIO_URL);
  if (running) {
    const base = baseUrl(running);
    await waitForHttp(base, 5000);
    return { url: base, async stop() {} };
  }
  return startStatic(findStudioDir(dir ?? process.env.STUDIO_DIR));
}
