//! WGSL compute shaders for RattleFX's `wgpu` GPU compute backend.
//!
//! All shaders operate in 32-bit float HDR (`array<f32>` RGBA or single-channel) and match the
//! CPU reference implementations to floating-point precision:
//! - `CONVOLVE_H_WGSL` / `CONVOLVE_V_WGSL`: ROI-aware separable convolution (1ch or 4ch, Clamp/Zero)
//! - `GLOW_BRIGHT_WGSL` / `GLOW_COMPOSITE_WGSL`: fused Glow bright-pass & HDR composite
//! - `LIGHT_BURST_WGSL`: CC Light Burst / CC Light Rays radial bilinear ray-march
//! - `GRADIENT_RAMP_WGSL`: Linear/Radial Gradient Ramp with hash scatter
//! - `BLEND38_WGSL`: All 38 EffectCraft / After Effects blend modes
//! - `WARP_2D_WGSL`: 2D affine inverse-mapping warp (bilinear & nearest)

#![forbid(unsafe_code)]

/// Horizontal separable convolution pass: reads `src` (full `w x h x ch`), writes compact ROI
/// buffer `tmp` (`cw x ch_rows x ch`) covering `[x0..x1, y0..y1)`.
pub const CONVOLVE_H_WGSL: &str = r#"
struct ConvParams {
    w: u32,
    h: u32,
    ch: u32,
    radius: u32,
    edge_clamp: u32,
    x0: u32,
    y0: u32,
    cw: u32,
    ch_rows: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> params: ConvParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read> weights: array<f32>;
@group(0) @binding(3) var<storage, read_write> tmp_buf: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gx = gid.x;
    let gy = gid.y;
    if (gx >= params.cw || gy >= params.ch_rows) {
        return;
    }
    let x = i32(params.x0 + gx);
    let y = params.y0 + gy;
    let w_i = i32(params.w);
    let r = i32(params.radius);
    let ch = params.ch;
    let row_base = y * params.w * ch;
    let dst_base = (gy * params.cw + gx) * ch;

    for (var c: u32 = 0u; c < ch; c = c + 1u) {
        var acc: f32 = 0.0;
        for (var i: i32 = -r; i <= r; i = i + 1) {
            let wt = weights[u32(i + r)];
            var sx = x + i;
            if (sx < 0 || sx >= w_i) {
                if (params.edge_clamp == 0u) {
                    continue;
                }
                sx = clamp(sx, 0, w_i - 1);
            }
            acc = acc + src_buf[row_base + u32(sx) * ch + c] * wt;
        }
        tmp_buf[dst_base + c] = acc;
    }
}
"#;

/// Vertical separable convolution pass: reads compact ROI `tmp_buf` (`cw x ch_rows x ch`) and
/// writes full-frame `dst_buf` (`w x h x ch`), zeroing pixels outside `[x0..x1, y0..y1)`.
pub const CONVOLVE_V_WGSL: &str = r#"
struct ConvParams {
    w: u32,
    h: u32,
    ch: u32,
    radius: u32,
    edge_clamp: u32,
    x0: u32,
    y0: u32,
    cw: u32,
    ch_rows: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> params: ConvParams;
@group(0) @binding(1) var<storage, read> tmp_buf: array<f32>;
@group(0) @binding(2) var<storage, read> weights: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst_buf: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.w || y >= params.h) {
        return;
    }
    let ch = params.ch;
    let dst_base = (y * params.w + x) * ch;
    let x1 = params.x0 + params.cw;
    let y1 = params.y0 + params.ch_rows;
    if (x < params.x0 || x >= x1 || y < params.y0 || y >= y1) {
        for (var c: u32 = 0u; c < ch; c = c + 1u) {
            dst_buf[dst_base + c] = 0.0;
        }
        return;
    }

    let gx = x - params.x0;
    let y_i = i32(y);
    let h_i = i32(params.h);
    let y0_i = i32(params.y0);
    let y1_i = i32(y1);
    let r = i32(params.radius);

    for (var c: u32 = 0u; c < ch; c = c + 1u) {
        var acc: f32 = 0.0;
        for (var i: i32 = -r; i <= r; i = i + 1) {
            let wt = weights[u32(i + r)];
            var sy = y_i + i;
            if (sy < 0 || sy >= h_i) {
                if (params.edge_clamp == 0u) {
                    continue;
                }
                sy = clamp(sy, 0, h_i - 1);
            }
            if (sy < y0_i || sy >= y1_i) {
                continue;
            }
            let ty = u32(sy - y0_i);
            acc = acc + tmp_buf[(ty * params.cw + gx) * ch + c] * wt;
        }
        dst_buf[dst_base + c] = acc;
    }
}
"#;

