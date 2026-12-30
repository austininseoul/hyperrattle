// Paints one clip: purple graphics, blue footage with a filmstrip, green, teal and olive sounds with their waveform.
import { flag } from "../core/store";
import { RATE, soundOf } from "../core/media";
import { fadeIn, fadeOut } from "../core/sound";
import { thumbnail } from "../core/footage";
import type { Role } from "../core/tracks";
import type { HfElement } from "../core/types";
import { diamond, type Surface } from "./axis";
import type { Clip } from "./model";

interface Look { head: string; body: string; text: string; tag?: string; wave?: string; soft?: string }
const LOOK: Record<Role, Look> = {
  graphics: { head: "#3f2e54", body: "#8560ad", text: "#f1ecf7" },
  camera: { head: "#2a3757", body: "#17181c", text: "#eef1f8", tag: "#7dcedd" },
  sync: { head: "#28483d", body: "#28483d", text: "#e3ece8", tag: "#47736f", wave: "#5d8a78", soft: "#4a7565" },
  voice: { head: "#2f7f63", body: "#2f7f63", text: "#eefaf4", wave: "#c3ebda", soft: "#8fd0b6" },
  sfx: { head: "#337281", body: "#337281", text: "#edf7f9", wave: "#a5dae3", soft: "#7dbcc8" },
  music: { head: "#5d7a2e", body: "#5d7a2e", text: "#f3f7ea", wave: "#a5c26d", soft: "#8aa853" },
};
const STILL: Look = { head: "#23424b", body: "#17181c", text: "#eaf3f5", tag: "#dc7bcd" };
const BLOCK: Look = { head: "#7c56a6", body: "#7c56a6", text: "#f4effa" };
export const FONT = "12px 'Segoe UI', Inter, system-ui, sans-serif";
const HEAD = 17;

const look = (el: HfElement, role: Role): Look =>
  el.kind === "image" ? (/^data:|\.(png|gif|svg)/i.test(el.src ?? "") ? STILL : LOOK.camera) : el.kind === "shape" ? BLOCK : el.kind === "video" ? LOOK.camera : LOOK[role === "camera" ? "graphics" : role];

/** `x`..`x + w` may reach far outside the canvas; only what shows is painted. */
export function paintClip(s: Surface, el: HfElement, role: Role, y: number, height: number, clip: Clip | undefined, on: boolean, ghost: boolean): void {
  const { g } = s, start = clip?.start ?? el.start, x = s.x(start), w = Math.max(3, (clip?.duration ?? el.duration) * s.ctx.view.pps - 1);
  const a = Math.max(-4, x), b = Math.min(s.w + 4, x + w);
  if (b <= a) return;
  const c = look(el, role), top = y + 1, h = height - 3, audio = el.kind === "audio", split = !audio && c.head !== c.body && h > HEAD + 6;
  const off = flag(el, "data-hidden") || flag(el, "data-muted");
  g.save();
  g.globalAlpha = ghost ? 0.55 : off && !audio ? 0.4 : 1;
  g.beginPath();
  g.roundRect(x, top, w, h, Math.min(3, w / 2));
  g.clip();
  g.fillStyle = c.body;
  g.fillRect(a, top, b - a, h);
  if (split) { g.fillStyle = c.head; g.fillRect(a, top, b - a, HEAD); }

  const media = el.kind === "video" || el.kind === "image";
  if (media && split) strip(s, el, x, a, b, top + HEAD, h - HEAD);
  if (c.wave) wave(s, el, x, a, b, top, h, c, off);

  if (audio) for (const [edge, len] of [[0, fadeIn(el)], [1, fadeOut(el)]] as const) {
    const px = Math.min(w, len * s.ctx.view.pps);
    if (px < 2) continue;
    const at = edge ? x + w : x, to = edge ? at - px : at + px;
    g.fillStyle = "rgb(14 18 18 / 45%)";
    g.beginPath(); g.moveTo(at, top); g.lineTo(to, top); g.lineTo(at, top + h); g.closePath(); g.fill();
    g.strokeStyle = "rgb(230 240 236 / 55%)"; g.lineWidth = 1;
    g.beginPath(); g.moveTo(to, top); g.lineTo(at, top + h); g.stroke();
  }

  // The name stays readable while the clip runs off the left edge.
  const tag = c.tag && w > 26, left = Math.max(a + (a > x ? 4 : 0), x) + 6, inset = tag ? 15 : 0;
  if (w > 20) {
    const middle = audio ? (role === "sfx" ? top + h / 2 + 1 : top + 10) : split ? top + HEAD / 2 + 0.5 : top + Math.min(h / 2, 11);
    if (tag) { g.fillStyle = c.tag!; g.globalAlpha *= el.kind === "audio" ? 0.9 : 1; g.beginPath(); g.roundRect(left, middle - 4.5, 9, 9, 2); g.fill(); }
    g.save();
    g.beginPath();
    g.rect(left, top, Math.max(0, b - left - 4), h);
    g.clip();
    g.font = FONT;
    g.textAlign = "left";
    g.fillStyle = c.text;
    g.globalAlpha *= 0.94;
    g.fillText(el.name || el.id, left + inset, middle);
    g.restore();
  }
  g.fillStyle = "#ffd36b";
  const shift = clip?.shift ?? 0;
  for (const k of new Set(el.keyframes.map((k) => Math.round(s.x(k.time + shift))))) if (k > a - 4 && k < b + 4) { diamond(g, k, top + h - 6, 3.2); g.fill(); }
  g.restore();

  if (on) {
    g.strokeStyle = "#fff";
    g.lineWidth = 1.5;
    g.beginPath();
    g.roundRect(x + 0.75, top + 0.75, Math.max(2, w - 1.5), h - 1.5, Math.min(3, w / 2));
    g.stroke();
  }
}

