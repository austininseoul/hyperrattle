/// <reference lib="esnext.disposable" preserve="true" />
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { statSync } from "node:fs";
import { dirname, resolve } from "node:path";
import {
  checkCwd,
  errorFromPayload,
  HyperRattleError,
  resolveBinary,
  spawnError,
  type AbortSignalLike,
  type BinaryOptions,
} from "./process.ts";
import type * as T from "./types.ts";

export interface SessionOptions extends BinaryOptions {
  /** Directories the server may read; default: the project's directory. */
  readRoots?: string[];
  /** Directories the server may write; default: the project's directory and `cwd`. */
  writeRoots?: string[];
  studioWs?: string;
  signal?: AbortSignalLike;
}

export interface CallOptions {
  /**
   * Aborting rejects the call at once and asks the server to stop. The server may have finished
   * already: an aborted edit can be applied, and an aborted render can have written its file.
   * Read `html()` before you repeat an edit. The session stays usable.
   */
  signal?: AbortSignalLike;
}

export interface ToolResult<T> {
  data: T;
  images: { data: string; mimeType: string }[];
}

interface Content {
  type: string;
  text?: string;
  data?: string;
  mimeType?: string;
}

interface Pending {
  resolve: (result: unknown) => void;
  reject: (error: unknown) => void;
}

const CLOSE_GRACE_MS = 2000;

/**
 * A stateful editing session over one project, backed by a `hyperframes mcp` child process.
 * `open`, `snapshot` and `render` resolve relative paths against `cwd`, not against the project.
 */
export class HyperRattleSession {
  #child: ChildProcessWithoutNullStreams;
  #pending = new Map<number, Pending>();
  #nextId = 1;
  #dead: HyperRattleError | undefined;
  #exited: Promise<void>;
  #cwd: string;

