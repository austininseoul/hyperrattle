import type { Frame } from "../core/types";

export type Rgb = readonly [number, number, number];
export interface Scene {
  frame: Frame | null;
  /** Drawn left of `split` when set. */
  original: Frame | null;
  /** Composition rectangle and split position in canvas pixels. */
  x: number; y: number; width: number; height: number; split: number;
  nearest: boolean;
  /** Checker cell in canvas pixels. */
  cell: number;
  /** sRGB 0..1. */
  stage: Rgb; checkA: Rgb; checkB: Rgb;
}
interface Backend { draw(scene: Scene): void; dispose(): void }

function uniforms(s: Scene, canvasHeight: number): Float32Array<ArrayBuffer> {
  const on = s.frame ? 1 : 0;
  return new Float32Array([
    s.x, s.y, s.width * on, s.height * on, ...s.stage, 1, ...s.checkA, 1, ...s.checkB, 1,
    s.original ? s.split : -1e6, s.nearest ? 1 : 0, s.cell, canvasHeight,
  ]);
}

// Texels are premultiplied before filtering, so transparent edges do not pick up hidden colour.
const GLSL_VERTEX = `#version 300 es
void main() { gl_Position = vec4(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0, 0.0, 1.0); }`;
const GLSL_FRAGMENT = `#version 300 es
precision highp float; precision highp int; precision highp sampler2D;
uniform vec4 u[5]; uniform sampler2D t0; uniform sampler2D t1; out vec4 color;
vec4 texel(sampler2D t, ivec2 p) { vec4 c = texelFetch(t, clamp(p, ivec2(0), textureSize(t, 0) - 1), 0); return vec4(c.rgb * c.a, c.a); }
vec4 linear(sampler2D t, vec2 uv) {
  vec2 p = uv * vec2(textureSize(t, 0)) - 0.5; ivec2 i = ivec2(floor(p)); vec2 f = fract(p);
  return mix(mix(texel(t, i), texel(t, i + ivec2(1, 0)), f.x), mix(texel(t, i + ivec2(0, 1)), texel(t, i + ivec2(1, 1)), f.x), f.y);
}
vec4 pick(sampler2D t, vec2 p) {
  vec2 size = vec2(textureSize(t, 0));
  if (u[4].y > 0.5) return texel(t, ivec2(floor(p / u[0].zw * size)));
  if (size.x <= u[0].z) return linear(t, p / u[0].zw);
  return 0.25 * (linear(t, (p + vec2(-0.25, -0.25)) / u[0].zw) + linear(t, (p + vec2(0.25, -0.25)) / u[0].zw)
    + linear(t, (p + vec2(-0.25, 0.25)) / u[0].zw) + linear(t, (p + vec2(0.25, 0.25)) / u[0].zw));
}
void main() {
  vec2 at = vec2(gl_FragCoord.x, u[4].w - gl_FragCoord.y); vec2 p = at - u[0].xy;
  if (p.x < 0.0 || p.y < 0.0 || p.x >= u[0].z || p.y >= u[0].w) { color = vec4(u[1].rgb, 1.0); return; }
  vec4 c = at.x < u[4].x ? pick(t1, p) : pick(t0, p);
  vec2 q = floor(p / u[4].z);
  vec3 back = mod(q.x + q.y, 2.0) < 0.5 ? u[2].rgb : u[3].rgb;
  color = vec4(c.rgb + back * (1.0 - c.a), 1.0);
}`;

