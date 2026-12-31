// Writes the studio's sound pack: every sound is synthesised here, so it carries no licence of its own.
// node scripts/make-sfx.mjs   ->  public/sfx/*.wav and src/core/sfx.ts
import { mkdirSync, writeFileSync } from "node:fs";
const SR = 32000, here = new URL("..", import.meta.url).pathname, TAU = Math.PI * 2;
let seed = 1;
const rnd = () => { seed = (seed * 1664525 + 1013904223) >>> 0; return seed / 2 ** 31 - 1; };
const make = (len, fn) => { const o = new Float32Array(Math.round(len * SR)); for (let i = 0; i < o.length; i++) o[i] = fn(i / SR, i); return o; };
/** Band-passed noise with a moving centre: state-variable filter. */
const noise = (len, hz, q, env) => { let lo = 0, bp = 0; return make(len, (t) => { const f = 2 * Math.sin(Math.PI * Math.min(0.24, hz(t) / SR)); const hi = rnd() - lo - bp / q; bp += f * hi; lo += f * bp; return bp * env(t); }); };
const bump = (at, up, down) => (t) => (t < at ? Math.exp(-(((t - at) / up) ** 2)) : Math.exp(-(((t - at) / down) ** 2)));
const decay = (k) => (t) => Math.exp(-t * k);
const mix = (...parts) => { const n = Math.max(...parts.map(([a, at = 0]) => a.length + Math.round(at * SR))), o = new Float32Array(n); for (const [a, at = 0, g = 1] of parts) { const s = Math.round(at * SR); for (let i = 0; i < a.length; i++) o[s + i] += a[i] * g; } return o; };
const tone = (len, hz, env, shape = Math.sin) => { let p = 0; return make(len, (t) => { p += (TAU * hz(t)) / SR; return shape(p) * env(t); }); };
const click = (g = 1) => noise(0.05, () => 3200, 1.2, (t) => g * Math.exp(-t * 130));
const bell = (hz, len, k) => mix(...[[1, 1], [2.01, 0.5], [2.98, 0.28], [4.2, 0.16], [5.4, 0.08]].map(([r, g]) => [tone(len, () => hz * r, decay(k * (0.7 + r * 0.3))), 0, g]));
const soft = (x) => Math.tanh(1.6 * Math.sin(x));