/// Glow stage 1: HDR bright-pass extraction matching `cat_stylize::ec.stylize.glow`.
pub const GLOW_BRIGHT_WGSL: &str = r#"
struct GlowParams {
    w: u32,
    h: u32,
    based_on: i32,
    color_mode: i32,
    comp_orig: i32,
    op: i32,
    thresh: f32,
    intensity: f32,
    col_a: vec4<f32>,
    col_b: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: GlowParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read_write> bright_buf: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.w || y >= params.h) {
        return;
    }
    let idx = (y * params.w + x) * 4u;
    let pr = src_buf[idx];
    let pg = src_buf[idx + 1u];
    let pb = src_buf[idx + 2u];
    let pa = src_buf[idx + 3u];

    var br: f32 = 0.0;
    var bg: f32 = 0.0;
    var bb: f32 = 0.0;
    var ba: f32 = 0.0;

    if (params.based_on == 1) {
        let a = max(pa - params.thresh, 0.0);
        br = params.col_a.x * a;
        bg = params.col_a.y * a;
        bb = params.col_a.z * a;
        ba = a;
    } else if (params.color_mode == 1) {
        let l = 0.299 * pr + 0.587 * pg + 0.114 * pb;
        if (l > params.thresh) {
            let t = clamp((l - params.thresh) / max(1.0 - params.thresh, 0.05), 0.0, 1.0);
            let excess = (l - params.thresh) * 1.6;
            br = (params.col_b.x + (params.col_a.x - params.col_b.x) * t) * excess;
            bg = (params.col_b.y + (params.col_a.y - params.col_b.y) * t) * excess;
            bb = (params.col_b.z + (params.col_a.z - params.col_b.z) * t) * excess;
            ba = pa;
        }
    } else {
        let denom = max(1.0 - params.thresh * 0.5, 0.25);
        if (pr > params.thresh) { br = (pr - params.thresh) / denom; }
        if (pg > params.thresh) { bg = (pg - params.thresh) / denom; }
        if (pb > params.thresh) { bb = (pb - params.thresh) / denom; }
        ba = pa;
    }

    bright_buf[idx] = br;
    bright_buf[idx + 1u] = bg;
    bright_buf[idx + 2u] = bb;
    bright_buf[idx + 3u] = ba;
}
"#;

/// Glow stage 4: combines `src_buf`, `halo1_buf`, and `halo2_buf` into `dst_buf`.
pub const GLOW_COMPOSITE_WGSL: &str = r#"
struct GlowParams {
    w: u32,
    h: u32,
    based_on: i32,
    color_mode: i32,
    comp_orig: i32,
    op: i32,
    thresh: f32,
    intensity: f32,
    col_a: vec4<f32>,
    col_b: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: GlowParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read> halo1_buf: array<f32>;
@group(0) @binding(3) var<storage, read> halo2_buf: array<f32>;
@group(0) @binding(4) var<storage, read_write> dst_buf: array<f32>;

fn combine_ch(o: f32, g: f32, op: i32) -> f32 {
    if (op == 1) {
        return 1.0 - (1.0 - min(o, 1.0)) * (1.0 - min(g, 1.0)) + max(o - 1.0, 0.0) + max(g - 1.0, 0.0);
    } else if (op == 2) {
        return max(o, g);
    } else {
        return o + g;
    }
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.w || y >= params.h) {
        return;
    }
    let idx = (y * params.w + x) * 4u;
    let gr = (halo1_buf[idx] * 0.65 + halo2_buf[idx] * 0.35) * params.intensity;
    let gg = (halo1_buf[idx + 1u] * 0.65 + halo2_buf[idx + 1u] * 0.35) * params.intensity;
    let gb = (halo1_buf[idx + 2u] * 0.65 + halo2_buf[idx + 2u] * 0.35) * params.intensity;
    let ga = clamp(halo1_buf[idx + 3u] * 0.65 + halo2_buf[idx + 3u] * 0.35, 0.0, 1.0);

    if (params.comp_orig == 2) {
        dst_buf[idx] = gr;
        dst_buf[idx + 1u] = gg;
        dst_buf[idx + 2u] = gb;
        dst_buf[idx + 3u] = ga;
        return;
    }