const WGSL = `
@group(0) @binding(0) var<uniform> u: array<vec4f, 5>;
@group(0) @binding(1) var t0: texture_2d<f32>;
@group(0) @binding(2) var t1: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(select(-1.0, 3.0, i == 1u), select(-1.0, 3.0, i == 2u), 0.0, 1.0);
}
fn texel(t: texture_2d<f32>, p: vec2i) -> vec4f {
  let c = textureLoad(t, clamp(p, vec2i(0), vec2i(textureDimensions(t)) - 1), 0); return vec4f(c.rgb * c.a, c.a);
}
fn bilinear(t: texture_2d<f32>, uv: vec2f) -> vec4f {
  let p = uv * vec2f(textureDimensions(t)) - 0.5; let i = vec2i(floor(p)); let f = fract(p);
  return mix(mix(texel(t, i), texel(t, i + vec2i(1, 0)), f.x), mix(texel(t, i + vec2i(0, 1)), texel(t, i + vec2i(1, 1)), f.x), f.y);
}
fn pick(t: texture_2d<f32>, p: vec2f) -> vec4f {
  let size = vec2f(textureDimensions(t)); let r = u[0].zw;
  if (u[4].y > 0.5) { return texel(t, vec2i(floor(p / r * size))); }
  if (size.x <= r.x) { return bilinear(t, p / r); }
  return 0.25 * (bilinear(t, (p + vec2f(-0.25, -0.25)) / r) + bilinear(t, (p + vec2f(0.25, -0.25)) / r)
    + bilinear(t, (p + vec2f(-0.25, 0.25)) / r) + bilinear(t, (p + vec2f(0.25, 0.25)) / r));
}
@fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
  let p = at.xy - u[0].xy;
  if (p.x < 0.0 || p.y < 0.0 || p.x >= u[0].z || p.y >= u[0].w) { return vec4f(u[1].rgb, 1.0); }
  var c: vec4f;
  if (at.x < u[4].x) { c = pick(t1, p); } else { c = pick(t0, p); }
  let q = vec2i(floor(p / u[4].z));
  let back = select(u[3].rgb, u[2].rgb, ((q.x + q.y) & 1) == 0);
  return vec4f(c.rgb + back * (1.0 - c.a), 1.0);
}`;

// The DOM lib has no WebGPU types; this is the part used here.
interface GpuTexture { createView(): object; destroy(): void }
interface GpuPass { setPipeline(p: object): void; setBindGroup(i: number, g: object): void; draw(n: number): void; end(): void }
interface GpuDevice {
  lost: Promise<{ reason: string }>;
  limits: { maxTextureDimension2D: number };
  queue: {
    writeBuffer(b: object, offset: number, data: Float32Array<ArrayBuffer>): void;
    writeTexture(dst: object, data: Uint8Array, layout: object, size: number[]): void;
    submit(c: object[]): void;
  };
  createShaderModule(d: object): object;
  createRenderPipelineAsync(d: object): Promise<{ getBindGroupLayout(i: number): object }>;
  createBuffer(d: object): object;
  createTexture(d: object): GpuTexture;
  createBindGroup(d: object): object;
  createCommandEncoder(): { beginRenderPass(d: object): GpuPass; finish(): object };
  destroy(): void;
}
interface Gpu { requestAdapter(): Promise<{ requestDevice(): Promise<GpuDevice> } | null>; getPreferredCanvasFormat(): string }
interface GpuContext { configure(d: object): void; getCurrentTexture(): GpuTexture }

