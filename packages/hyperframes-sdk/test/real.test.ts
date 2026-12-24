import assert from "node:assert/strict";
import { mkdtemp, readdir, rm, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  HyperRattleSession,
  lintComposition,
  parseComposition,
  renderComposition,
} from "../src/index.ts";
import { runCli } from "../src/process.ts";

const skip = process.env["HYPERFRAMES_BIN"] ? false : "set HYPERFRAMES_BIN to run against a real binary";

test("real binary: CLI and MCP session", { skip }, async () => {
  const dir = await mkdtemp(join(tmpdir(), "sdk-real-"));
  try {
    await runCli(["init", "--", dir]);
    assert.equal(typeof (await lintComposition(dir)).errorCount, "number");
    assert.ok((await parseComposition(dir)).info.width > 0);
    const session = await HyperRattleSession.open(".", { cwd: dir });
    try {
      const html = await session.html();
      assert.match(html, /<html|<div/);
      assert.ok(Array.isArray((await session.timeline()).tracks));
      await session.render({ output: "session.png", time: 0, scale: 0.25 });
      assert.ok((await stat(join(dir, "session.png"))).size > 0);
      await assert.rejects(session.render({ output: "../outside.png", time: 0 }), { code: "access-denied" });
      const signal = AbortSignal.timeout(20);
      await assert.rejects(session.render({ output: "aborted.mp4", end: 0.2 }, { signal }), { name: "TimeoutError" });
      assert.ok(Array.isArray((await session.timeline()).tracks));
      const before = await readdir(dir);
      assert.ok(!before.includes("aborted.mp4"));
      const rendered = await renderComposition({ html, baseDir: "." }, { cwd: dir, format: "png", scale: 0.25 });
      assert.ok((await stat(rendered.output)).size > 0);
      assert.deepEqual((await readdir(dir)).sort(), [...before, "renders"].sort());
    } finally {
      await session.close();
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
