import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { HyperRattleSession, lintComposition, parseComposition } from "../src/index.ts";
import { runCli } from "../src/process.ts";

const skip = process.env["HYPERFRAMES_BIN"] ? false : "set HYPERFRAMES_BIN to run against a real binary";

test("real binary: CLI and MCP session", { skip }, async () => {
  const dir = await mkdtemp(join(tmpdir(), "sdk-real-"));
  try {
    await runCli(["init", "--", dir]);
    assert.equal(typeof (await lintComposition(dir)).errorCount, "number");
    assert.ok((await parseComposition(dir)).info.width > 0);
    const session = await HyperRattleSession.open(dir);
    try {
      const html = await session.html();
      assert.match(html, /<html|<div/);
      assert.ok(Array.isArray((await session.timeline()).tracks));
    } finally {
      await session.close();
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
