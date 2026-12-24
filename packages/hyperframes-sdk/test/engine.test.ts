import assert from "node:assert/strict";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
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