    let or_ = src_buf[idx];
    let og = src_buf[idx + 1u];
    let ob = src_buf[idx + 2u];
    let oa = src_buf[idx + 3u];
    dst_buf[idx] = combine_ch(or_, gr, params.op);
    dst_buf[idx + 1u] = combine_ch(og, gg, params.op);
    dst_buf[idx + 2u] = combine_ch(ob, gb, params.op);
    dst_buf[idx + 3u] = clamp(max(oa, ga), 0.0, 1.0);
}
"#;

/// CC Light Burst / CC Light Rays compute shader.
pub const LIGHT_BURST_WGSL: &str = r#"
struct LightBurstParams {
    w: u32,
    h: u32,
    tap_count: u32,
    has_bounds: u32,
    cx: f32,
    cy: f32,
    inv: f32,
    _pad0: f32,
    bb: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: LightBurstParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read> taps: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> dst_buf: array<f32>;

fn fetch_px(x: i32, y: i32) -> vec4<f32> {
    if (x < 0 || y < 0 || x >= i32(params.w) || y >= i32(params.h)) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let idx = (u32(y) * params.w + u32(x)) * 4u;
    return vec4<f32>(src_buf[idx], src_buf[idx + 1u], src_buf[idx + 2u], src_buf[idx + 3u]);
}

fn sample_bilinear(sx: f32, sy: f32) -> vec4<f32> {
    let x0 = i32(floor(sx));
    let y0 = i32(floor(sy));
    let fx = sx - f32(x0);
    let fy = sy - f32(y0);
    let p00 = fetch_px(x0, y0);
    let p10 = fetch_px(x0 + 1, y0);
    let p01 = fetch_px(x0, y0 + 1);
    let p11 = fetch_px(x0 + 1, y0 + 1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    return p00 * w00 + p10 * w10 + p01 * w01 + p11 * w11;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.w || y >= params.h) {
        return;
    }
    let idx = (y * params.w + x) * 4u;
    let orig = vec4<f32>(src_buf[idx], src_buf[idx + 1u], src_buf[idx + 2u], src_buf[idx + 3u]);
    var acc = vec3<f32>(0.0, 0.0, 0.0);

    if (params.has_bounds != 0u) {
        let xf = f32(x);
        let yf = f32(y);
        let dx = params.cx - xf;
        let dy = params.cy - yf;
        for (var s: u32 = 0u; s < params.tap_count; s = s + 1u) {
            let tap = taps[s];
            let sx = xf + dx * tap.x;
            let sy = yf + dy * tap.x;
            if (sx < params.bb.x || sy < params.bb.y || sx >= params.bb.z || sy >= params.bb.w) {
                continue;
            }
            let sp = sample_bilinear(sx, sy);
            acc = acc + sp.xyz * (sp.w * tap.y);
        }
    }

    let r = orig.x + acc.x * params.inv;
    let g = orig.y + acc.y * params.inv;
    let b = orig.z + acc.z * params.inv;
    let a = max(orig.w, clamp((acc.x + acc.y + acc.z) * params.inv * 0.25, 0.0, 1.0));
    dst_buf[idx] = r;
    dst_buf[idx + 1u] = g;
    dst_buf[idx + 2u] = b;
    dst_buf[idx + 3u] = a;
}
"#;

/// Gradient Ramp compute shader (linear & radial + scatter + blend with original).
pub const GRADIENT_RAMP_WGSL: &str = r#"
struct RampParams {
    w: u32,
    h: u32,
    shape: i32,
    _pad0: u32,
    p0: vec2<f32>,
    v: vec2<f32>,
    len2: f32,
    len: f32,
    scatter: f32,
    blend: f32,
    c0: vec4<f32>,
    c1: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: RampParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst_buf: array<f32>;

fn hash2(x: i32, y: i32, seed: i32) -> f32 {
    var h: u32 = bitcast<u32>(x) * 374761393u + bitcast<u32>(y) * 668265263u + bitcast<u32>(seed) * 1274126177u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0x00FFFFFFu) / 16777215.0;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.w || y >= params.h) {
        return;
    }
    let idx = (y * params.w + x) * 4u;
    let dx = f32(x) + 0.5 - params.p0.x;
    let dy = f32(y) + 0.5 - params.p0.y;
    var t: f32;
    if (params.shape == 1) {
        t = length(vec2<f32>(dx, dy)) / params.len;
    } else {
        t = (dx * params.v.x + dy * params.v.y) / params.len2;
    }
    if (params.scatter > 0.0) {
        t = t + (hash2(i32(x), i32(y), 11) - 0.5) * params.scatter;
    }
    t = clamp(t, 0.0, 1.0);
    let g = params.c0 + (params.c1 - params.c0) * t;
    let orig = vec4<f32>(src_buf[idx], src_buf[idx + 1u], src_buf[idx + 2u], src_buf[idx + 3u]);
    let w_g = 1.0 - params.blend;
    dst_buf[idx] = g.x * w_g + orig.x * params.blend;
    dst_buf[idx + 1u] = g.y * w_g + orig.y * params.blend;
    dst_buf[idx + 2u] = g.z * w_g + orig.z * params.blend;
    dst_buf[idx + 3u] = max(orig.w, g.w * w_g);
}
"#;

