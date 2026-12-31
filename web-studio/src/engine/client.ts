import { Footage } from "../core/footage";
import { audible, mixdown, wav } from "../core/sound";
import type { EditResult, EngineClient, Frame, HfDocument, RenderRequest } from "../core/types";
import { movie, needsMovie } from "../export/movie";
import type { Calls, FromWorker, Op, ToWorker } from "./protocol";
import workerUrl from "./worker.ts?worker&url";

export interface StudioEngine extends EngineClient { readonly exporting: boolean }

interface Pending {
  resolve(value: never): void;
  reject(e: Error): void;
  progress?: (done: number, total: number) => void;
}
interface QueuedRender { req: RenderRequest; resolve(f: Frame): void; reject(e: Error): void }

const aborted = (message: string) => new DOMException(message, "AbortError");
/** True for renders replaced by a newer one and for cancelled exports. */
export const isAbort = (e: unknown): boolean => e instanceof DOMException && e.name === "AbortError";

/** Browsers refuse cross-origin worker scripts, even with CORS, but a local module may import one. */
function spawn(): Worker {
  const url = new URL(workerUrl, import.meta.url);
  const options: WorkerOptions = { type: "module", name: "hyperrattle-engine" };
  if (url.origin === location.origin) return new Worker(url, options);
  const shim = URL.createObjectURL(new Blob([`import ${JSON.stringify(url.href)};`], { type: "text/javascript" }));
  const worker = new Worker(shim, options);
  // Revoking before the shim has loaded would abort the load; the first reply proves it has.
  worker.addEventListener("message", () => URL.revokeObjectURL(shim), { once: true });
  return worker;
}

/** `onCrash` runs once if the worker dies; every pending and later call then rejects. */
export function createEngine(onCrash?: (error: Error) => void): StudioEngine {
  const worker = spawn();
  const pending = new Map<number, Pending>();
  let next = 0;
  let dead: Error | null = null;
  let exports = 0;

  const stop = (error: Error) => {
    dead = error;
    worker.terminate();
    for (const p of pending.values()) p.reject(error);
    pending.clear();
  };
  const die = (reason: string) => {
    if (dead) return;
    const error = new Error(`The render engine stopped: ${reason}. Reload the page to continue.`);
    stop(error);
    onCrash?.(error);
  };

  worker.onerror = (e) => { e.preventDefault(); die(e.message || "its worker failed to load"); };
  worker.onmessageerror = () => die("a message could not be decoded");
  worker.onmessage = ({ data }: MessageEvent<FromWorker>) => {
    if ("crash" in data) return die(data.crash);
    const p = pending.get(data.id);
    if (!p) return;
    if ("total" in data) return p.progress?.(data.done, data.total);
    pending.delete(data.id);
    if ("error" in data) p.reject(data.aborted ? aborted(data.error) : new Error(data.error));
    else p.resolve(data.value as never);
  };

  function send<K extends Op>(op: K, req: Calls[K]["req"], progress?: Pending["progress"]): { id: number; result: Promise<Calls[K]["res"]> } {
    const id = ++next;
    const result = new Promise<Calls[K]["res"]>((resolve, reject) => {
      if (dead) return reject(dead);
      pending.set(id, { resolve, reject, progress });
      worker.postMessage({ id, op, req } as ToWorker);
    });
    return { id, result };
  }
  const call = <K extends Op>(op: K, req: Calls[K]["req"]) => send(op, req).result;

  // Video clips are drawn from pictures taken here: the worker has no video decoder.
  const footage = new Footage();
  let doc: HfDocument | null = null;
  const edited = async (p: Promise<EditResult>): Promise<EditResult> => { const r = await p; doc = r.document; return r; };
  const render = async (req: RenderRequest): Promise<Frame> => {
    const stills = doc?.elements.some((e) => e.kind === "video") ? await footage.at(doc, req.time, req.scale) : [];
    return call("render", stills.length ? { ...req, stills } : req);
  };

  // One render is in flight at a time; per lane only the newest waits, older ones are dropped.
  const waiting: Record<"main" | "bypass", QueuedRender | null> = { main: null, bypass: null };
  let rendering = false;
  const pump = () => {
    if (rendering) return;
    const lane = waiting.main ? "main" : "bypass";
    const job = waiting[lane];
    if (!job) return;
    waiting[lane] = null;
    rendering = true;
    render(job.req).then(job.resolve, job.reject).finally(() => { rendering = false; pump(); });
  };

  call("init", null).catch((e: Error) => { if (!isAbort(e)) die(e.message); });

  return {
    get exporting() { return exports > 0; },
    load: (html, base = document.baseURI) => edited(call("load", { html, base })),
    setHtml: (html, coalesce = "") => edited(call("setHtml", { html, key: coalesce })),
    patch: (ops, coalesce = "") => edited(call("patch", { ops, key: coalesce })),
    exec: (id, params) => edited(call("exec", { id, params })),
    applyPreset: (elementId, presetId) => edited(call("preset", { elementId, presetId })),
    undo: () => edited(call("undo", null)),
    redo: () => edited(call("redo", null)),
    effects: () => call("effects", null),
    presets: () => call("presets", null),
    commands: () => call("commands", null),
    render: (req) => new Promise((resolve, reject) => {
      const lane = req.bypass ? "bypass" : "main";
      waiting[lane]?.reject(aborted("Replaced by a newer render"));
      waiting[lane] = { req, resolve, reject };
      pump();
    }),
    async export(req, onProgress, signal) {
      if (signal.aborted) throw aborted("Export cancelled");
      const scene = doc;
      if (scene && (req.format === "wav" || (req.format === "mp4" && needsMovie(scene)))) {
        exports++;
        try {
          if (req.format === "wav") return { bytes: wav(await mixdown(scene, req.start, req.end)), warnings: audible(scene).length ? [] : ["The composition has no sound, so the file is silent"] };
          const made = await movie(scene, req, render, onProgress, signal);
          if (made) return made;
        } finally { exports--; }
      }
      const lost = scene && ["mp4", "av1", "webm", "gif"].includes(req.format)
        ? [...(audible(scene).length ? [`${req.format.toUpperCase()} files from here are silent. MP4 H.264 keeps the sound.`] : []), ...(scene.elements.some((e) => e.kind === "video") ? ["Video clips show one frame. MP4 H.264 keeps them moving."] : [])] : [];
      const { id, result } = send("export", req, onProgress);
      const cancel = () => worker.postMessage({ cancel: id } satisfies ToWorker);
      signal.addEventListener("abort", cancel);
      exports++;
      try {
        const made = await result;
        return { ...made, warnings: [...lost, ...made.warnings] };
      } finally {
        exports--;
        signal.removeEventListener("abort", cancel);
      }
    },
    dispose() { if (!dead) stop(aborted("The engine was disposed")); },
  };
}
