// Prints a digest of one rendered frame; build-wasm.sh compares it before and after wasm-opt.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const dir = resolve(process.argv[2]);
const { initSync, HyperRattleWasmSession } = await import(pathToFileURL(`${dir}/hyperframes_wasm.js`).href);
initSync({ module: readFileSync(`${dir}/hyperframes_wasm_bg.wasm`) });
const session = new HyperRattleWasmSession(`<div data-composition-id="smoke" data-width="160" data-height="90" data-duration="1" data-fps="30" style="background:#102030">
<div id="a" data-start="0" data-duration="1" style="left:20px;top:20px;width:60px;height:40px;background:#e05030;border-radius:8px"></div>
<div id="b" data-kind="text" data-start="0" data-duration="1" style="left:10px;top:10px;width:140px;height:40px;color:#fff;font-size:24px">Smoke</div></div>`);
const elements = JSON.parse(session.getDocumentJson()).elements.length;
const pixels = session.renderFrameRgba(0.5, 1, false);
console.log(elements, session.lastFrameWidth, session.lastFrameHeight, createHash("sha256").update(pixels).digest("hex"));