const pack = {
  "camera-click.wav": mix([click(), 0.22], [click(0.6), 0.29], [noise(0.08, () => 1500, 2, decay(60)), 0.31], [click(0.9), 0.47], [noise(0.3, () => 900, 1, decay(18)), 0.52, 0.35], [make(1.1, () => 0), 0]),
  "futuristic-ui.wav": mix([tone(0.5, (t) => 900 + 1400 * Math.exp(-t * 14), decay(9)), 0], ...Array.from({ length: 34 }, (_, i) => [tone(0.07, () => 700 + ((i * 397) % 1300), decay(45)), 0.35 + i * 0.13, 0.2 + ((i * 7) % 5) * 0.03])),
  "camera-shutter.wav": mix([click(0.4), 0.02], [click(0.25), 0.12], [click(1.1), 0.36], [click(0.2), 0.52], [click(0.6), 0.71], [click(0.4), 0.8], [make(1.2, () => 0), 0]),
  "impact-deep.wav": mix([tone(5.6, (t) => 42 + 90 * Math.exp(-t * 16), decay(1.5), soft), 0, 0.9], [noise(2.4, () => 420, 0.8, decay(3.2)), 0, 0.9], [click(), 0]),
  "swoosh-ui.wav": noise(2.6, (t) => 500 + 3200 * Math.exp(-(((t - 0.62) / 0.3) ** 2)), 1.6, bump(0.6, 0.14, 0.42)),
  "ui-motion-rise.wav": mix([noise(1.4, (t) => 400 + t * 3400, 2, bump(1.0, 0.34, 0.12)), 0], [tone(1.4, (t) => 260 + 700 * t * t, bump(1.02, 0.3, 0.1)), 0, 0.35]),
  "cinematic-whoosh.wav": mix([noise(4.8, (t) => 180 + 1500 * Math.exp(-(((t - 1.9) / 0.7) ** 2)), 1.1, bump(1.9, 0.5, 0.55)), 0], [tone(4.8, () => 55, bump(1.95, 0.4, 0.9)), 0, 0.5]),
  "light-reveal.wav": mix([noise(4.6, (t) => 900 + 900 * t, 2.4, bump(1.9, 0.5, 0.2)), 0, 0.8], [bell(880, 2.6, 2.2), 1.9, 0.35], [bell(1318, 2.4, 2.4), 1.98, 0.22]),
  "room-tone.wav": noise(16.5, (t) => 240 + 40 * Math.sin(t), 0.6, (t) => 0.5 * Math.min(1, t * 4) * Math.min(1, (16.5 - t) * 4)),
  "small-tick.wav": mix([noise(0.9, () => 1800, 3, bump(0.36, 0.045, 0.07)), 0], [tone(0.9, () => 620, bump(0.36, 0.03, 0.06)), 0, 0.4]),
  "bell-notification.wav": mix([bell(1046, 1.4, 5), 0, 0.7], [bell(1568, 1.3, 5), 0.09, 0.55]),
  "large-whoosh.wav": noise(3.1, (t) => 160 + 2100 * Math.exp(-(((t - 1.25) / 0.42) ** 2)), 0.9, bump(1.25, 0.32, 0.3)),
  "magical-sparkle.wav": mix(...Array.from({ length: 30 }, (_, i) => [bell(1200 + ((i * 613) % 2600), 1.1, 6), i * 0.075, 0.5 * Math.exp(-i * 0.09)]), [make(3.8, () => 0), 0]),
  "hissing-whoosh.wav": noise(4.7, (t) => 2600 + 3000 * Math.exp(-t * 1.2), 0.8, bump(0.75, 0.2, 0.75)),
  "magical-twinkle.wav": mix(...[0, 4, 7, 12, 16, 19].map((n, i) => [bell(1046 * 2 ** (n / 12), 2.4, 3.2), 0.4 + i * 0.07, 0.42]), [make(3.6, () => 0), 0]),
  "cash-register.wav": mix([noise(0.5, () => 700, 1.4, bump(0.3, 0.08, 0.1)), 0.55, 0.6], [click(), 1.18, 0.6], [bell(2093, 0.9, 5), 1.24, 0.8], [bell(2637, 0.9, 5), 1.28, 0.5]),
  "glitch-22.wav": mix([make(0.05, (t, i) => (i % 97 < 40 ? 0.9 : -0.9)), 0.04], [make(0.04, (t, i) => (i % 41 < 20 ? 0.9 : -0.9)), 0.17], [noise(0.3, () => 2400, 3, bump(0.12, 0.06, 0.08)), 0.3, 0.45], [make(0.06, (t, i) => (i % 63 < 30 ? 0.5 : -0.5)), 0.86], [make(1.05, () => 0), 0]),
  "boom-low.wav": mix([tone(6.6, (t) => 34 + 60 * Math.exp(-t * 9), decay(1.1), soft), 0, 0.9], [noise(1.2, () => 260, 0.7, decay(5)), 0, 0.9], [click(0.8), 0], [click(0.5), 0.2]),
};
// Eight bars of slow keys and soft drums at 84 bpm, for the example composition.
{
  const beat = 60 / 84, bars = [[57, 60, 64, 67], [53, 57, 60, 64], [48, 55, 60, 64], [55, 59, 62, 65]], parts = [];
  const hz = (n) => 440 * 2 ** ((n - 69) / 12);
  for (let bar = 0; bar < 8; bar++) {
    const at = bar * 4 * beat;
    for (const n of bars[bar % 4]) parts.push([tone(4 * beat, (t) => hz(n) * (1 + 0.002 * Math.sin(t * 5)), (t) => Math.min(1, t * 30) * Math.exp(-t * 0.9)), at, 0.16]);
    parts.push([tone(2 * beat, () => hz(bars[bar % 4][0] - 12), decay(1.6), soft), at, 0.3]);
    for (let k = 0; k < 8; k++) parts.push([noise(0.06, () => 6500, 1, decay(90)), at + (k + (k % 2 ? 0.16 : 0)) * beat / 2, 0.14]);
    for (const k of [0, 2.5]) parts.push([tone(0.3, (t) => 48 + 90 * Math.exp(-t * 40), decay(14)), at + k * beat, 0.7]);
    for (const k of [1, 3]) parts.push([noise(0.18, () => 1700, 0.8, decay(26)), at + k * beat, 0.42]);
  }
  pack["../demo/slow-keys.wav"] = mix(...parts);
}

mkdirSync(`${here}public/sfx`, { recursive: true });
mkdirSync(`${here}public/demo`, { recursive: true });
const list = [];
for (const [name, data] of Object.entries(pack)) {
  let top = 0; for (const v of data) top = Math.max(top, Math.abs(v));
  const out = Buffer.alloc(44 + data.length * 2), fade = SR * 0.01;
  out.write("RIFF", 0); out.writeUInt32LE(36 + data.length * 2, 4); out.write("WAVEfmt ", 8); out.writeUInt32LE(16, 16); out.writeUInt16LE(1, 20); out.writeUInt16LE(1, 22);
  out.writeUInt32LE(SR, 24); out.writeUInt32LE(SR * 2, 28); out.writeUInt16LE(2, 32); out.writeUInt16LE(16, 34); out.write("data", 36); out.writeUInt32LE(data.length * 2, 40);
  data.forEach((v, i) => out.writeInt16LE(Math.round((v / top) * 0.92 * Math.min(1, (data.length - i) / fade) * 32767), 44 + i * 2));
  writeFileSync(`${here}public/sfx/${name}`, out);
  if (!name.startsWith("..")) list.push([name, Number((data.length / SR).toFixed(2))]);
}
writeFileSync(`${here}src/core/sfx.ts`, `// Written by scripts/make-sfx.mjs. File name and length in seconds.\nexport const SFX: readonly (readonly [file: string, duration: number])[] = [\n${list.map(([n, d]) => `  ["${n}", ${d}],`).join("\n")}\n];\n`);
console.log(list.length, "sounds");
