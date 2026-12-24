import { spawn } from "node:child_process";

export class HyperRattleError extends Error {
  readonly code: string;
  readonly hint: string | undefined;

  constructor(code: string, message: string, hint?: string) {
    super(message);
    this.name = "HyperRattleError";
    this.code = code;
    this.hint = hint;
  }
}

export interface BinaryOptions {
  /** Path of the `hyperframes` executable; default: `HYPERFRAMES_BIN`, then `PATH`. */
  binary?: string;
  cwd?: string;
  env?: NodeJS.ProcessEnv;
}

export interface RunOptions extends BinaryOptions {
  signal?: AbortSignal;
}

export function resolveBinary(options: BinaryOptions): string {
  return options.binary || (options.env ?? process.env)["HYPERFRAMES_BIN"] || "hyperframes";
}

export function spawnError(binary: string, error: Error): HyperRattleError {
  const code = (error as NodeJS.ErrnoException).code;
  return code === "ENOENT" || code === "EACCES"
    ? new HyperRattleError(
        "binary-not-found",
        `cannot run \`${binary}\`: ${error.message}`,
        "Install the hyperframes CLI on PATH, set HYPERFRAMES_BIN, or pass the `binary` option",
      )
    : new HyperRattleError("spawn-failed", error.message);
}

export function errorFromPayload(value: unknown): HyperRattleError | undefined {
  const error = (value as { error?: { code?: unknown; message?: unknown; hint?: unknown } } | null)?.error;
  if (!error || typeof error.code !== "string") return undefined;
  return new HyperRattleError(
    error.code,
    String(error.message ?? error.code),
    typeof error.hint === "string" ? error.hint : undefined,
  );
}

/**
 * Runs `hyperframes --json <args>` and returns the payload. A payload without `error` is a
 * result even when the exit code is 1: that is how `check` reports a negative verdict.
 */
export function runCli<T>(args: readonly string[], options: RunOptions = {}): Promise<T> {
  const { signal } = options;
  const binary = resolveBinary(options);
  return new Promise<T>((resolve, reject) => {
    signal?.throwIfAborted();
    const child = spawn(binary, ["--json", ...args], {
      cwd: options.cwd,
      env: options.env,
      stdio: ["ignore", "pipe", "pipe"],
    });
    const stdout: Buffer[] = [];
    let stderr = "";
    const onAbort = () => {
      child.kill("SIGKILL");
      reject(signal?.reason);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    child.stdout.on("data", (chunk: Buffer) => stdout.push(chunk));
    child.stderr.on("data", (chunk: Buffer) => {
      stderr = (stderr + chunk.toString()).slice(-4096);
    });
    child.on("error", (error) => {
      signal?.removeEventListener("abort", onAbort);
      reject(spawnError(binary, error));
    });
    child.on("close", (exitCode, killedBy) => {
      signal?.removeEventListener("abort", onAbort);
      let payload: unknown;
      try {
        payload = JSON.parse(Buffer.concat(stdout).toString("utf8"));
      } catch {
        payload = undefined;
      }
      const failure = errorFromPayload(payload);
      if (failure) return reject(failure);
      if (payload && typeof payload === "object" && (exitCode === 0 || exitCode === 1)) {
        return resolve(payload as T);
      }
      reject(
        new HyperRattleError(
          "invalid-output",
          `\`${binary}\` ${killedBy ? `was killed by ${killedBy}` : `exited with ${exitCode}`} without a JSON result${stderr ? `: ${stderr.trim()}` : ""}`,
        ),
      );
    });
  });
}