async function webgpu(canvas: HTMLCanvasElement, lost: () => void): Promise<Backend | null> {
  const gpu = (navigator as unknown as { gpu?: Gpu }).gpu;
  const adapter = await gpu?.requestAdapter();
  if (!gpu || !adapter) return null;
  const device = await adapter.requestDevice();
  const format = gpu.getPreferredCanvasFormat();
  const module = device.createShaderModule({ code: WGSL });
  const pipeline = await device.createRenderPipelineAsync({
    layout: "auto", vertex: { module, entryPoint: "vs" }, fragment: { module, entryPoint: "fs", targets: [{ format }] },
  });
  const context = canvas.getContext("webgpu") as unknown as GpuContext | null;
  if (!context) { device.destroy(); return null; }
  // COPY_SRC | RENDER_ATTACHMENT
  context.configure({ device, format, alphaMode: "opaque", usage: 0x01 | 0x10 });
  // COPY_DST | UNIFORM
  const buffer = device.createBuffer({ size: 80, usage: 0x08 | 0x40 });
  const slots: { frame: Frame | null; texture: GpuTexture | null; w: number; h: number }[] =
    [{ frame: null, texture: null, w: 0, h: 0 }, { frame: null, texture: null, w: 0, h: 0 }];
  let group: object | null = null;
  let disposed = false;
  const upload = (i: 0 | 1, frame: Frame | null) => {
    const s = slots[i]!, w = frame?.width ?? 1, h = frame?.height ?? 1;
    if (s.texture && s.frame === frame) return;
    if (!s.texture || s.w !== w || s.h !== h) {
      s.texture?.destroy();
      // COPY_DST | TEXTURE_BINDING
      s.texture = device.createTexture({ size: [w, h], format: "rgba8unorm", usage: 0x02 | 0x04 });
      s.w = w; s.h = h;
      group = null;
    }
    if (frame) device.queue.writeTexture({ texture: s.texture }, frame.pixels, { bytesPerRow: w * 4 }, [w, h]);
    s.frame = frame;
  };
  void device.lost.then(() => { if (!disposed) lost(); });
  return {
    draw(scene) {
      upload(0, scene.frame);
      upload(1, scene.original);
      group ??= device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [{ binding: 0, resource: { buffer } }, ...slots.map((s, i) => ({ binding: i + 1, resource: s.texture!.createView() }))],
      });
      device.queue.writeBuffer(buffer, 0, uniforms(scene, canvas.height));
      const encoder = device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: context.getCurrentTexture().createView(), loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }],
      });
      pass.setPipeline(pipeline);
      pass.setBindGroup(0, group);
      pass.draw(3);
      pass.end();
      device.queue.submit([encoder.finish()]);
    },
    dispose() { disposed = true; device.destroy(); },
  };
}

function webgl2(canvas: HTMLCanvasElement, restored: () => void): Backend | null {
  const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, depth: false, preserveDrawingBuffer: true });
  if (!gl) return null;
  let location: WebGLUniformLocation | null = null;
  let slots: { frame: Frame | null; texture: WebGLTexture; w: number; h: number }[] = [];
  const setup = (): boolean => {
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, GLSL_VERTEX], [gl.FRAGMENT_SHADER, GLSL_FRAGMENT]] as const) {
      const shader = gl.createShader(type);
      if (!shader) return false;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return false;
    gl.useProgram(program);
    gl.bindVertexArray(gl.createVertexArray());
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    location = gl.getUniformLocation(program, "u");
    slots = [0, 1].map((i) => {
      gl.uniform1i(gl.getUniformLocation(program, `t${i}`), i);
      const texture = gl.createTexture();
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]] as const) gl.texParameteri(gl.TEXTURE_2D, k, v);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
      return { frame: null, texture, w: 1, h: 1 };
    });
    return true;
  };
  if (!setup()) return null;
  const onLost = (e: Event) => e.preventDefault();
  const onRestored = () => { if (setup()) restored(); };
  canvas.addEventListener("webglcontextlost", onLost);
  canvas.addEventListener("webglcontextrestored", onRestored);
  return {
    draw(scene) {
      if (gl.isContextLost()) return;
      [scene.frame, scene.original].forEach((frame, i) => {
        const s = slots[i]!;
        if (!frame || s.frame === frame) return;
        gl.activeTexture(gl.TEXTURE0 + i);
        if (s.w === frame.width && s.h === frame.height) gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, s.w, s.h, gl.RGBA, gl.UNSIGNED_BYTE, frame.pixels);
        else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, frame.width, frame.height, 0, gl.RGBA, gl.UNSIGNED_BYTE, frame.pixels);
        s.frame = frame; s.w = frame.width; s.h = frame.height;
      });
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.uniform4fv(location, uniforms(scene, canvas.height));
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
    dispose() {
      canvas.removeEventListener("webglcontextlost", onLost);
      canvas.removeEventListener("webglcontextrestored", onRestored);
      slots.forEach((s) => gl.deleteTexture(s.texture));
    },
  };
}