/// All 38 EffectCraft / After Effects blend modes in 32-bit float HDR on the GPU.
pub const BLEND38_WGSL: &str = r#"
struct BlendParams {
    w: u32,
    h: u32,
    dst_w: u32,
    src_w: u32,
    mode: u32,
    seed_mix: u32,
    opacity: f32,
    _pad0: u32,
};

@group(0) @binding(0) var<uniform> params: BlendParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst_buf: array<f32>;

fn luma_rgb(c: vec3<f32>) -> f32 {
    return 0.299 * c.x + 0.587 * c.y + 0.114 * c.z;
}

fn sat_rgb(c: vec3<f32>) -> f32 {
    return max(max(c.x, c.y), c.z) - min(min(c.x, c.y), c.z);
}

fn clip_color(c_in: vec3<f32>) -> vec3<f32> {
    var c = c_in;
    let l = luma_rgb(c);
    let n = min(min(c.x, c.y), c.z);
    let x = max(max(c.x, c.y), c.z);
    if (n < 0.0 && abs(l - n) > 1e-6) {
        let f = l / (l - n);
        c = vec3<f32>(l) + (c - vec3<f32>(l)) * f;
    }
    if (x > 1.0 && abs(x - l) > 1e-6) {
        let f = (1.0 - l) / (x - l);
        c = vec3<f32>(l) + (c - vec3<f32>(l)) * f;
    }
    return c;
}

fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
    let d = l - luma_rgb(c);
    return clip_color(c + vec3<f32>(d));
}

fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    var arr = array<f32, 3>(c.x, c.y, c.z);
    var idx = array<u32, 3>(0u, 1u, 2u);
    if (arr[idx[0]] > arr[idx[1]]) { let t = idx[0]; idx[0] = idx[1]; idx[1] = t; }
    if (arr[idx[1]] > arr[idx[2]]) { let t = idx[1]; idx[1] = idx[2]; idx[2] = t; }
    if (arr[idx[0]] > arr[idx[1]]) { let t = idx[0]; idx[0] = idx[1]; idx[1] = t; }
    var res = array<f32, 3>(0.0, 0.0, 0.0);
    let span = arr[idx[2]] - arr[idx[0]];
    if (span > 1e-6) {
        res[idx[1]] = ((arr[idx[1]] - arr[idx[0]]) * s) / span;
        res[idx[2]] = s;
        res[idx[0]] = 0.0;
    }
    return vec3<f32>(res[0], res[1], res[2]);
}

fn hash_u32(x_in: u32) -> f32 {
    var x = x_in;
    x = x ^ (x >> 16u);
    x = x * 0x7FEB352Du;
    x = x ^ (x >> 15u);
    x = x * 0x846CA68Bu;
    x = x ^ (x >> 16u);
    return f32(x) / 4294967295.0;
}

fn ch_color_burn(b: f32, s: f32) -> f32 {
    if (b >= 1.0) { return 1.0; }
    if (s <= 1e-6) { return 0.0; }
    return 1.0 - min((1.0 - b) / s, 1.0);
}

fn ch_classic_burn(b: f32, s: f32) -> f32 {
    if (s <= 1e-6) { return 0.0; }
    return clamp(1.0 - (1.0 - b) / s, 0.0, 1.0);
}

fn ch_color_dodge(b: f32, s: f32) -> f32 {
    if (b <= 0.0) { return 0.0; }
    if (s >= 1.0 - 1e-6) { return 1.0; }
    return min(b / (1.0 - s), 1.0);
}

