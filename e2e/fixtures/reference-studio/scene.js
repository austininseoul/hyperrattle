/**
 * E2E reference double - not HyperRattle. It checks the E2E suite, never the product.
 *
 * Demos, live HTML -> scene model, and canvas drawing. The picture depends only on (html, time).
 */
const el = (id, start, duration, track, anim, style, text = "") =>
  `  <div id="${id}" data-start="${start}" data-duration="${duration}" data-track-index="${track}" data-anim="${anim}" style="${style}">${text}</div>`;

const composition = (id, width, height, colors, elements) =>
  [
    `<div id="root" data-composition-id="${id}" data-width="${width}" data-height="${height}" data-duration="3" style="background-color: ${colors[0]}; color: ${colors[1]}">`,
    ...elements,
    "</div>",
  ].join("\n");

export const DEMOS = [
  {
    id: "launch-intro",
    label: "Launch Intro",
    width: 1920,
    height: 1080,
    html: composition("launch-intro", 1920, 1080, ["#101a3c", "#5b2a86"], [
      el("orb", 0, 3, 0, "drift", "left: 1300px; top: 160px; width: 360px; height: 360px; border-radius: 180px; background-color: #ff8a3d"),
      el("title", 0, 3, 1, "rise", "left: 360px; top: 420px; width: 1200px; height: 220px; font-size: 170px; color: #ffffff", "Launch Day"),
      el("tagline", 0.5, 2.5, 2, "rise", "left: 560px; top: 680px; width: 800px; height: 90px; font-size: 56px; color: #ffd9b8", "Reference composition"),
      el("bar", 0, 3, 3, "wipe", "left: 360px; top: 820px; width: 1200px; height: 16px; background-color: #4de1c1"),
    ]),
  },
  {
    id: "ray-traced-cards",
    label: "3D Ray-Traced Cards",
    width: 1920,
    height: 1080,
    html: composition("ray-traced-cards", 1920, 1080, ["#0b0d12", "#2f3b4a"], [
      el("card-back", 0, 3, 0, "drift", "left: 380px; top: 260px; width: 520px; height: 560px; border-radius: 36px; background-color: #d1495b; transform: skewY(-10deg)", "1"),
      el("card-front", 0, 3, 2, "rise", "left: 1020px; top: 260px; width: 520px; height: 560px; border-radius: 36px; background-color: #30638e; transform: skewY(10deg)", "3"),
      el("card-mid", 0, 3, 1, "rise", "left: 700px; top: 220px; width: 520px; height: 640px; border-radius: 36px; background-color: #edae49", "2"),
      el("floor", 0, 3, 3, "wipe", "left: 260px; top: 930px; width: 1400px; height: 12px; background-color: #9fb3c8"),
    ]),
  },
  {
    id: "social-vertical",
    label: "Social Vertical",
    width: 1080,
    height: 1920,
    html: composition("social-vertical", 1080, 1920, ["#0f5132", "#f2c14e"], [
      el("sticker", 0, 3, 0, "drift", "left: 120px; top: 260px; width: 420px; height: 420px; border-radius: 80px; background-color: #e4572e; transform: rotate(-8deg)"),
      el("headline", 0, 3, 1, "rise", "left: 90px; top: 830px; width: 900px; height: 260px; font-size: 180px; color: #ffffff", "New Drop"),
      el("handle", 0.4, 2.6, 2, "rise", "left: 240px; top: 1140px; width: 600px; height: 110px; font-size: 72px; color: #10231a; background-color: #ffffff; border-radius: 55px", "@reference"),
      el("progress", 0, 3, 3, "wipe", "left: 90px; top: 1760px; width: 900px; height: 24px; background-color: #ffffff"),
    ]),
  },
];

/** `filter` is a canvas filter; the filtered frame is composited back with `blend`. */
export const EFFECTS = [
  ["Glow", "blur(24px) brightness(1.4)", "lighter"],
  ["Soft Glow", "blur(48px)", "lighter"],
  ["Neon Glow", "blur(16px) saturate(4)", "lighter"],
  ["Edge Glow", "blur(8px) contrast(2)", "screen"],
  ["Bloom", "blur(32px) brightness(1.2)", "screen"],
  ["Gaussian Blur", "blur(12px)", "copy"],
  ["Heavy Blur", "blur(40px)", "copy"],
  ["Grayscale", "grayscale(1)", "copy"],
  ["Sepia", "sepia(1)", "copy"],
  ["Invert", "invert(1)", "copy"],
  ["Hue Shift", "hue-rotate(90deg)", "copy"],
  ["Complementary", "hue-rotate(180deg)", "copy"],
  ["Saturate", "saturate(3)", "copy"],
  ["Desaturate", "saturate(0.3)", "copy"],
  ["Brighten", "brightness(1.6)", "copy"],
  ["Darken", "brightness(0.5)", "copy"],
  ["High Contrast", "contrast(2)", "copy"],
  ["Low Contrast", "contrast(0.4)", "copy"],
  ["Multiply Self", "blur(4px)", "multiply"],
  ["Difference Edges", "blur(6px)", "difference"],
].map(([name, filter, blend]) => ({ id: name.toLowerCase().replaceAll(" ", "-"), name, filter, blend }));

