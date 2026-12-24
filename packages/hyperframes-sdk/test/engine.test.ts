import assert from "node:assert/strict";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  createRenderJob,
  executeRenderJob,
  HyperRattleSession,
  lintComposition,
  parseComposition,
  renderComposition,
  snapshotComposition,
} from "../src/index.ts";

const binary = fileURLToPath(new URL("./fake.mjs", import.meta.url));

test("a negative check verdict is a result; an error object is thrown", async () => {
  const dir = await mkdtemp(join(tmpdir(), "sdk-"));
  assert.equal((await lintComposition({ html: "<p>", baseDir: dir }, { binary })).errorCount, 1);
  assert.deepEqual(await readdir(dir), []);
  await rm(dir, { recursive: true });
  await assert.rejects(parseComposition(".", { binary }), { code: "not-found", hint: "look" });
  await assert.rejects(parseComposition(".", { binary: "/nonexistent" }), { code: "binary-not-found" });
});

test("large stdout, arguments, abort and render jobs", async () => {
  const result = (await renderComposition("-dir; $x", { binary, output: "a b.mp4" })) as unknown as {
    argv: string[];
    big: string;
  };
  assert.equal(result.big.length, 3_000_000);
  assert.deepEqual(result.argv, ["--json", "render", "--output=a b.mp4", "--", "-dir; $x"]);
  await assert.rejects(snapshotComposition(".", { binary, signal: AbortSignal.timeout(100) }), {
    name: "TimeoutError",
  });
  const job = createRenderJob({ fps: { num: 30, den: 1 }, quality: "high" });
  const realBinary = process.env["HYPERFRAMES_BIN"];
  process.env["HYPERFRAMES_BIN"] = binary;
  await executeRenderJob(job, ".", "o.mp4");
  // `bun test` runs every file in one process, and real.test.ts reads the variable.
  if (realBinary === undefined) delete process.env["HYPERFRAMES_BIN"];
  else process.env["HYPERFRAMES_BIN"] = realBinary;
  assert.equal(job.status, "complete");
});

test("session: concurrency, errors, large lines, close and early exit", async () => {
  const session = await HyperRattleSession.open(".", { binary });
  const [html, patch] = await Promise.all([session.html(), session.patch({ op: "set_text" })]);
  assert.equal(html, "é".repeat(2_000_000));
  assert.deepEqual((patch as unknown as { args: unknown }).args, { ops: [{ op: "set_text" }] });
  await assert.rejects(session.undo(), { code: "nothing-to-undo", hint: "h" });
  await assert.rejects(session.callTool("hang", {}, { signal: AbortSignal.timeout(50) }), { name: "TimeoutError" });
  const hanging = assert.rejects(session.callTool("hang"), { code: "session-closed" });
  await session.close();
  await hanging;
  await assert.rejects(session.html(), { code: "session-closed" });

  const crashing = await HyperRattleSession.open(".", { binary });
  await Promise.all([
    assert.rejects(crashing.callTool("hang"), { code: "mcp-exited" }),
    assert.rejects(crashing.redo(), { code: "mcp-exited" }),
  ]);
  await crashing[Symbol.asyncDispose]();
});

test("session: an abort cancels its own request and drops the late response", async () => {
  const session = await HyperRattleSession.open(".", { binary });
  try {
    const controller = new AbortController();
    const hanging = session.callTool("hang", {}, { signal: controller.signal });
    controller.abort();
    await assert.rejects(hanging, { name: "AbortError" });
    assert.deepEqual((await session.callTool("cancelled")).data, { cancelled: [true] });
  } finally {
    await session.close();
  }
});

test("session: paths resolve against cwd, which is also a default write root", async () => {
  const cwd = await mkdtemp(join(tmpdir(), "sdk-"));
  const session = await HyperRattleSession.open("video/index.html", { binary, cwd });
  try {
    const sent = async (call: Promise<unknown>) => ((await call) as { args: Record<string, unknown> }).args;
    assert.equal((await sent(session.render({ output: "video/out.mp4" })))["output_path"], join(cwd, "video/out.mp4"));
    const { data } = await session.snapshot({ output_path: "a.png" });
    assert.equal((data as unknown as { args: Record<string, unknown> }).args["output_path"], join(cwd, "a.png"));
    const { argv } = (await session.callTool<{ argv: string[] }>("argv")).data;
    const video = join(cwd, "video");
    assert.deepEqual(argv, ["mcp", `--read-root=${video}`, `--write-root=${video}`, `--write-root=${cwd}`]);
  } finally {
    await session.close();
    await rm(cwd, { recursive: true });
  }
});

test("HTML text renders to a file outside its temporary directory", async () => {
  const outputOf = async (input: Parameters<typeof renderComposition>[0]) => {
    const { argv } = (await renderComposition(input, { binary, format: "prores" })) as unknown as { argv: string[] };
    return argv.find((a) => a.startsWith("--output="))?.slice("--output=".length) ?? "";
  };
  const uuid = /composition-[0-9a-f-]{36}\.mov$/;
  const bare = await outputOf({ html: "<p>" });
  assert.match(bare, uuid);
  assert.ok(bare.startsWith(resolve("renders")));
  const based = await outputOf({ html: "<p>", baseDir: tmpdir() });
  assert.match(based, uuid);
  assert.ok(based.startsWith(join(tmpdir(), "renders")));
});

test("a missing cwd is not a missing binary", async () => {
  const options = { binary, cwd: "/nonexistent" };
  await assert.rejects(lintComposition(".", options), { code: "invalid-cwd" });
  await assert.rejects(lintComposition({ html: "", baseDir: "x" }, options), { code: "invalid-cwd" });
  await assert.rejects(HyperRattleSession.open(".", options), { code: "invalid-cwd" });
});
