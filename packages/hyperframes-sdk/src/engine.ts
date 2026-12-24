import { randomUUID } from "node:crypto";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { runCli, type RunOptions } from "./process.ts";
import type * as T from "./types.ts";

/** A project directory or .html file, or HTML text whose relative assets resolve against `baseDir`. */
export type CompositionInput = string | { html: string; baseDir?: string };

async function withPath<R>(
  input: CompositionInput,
  options: RunOptions,
  use: (path: string) => Promise<R>,
): Promise<R> {
  if (typeof input === "string") return use(input);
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
    return { info, timeline };
  });
}

export function lintComposition(input: CompositionInput, options: RunOptions = {}): Promise<T.LintReport> {
  return withPath(input, options, (path) => runCli<T.LintReport>(["check", "--", path], options));
}

/** Without `output` the CLI picks the file, which for HTML text without `baseDir` would be deleted. */
export function renderComposition(
  input: CompositionInput,
  options: T.RenderOptions & RunOptions = {},
): Promise<T.RenderResult> {
  const { output, format, time, start, end, fps, scale, quality, backend } = options;
  return withPath(input, options, (path) =>
    runCli<T.RenderResult>(
      ["render", ...flags({ output, format, time, start, end, fps, scale, quality, backend }), "--", path],
      options,
    ),
  );
}

export function snapshotComposition(
  input: CompositionInput,
  options: T.SnapshotOptions & RunOptions = {},
): Promise<T.SnapshotResult> {
  const { at, count, contactSheet, scale, quality, backend } = options;
  // The default out dir is inside the project, which is temporary for bare HTML text.
  const outDir =
    options.outDir ?? (typeof input !== "string" && input.baseDir === undefined ? "snapshots" : undefined);
  return withPath(input, options, (path) =>
    runCli<T.SnapshotResult>(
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
    ),
  );
}