  private constructor(project: string, options: SessionOptions) {
    checkCwd(options);
    const cwd = resolve(options.cwd ?? ".");
    this.#cwd = cwd;
    const path = resolve(cwd, project);
    const root = statSync(path, { throwIfNoEntry: false })?.isDirectory() ? path : dirname(path);
    const binary = resolveBinary(options);
    const args = ["mcp"];
    for (const dir of options.readRoots ?? [root]) args.push(`--read-root=${resolve(cwd, dir)}`);
    for (const dir of options.writeRoots ?? new Set([root, cwd])) args.push(`--write-root=${resolve(cwd, dir)}`);
    if (options.studioWs) args.push(`--studio-ws=${options.studioWs}`);

    const child = spawn(binary, args, { cwd, env: options.env, stdio: ["pipe", "pipe", "pipe"] });
    this.#child = child;
    let stderr = "";
    let parts: string[] = [];
    child.stdout.setEncoding("utf8").on("data", (chunk: string) => {
      // Lines can be megabytes (images): join only once a newline has arrived.
      if (!chunk.includes("\n")) return void parts.push(chunk);
      const lines = (parts.join("") + chunk).split("\n");
      parts = [lines.pop() ?? ""];
      for (const line of lines) this.#receive(line);
    });
    child.stderr.setEncoding("utf8").on("data", (chunk: string) => {
      stderr = (stderr + chunk).slice(-4096);
    });
    // EPIPE after an early exit; the exit handler reports it.
    child.stdin.on("error", () => {});
    this.#exited = new Promise((done) => {
      child.on("error", (error) => {
        this.#fail(spawnError(binary, error));
        done();
      });
      child.on("close", (code, signal) => {
        const detail = stderr.trim();
        this.#fail(
          new HyperRattleError(
            "mcp-exited",
            `\`${binary} mcp\` exited (${signal ?? code})${detail ? `: ${detail}` : ""}`,
          ),
        );
        done();
      });
    });
  }

  static async open(project: string, options: SessionOptions = {}): Promise<HyperRattleSession> {
    options.signal?.throwIfAborted();
    const session = new HyperRattleSession(project, options);
    try {
      await session.#request(
        "initialize",
        {
          protocolVersion: "2024-11-05",
          capabilities: {},
          clientInfo: { name: "hyperframes-sdk", version: "0.1.0" },
        },
        options,
      );
      session.#send({ method: "notifications/initialized" });
      await session.open(project, options);
    } catch (error) {
      await session.close();
      throw error;
    }
    return session;
  }

  #send(message: object): void {
    this.#child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
  }

  #receive(line: string): void {
    let message: { id?: unknown; method?: unknown; result?: unknown; error?: { code: number; message: string } };
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    if (typeof message?.id !== "number" || message.method !== undefined) return;
    const pending = this.#pending.get(message.id);
    if (!pending) return;
    this.#pending.delete(message.id);
    if (message.error) {
      pending.reject(new HyperRattleError(`rpc${message.error.code}`, message.error.message));
    } else pending.resolve(message.result);
  }

  #fail(error: HyperRattleError): void {
    this.#dead ??= error;
    for (const pending of this.#pending.values()) pending.reject(this.#dead);
    this.#pending.clear();
  }

  #request(method: string, params: object, { signal }: CallOptions = {}): Promise<unknown> {
    return new Promise((done, fail) => {
      if (this.#dead) return fail(this.#dead);
      signal?.throwIfAborted();
      const id = this.#nextId++;
      const onAbort = () => {
        // A response that still arrives finds no pending entry and is dropped.
        this.#pending.delete(id);
        // MCP forbids cancelling `initialize`; an aborted `open` closes the session instead.
        if (method !== "initialize") {
          this.#send({ method: "notifications/cancelled", params: { requestId: id } });
        }
        fail(signal?.reason);
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      const settled = () => signal?.removeEventListener("abort", onAbort);
      this.#pending.set(id, {
        resolve: (result) => (settled(), done(result)),
        reject: (error) => (settled(), fail(error)),
      });
      this.#send({ id, method, params });
    });
  }

  /** Calls any MCP tool, including the engine's own. Give absolute paths in `args`: the server resolves relative ones against its roots. */
  async callTool<R>(name: string, args: object = {}, options: CallOptions = {}): Promise<ToolResult<R>> {
    const result = (await this.#request("tools/call", { name, arguments: args }, options)) as {
      content?: Content[];
      isError?: boolean;
    };
    const content = result.content ?? [];
    const text = content.find((c) => c.type === "text")?.text ?? "";
    let data: unknown = text;
    try {
      data = JSON.parse(text);
    } catch {
      // Plain-text tool output stays a string.
    }
    if (result.isError) {
      throw errorFromPayload(data) ?? new HyperRattleError("tool-failed", text || `${name} failed`);
    }
    const images = content
      .filter((c) => c.type === "image")
      .map((c) => ({ data: c.data ?? "", mimeType: c.mimeType ?? "" }));
    return { data: data as R, images };
  }

  async #data<R>(name: string, args: object = {}, options?: CallOptions): Promise<R> {
    return (await this.callTool<R>(name, args, options)).data;
  }

  async open(path: string, options?: CallOptions): Promise<void> {
    await this.#data("hf_open_html", { path: resolve(this.#cwd, path) }, options);
  }

  async html(options?: CallOptions): Promise<string> {
    const data = await this.#data<string | { html: string }>("hf_get_html", {}, options);
    return typeof data === "string" ? data : data.html;
  }

  patch(ops: object | object[], options?: CallOptions): Promise<T.Change> {
    return this.#data("hf_patch_html", { ops: Array.isArray(ops) ? ops : [ops] }, options);
  }

  lint(options?: CallOptions): Promise<T.LintReport> {
    return this.#data("hf_lint", {}, options);
  }

  timeline(options?: CallOptions): Promise<T.Timeline> {
    return this.#data("hf_timeline", {}, options);
  }

  snapshot(
    { output_path, ...request }: {
      time?: number;
      times?: number[];
      count?: number;
      scale?: number;
      max_side?: number;
      output_path?: string;
    } = {},
    options?: CallOptions,
  ): Promise<ToolResult<T.SessionSnapshot>> {
    const output = output_path === undefined ? {} : { output_path: resolve(this.#cwd, output_path) };
    return this.callTool("hf_snapshot", { ...request, ...output }, options);
  }

  render(
    { output, ...request }: T.RenderOptions & { output: string },
    options?: CallOptions,
  ): Promise<T.RenderResult> {
    return this.#data("hf_render_video", { output_path: resolve(this.#cwd, output), ...request }, options);
  }

  addBlock(
    block: string,
    request: { start?: number; duration?: number; track?: number; text?: string } = {},
    options?: CallOptions,
  ): Promise<T.AddedBlock> {
    return this.#data("hf_add_block", { block, ...request }, options);
  }

  undo(options?: CallOptions): Promise<T.Change> {
    return this.#data("hf_undo", {}, options);
  }

  redo(options?: CallOptions): Promise<T.Change> {
    return this.#data("hf_redo", {}, options);
  }

  /** Rejects pending requests with `session-closed` and waits for the child to exit. */
  async close(): Promise<void> {
    this.#fail(new HyperRattleError("session-closed", "the session is closed"));
    this.#child.stdin.end();
    const timer = setTimeout(() => this.#child.kill("SIGKILL"), CLOSE_GRACE_MS);
    await this.#exited;
    clearTimeout(timer);
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }
}
