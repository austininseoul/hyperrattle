import { execFile } from "node:child_process";
import { promisify } from "node:util";

const run = promisify(execFile);
const POLL_MS = 60;
const STABLE_MS = 400;
const pause = () => new Promise((r) => setTimeout(r, POLL_MS));

/**
 * Pixels of a canvas at its backing-store size. `variance` is that of alpha-weighted luma (0..255),
 * `uniqueColors` counts distinct RGB values, `opaqueRatio` is the share of pixels with alpha 255.
 */
export function readCanvas(locator) {
  return locator.evaluate(async (canvas) => {
    if (!(canvas instanceof HTMLCanvasElement)) throw new Error(`expected a <canvas>, got <${canvas.localName}>`);
    const { width, height, data } = await new Promise((resolve, reject) => {
      requestAnimationFrame(() => {
        try {
          const { width, height } = canvas;
          if (!width || !height) return resolve({ width, height, data: new Uint8ClampedArray() });
          const copy = document.createElement("canvas");
          copy.width = width;
          copy.height = height;
          const ctx = copy.getContext("2d", { willReadFrequently: true });
          ctx.drawImage(canvas, 0, 0);
          resolve(ctx.getImageData(0, 0, width, height));
        } catch (e) {
          reject(e);
        }
      });
    });

    const pixels = new Uint32Array(data.buffer);
    const seen = new Uint32Array(1 << 19); // one bit per 24-bit RGB value
    let h1 = 0xdeadbeef ^ width;
    let h2 = 0x41c6ce57 ^ height;
    let uniqueColors = 0;
    let opaque = 0;
    let sum = 0;
    let sumSquares = 0;
    for (let i = 0; i < pixels.length; i++) {
      const p = pixels[i]; // ABGR: x86 and ARM are little-endian
      h1 = Math.imul(h1 ^ p, 2654435761);
      h1 ^= h1 >>> 15;
      h2 = Math.imul(h2 ^ p, 1597334677);
      h2 ^= h2 >>> 13;
      const rgb = p & 0xffffff;
      const bit = 1 << (rgb & 31);
      if (!(seen[rgb >>> 5] & bit)) {
        seen[rgb >>> 5] |= bit;
        uniqueColors++;
      }
      const alpha = p >>> 24;
      if (alpha === 255) opaque++;
      const luma = ((0.2126 * (p & 255) + 0.7152 * ((p >>> 8) & 255) + 0.0722 * ((p >>> 16) & 255)) * alpha) / 255;
      sum += luma;
      sumSquares += luma * luma;
    }
    const n = pixels.length || 1;
    const hex = (h) => (h >>> 0).toString(16).padStart(8, "0");
    return {
      width,
      height,
      hash: hex(h1) + hex(h2),
      variance: Math.max(0, sumSquares / n - (sum / n) ** 2),
      uniqueColors,
      opaqueRatio: opaque / n,
    };
  });
}

const GRID = 16;

/** Mean RGB, over black, of each cell in a 16x16 grid. Takes a canvas locator or handle. */
function readGrid(target) {
  return target.evaluate((canvas, n) => {
    const { width, height } = canvas;
    const copy = new OffscreenCanvas(width, height);
    const ctx = copy.getContext("2d", { willReadFrequently: true });
    ctx.fillRect(0, 0, width, height);
    ctx.drawImage(canvas, 0, 0);
    const { data } = ctx.getImageData(0, 0, width, height);
    const sums = new Array(n * n * 3).fill(0);
    const counts = new Array(n * n).fill(0);
    for (let y = 0, i = 0; y < height; y++) {
      const row = Math.floor((y * n) / height) * n;
      for (let x = 0; x < width; x++, i += 4) {
        const cell = row + Math.floor((x * n) / width);
        counts[cell]++;
        for (let c = 0; c < 3; c++) sums[cell * 3 + c] += data[i + c];
      }
    }
    return sums.map((sum, i) => sum / counts[Math.floor(i / 3)]);
  }, GRID);
}

/** Mean and largest difference (0..255) between two pictures of any size, on a 16x16 grid. */
export async function pictureDistance(a, b) {
  const [gridA, gridB] = [await readGrid(a), await readGrid(b)];
  const distances = gridA.map((v, i) => Math.abs(v - gridB[i]));
  return { mean: distances.reduce((sum, d) => sum + d, 0) / distances.length, max: Math.max(...distances) };
}

/** Decodes the whole video file. `variance` is the largest luma variance of any frame. */
export async function decodeVideo(file) {
  const entries = "stream=width,height,nb_read_frames:format=duration";
  const probe = await run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries", entries, "-of", "json", file]);
  const { streams: [stream], format } = JSON.parse(probe.stdout);
  if (!stream) throw new Error("the file has no video stream");
  const size = GRID * GRID;
  const { stdout: luma } = await run(
    "ffmpeg",
    ["-v", "error", "-i", file, "-map", "0:v:0", "-vf", `scale=${GRID}:${GRID}:flags=area`, "-pix_fmt", "gray", "-f", "rawvideo", "-"],
    { encoding: "buffer", maxBuffer: 1 << 28 },
  );
  let variance = 0;
  for (let at = 0; at + size <= luma.length; at += size) {
    const frame = luma.subarray(at, at + size);
    const mean = frame.reduce((sum, v) => sum + v, 0) / size;
    variance = Math.max(variance, frame.reduce((sum, v) => sum + (v - mean) ** 2, 0) / size);
  }
  return { width: stream.width, height: stream.height, frames: Number(stream.nb_read_frames), duration: Number(format.duration), variance };
}

/** Polls until the canvas differs from `previousHash`; returns the new reading. */
export async function waitForCanvasChange(locator, previousHash, timeout = 10_000) {
  const deadline = Date.now() + timeout;
  for (;;) {
    const reading = await readCanvas(locator);
    if (reading.hash !== previousHash) return reading;
    if (Date.now() > deadline) throw new Error(`canvas did not change within ${timeout} ms (hash ${previousHash})`);
    await pause();
  }
}

/** Polls until the canvas holds the same pixels for 400 ms (at least 3 readings); returns that reading. */
export async function waitForStableCanvas(locator, timeout = 15_000) {
  const deadline = Date.now() + timeout;
  let first = null;
  let since = 0;
  let count = 0;
  for (;;) {
    const reading = await readCanvas(locator);
    if (reading.hash !== first?.hash) {
      first = reading;
      since = Date.now();
      count = 1;
    } else if (++count >= 3 && Date.now() - since >= STABLE_MS) {
      return reading;
    }
    if (Date.now() > deadline) throw new Error(`canvas still changing after ${timeout} ms`);
    await pause();
  }
}

/**
 * Call before `page.goto`. Chromium discards a WebGL canvas's pixels once they are on screen, so an idle
 * canvas would read back as blank. This keeps them; it does not change what the page draws.
 */
export function keepWebglPixels(page) {
  return page.addInitScript(() => {
    const { getContext } = HTMLCanvasElement.prototype;
    HTMLCanvasElement.prototype.getContext = function (type, attributes) {
      return /webgl/.test(type)
        ? getContext.call(this, type, { ...attributes, preserveDrawingBuffer: true })
        : getContext.call(this, type, attributes);
    };
  });
}
