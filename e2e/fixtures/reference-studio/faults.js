/**
 * E2E reference double - not HyperRattle. It checks the E2E suite, never the product.
 *
 * Every fault breaks one behaviour; `test` is the number that starts the title of the spec test that
 * must catch it. Shared by the pages (browser) and selftest.mjs (Node).
 */
export const FAULTS = {
  "blank-canvas": { test: 1, breaks: "viewport is one flat colour" },
  "console-error": { test: 1, breaks: "console.error on load" },
  "wrong-dimensions": { test: 2, breaks: "canvas is 1280x720 for every demo" },
  "demo-static": { test: 2, breaks: "every demo shows the first demo's picture" },
  "scrub-static": { test: 3, breaks: "picture stays at 0 s, timecode moves" },
  "timecode-frozen": { test: 3, breaks: "timecode stays at 0, picture moves" },
  "html-loses-timing": { test: 4, breaks: "a move strips data-start/duration/track-index" },
  "drag-no-html": { test: 4, breaks: "a move changes the picture, not the HTML" },
  "drag-wrong-way": { test: 4, breaks: "a drag to the right moves the layer 3 px left" },
  "inspector-wrong-layer": { test: 4, breaks: "inspector X moves a layer that is not selected" },
  "search-unfiltered": { test: 5, breaks: "effect search returns everything" },
  "effect-noop": { test: 5, breaks: "clicking an effect does nothing" },
  "graph-no-handles": { test: 6, breaks: "graph has a curve but no keyframe handles" },
  "graph-count-only": { test: 6, breaks: "graph SVG states a keyframe count but has no handles" },
  "export-bad-png": { test: 7, breaks: "PNG download is not a PNG" },
  "export-bad-mp4": { test: 7, breaks: "MP4 download has an ftyp box and no video" },
  "export-unrelated-png": { test: 7, breaks: "PNG is a valid picture of something else" },
  "export-random-mp4": { test: 7, breaks: "MP4 boxes hold random bytes" },
  "export-via-server": { test: 7, breaks: "exports are POSTed to a server first" },
  "export-via-get": { test: 7, breaks: "exports ask a server with GET render.php" },
  "export-via-websocket": { test: 7, breaks: "exports use a WebSocket that is open since page load" },
  "player-ignores-seek": { test: 8, breaks: "player.seek() does nothing" },
  "player-seek-drifts": { test: 8, breaks: "seeking to the same time again gives another picture" },
  "player-pause-ignored": { test: 8, breaks: "player.pause() reports paused but keeps playing" },
};

/** Active fault name (`?fault=` or the global that selftest.mjs injects), or null. */
export function activeFault() {
  const name = new URLSearchParams(location.search).get("fault") ?? window.__FAULT__ ?? null;
  if (name !== null && !Object.hasOwn(FAULTS, name)) throw new Error(`unknown fault "${name}"`);
  return name;
}