fn ch_classic_dodge(b: f32, s: f32) -> f32 {
    if (s >= 1.0 - 1e-6) { return 1.0; }
    return clamp(b / (1.0 - s), 0.0, 1.0);
}

fn ch_overlay(b: f32, s: f32) -> f32 {
    if (b < 0.5) { return 2.0 * b * s; }
    return 1.0 - 2.0 * (1.0 - b) * (1.0 - s);
}

fn ch_soft_light(b: f32, s: f32) -> f32 {
    let bc = clamp(b, 0.0, 1.0);
    if (s <= 0.5) {
        return bc - (1.0 - 2.0 * s) * bc * (1.0 - bc);
    }
    var d: f32;
    if (bc <= 0.25) {
        d = ((16.0 * bc - 12.0) * bc + 4.0) * bc;
    } else {
        d = sqrt(bc);
    }
    return bc + (2.0 * s - 1.0) * (d - bc);
}

fn ch_hard_light(b: f32, s: f32) -> f32 {
    if (s < 0.5) { return 2.0 * b * s; }
    return 1.0 - 2.0 * (1.0 - b) * (1.0 - s);
}

fn ch_vivid_light(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return ch_color_burn(b, 2.0 * s); }
    return ch_color_dodge(b, 2.0 * s - 1.0);
}

fn ch_pin_light(b: f32, s: f32) -> f32 {
    if (s < 0.5) { return min(b, 2.0 * s); }
    return max(b, 2.0 * s - 1.0);
}

