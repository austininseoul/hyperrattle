#!/usr/bin/env node
import { createInterface } from "node:readline";
const argv = process.argv.slice(2);
const out = (v) => process.stdout.write(JSON.stringify({ ...v, _meta: { version: "0" } }) + "\n");
if (argv[0] === "mcp") {
  const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n");
  const text = (v, isError) => ({ content: [{ type: "text", text: JSON.stringify(v) }], isError });
  const cancelled = [];
  let hanging;
  createInterface({ input: process.stdin }).on("line", (line) => {
    const { id, method, params } = JSON.parse(line);
    if (method === "notifications/cancelled") {
      cancelled.push(params.requestId === hanging);
      return send(params.requestId, text({ ok: true, late: true }));
    }
    if (id === undefined) return;
    if (method === "initialize") return send(id, {});
    const { name } = params;
    if (name === "hf_get_html") send(id, text({ ok: true, html: "é".repeat(2_000_000) }));
    else if (name === "hf_undo") send(id, text({ ok: false, error: { code: "nothing-to-undo", message: "no", hint: "h" } }, true));
    else if (name === "hf_redo") process.exit(3);
    else if (name === "cancelled") send(id, text({ cancelled }));
    else if (name === "argv") send(id, text({ argv }));
    else if (name === "hang") hanging = id;
    else send(id, text({ ok: true, name, args: params.arguments }));
  });
} else {
  const command = argv[1];
  if (command === "check") {
    out({ ok: false, errorCount: 1, warningCount: 0, infoCount: 0, findings: [], argv });
    process.exitCode = 1;
  } else if (command === "info") {
    out({ ok: false, error: { code: "not-found", message: "missing", hint: "look" } });
    process.exitCode = 1;
  } else if (command === "snapshot") setInterval(() => {}, 1000);
  else out({ ok: true, argv, big: "x".repeat(3_000_000) });
}
