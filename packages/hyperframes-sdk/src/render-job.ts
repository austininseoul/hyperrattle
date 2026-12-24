// The part of @hyperframes/producer's render job API that the CLI can honour.
import { resolve } from "node:path";
import { renderComposition } from "./engine.ts";
import { HyperRattleError, type AbortSignalLike } from "./process.ts";
import type { RenderFormat, RenderResult } from "./types.ts";

export interface RenderConfig {
  fps: number | { num: number; den: number };
  quality: "draft" | "standard" | "high";
  format?: "mp4" | "webm" | "mov" | "gif";
  entryFile?: string;
}

export interface RenderJob {
  id: string;
  config: RenderConfig;
  status: "queued" | "rendering" | "complete" | "failed" | "cancelled";
  progress: number;
  currentStage: string;
  createdAt: Date;
  completedAt?: Date;
  error?: string;
  warnings: string[];
  result?: RenderResult;
}

export class RenderCancelledError extends Error {
  reason: "user_cancelled" | "timeout" | "aborted";
  constructor(message = "render_cancelled", reason: RenderCancelledError["reason"] = "aborted") {
    super(message);
    this.name = "RenderCancelledError";
    this.reason = reason;
  }
}

const FORMATS: Record<NonNullable<RenderConfig["format"]>, RenderFormat> = {
  mp4: "h264",
  webm: "webm",
  mov: "prores",
  gif: "gif",
};

export function createRenderJob(config: RenderConfig): RenderJob {
  return {
    id: crypto.randomUUID(),
    config,
    status: "queued",
    progress: 0,
    currentStage: "Queued",
    createdAt: new Date(),
    warnings: [],
  };
}

export async function executeRenderJob(
  job: RenderJob,
  projectDir: string,
  outputPath: string,
  onProgress?: (job: RenderJob, message: string) => void | Promise<void>,
  abortSignal?: AbortSignalLike,
): Promise<void> {
  const report = async (status: RenderJob["status"], progress: number, message: string) => {
    Object.assign(job, { status, progress, currentStage: message });
    await onProgress?.(job, message);
  };
  try {
    const { fps, quality, format = "mp4", entryFile } = job.config;
    const target = FORMATS[format];
    if (!target) throw new HyperRattleError("unsupported-format", `cannot render format "${format}"`);
    await report("rendering", 0, "Rendering");
    job.result = await renderComposition(entryFile ? resolve(projectDir, entryFile) : projectDir, {
      output: resolve(outputPath),
      format: target,
      fps: typeof fps === "number" ? fps : fps.num / fps.den,
      quality: quality === "draft" ? "draft" : "full",
      signal: abortSignal,
    });
    job.warnings = job.result.warnings;
    job.completedAt = new Date();
    await report("complete", 100, "Complete");
  } catch (error) {
    if (abortSignal?.aborted) {
      await report("cancelled", job.progress, "Cancelled");
      throw new RenderCancelledError();
    }
    job.error = error instanceof Error ? error.message : String(error);
    await report("failed", job.progress, "Failed");
    throw error;
  }
}
