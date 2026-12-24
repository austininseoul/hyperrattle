import { randomUUID } from "node:crypto";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { checkCwd, runCli, type RunOptions } from "./process.ts";
import type * as T from "./types.ts";

/** A project directory or .html file, or HTML text whose relative assets resolve against `baseDir`. */
export type CompositionInput = string | { html: string; baseDir?: string };

async function withPath<R>(
  input: CompositionInput,
  options: RunOptions,
  use: (path: string) => Promise<R>,
): Promise<R> {
  if (typeof input === "string") return use(input);
  checkCwd(options);
  // The CLI reads files only; assets resolve next to the file.
  const temporary = input.baseDir === undefined ? await mkdtemp(join(tmpdir(), "hyperframes-")) : undefined;
  const path = temporary
    ? join(temporary, "index.html")
    : resolve(options.cwd ?? ".", input.baseDir ?? ".", `.hyperframes-${randomUUID()}.html`);
  try {
    await writeFile(path, input.html);
    return await use(path);
  } finally {
    await rm(temporary ?? path, { recursive: true, force: true });
  }
}

function flags(values: Record<string, string | number | undefined>): string[] {
  return Object.entries(values)
    .filter(([, value]) => value !== undefined)
    .map(([name, value]) => `--${name}=${value}`);
}

export function parseComposition(input: CompositionInput, options: RunOptions = {}): Promise<T.Composition> {
  return withPath(input, options, async (path) => {
    const info = await runCli<T.CompositionInfo>(["info", "--", path], options);
    const timeline = await runCli<T.Timeline>(["timeline", "--", path], options);
    return { info: typeof input === "string" ? info : { ...info, path: null }, timeline };
  });
}

export function lintComposition(input: CompositionInput, options: RunOptions = {}): Promise<T.LintReport> {
  return withPath(input, options, async (path) => {
    const report = await runCli<T.LintReport>(["check", "--", path], options);
    return typeof input === "string" ? report : { ...report, path: null };
  });
}

const EXTENSIONS: Record<T.RenderFormat, string> = {
  h264: "mp4",
  hevc: "mp4",
  av1: "mp4",
  prores: "mov",
  webm: "webm",
  gif: "gif",
  exr: "exr",
  png: "png",
  jpeg: "jpg",
  lottie: "lottie",
};

/** The CLI prints paths relative to its own working directory, which `cwd` may have changed. */
function fromCwd(path: string, { cwd }: RunOptions): string {
  return cwd === undefined ? path : resolve(cwd, path);
}

/**
 * Without `output` the file goes next to the project. HTML text gets a new file in `renders/`
 * under `baseDir`, or under `cwd` without one, because its own file is temporary.
 */
export function renderComposition(
  input: CompositionInput,
  options: T.RenderOptions & RunOptions = {},
): Promise<T.RenderResult> {
  const { format, time, start, end, fps, scale, quality, backend } = options;
  let { output } = options;
  if (output === undefined && typeof input !== "string") {
    const name = `composition-${randomUUID()}.${EXTENSIONS[format ?? "h264"] ?? format}`;
    output = resolve(options.cwd ?? ".", input.baseDir ?? ".", "renders", name);
  }
  return withPath(input, options, async (path) => {
    const result = await runCli<T.RenderResult>(
      ["render", ...flags({ output, format, time, start, end, fps, scale, quality, backend }), "--", path],
      options,
    );
    return { ...result, output: fromCwd(result.output, options) };
  });
}

export function snapshotComposition(
  input: CompositionInput,
  options: T.SnapshotOptions & RunOptions = {},
): Promise<T.SnapshotResult> {
  const { at, count, contactSheet, scale, quality, backend } = options;
  // The default out dir is inside the project, which is temporary for bare HTML text.
  const outDir =
    options.outDir ?? (typeof input !== "string" && input.baseDir === undefined ? "snapshots" : undefined);
  return withPath(input, options, async (path) => {
    const result = await runCli<T.SnapshotResult>(
      [
        "snapshot",
        ...flags({
          at: at?.join(","),
          count,
          "contact-sheet": contactSheet,
          "out-dir": outDir,
          scale,
          quality,
          backend,
        }),
        "--",
        path,
      ],
      options,
    );
    return {
      ...result,
      outDir: fromCwd(result.outDir, options),
      frames: result.frames.map((frame) => ({ ...frame, path: fromCwd(frame.path, options) })),
      contactSheet: { ...result.contactSheet, path: fromCwd(result.contactSheet.path, options) },
    };
  });
}
