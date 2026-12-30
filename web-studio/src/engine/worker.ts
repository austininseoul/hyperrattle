import type { EditResult, ExportRequest, Frame, LayerGeometry } from "../core/types";
import init, { HyperRattleWasmSession } from "./pkg/hyperframes_wasm.js";
import type { Calls, FromWorker, Op, Request, ToWorker } from "./protocol";

const scope = self as unknown as {
  onmessage: ((e: MessageEvent<ToWorker>) => void) | null;
  postMessage(message: FromWorker, transfer?: Transferable[]): void;
};
const post = (m: FromWorker, transfer: Transferable[] = []) => scope.postMessage(m, transfer);

const BLANK = '<div data-composition-id="blank" data-width="1920" data-height="1080" data-duration="5" data-fps="30"></div>';
const ASSET_TIMEOUT_MS = 15_000;

let session: HyperRattleWasmSession | null = null;
let baseURI = "";
let revision = 0;
/** Assets that could not be fetched: not retried until the next load. */
const unavailable = new Set<string>();

function engine(): HyperRattleWasmSession {
  if (!session) throw new Error("The engine is not initialised");
  return session;
}

async function fetchAsset(src: string): Promise<Uint8Array | null> {
  try {
    const res = await fetch(new URL(src, baseURI), { signal: AbortSignal.timeout(ASSET_TIMEOUT_MS) });
    // Dev servers answer unknown paths with their HTML index and status 200.
    if (!res.ok || res.headers.get("content-type")?.startsWith("text/html")) return null;
    return new Uint8Array(await res.arrayBuffer());
  } catch {
    return null;
  }
}

/** Fetches media the edit introduced, then returns the state including it. */
async function settle(json: string): Promise<EditResult> {
  const s = engine();
  const edit = JSON.parse(json) as EditResult;
  let result = edit;
  const missing = (JSON.parse(s.getMissingAssetsJson()) as string[]).filter((src) => !unavailable.has(src));
  if (missing.length > 0) {
    const files = await Promise.all(missing.map(async (src) => ({ src, bytes: await fetchAsset(src) })));
    for (const { src, bytes } of files) {
      if (bytes) s.registerAsset(src, bytes);
      else unavailable.add(src);
    }
    result = { ...(JSON.parse(s.getStateJson()) as EditResult), result: edit.result, unsynced: edit.unsynced };
  }
  revision = result.revision;
  return result;
}

function render({ time, scale, draft, bypass, stills }: Calls["render"]["req"]): Frame {
  const s = engine();
  for (const { src, bytes } of stills ?? []) s.registerAsset(src, bytes);
  const t0 = performance.now();
  const pixels = bypass ? s.renderFrameBypassedRgba(time, scale, draft) : s.renderFrameRgba(time, scale, draft);
  const ms = performance.now() - t0;
  const layers = JSON.parse(s.getLayerGeometryJson(time)) as Record<string, LayerGeometry>;
  return { time, scale, revision, pixels, width: s.lastFrameWidth, height: s.lastFrameHeight, ms, layers };
}

let exporting: { id: number; cancelled: boolean } | null = null;

const yields = new MessageChannel();
let resume: (() => void) | null = null;
yields.port1.onmessage = () => resume?.();
/** Lets queued messages in, without the 4 ms clamp of nested timers. */
const breathe = () => new Promise<void>((done) => { resume = done; yields.port2.postMessage(null); });

async function runExport(id: number, req: ExportRequest): Promise<void> {
  if (exporting) return void post({ id, error: "Another export is already running", aborted: false });
  const job = (exporting = { id, cancelled: false });
  try {
    const s = engine();
    const total = s.exportBegin(req.format, req.fps, req.scale, req.start, req.end, req.time);
    for (;;) {
      await breathe();
      if (job.cancelled) {
        s.exportCancel();
        return void post({ id, error: "Export cancelled", aborted: true });
      }
      const done = s.exportStep();
      post({ id, done, total });
      if (done >= total) break;
    }
    const bytes = s.exportFinish() as Uint8Array<ArrayBuffer>;
    post({ id, value: { bytes, warnings: JSON.parse(s.exportWarningsJson()) as string[] } }, [bytes.buffer]);
  } catch (e) {
    if (!(e instanceof WebAssembly.RuntimeError)) session?.exportCancel();
    fail(id, e);
  } finally {
    exporting = null;
  }
}

async function call(m: Request): Promise<Calls[Op]["res"]> {
  switch (m.op) {
    case "init":
      await init();
      session = new HyperRattleWasmSession(BLANK);
      return null;
    case "load":
      unavailable.clear();
      baseURI = m.req.base;
      return settle(engine().loadHtml(m.req.html));
    case "setHtml": return settle(engine().setHtml(m.req.html, m.req.key));
    case "patch": return settle(engine().applyPatchesJson(JSON.stringify(m.req.ops), m.req.key));
    case "exec": return settle(engine().execCommand(m.req.id, JSON.stringify(m.req.params ?? {})));
    case "preset": return settle(engine().applyPreset(m.req.elementId, m.req.presetId));
    case "undo": engine().undo(); return settle(engine().getStateJson());
    case "redo": engine().redo(); return settle(engine().getStateJson());
    case "render": return render(m.req);
    case "effects": return JSON.parse(engine().getEffectsCatalogJson());
    case "presets": return JSON.parse(engine().getPresetsCatalogJson());
    case "commands": return JSON.parse(engine().getCommandsCatalogJson());
    case "export": throw new Error("Exports do not run on the edit queue");
  }
}

function fail(id: number, e: unknown): void {
  const message = e instanceof Error ? e.message : String(e);
  // A trap leaves the instance's memory undefined: nothing after it can be trusted.
  if (e instanceof WebAssembly.RuntimeError) post({ crash: message });
  else post({ id, error: message, aborted: false });
}

// Edits that wait for media must finish before later edits and renders run.
let queue: Promise<void> = Promise.resolve();
scope.onmessage = ({ data }) => {
  if ("cancel" in data) {
    if (exporting?.id === data.cancel) exporting.cancelled = true;
    return;
  }
  queue = queue.then(async () => {
    if (data.op === "export") return void runExport(data.id, data.req);
    try {
      const value = await call(data);
      post({ id: data.id, value }, data.op === "render" ? [(value as Frame).pixels.buffer as ArrayBuffer] : []);
    } catch (e) {
      fail(data.id, e);
    }
  });
};