function canvas2d(canvas: HTMLCanvasElement): Backend | null {
  const ctx = canvas.getContext("2d", { alpha: false });
  if (!ctx) return null;
  const slots = [0, 1].map(() => ({ frame: null as Frame | null, canvas: document.createElement("canvas") }));
  const css = (c: Rgb) => `rgb(${c.map((v) => Math.round(v * 255)).join(" ")})`;
  const load = (i: 0 | 1, frame: Frame) => {
    const s = slots[i]!;
    if (s.frame !== frame) {
      s.canvas.width = frame.width; s.canvas.height = frame.height;
      const image = new ImageData(frame.width, frame.height);
      image.data.set(frame.pixels);
      s.canvas.getContext("2d")?.putImageData(image, 0, 0);
      s.frame = frame;
    }
    return s.canvas;
  };
  const tile = document.createElement("canvas");
  return {
    draw(s) {
      ctx.fillStyle = css(s.stage);
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      if (!s.frame) return;
      const cell = Math.max(1, Math.round(s.cell));
      tile.width = tile.height = cell * 2;
      const t = tile.getContext("2d");
      if (t) {
        t.fillStyle = css(s.checkA); t.fillRect(0, 0, cell * 2, cell * 2);
        t.fillStyle = css(s.checkB); t.fillRect(cell, 0, cell, cell); t.fillRect(0, cell, cell, cell);
      }
      ctx.save();
      ctx.translate(s.x, s.y);
      ctx.fillStyle = ctx.createPattern(tile, "repeat") ?? css(s.checkA);
      ctx.fillRect(0, 0, s.width, s.height);
      ctx.imageSmoothingEnabled = !s.nearest;
      ctx.imageSmoothingQuality = "high";
      const cut = s.original ? Math.min(s.width, Math.max(0, s.split - s.x)) : 0;
      const half = (source: HTMLCanvasElement, from: number, to: number) => {
        if (to <= from) return;
        ctx.save();
        ctx.beginPath(); ctx.rect(from, 0, to - from, s.height); ctx.clip();
        ctx.drawImage(source, 0, 0, s.width, s.height);
        ctx.restore();
      };
      if (s.original) half(load(1, s.original), 0, cut);
      half(load(0, s.frame), cut, s.width);
      ctx.restore();
    },
    dispose() { slots.forEach((s) => { s.canvas.width = 0; }); },
  };
}

/** Owns `#viewport-canvas`; the element is replaced when a context type has to change. */
export class Presenter {
  canvas = this.create();
  private backend: Backend | null = null;

  constructor(private readonly invalidate: () => void) { void this.select(true); }

  private create(): HTMLCanvasElement {
    const c = document.createElement("canvas");
    c.id = "viewport-canvas";
    c.dataset.testid = "viewport-canvas";
    return c;
  }
  /** A canvas is locked to its first context type, so each further attempt needs a new one. */
  private replace(): void {
    const next = this.create();
    next.width = this.canvas.width; next.height = this.canvas.height;
    this.canvas.replaceWith(next);
    this.canvas = next;
  }
  private async select(tryGpu: boolean): Promise<void> {
    let b: Backend | null = null;
    if (tryGpu) {
      try { b = await webgpu(this.canvas, () => { this.backend = null; this.replace(); void this.select(false); }); } catch { this.replace(); }
    }
    b ??= webgl2(this.canvas, this.invalidate);
    if (!b) { this.replace(); b = canvas2d(this.canvas); }
    this.backend = b;
    this.invalidate();
  }
  draw(scene: Scene, width: number, height: number): void {
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    this.backend?.draw(scene);
  }
}
