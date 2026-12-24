/**
 * What the E2E suite expects from `web-studio`. Each control is found by the first VISIBLE match, in
 * order: the `data-testid` (the stable contract; web-studio should set it), then a semantic fallback
 * by ARIA role, label or text.
 *
 * Engine ready: `window.__HYPERRATTLE_READY__ === true` or an element with `data-engine-status="ready"`.
 * Engine failed: `data-engine-status="error"`.
 * Demo labels: "Launch Intro", "3D Ray-Traced Cards", "Social Vertical".
 * Timecode text: any of `1.25s`, `00:01.25`, `00:00:01:07` (HH:MM:SS:FF); see `parseTimecode`.
 *
 * Canvas: the studio opens at a drawn frame. A demo may be blank at 0 s, but not in mid-clip, and its
 * picture changes between the two. The same time always gives the same pixels. The canvas box shows the
 * whole composition. Several canvases may take turns if only the current one is visible.
 * Toggles: a second click closes the panel. An open HTML drawer leaves the other controls usable. A
 * collapsed panel is not visible to Playwright (`display: none`, not a clipped or zero-height parent).
 * Position edits write inline px styles: `left`/`top`, `transform`, `translate`, or upstream's
 * `--hf-studio-offset-x/y` with `data-hf-studio-path-offset`. A drag moves the layer with the pointer, to
 * within a third of the distance (room for snapping). Inspector X shows a number, with or without `px`,
 * edits the selected layer, and shows the new value after the edit.
 * Layer rows name their element: `data-element-id`, `data-layer-id` or a line of text equal to its `id`.
 *
 * Exports start a browser download from a blob: or data: URL. Meanwhile the page may only GET static
 * assets (ASSET), and may neither open a WebSocket nor send on one that is open.
 * PNG: the picture on the canvas; selection outlines may be missing. MP4: a video at a preview size of the
 * selected composition; the test host decodes it with `ffprobe` and `ffmpeg`, which must be in PATH.
 *
 * Player page: `player.html` holds a `<hyperframes-player>` with a <canvas> in its light or shadow DOM,
 * `.seek(seconds)`, `.play()`, `.pause()`, `.currentTime` (seconds) and `.paused`.
 */
export const DEMOS = ["Launch Intro", "3D Ray-Traced Cards", "Social Vertical"];

/** Paths that a page may fetch lazily during an export, such as an encoder's code. */
export const ASSET = /\.(js|mjs|css|wasm|data|json|map|wgsl|glsl|woff2?|ttf|otf|png|jpe?g|webp|gif|svg|ico|mp3|wav|ogg)$/i;

export const CONTROLS = {
  canvas: ['[data-testid="viewport-canvas"]', "#viewport canvas", "main canvas", "canvas"],
  demoSelect: ['[data-testid="demo-select"]', 'select[aria-label*="demo" i]', 'select[aria-label*="composition" i]'],
  timecode: ['[data-testid="timecode"]', '[aria-label*="timecode" i]', "#timecode", ".timecode"],
  /** `<input type=range>` in seconds or 0..max, or a role=slider / div scrubbed by pointer: the track
   * itself, or a thumb whose nearest ancestor of 64 px or wider is the track. The track spans the clip. */
  scrubber: ['[data-testid="timeline-scrubber"]', 'input[type="range"][aria-label*="time" i]', '[role="slider"][aria-label*="time" i]', '[role="slider"][aria-label*="playhead" i]'],
  /** Starts playback, and pauses it. */
  play: ['[data-testid="play-toggle"]', 'role=button[name=/^(play|pause)\\b/i]'],
  htmlToggle: ['[data-testid="html-drawer-toggle"]', 'role=button[name=/html/i]'],
  /** Text of the live HTML: a textarea/input value, or textContent. */
  htmlSource: ['[data-testid="html-source"]', 'textarea[aria-label*="html" i]', '[data-testid="html-drawer"] textarea', '[data-testid="html-drawer"] pre', ".cm-content", "#html-drawer pre"],
  layer: ['[data-testid="layer-row"]', '[role="treeitem"]', '[role="listitem"][data-element-id]', "[data-layer-id]"],
  inspectorX: ['[data-testid="inspector-x"]', 'input[aria-label="X" i]', 'input[aria-label*="position x" i]', 'input[name="x"]'],
  effectsTab: ['[data-testid="effects-tab"]', 'role=tab[name=/effects/i]', 'role=button[name=/effects/i]'],
  effectsSearch: ['[data-testid="effects-search"]', 'input[type="search"][placeholder*="effect" i]', 'input[placeholder*="effect" i]', 'input[aria-label*="effect" i]'],
  effectResult: ['[data-testid="effect-item"]', "[data-effect-id]"],
  graphToggle: ['[data-testid="graph-editor-toggle"]', 'role=button[name=/graph/i]'],
  /** A <canvas> or <svg>. */
  graphSurface: ['[data-testid="graph-canvas"]', '[data-testid="graph-editor"] canvas', '[data-testid="graph-editor"] svg', "#graph-editor canvas", "#graph-editor svg"],
  /** Handles as DOM/SVG nodes. A canvas-only editor states the count in `data-keyframe-count` on graphSurface. */
  graphHandle: ['[data-testid="keyframe-handle"]', '[data-testid="graph-editor"] circle', "#graph-editor circle"],
  exportMenu: ['[data-testid="export-menu"]', 'role=button[name=/^export$/i]'],
  exportPng: ['[data-testid="export-png"]', 'role=button[name=/png/i]', 'role=menuitem[name=/png/i]'],
  exportMp4: ['[data-testid="export-mp4"]', 'role=button[name=/mp4/i]', 'role=menuitem[name=/mp4/i]'],
  themeToggle: ['[data-testid="theme-toggle"]', 'role=button[name=/theme|light/i]'],
};

/** First visible match for a control, or null. The locator looks for the visible one again on every use. */
export async function find(page, name) {
  for (const selector of CONTROLS[name]) {
    const visible = page.locator(selector).filter({ visible: true });
    if (await visible.count()) return visible.first();
  }
  return null;
}

/** Waits for a control; the error names the control and every selector that was tried. */
export async function control(page, name, timeout = 10_000) {
  const deadline = Date.now() + timeout;
  for (;;) {
    const hit = await find(page, name);
    if (hit) return hit;
    if (Date.now() > deadline) {
      throw new Error(`web-studio control "${name}" not visible. Tried: ${CONTROLS[name].join(" | ")}`);
    }
    await page.waitForTimeout(100);
  }
}

/** Seconds from `1.25s`, `1.25`, `MM:SS.cc`, or `HH:MM:SS:FF` / `HH:MM:SS;FF` at `fps`. NaN if none. */
export function parseTimecode(text, fps = 30) {
  let m = /(\d+):(\d{2}):(\d{2})[:;](\d{2})/.exec(text);
  if (m) return +m[1] * 3600 + +m[2] * 60 + +m[3] + +m[4] / fps;
  m = /(?:(\d+):)?(\d{1,2}):(\d{2}(?:\.\d+)?)/.exec(text);
  if (m) return +(m[1] ?? 0) * 3600 + +m[2] * 60 + +m[3];
  m = /(\d+(?:\.\d+)?)\s*s?\b/.exec(text);
  return m ? +m[1] : NaN;
}
