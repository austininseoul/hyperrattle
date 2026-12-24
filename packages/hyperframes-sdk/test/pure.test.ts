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

test("character references survive a read-modify-write", () => {
  const edit = (raw: string, change: (value: string) => string) => {
    const element = elementAttributes(`<p id=a t="${raw}">`, "a");
    element.setAttribute("t", change(element.getAttribute("t") ?? ""));
    return element.html.slice(`<p id=a t="`.length, -2);
  };
  const append = (value: string) => `${value} x`;
  for (const raw of ["&copy; 2026", "&unknown; &nbsp;&#8212;", "&amp;copy; a", "&lt;b&gt; &#39;&quot;", "&#150;&#xD800;"]) {
    assert.equal(edit(raw, append), `${raw} x`);
  }
  assert.equal(edit("&copy 2026", (v) => v.replace(" ", "")), "&copy;2026");
  assert.equal(edit("?a=1&copy=2", append), "?a=1&amp;copy=2 x");
  assert.equal(edit("a", () => "&copy;"), "&amp;copy;");
  assert.equal(elementAttributes(`<p id=a t="&copy; &yuml; &hellip; &amp;copy;">`, "a").getAttribute("t"), "© ÿ … &copy;");
});

test("only real elements are found", () => {
  const decoys = [
    "<!-->", "<!--->", "<!-- x --!>", "</>", "<!-- <p id=a> -->", "<noscript><p id=a></noscript>",
    "<iframe><p id=a></iframe >", "<? <p id=a>", "<! <p id=a>", "</p id=a>", `</p title=">" id=a>`,
    "<script>'<p id=a>'</script x>", "<title><p id=a></title>", "<p title='<p id=a>'>", "<p title=it's>",
  ];
  for (const decoy of decoys) {
    const element = elementAttributes(`${decoy}<div id=a>`, "a");
    element.setAttribute("x", "1");
    assert.equal(element.html, `${decoy}<div id=a x="1">`);
  }
  assert.throws(() => elementAttributes(`<p title="><div id=a>`, "a"), { code: "element-not-found" });
});

test("edits keep the neighbours of an attribute intact", () => {
  const edit = (html: string, change: (element: ReturnType<typeof elementAttributes>) => void) => {
    const element = elementAttributes(html, "a");
    change(element);
    return element.html;
  };
  for (const name of [`x="1" onload`, "", "a b", "a=b", "a>", "a/b", "a'"]) {
    assert.throws(() => edit("<p id=a>", (e) => e.setAttribute(name, "y")), { code: "invalid-attribute-name" });
  }
  assert.equal(edit("<p id=a>", (e) => e.setAttribute("@click.once", "y")), `<p id=a @click.once="y">`);
  assert.equal(edit(`<p id="a"x="1"y="2">`, (e) => e.removeAttribute("x")), `<p id="a"y="2">`);
  assert.equal(edit(`<p x="1"id="a">`, (e) => e.removeAttribute("x")), `<p id="a">`);
  assert.equal(edit(`<p id=a x="1"/>`, (e) => e.removeAttribute("x")), `<p id=a />`);
  assert.equal(edit("<p id=a x= >", (e) => e.setAttribute("y", "1")), `<p id=a y="1" x= >`);
  assert.equal(edit("<p id=a X = 1 z>", (e) => e.setAttribute("x", "2")), `<p id=a X = "2" z>`);
  assert.equal(edit("<p x id=a>", (e) => e.setAttribute("x", "2")), `<p x="2" id=a>`);
});