function strip(s: Surface, el: HfElement, x: number, a: number, b: number, top: number, h: number): void {
  const { g } = s, pps = s.ctx.view.pps, first = thumbnail(el, el.trim_start, s.ctx.redraw), tall = first ? first.height > first.width : false;
  if (!first) return;
  // Of an upright picture the strip shows the part with the face, in frames wide enough to read.
  const tile = Math.max(12, (tall ? 1.35 : first.width / first.height) * h);
  for (let i = Math.max(0, Math.floor((a - x) / tile)); x + i * tile < b; i++) {
    const at = x + i * tile, t = el.trim_start + ((i * tile) / pps) * (el.playback_rate || 1);
    const pic = thumbnail(el, t, s.ctx.redraw) ?? first;
    if (tall) g.drawImage(pic, 0, pic.height * 0.12, pic.width, pic.width / 1.35, at, top, tile + 0.5, h);
    else g.drawImage(pic, at, top, tile + 0.5, h);
  }
}

function wave(s: Surface, el: HfElement, x: number, a: number, b: number, top: number, h: number, c: Look, off: boolean): void {
  const sound = el.src ? soundOf(el.src) : null, { g } = s, base = top + h - 2.5, tall = h - (h > 36 ? 17 : 9);
  g.fillStyle = c.wave!;
  g.globalAlpha *= off ? 0.55 : 1;
  if (sound) {
    const pps = s.ctx.view.pps, rate = el.playback_rate || 1, gain = Math.min(2, Math.max(0.25, el.volume)) ** 0.5;
    const level = (data: Float32Array, px: number): number => {
      const from = Math.floor((((px - x) / pps) * rate + el.trim_start) * RATE), to = Math.max(from + 1, Math.floor((((px + 1 - x) / pps) * rate + el.trim_start) * RATE));
      let v = 0;
      for (let i = Math.max(0, from); i < to && i < data.length; i++) if (data[i]! > v) v = data[i]!;
      return Math.min(1, v * gain);
    };
    for (const [data, color] of [[sound.peak, c.wave!], [sound.mean, c.soft!]] as const) {
      g.fillStyle = color;
      g.beginPath();
      g.moveTo(a, base);
      const boost = data === sound.mean ? 1.6 : 1;
      for (let px = Math.floor(a); px <= b; px++) { const y = base - Math.min(1, level(data, px) * boost) * tall; g.lineTo(px, y); g.lineTo(px + 1, y); }
      g.lineTo(b, base);
      g.fill();
    }
    g.fillStyle = c.wave!;
  }
  g.fillRect(a, base, b - a, 1);
  g.globalAlpha /= off ? 0.55 : 1;
}
