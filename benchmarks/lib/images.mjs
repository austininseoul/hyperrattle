import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { REPO_DIR } from "./suite.mjs";

// Relative to REPO_DIR (ffmpeg's cwd), so no checkout path has to be escaped inside a filtergraph.
const FONT = "assets/fonts/Inter-Medium.ttf";
const CELL_W = 480;
const CELL_H = 270;
const LABEL_H = 28;
export const DIFF_GAIN = 8;

export function ffmpeg(args) {
  const r = spawnSync("ffmpeg", ["-hide_banner", "-nostdin", "-y", "-xerror", ...args], {
    cwd: REPO_DIR,
    encoding: "utf8",
    maxBuffer: 1 << 24,
  });
  if (r.error) throw r.error;
  if (r.status !== 0) throw new Error(`ffmpeg exit ${r.status}: ${r.stderr.trim().slice(-1000)}`);
  return r.stderr;
}

export function pngSize(file) {
  const head = Buffer.alloc(24);
  const fd = fs.openSync(file, "r");
  try {
    fs.readSync(fd, head, 0, 24, 0);
  } finally {
    fs.closeSync(fd);
  }
  if (head.toString("hex", 0, 8) !== "89504e470d0a1a0a") throw new Error(`not a PNG: ${file}`);
  return { width: head.readUInt32BE(16), height: head.readUInt32BE(20) };
}

const sizeText = ({ width, height }) => `${width}x${height}`;

/** Alpha is composited over black so transparent pixels compare by what they look like. */
const flatten = (input, { width, height }, out) =>
  `color=black:s=${width}x${height},format=rgb24[bg${out}];` +
  `[bg${out}][${input}:v]overlay=shortest=1:format=rgb,format=gbrp`;

/**
 * PSNR (dB) and SSIM of two equally sized PNGs. Identical pixels have infinite PSNR, which JSON
 * cannot hold: they are returned as { identical: true, psnrDb: null }.
 */
export function comparePng(a, b) {
  const size = pngSize(a);
  const other = pngSize(b);
  if (size.width !== other.width || size.height !== other.height) {
    throw new Error(`dimension mismatch: ${sizeText(size)} vs ${sizeText(other)}`);
  }
  const log = ffmpeg([
    "-i", path.resolve(a), "-i", path.resolve(b),
    "-filter_complex",
    `${flatten(0, size, "a")},split[a1][a2];${flatten(1, size, "b")},split[b1][b2];[a1][b1]psnr;[a2][b2]ssim`,
    "-f", "null", "-",
  ]);
  const psnr = /PSNR .*average:(inf|[\d.]+)/.exec(log)?.[1];
  const ssim = /SSIM .*All:([\d.]+)/.exec(log)?.[1];
  if (psnr === undefined || ssim === undefined) throw new Error(`no PSNR/SSIM in ffmpeg output for ${a} and ${b}`);
  const identical = psnr === "inf";
  return { identical, psnrDb: identical ? null : Number(psnr), ssim: Number(ssim) };
}

/**
 * Writes one row per entry: upstream | hyperrattle | amplified absolute difference.
 * rows: [{ label, upstream: { path } | { note }, hyperrattle: { path } | { note } }]
 * A missing or differently sized input produces a labelled placeholder, never a blank or rescaled diff.
 */
export function contactSheet(rows, outFile) {
  if (!rows.length) throw new Error("contactSheet: no rows");
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "hr-sheet-"));
  try {
    const rowFiles = rows.map((row, r) => {
      const inputs = [];
      const chains = [];
      const addInput = (file) => inputs.push(path.resolve(file)) - 1;
      const text = (name, value, position) => {
        const file = path.join(tmp, `${r}-${name}.txt`);
        fs.writeFileSync(file, value);
        return `drawtext=fontfile=${FONT}:textfile=${file}:expansion=none:fontsize=16:fontcolor=white:${position}`;
      };
      const fit =
        `scale=${CELL_W}:${CELL_H}:force_original_aspect_ratio=decrease,` +
        `pad=${CELL_W}:${CELL_H}:(ow-iw)/2:(oh-ih)/2:color=0x202020,setsar=1,format=rgb24`;
      const cell = (i, title, source) => {
        const body =
          source.graph ??
          `color=0x503030:s=${CELL_W}x${CELL_H}:d=1,format=rgb24,` +
            text(`note${i}`, source.note, "x=(w-tw)/2:y=(h-th)/2");
        chains.push(
          `${body},pad=${CELL_W}:${CELL_H + LABEL_H}:0:${LABEL_H}:color=black,` +
            `${text(`title${i}`, title, "x=8:y=6")}[c${i}]`,
        );
      };

      const sides = [row.upstream, row.hyperrattle];
      sides.forEach((side, i) => {
        const source = side.path ? { graph: `${flatten(addInput(side.path), pngSize(side.path), `s${i}`)},${fit}` } : side;
        cell(i, i === 0 ? `${row.label} | upstream` : "hyperrattle", source);
      });
      let diff = { note: "difference not available" };
      if (sides[0].path && sides[1].path) {
        const [a, b] = sides.map((s) => pngSize(s.path));
        if (a.width !== b.width || a.height !== b.height) {
          diff = { note: `size mismatch ${sizeText(a)} vs ${sizeText(b)}` };
        } else {
          const gain = `'clip(val*${DIFF_GAIN},0,255)'`;
          diff = {
            graph:
              `${flatten(addInput(sides[0].path), a, "da")}[da];${flatten(addInput(sides[1].path), b, "db")}[db];` +
              `[da][db]blend=all_mode=difference,lutrgb=r=${gain}:g=${gain}:b=${gain},${fit}`,
          };
        }
      }
      cell(2, `difference x${DIFF_GAIN}`, diff);

      const out = path.join(tmp, `row${String(r).padStart(3, "0")}.png`);
      ffmpeg([
        ...inputs.flatMap((f) => ["-i", f]),
        "-filter_complex", `${chains.join(";")};[c0][c1][c2]hstack=inputs=3[out]`,
        "-map", "[out]", "-frames:v", "1", "-update", "1", out,
      ]);
      return out;
    });
    const stack = rowFiles.length > 1 ? `vstack=inputs=${rowFiles.length}` : "null";
    ffmpeg([
      ...rowFiles.flatMap((f) => ["-i", f]),
      "-filter_complex", `${rowFiles.map((_, i) => `[${i}:v]`).join("")}${stack}[out]`,
      "-map", "[out]", "-frames:v", "1", "-update", "1", path.resolve(outFile),
    ]);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
