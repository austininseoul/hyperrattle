import assert from "node:assert/strict";
import { test } from "node:test";
import {
  CANVAS_DIMENSIONS,
  elementAttributes,
  normalizeResolutionFlag,
  readClipTiming,
  writeClipTiming,
} from "../src/index.ts";

test("resolution flags", () => {
  assert.equal(normalizeResolutionFlag("4K"), "landscape-4k");
  assert.equal(normalizeResolutionFlag("portrait-1080p"), "portrait");
  assert.equal(normalizeResolutionFlag(""), undefined);
  assert.equal(normalizeResolutionFlag("8k"), undefined);
  assert.deepEqual(CANVAS_DIMENSIONS["landscape-480p"], { width: 854, height: 480 });
});

test("timing edits leave all other bytes unchanged", () => {
  const head = `<!-- <div id="a" data-start="9"> -->\r\n<script>'<div id="a">'</script>\n<div  data-x="a>b" id='a' `;
  const html = `${head}data-start='1' data-end="4" data-layer=2 >t</div><div id="b" data-start="1"></div>`;
  const element = elementAttributes(html, "a");
  assert.equal(readClipTiming(element).duration, 3);
  writeClipTiming(element, { start: 2 });
  assert.equal(
    element.html,
    `${head}data-start='2' data-duration="3" data-track-index="2" >t</div><div id="b" data-start="1"></div>`,
  );
  assert.throws(() => elementAttributes(html, "nope"), { code: "element-not-found" });
});

test("values are escaped and self-closing tags stay valid", () => {
  const element = elementAttributes(`<img id="i" />`, "i");
  element.setAttribute("alt", `a"&<`);
  assert.equal(element.html, `<img id="i" alt="a&quot;&amp;<" />`);
  assert.equal(element.getAttribute("alt"), `a"&<`);
});