fn eval_blend_rgb(b: vec3<f32>, s: vec3<f32>, mode: u32) -> vec3<f32> {
    switch (mode) {
        case 3u: { return min(b, s); } // Darken
        case 4u: { return b * s; } // Multiply
        case 5u: { return vec3<f32>(ch_color_burn(b.x, s.x), ch_color_burn(b.y, s.y), ch_color_burn(b.z, s.z)); }
        case 6u: { return vec3<f32>(ch_classic_burn(b.x, s.x), ch_classic_burn(b.y, s.y), ch_classic_burn(b.z, s.z)); }
        case 7u: { return max(b + s - vec3<f32>(1.0), vec3<f32>(0.0)); } // LinearBurn
        case 8u: { if (luma_rgb(s) < luma_rgb(b)) { return s; } else { return b; } } // DarkerColor
        case 9u, 14u: { return b + s; } // Add, LinearDodge
        case 10u: { return max(b, s); } // Lighten
        case 11u: { return b + s - clamp(b, vec3<f32>(0.0), vec3<f32>(1.0)) * clamp(s, vec3<f32>(0.0), vec3<f32>(1.0)); } // Screen
        case 12u: { return vec3<f32>(ch_color_dodge(b.x, s.x), ch_color_dodge(b.y, s.y), ch_color_dodge(b.z, s.z)); }
        case 13u: { return vec3<f32>(ch_classic_dodge(b.x, s.x), ch_classic_dodge(b.y, s.y), ch_classic_dodge(b.z, s.z)); }
        case 15u: { if (luma_rgb(s) > luma_rgb(b)) { return s; } else { return b; } } // LighterColor
        case 16u: { return vec3<f32>(ch_overlay(b.x, s.x), ch_overlay(b.y, s.y), ch_overlay(b.z, s.z)); }
        case 17u: { return vec3<f32>(ch_soft_light(b.x, s.x), ch_soft_light(b.y, s.y), ch_soft_light(b.z, s.z)); }
        case 18u: { return vec3<f32>(ch_hard_light(b.x, s.x), ch_hard_light(b.y, s.y), ch_hard_light(b.z, s.z)); }
        case 19u: { return b + 2.0 * s - vec3<f32>(1.0); } // LinearLight
        case 20u: { return vec3<f32>(ch_vivid_light(b.x, s.x), ch_vivid_light(b.y, s.y), ch_vivid_light(b.z, s.z)); }
        case 21u: { return vec3<f32>(ch_pin_light(b.x, s.x), ch_pin_light(b.y, s.y), ch_pin_light(b.z, s.z)); }
        case 22u: {
            return vec3<f32>(
                select(0.0, 1.0, b.x + s.x >= 1.0),
                select(0.0, 1.0, b.y + s.y >= 1.0),
                select(0.0, 1.0, b.z + s.z >= 1.0)
            );
        }
        case 23u: { return abs(b - s); } // Difference
        case 24u: { return abs(clamp(b, vec3<f32>(0.0), vec3<f32>(1.0)) - clamp(s, vec3<f32>(0.0), vec3<f32>(1.0))); }
        case 25u: { return b + s - 2.0 * b * s; } // Exclusion
        case 26u: { return max(b - s, vec3<f32>(0.0)); } // Subtract
        case 27u: {
            let rx = select(b.x / s.x, select(1.0, 0.0, b.x <= 0.0), s.x <= 1e-6);
            let ry = select(b.y / s.y, select(1.0, 0.0, b.y <= 0.0), s.y <= 1e-6);
            let rz = select(b.z / s.z, select(1.0, 0.0, b.z <= 0.0), s.z <= 1e-6);
            return vec3<f32>(rx, ry, rz);
        }
        case 28u: {
            let bc = clamp(b, vec3<f32>(0.0), vec3<f32>(1.0));
            let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
            return set_lum(set_sat(sc, sat_rgb(bc)), luma_rgb(bc));
        }
        case 29u: {
            let bc = clamp(b, vec3<f32>(0.0), vec3<f32>(1.0));
            let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
            return set_lum(set_sat(bc, sat_rgb(sc)), luma_rgb(bc));
        }
        case 30u: {
            let bc = clamp(b, vec3<f32>(0.0), vec3<f32>(1.0));
            let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
            return set_lum(sc, luma_rgb(bc));
        }
        case 31u: {
            let bc = clamp(b, vec3<f32>(0.0), vec3<f32>(1.0));
            let sc = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
            return set_lum(bc, luma_rgb(sc));
        }
        default: { return s; }
    }
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.w || y >= params.h) {
        return;
    }
    let si = (y * params.src_w + x) * 4u;
    let di = (y * params.dst_w + x) * 4u;
    let src = vec4<f32>(src_buf[si], src_buf[si + 1u], src_buf[si + 2u], src_buf[si + 3u]);
    let dst = vec4<f32>(dst_buf[di], dst_buf[di + 1u], dst_buf[di + 2u], dst_buf[di + 3u]);

    let op = clamp(params.opacity, 0.0, 1.0);
    let da = clamp(dst.w, 0.0, 1.0);
    let sa = clamp(src.w * op, 0.0, 1.0);
    let mode = params.mode;

    var res = dst;
    if (mode == 32u) { // StencilAlpha
        res = vec4<f32>(dst.xyz, clamp(da * sa, 0.0, 1.0));
    } else if (mode == 33u) { // StencilLuma
        let mask = clamp(luma_rgb(src.xyz), 0.0, 1.0) * sa;
        res = vec4<f32>(dst.xyz, clamp(da * mask, 0.0, 1.0));
    } else if (mode == 34u) { // SilhouetteAlpha
        res = vec4<f32>(dst.xyz, clamp(da * (1.0 - sa), 0.0, 1.0));
    } else if (mode == 35u) { // SilhouetteLuma
        let mask = clamp(luma_rgb(src.xyz), 0.0, 1.0) * sa;
        res = vec4<f32>(dst.xyz, clamp(da * (1.0 - mask), 0.0, 1.0));
    } else if (mode == 36u) { // AlphaAdd
        if (sa > 1e-7) {
            let out_a = clamp(da + sa, 0.0, 1.0);
            if (out_a <= 1e-7) {
                res = vec4<f32>(0.0);
            } else {
                let rem_d = max(out_a - sa, 0.0);
                res = vec4<f32>((src.xyz * sa + dst.xyz * rem_d) / out_a, out_a);
            }
        }
    } else if (mode == 37u) { // LuminescentPremul
        if (sa > 1e-7 || abs(src.x) > 1e-7 || abs(src.y) > 1e-7 || abs(src.z) > 1e-7) {
            let out_a = clamp(sa + da * (1.0 - sa), 0.0, 1.0);
            let premul = dst.xyz * da + src.xyz * op;
            if (out_a <= 1e-7) {
                res = vec4<f32>(premul, 0.0);
            } else {
                res = vec4<f32>(premul / out_a, out_a);
            }
        }
    } else if (mode == 1u || mode == 2u) { // Dissolve, DancingDissolve
        if (sa > 1e-7) {
            if (sa >= 1.0 - 1e-6) {
                res = vec4<f32>(src.xyz, 1.0);
            } else {
                let px_seed = (y * 0x27D4EB2Du ^ params.seed_mix) ^ (x * 0x165667B1u);
                if (sa > hash_u32(px_seed)) {
                    res = vec4<f32>(src.xyz, 1.0);
                }
            }
        }
    } else if (sa > 1e-7) {
        let out_a = sa + da * (1.0 - sa);
        if (out_a <= 1e-7) {
            res = vec4<f32>(0.0);
        } else {
            let blended = eval_blend_rgb(dst.xyz, src.xyz, mode);
            let w_src = sa * (1.0 - da);
            let w_dst = da * (1.0 - sa);
            let w_both = sa * da;
            let rgb = (src.xyz * w_src + dst.xyz * w_dst + blended * w_both) / out_a;
            res = vec4<f32>(rgb, clamp(out_a, 0.0, 1.0));
        }
    }

    dst_buf[di] = res.x;
    dst_buf[di + 1u] = res.y;
    dst_buf[di + 2u] = res.z;
    dst_buf[di + 3u] = res.w;
}
"#;