/** Seconds an element takes to fade in; the graph editor shows this curve. */
export const FADE_IN = 0.6;
export const FADE_FROM = 0.3;

const clamp01 = (v) => Math.min(1, Math.max(0, v));
const px = (v) => parseFloat(v) || 0;

export function parseScene(html) {
  const root = new DOMParser().parseFromString(html, "text/html").querySelector("[data-composition-id]");
  if (!root) return { duration: 0, colors: ["#000", "#000"], effects: [], elements: [] };
  const elements = [...root.querySelectorAll("[id]")].map((node) => ({
    id: node.id,
    start: Number(node.dataset.start ?? 0),
    duration: Number(node.dataset.duration ?? Infinity),
    track: Number(node.dataset.trackIndex ?? 0),
    anim: node.dataset.anim,
    text: node.textContent.trim(),
    left: px(node.style.left),
    top: px(node.style.top),
    width: px(node.style.width),
    height: px(node.style.height),
    radius: px(node.style.borderRadius),
    fontSize: px(node.style.fontSize) || 200,
    color: node.style.color || "#ffffff",
    background: node.style.backgroundColor,
    transform: node.style.transform,
  }));
  elements.sort((a, b) => a.track - b.track);
  return {
    duration: Number(root.dataset.duration ?? 0),
    colors: [root.style.backgroundColor || "#000", root.style.color || "#000"],
    effects: (root.dataset.vfx ?? "").split(",").filter(Boolean),
    elements,
  };
}

/** Rewrites one element's opening tag; the rest of the source text is untouched. */
function patchTag(html, id, change) {
  return html.replace(/<[a-z][^>]*>/gi, (tag) => (tag.includes(` id="${id}"`) ? change(tag) : tag));
}

export function patchPosition(html, id, left, top) {
  return patchTag(html, id, (tag) =>
    tag.replace(/([";\s])left:[^;"]*/, `$1left: ${left}px`).replace(/([";\s])top:[^;"]*/, `$1top: ${top}px`));
}

export function stripTiming(html, id) {
  return patchTag(html, id, (tag) => tag.replace(/ data-(start|duration|track-index)="[^"]*"/g, ""));
}

export function addEffect(html, effectId) {
  return patchTag(html, "root", (tag) =>
    tag.includes(" data-vfx=")
      ? tag.replace(/ data-vfx="([^"]*)"/, ` data-vfx="$1,${effectId}"`)
      : tag.replace(/>$/, ` data-vfx="${effectId}">`));
}

const isActive = (e, time) => time >= e.start && time <= e.start + e.duration;

/** Element box -> canvas matrix at `time`, with the inline transform around the box centre. */
function elementMatrix(e, time) {
  const local = time - e.start;
  const dx = e.anim === "drift" ? local * 40 : 0;
  const dy = e.anim === "rise" ? 60 * (1 - clamp01(local / FADE_IN)) ** 3 : 0;
  return new DOMMatrix()
    .translate(e.left + dx + e.width / 2, e.top + dy + e.height / 2)
    .multiply(new DOMMatrix(e.transform));
}

/** Topmost active element under a canvas point, or undefined. */
export function hitTest(scene, x, y, time) {
  return scene.elements.findLast((e) => {
    if (!isActive(e, time)) return false;
    const p = elementMatrix(e, time).inverse().transformPoint({ x, y });
    return Math.abs(p.x) <= e.width / 2 && Math.abs(p.y) <= e.height / 2;
  });
}

export function drawScene(canvas, scene, time) {
  const ctx = canvas.getContext("2d");
  const { width, height } = canvas;
  const backdrop = ctx.createLinearGradient(0, 0, width, height);
  backdrop.addColorStop(0, scene.colors[0]);
  backdrop.addColorStop(1, scene.colors[1]);
  ctx.fillStyle = backdrop;
  ctx.fillRect(0, 0, width, height);

  for (const e of scene.elements) {
    if (!isActive(e, time)) continue;
    const local = time - e.start;
    ctx.save();
    ctx.setTransform(elementMatrix(e, time));
    ctx.globalAlpha = FADE_FROM + (1 - FADE_FROM) * clamp01(local / FADE_IN);
    if (e.background) {
      const shown = e.anim === "wipe" ? 0.1 + 0.9 * clamp01(local / scene.duration) : 1;
      ctx.shadowColor = "rgba(0, 0, 0, 0.5)";
      ctx.shadowBlur = 40;
      ctx.shadowOffsetY = 24;
      ctx.fillStyle = e.background;
      ctx.beginPath();
      ctx.roundRect(-e.width / 2, -e.height / 2, e.width * shown, e.height, e.radius);
      ctx.fill();
      ctx.shadowColor = "transparent";
    }
    if (e.text) {
      ctx.fillStyle = e.color;
      ctx.font = `700 ${e.fontSize}px sans-serif`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(e.text, 0, 0, e.width);
    }
    ctx.restore();
  }

  for (const id of scene.effects) {
    const effect = EFFECTS.find((f) => f.id === id);
    if (!effect) continue;
    const frame = new OffscreenCanvas(width, height);
    frame.getContext("2d").drawImage(canvas, 0, 0);
    ctx.save();
    ctx.filter = effect.filter;
    ctx.globalCompositeOperation = effect.blend;
    ctx.drawImage(frame, 0, 0);
    ctx.restore();
  }
}