/// 2D affine inverse-mapping warp compute shader (bilinear & nearest).
pub const WARP_2D_WGSL: &str = r#"
struct WarpParams {
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    ia: f32,
    ib: f32,
    ic: f32,
    id: f32,
    itx: f32,
    ity: f32,
    quality_best: u32,
    _pad0: u32,
};

@group(0) @binding(0) var<uniform> params: WarpParams;
@group(0) @binding(1) var<storage, read> src_buf: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst_buf: array<f32>;

fn fetch_px(x: i32, y: i32) -> vec4<f32> {
    if (x < 0 || y < 0 || x >= i32(params.src_w) || y >= i32(params.src_h)) {
        return vec4<f32>(0.0);
    }
    let idx = (u32(y) * params.src_w + u32(x)) * 4u;
    return vec4<f32>(src_buf[idx], src_buf[idx + 1u], src_buf[idx + 2u], src_buf[idx + 3u]);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= params.out_w || y >= params.out_h) {
        return;
    }
    let idx = (y * params.out_w + x) * 4u;
    if (x < params.min_x || x >= params.max_x || y < params.min_y || y >= params.max_y) {
        dst_buf[idx] = 0.0;
        dst_buf[idx + 1u] = 0.0;
        dst_buf[idx + 2u] = 0.0;
        dst_buf[idx + 3u] = 0.0;
        return;
    }

    let dx = f32(x) + 0.5;
    let dy = f32(y) + 0.5;
    let sx = params.ia * dx + params.ic * dy + params.itx - 0.5;
    let sy = params.ib * dx + params.id * dy + params.ity - 0.5;
    let sw = f32(params.src_w);
    let sh = f32(params.src_h);
    if (sx < -1.0 || sy < -1.0 || sx > sw || sy > sh) {
        dst_buf[idx] = 0.0;
        dst_buf[idx + 1u] = 0.0;
        dst_buf[idx + 2u] = 0.0;
        dst_buf[idx + 3u] = 0.0;
        return;
    }

    var px: vec4<f32>;
    if (params.quality_best != 0u) {
        let x0 = i32(floor(sx));
        let y0 = i32(floor(sy));
        let fx = sx - f32(x0);
        let fy = sy - f32(y0);
        let p00 = fetch_px(x0, y0);
        let p10 = fetch_px(x0 + 1, y0);
        let p01 = fetch_px(x0, y0 + 1);
        let p11 = fetch_px(x0 + 1, y0 + 1);
        px = p00 * ((1.0 - fx) * (1.0 - fy))
           + p10 * (fx * (1.0 - fy))
           + p01 * ((1.0 - fx) * fy)
           + p11 * (fx * fy);
    } else {
        px = fetch_px(i32(round(sx)), i32(round(sy)));
    }

    if (px.w > 1e-6 || abs(px.x) > 1e-6 || abs(px.y) > 1e-6 || abs(px.z) > 1e-6) {
        dst_buf[idx] = px.x;
        dst_buf[idx + 1u] = px.y;
        dst_buf[idx + 2u] = px.z;
        dst_buf[idx + 3u] = px.w;
    } else {
        dst_buf[idx] = 0.0;
        dst_buf[idx + 1u] = 0.0;
        dst_buf[idx + 2u] = 0.0;
        dst_buf[idx + 3u] = 0.0;
    }
}
"#;
