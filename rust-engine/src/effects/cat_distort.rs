//! Distort category (39 built-in effects: `ec.distort.*`).
//! Real 32-bit float HDR spatial warping and resampling: Coons-patch Bezier Warp,
//! 3x3 projective Corner Pin & Perspective Pin, 2D affine Transform, multi-octave fBm
//! Turbulent Displace, 3D cylinder Page Curl, Moving-Least-Squares Puppet, Bulge,
//! Spherize, Optics Compensation, Magnify, Twirl, Polar Coordinates, Wave Warp, Ripple,
//! Mirror, Offset, Displacement Map, Mesh Warp, Liquify, Bend, Slant, Split, Tiles,
//! Smear, Organic Displacement, Reshape, Warp (15 styles), Detail-preserving Upscale,
//! Rolling Shutter Repair, and Warp Stabilizer.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::model::{ImageF32, PropValue};

use super::types::{EffectContext, EffectParamSpec, EffectSpec};

// ---------------------------------------------------------------------------
// Parameter lookup helpers
// ---------------------------------------------------------------------------

fn pf32(params: &HashMap<String, PropValue>, keys: &[&str], default: f32) -> f32 {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_f64()) {
            if v.is_finite() {
                return v as f32;
            }
        }
    }
    default
}

fn pi32(params: &HashMap<String, PropValue>, keys: &[&str], default: i32) -> i32 {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_i32()) {
            return v;
        }
    }
    default
}

fn pbool(params: &HashMap<String, PropValue>, keys: &[&str], default: bool) -> bool {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_bool()) {
            return v;
        }
    }
    default
}

fn pvec2(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 2]) -> [f32; 2] {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_vec2()) {
            if v[0].is_finite() && v[1].is_finite() {
                return [v[0] as f32, v[1] as f32];
            }
        }
    }
    default
}

fn pcolor(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 4]) -> [f32; 4] {
    for &k in keys {
        if let Some(c) = params.get(k).and_then(|v| v.as_color()) {
            return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
        }
    }
    default
}

fn player_ref(params: &HashMap<String, PropValue>, keys: &[&str]) -> Option<u64> {
    for &k in keys {
        if let Some(id) = params.get(k).and_then(|v| v.as_layer_ref()) {
            return Some(id);
        }
    }
    None
}

#[inline]
fn resolve_point(
    params: &HashMap<String, PropValue>,
    keys: &[&str],
    frac_x: f32,
    frac_y: f32,
    w: f32,
    h: f32,
) -> [f32; 2] {
    pvec2(params, keys, [w * frac_x, h * frac_y])
}

// ---------------------------------------------------------------------------
// Sampling, edge modes, color, and math helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeMode {
    Transparent,
    Clamp,
    Wrap,
    Mirror,
}

#[inline]
fn reflect_coord(v: f32, max: f32) -> f32 {
    if max <= 0.0 {
        return 0.0;
    }
    let period = 2.0 * max;
    let m = v.rem_euclid(period);
    if m <= max { m } else { period - m }
}

fn sample_wrapped(img: &ImageF32, x: f32, y: f32) -> [f32; 4] {
    if img.is_empty() || !x.is_finite() || !y.is_finite() {
        return [0.0; 4];
    }
    let wi = img.width as i32;
    let hi = img.height as i32;
    let wf = img.width as f32;
    let hf = img.height as f32;
    let wx = x.rem_euclid(wf);
    let wy = y.rem_euclid(hf);
    let x0 = wx.floor() as i32;
    let y0 = wy.floor() as i32;
    let fx = wx - x0 as f32;
    let fy = wy - y0 as f32;
    let ix0 = x0.rem_euclid(wi);
    let ix1 = (x0 + 1).rem_euclid(wi);
    let iy0 = y0.rem_euclid(hi);
    let iy1 = (y0 + 1).rem_euclid(hi);
    let p00 = img.get_pixel(ix0, iy0);
    let p10 = img.get_pixel(ix1, iy0);
    let p01 = img.get_pixel(ix0, iy1);
    let p11 = img.get_pixel(ix1, iy1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    [
        p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
        p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
        p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
        p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11,
    ]
}

#[inline]
fn sample_edge(img: &ImageF32, x: f32, y: f32, mode: EdgeMode) -> [f32; 4] {
    if !x.is_finite() || !y.is_finite() || img.is_empty() {
        return [0.0; 4];
    }
    match mode {
        EdgeMode::Transparent => img.sample_bilinear(x, y),
        EdgeMode::Clamp => img.sample_bilinear_clamped(x, y),
        EdgeMode::Wrap => sample_wrapped(img, x, y),
        EdgeMode::Mirror => {
            let rx = reflect_coord(x, (img.width - 1) as f32);
            let ry = reflect_coord(y, (img.height - 1) as f32);
            img.sample_bilinear_clamped(rx, ry)
        }
    }
}

#[inline]
fn sample_bicubic_transparent(img: &ImageF32, x: f32, y: f32) -> [f32; 4] {
    if img.is_empty() || !x.is_finite() || !y.is_finite() {
        return [0.0; 4];
    }
    let wf = img.width as f32;
    let hf = img.height as f32;
    if x < -1.0 || y < -1.0 || x > wf || y > hf {
        return [0.0; 4];
    }
    let mut p = img.sample_bicubic(x, y);
    let edge_x = (x + 1.0).min(wf - x).clamp(0.0, 1.0);
    let edge_y = (y + 1.0).min(hf - y).clamp(0.0, 1.0);
    p[3] = (p[3] * edge_x * edge_y).clamp(0.0, 1.0);
    p
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-8 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let d = max - min;
    if d <= 1e-7 {
        return [0.0, 0.0, l];
    }
    let denom = 1.0 - (2.0 * l - 1.0).abs();
    let s = if denom > 1e-7 { (d / denom).clamp(0.0, 1.0) } else { 0.0 };
    let h = if (max - r).abs() <= 1e-7 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() <= 1e-7 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    [h.rem_euclid(1.0), s, l]
}

fn channel_value(px: [f32; 4], ch: i32) -> f32 {
    match ch {
        0 => px[0],
        1 => px[1],
        2 => px[2],
        3 => px[3],
        4 => luma(px),
        5 => rgb_to_hsl(px[0], px[1], px[2])[0],
        6 => rgb_to_hsl(px[0], px[1], px[2])[2],
        7 => rgb_to_hsl(px[0], px[1], px[2])[1],
        8 => 1.0,
        _ => 0.5,
    }
}

#[inline]
fn lerp_px(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let u = 1.0 - t;
    [
        a[0] * u + b[0] * t,
        a[1] * u + b[1] * t,
        a[2] * u + b[2] * t,
        a[3] * u + b[3] * t,
    ]
}

#[inline]
fn composite_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3].clamp(0.0, 1.0);
    let da = dst[3].clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-7 {
        return [0.0; 4];
    }
    let inv = 1.0 / out_a;
    let dw = da * (1.0 - sa);
    [
        (src[0] * sa + dst[0] * dw) * inv,
        (src[1] * sa + dst[1] * dw) * inv,
        (src[2] * sa + dst[2] * dw) * inv,
        out_a,
    ]
}

#[inline]
fn hash3(ix: i32, iy: i32, iz: i32, seed: u32) -> f32 {
    let mut n = (ix as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((iy as u32).wrapping_mul(668_265_263))
        .wrapping_add((iz as u32).wrapping_mul(2_147_483_647))
        .wrapping_add(seed.wrapping_mul(1_597_334_677));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn value_noise_3d(x: f32, y: f32, z: f32, seed: u32, quintic: bool) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let fz = z - iz as f32;
    let fade = |t: f32| {
        if quintic {
            t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
        } else {
            t * t * (3.0 - 2.0 * t)
        }
    };
    let u = fade(fx);
    let v = fade(fy);
    let w = fade(fz);

    let c000 = hash3(ix, iy, iz, seed);
    let c100 = hash3(ix + 1, iy, iz, seed);
    let c010 = hash3(ix, iy + 1, iz, seed);
    let c110 = hash3(ix + 1, iy + 1, iz, seed);
    let c001 = hash3(ix, iy, iz + 1, seed);
    let c101 = hash3(ix + 1, iy, iz + 1, seed);
    let c011 = hash3(ix, iy + 1, iz + 1, seed);
    let c111 = hash3(ix + 1, iy + 1, iz + 1, seed);

    let x00 = c000 + (c100 - c000) * u;
    let x10 = c010 + (c110 - c010) * u;
    let x01 = c001 + (c101 - c001) * u;
    let x11 = c011 + (c111 - c011) * u;
    let y0 = x00 + (x10 - x00) * v;
    let y1 = x01 + (x11 - x01) * v;
    (y0 + (y1 - y0) * w) * 2.0 - 1.0
}

fn fbm_3d(x: f32, y: f32, z: f32, octaves: f32, seed: u32, quintic: bool) -> f32 {
    let oct_clamped = octaves.clamp(1.0, 10.0);
    let whole = oct_clamped.floor() as i32;
    let frac = oct_clamped - whole as f32;
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let mut freq = 1.0_f32;
    let mut norm = 0.0_f32;
    for i in 0..whole {
        sum += amp * value_noise_3d(x * freq, y * freq, z * freq, seed.wrapping_add(i as u32 * 97), quintic);
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    if frac > 1e-4 {
        let a = amp * frac;
        sum += a * value_noise_3d(x * freq, y * freq, z * freq, seed.wrapping_add(whole as u32 * 97), quintic);
        norm += a;
    }
    if norm > 0.0 { sum / norm } else { 0.0 }
}

/// Solves a 3x3 projective homography `H` mapping 4 destination points `dst[i]` to
/// 4 source points `src[i]` (so `src ~ H * dst` in homogeneous coordinates).
fn solve_homography(dst: [[f64; 2]; 4], src: [[f64; 2]; 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0_f64; 9]; 8];
    for i in 0..4 {
        let x = dst[i][0];
        let y = dst[i][1];
        let u = src[i][0];
        let v = src[i][1];
        let r0 = i * 2;
        let r1 = r0 + 1;
        a[r0] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[r1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }

    // Gaussian elimination with partial pivoting
    for col in 0..8 {
        let mut pivot_row = col;
        let mut pivot_val = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            if row[col].abs() > pivot_val {
                pivot_val = row[col].abs();
                pivot_row = r;
            }
        }
        if pivot_val < 1e-12 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
        }
        let inv_p = 1.0 / a[col][col];
        for c in col..9 {
            a[col][c] *= inv_p;
        }
        for r in 0..8 {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor.abs() > 1e-15 {
                for c in col..9 {
                    a[r][c] -= factor * a[col][c];
                }
            }
        }
    }

    Some([
        a[0][8], a[1][8], a[2][8],
        a[3][8], a[4][8], a[5][8],
        a[6][8], a[7][8], 1.0,
    ])
}

#[inline]
fn apply_homography(h: &[f64; 9], x: f64, y: f64) -> Option<(f32, f32)> {
    let w = h[6] * x + h[7] * y + h[8];
    if w.abs() < 1e-9 || !w.is_finite() {
        return None;
    }
    let u = (h[0] * x + h[1] * y + h[2]) / w;
    let v = (h[3] * x + h[4] * y + h[5]) / w;
    if u.is_finite() && v.is_finite() {
        Some((u as f32, v as f32))
    } else {
        None
    }
}

#[inline]
fn cubic_bezier_2d(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let b0 = u * u * u;
    let b1 = 3.0 * u * u * t;
    let b2 = 3.0 * u * t * t;
    let b3 = t * t * t;
    [
        b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
        b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1],
    ]
}

#[inline]
fn cubic_bezier_deriv_2d(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let d0 = 3.0 * u * u;
    let d1 = 6.0 * u * t;
    let d2 = 3.0 * t * t;
    [
        d0 * (p1[0] - p0[0]) + d1 * (p2[0] - p1[0]) + d2 * (p3[0] - p2[0]),
        d0 * (p1[1] - p0[1]) + d1 * (p2[1] - p1[1]) + d2 * (p3[1] - p2[1]),
    ]
}

#[inline]
fn pin_mask(x: f32, y: f32, w: f32, h: f32, mode: i32) -> f32 {
    let u = (x / (w - 1.0).max(1.0)).clamp(0.0, 1.0);
    let v = (y / (h - 1.0).max(1.0)).clamp(0.0, 1.0);
    let left = smoothstep(0.0, 0.15, u);
    let right = smoothstep(0.0, 0.15, 1.0 - u);
    let top = smoothstep(0.0, 0.15, v);
    let bottom = smoothstep(0.0, 0.15, 1.0 - v);
    match mode {
        1 => left * right * top * bottom, // Pin All
        2 => left * right,                // Pin Horizontally (left & right edges)
        3 => top * bottom,                // Pin Vertically (top & bottom edges)
        4 => left * right * bottom,       // All Except Top
        5 => left * right * top,          // All Except Bottom
        6 => right * top * bottom,        // All Except Left
        7 => left * top * bottom,         // All Except Right
        _ => 1.0,                         // None
    }
}

/// Estimates coarse global translation `(dx, dy)` between `prev` and `curr`
/// using sparse luminance block matching.
fn estimate_global_motion(prev: &ImageF32, curr: &ImageF32) -> (f32, f32, f32, f32) {
    if prev.is_empty() || curr.is_empty() || prev.width != curr.width || prev.height != curr.height {
        return (0.0, 0.0, 0.0, 1.0);
    }
    let w = curr.width as i32;
    let h = curr.height as i32;
    if w < 16 || h < 16 {
        return (0.0, 0.0, 0.0, 1.0);
    }
    let search = (w.min(h) / 16).clamp(2, 12);
    let step_x = (w / 5).max(4);
    let step_y = (h / 5).max(4);
    let mut sum_dx = 0.0_f32;
    let mut sum_dy = 0.0_f32;
    let mut count = 0.0_f32;
    let mut samples: Vec<(f32, f32, f32, f32)> = Vec::new();

    for gy in (step_y..h - step_y).step_by(step_y as usize) {
        for gx in (step_x..w - step_x).step_by(step_x as usize) {
            let mut best_dx = 0_i32;
            let mut best_dy = 0_i32;
            let mut best_sad = f32::INFINITY;
            for dy in (-search..=search).step_by(2) {
                for dx in (-search..=search).step_by(2) {
                    let mut sad = 0.0_f32;
                    for oy in [-2_i32, 0, 2] {
                        for ox in [-2_i32, 0, 2] {
                            let c = luma(curr.get_pixel_clamped(gx + ox, gy + oy));
                            let p = luma(prev.get_pixel_clamped(gx + ox - dx, gy + oy - dy));
                            sad += (c - p).abs();
                        }
                    }
                    if sad < best_sad {
                        best_sad = sad;
                        best_dx = dx;
                        best_dy = dy;
                    }
                }
            }
            sum_dx += best_dx as f32;
            sum_dy += best_dy as f32;
            count += 1.0;
            samples.push((gx as f32, gy as f32, best_dx as f32, best_dy as f32));
        }
    }

    if count <= 0.0 {
        return (0.0, 0.0, 0.0, 1.0);
    }
    let mean_dx = sum_dx / count;
    let mean_dy = sum_dy / count;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let mut rot_num = 0.0_f32;
    let mut scale_num = 0.0_f32;
    let mut denom = 0.0_f32;
    for &(px, py, vx, vy) in &samples {
        let rx = px - cx;
        let ry = py - cy;
        let r2 = rx * rx + ry * ry;
        if r2 > 1.0 {
            let dvx = vx - mean_dx;
            let dvy = vy - mean_dy;
            rot_num += rx * dvy - ry * dvx;
            scale_num += rx * dvx + ry * dvy;
            denom += r2;
        }
    }
    let dtheta = if denom > 1e-3 { (rot_num / denom).clamp(-0.25, 0.25) } else { 0.0 };
    let dscale = if denom > 1e-3 { (1.0 + scale_num / denom).clamp(0.85, 1.15) } else { 1.0 };
    (mean_dx, mean_dy, dtheta, dscale)
}

// ---------------------------------------------------------------------------
// Effect specifications (all 39 Distort effects)
// ---------------------------------------------------------------------------

/// Returns specifications for all 39 built-in Distort effects (`ec.distort.*`).
pub fn specs() -> Vec<EffectSpec> {
    let make = |id: &str, name: &str, gpu: bool, params: Vec<EffectParamSpec>| EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: "Distort".to_string(),
        ae_supports_gpu: gpu,
        gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated(id),
        supports_32bpc: true,
        is_audio: false,
        params,
    };

    vec![
        // 1. Bezier Warp
        make(
            "ec.distort.bezierwarp",
            "Bezier Warp",
            true,
            vec![
                EffectParamSpec::point2d("top_left_vertex", "Top Left Vertex", 0.0, 0.0),
                EffectParamSpec::point2d("top_left_tangent", "Top Left Tangent", 640.0, 0.0),
                EffectParamSpec::point2d("top_right_tangent", "Top Right Tangent", 1280.0, 0.0),
                EffectParamSpec::point2d("top_right_vertex", "Top Right Vertex", 1920.0, 0.0),
                EffectParamSpec::point2d("right_top_tangent", "Right Top Tangent", 1920.0, 360.0),
                EffectParamSpec::point2d("right_bottom_tangent", "Right Bottom Tangent", 1920.0, 720.0),
                EffectParamSpec::point2d("bottom_right_vertex", "Bottom Right Vertex", 1920.0, 1080.0),
                EffectParamSpec::point2d("bottom_right_tangent", "Bottom Right Tangent", 1280.0, 1080.0),
                EffectParamSpec::point2d("bottom_left_tangent", "Bottom Left Tangent", 640.0, 1080.0),
                EffectParamSpec::point2d("bottom_left_vertex", "Bottom Left Vertex", 0.0, 1080.0),
                EffectParamSpec::point2d("left_bottom_tangent", "Left Bottom Tangent", 0.0, 720.0),
                EffectParamSpec::point2d("left_top_tangent", "Left Top Tangent", 0.0, 360.0),
                EffectParamSpec::slider("quality", "Quality", 5.0, 1.0, 10.0, ""),
            ],
        ),
        // 2. Bulge
        make(
            "ec.distort.bulge",
            "Bulge",
            true,
            vec![
                EffectParamSpec::slider("horizontal_radius", "Horizontal Radius", 240.0, 0.0, 4000.0, "px"),
                EffectParamSpec::slider("vertical_radius", "Vertical Radius", 240.0, 0.0, 4000.0, "px"),
                EffectParamSpec::point2d("bulge_center", "Bulge Center", 960.0, 540.0),
                EffectParamSpec::slider("bulge_height", "Bulge Height", 1.0, -4.0, 4.0, ""),
                EffectParamSpec::slider("taper_radius", "Taper Radius", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("pinning", "Pin All Edges", false),
            ],
        ),
        // 3. Corner Pin
        make(
            "ec.distort.cornerpin",
            "Corner Pin",
            true,
            vec![
                EffectParamSpec::point2d("upper_left", "Upper Left", 0.0, 0.0),
                EffectParamSpec::point2d("upper_right", "Upper Right", 1920.0, 0.0),
                EffectParamSpec::point2d("lower_left", "Lower Left", 0.0, 1080.0),
                EffectParamSpec::point2d("lower_right", "Lower Right", 1920.0, 1080.0),
            ],
        ),
        // 4. Directional Smear
        make(
            "ec.distort.ccsmear",
            "Directional Smear",
            true,
            vec![
                EffectParamSpec::point2d("from", "From", 768.0, 540.0),
                EffectParamSpec::point2d("to", "To", 1152.0, 540.0),
                EffectParamSpec::slider("reach", "Reach", 100.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("radius", "Radius", 150.0, 1.0, 2000.0, "px"),
            ],
        ),
        // 5. Displacement Map
        make(
            "ec.distort.displacementmap",
            "Displacement Map",
            true,
            vec![
                EffectParamSpec::layer_ref("displacement_map_layer", "Displacement Map Layer"),
                EffectParamSpec::popup(
                    "use_for_horizontal",
                    "Use For Horizontal Displacement",
                    0,
                    &["Red", "Green", "Blue", "Alpha", "Luminance", "Hue", "Lightness", "Saturation", "Full", "Off"],
                ),
                EffectParamSpec::slider("max_horizontal_displacement", "Max Horizontal Displacement", 5.0, -2000.0, 2000.0, "px"),
                EffectParamSpec::popup(
                    "use_for_vertical",
                    "Use For Vertical Displacement",
                    1,
                    &["Red", "Green", "Blue", "Alpha", "Luminance", "Hue", "Lightness", "Saturation", "Full", "Off"],
                ),
                EffectParamSpec::slider("max_vertical_displacement", "Max Vertical Displacement", 5.0, -2000.0, 2000.0, "px"),
                EffectParamSpec::popup(
                    "displacement_map_behavior",
                    "Displacement Map Behavior",
                    1,
                    &["Center Map", "Stretch Map to Fit", "Tile Map"],
                ),
                EffectParamSpec::popup(
                    "edge_behavior",
                    "Edge Behavior",
                    2,
                    &["Transparent", "Wrap Pixels Around", "Repeat Edge Pixels"],
                ),
            ],
        ),
        // 6. Dual Lens Warp
        make(
            "ec.distort.ccflomotion",
            "Dual Lens Warp",
            true,
            vec![
                EffectParamSpec::point2d("knot_1", "Knot 1", 576.0, 540.0),
                EffectParamSpec::slider("amount_1", "Amount 1", 25.0, -100.0, 100.0, "%"),
                EffectParamSpec::point2d("knot_2", "Knot 2", 1344.0, 540.0),
                EffectParamSpec::slider("amount_2", "Amount 2", 25.0, -100.0, 100.0, "%"),
                EffectParamSpec::popup("falloff", "Falloff", 1, &["Linear", "Smooth", "Exponential"]),
                EffectParamSpec::checkbox("antispill", "Antispill", false),
            ],
        ),
        // 7. Dual Split Warp
        make(
            "ec.distort.ccsplit2",
            "Dual Split Warp",
            true,
            vec![
                EffectParamSpec::point2d("point_a", "Point A", 576.0, 540.0),
                EffectParamSpec::point2d("point_b", "Point B", 1344.0, 540.0),
                EffectParamSpec::slider("split_1", "Split 1", 25.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("split_2", "Split 2", 25.0, 0.0, 200.0, "%"),
            ],
        ),
        // 8. Flexible Bend
        make(
            "ec.distort.ccbender",
            "Flexible Bend",
            true,
            vec![
                EffectParamSpec::slider("amount", "Amount", 25.0, -500.0, 500.0, "%"),
                EffectParamSpec::point2d("top", "Top", 960.0, 108.0),
                EffectParamSpec::point2d("base", "Base", 960.0, 972.0),
                EffectParamSpec::popup("style", "Style", 0, &["Marilyn", "Boxer", "Sharp", "Mariner", "Boxer (2)"]),
                EffectParamSpec::popup("area", "Area", 0, &["Complete", "Above Base", "Between"]),
            ],
        ),
        // 9. Lens Distortion
        make(
            "ec.distort.cclens",
            "Lens Distortion",
            true,
            vec![
                EffectParamSpec::slider("size", "Size", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("convergence", "Convergence", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::point2d("center", "Center", 960.0, 540.0),
            ],
        ),
        // 10. Liquify
        make(
            "ec.distort.liquify",
            "Liquify",
            true,
            vec![
                EffectParamSpec::popup(
                    "warp_tool",
                    "Warp Tool",
                    0,
                    &["Warp", "Turbulence", "Twirl Clockwise", "Twirl Counterclockwise", "Pucker", "Bloat", "Shift Pixels"],
                ),
                EffectParamSpec::point2d("brush_position", "Brush Position", 960.0, 540.0),
                EffectParamSpec::point2d("brush_direction", "Brush Direction", 40.0, 0.0),
                EffectParamSpec::slider("brush_size", "Brush Size", 120.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("brush_pressure", "Brush Pressure", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("distortion_percentage", "Distortion Percentage", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("turbulence_jitter", "Turbulence Jitter", 25.0, 0.0, 100.0, "%"),
            ],
        ),
        // 11. Magnify
        make(
            "ec.distort.magnify",
            "Magnify",
            true,
            vec![
                EffectParamSpec::popup("shape", "Shape", 0, &["Circle", "Square"]),
                EffectParamSpec::point2d("center", "Center", 960.0, 540.0),
                EffectParamSpec::slider("magnification", "Magnification", 150.0, 10.0, 2000.0, "%"),
                EffectParamSpec::popup("link", "Link", 0, &["None", "Size to Magnification", "Size & Feather to Magnification"]),
                EffectParamSpec::slider("size", "Size", 120.0, 0.0, 2000.0, "px"),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 500.0, "px"),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("scaling", "Scaling", 0, &["Standard", "Soft", "Scatter"]),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 1, &["None", "Normal", "Multiply", "Screen", "Add"]),
            ],
        ),
        // 12. Mesh Warp
        make(
            "ec.distort.meshwarp",
            "Mesh Warp",
            true,
            vec![
                EffectParamSpec::slider("rows", "Rows", 4.0, 1.0, 31.0, ""),
                EffectParamSpec::slider("columns", "Columns", 4.0, 1.0, 31.0, ""),
                EffectParamSpec::slider("quality", "Quality", 5.0, 1.0, 10.0, ""),
                EffectParamSpec::slider("bend_amount", "Bend Amount", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("wave_x", "Wave X", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("wave_y", "Wave Y", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("pinch", "Pinch", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("distortion_seed", "Distortion Seed", 0.0, 0.0, 1000.0, ""),
            ],
        ),
        // 13. Mirror
        make(
            "ec.distort.mirror",
            "Mirror",
            true,
            vec![
                EffectParamSpec::point2d("reflection_center", "Reflection Center", 960.0, 540.0),
                EffectParamSpec::angle("reflection_angle", "Reflection Angle", 0.0),
            ],
        ),
        // 14. Offset
        make(
            "ec.distort.offset",
            "Offset",
            true,
            vec![
                EffectParamSpec::point2d("shift_center_to", "Shift Center To", 960.0, 540.0),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 15. Optics Compensation
        make(
            "ec.distort.opticscompensation",
            "Optics Compensation",
            true,
            vec![
                EffectParamSpec::slider("fov", "Field Of View (FOV)", 0.0, 0.0, 179.0, "deg"),
                EffectParamSpec::checkbox("reverse_lens_distortion", "Reverse Lens Distortion", false),
                EffectParamSpec::popup("fov_orientation", "FOV Orientation", 0, &["Horizontal", "Vertical", "Diagonal"]),
                EffectParamSpec::checkbox("optimal_pixels", "Optimal Pixels", false),
                EffectParamSpec::point2d("view_center", "View Center", 960.0, 540.0),
            ],
        ),
        // 16. Organic Displacement
        make(
            "ec.distort.ccblobbylize",
            "Organic Displacement",
            true,
            vec![
                EffectParamSpec::layer_ref("blob_layer", "Blob Layer"),
                EffectParamSpec::popup("property", "Property", 0, &["Luminance", "Red", "Green", "Blue", "Alpha"]),
                EffectParamSpec::slider("softness", "Softness", 5.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("cut_away", "Cut Away", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("light_height", "Light Height", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::angle("light_direction", "Light Direction", 45.0),
                EffectParamSpec::slider("ambient", "Ambient", 30.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("diffuse", "Diffuse", 70.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("specular", "Specular", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("roughness", "Roughness", 0.25, 0.01, 1.0, ""),
                EffectParamSpec::slider("refraction", "Refraction", 20.0, -100.0, 100.0, ""),
            ],
        ),
        // 17. Page Curl
        make(
            "ec.distort.ccpageturn",
            "Page Curl",
            true,
            vec![
                EffectParamSpec::popup("controls", "Controls", 0, &["Classic UI", "Fold Position"]),
                EffectParamSpec::point2d("fold_position", "Fold Position", 1440.0, 810.0),
                EffectParamSpec::angle("fold_direction", "Fold Direction", -45.0),
                EffectParamSpec::slider("fold_radius", "Fold Radius", 60.0, 1.0, 1000.0, "px"),
                EffectParamSpec::angle("light_direction", "Light Direction", 45.0),
                EffectParamSpec::popup("render", "Render", 0, &["Front & Back Page", "Front Page", "Back Page"]),
                EffectParamSpec::layer_ref("back_page", "Back Page"),
                EffectParamSpec::slider("back_opacity", "Back Opacity", 85.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("paper_color", "Paper Color", [0.92, 0.90, 0.85, 1.0]),
            ],
        ),
        // 18. Perspective Pin
        make(
            "ec.distort.ccpowerpin",
            "Perspective Pin",
            true,
            vec![
                EffectParamSpec::point2d("top_left", "Top Left", 0.0, 0.0),
                EffectParamSpec::point2d("top_right", "Top Right", 1920.0, 0.0),
                EffectParamSpec::point2d("bottom_left", "Bottom Left", 0.0, 1080.0),
                EffectParamSpec::point2d("bottom_right", "Bottom Right", 1920.0, 1080.0),
                EffectParamSpec::slider("expansion_top", "Expansion Top", 0.0, -50.0, 200.0, "%"),
                EffectParamSpec::slider("expansion_bottom", "Expansion Bottom", 0.0, -50.0, 200.0, "%"),
                EffectParamSpec::slider("expansion_left", "Expansion Left", 0.0, -50.0, 200.0, "%"),
                EffectParamSpec::slider("expansion_right", "Expansion Right", 0.0, -50.0, 200.0, "%"),
                EffectParamSpec::slider("perspective", "Perspective", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("unstretch", "Unstretch", false),
            ],
        ),
        // 19. Polar Coordinates
        make(
            "ec.distort.polar",
            "Polar Coordinates",
            true,
            vec![
                EffectParamSpec::slider("interpolation", "Interpolation", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("type_of_conversion", "Type of Conversion", 0, &["Rect to Polar", "Polar to Rect"]),
            ],
        ),
        // 20. Pulsed Ripple
        make(
            "ec.distort.ccripplepulse",
            "Pulsed Ripple",
            true,
            vec![
                EffectParamSpec::point2d("birth_center", "Birth Center", 960.0, 540.0),
                EffectParamSpec::slider("pulse_level", "Pulse Level", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("time_span", "Time Span", 1.0, 0.05, 10.0, "s"),
                EffectParamSpec::slider("amplitude", "Amplitude", 20.0, -200.0, 200.0, "px"),
                EffectParamSpec::slider("wavelength", "Wavelength", 40.0, 1.0, 500.0, "px"),
                EffectParamSpec::angle("phase", "Phase", 0.0),
            ],
        ),
        // 21. Reshape
        make(
            "ec.distort.reshape",
            "Reshape",
            true,
            vec![
                EffectParamSpec::point2d("source_center", "Source Center", 864.0, 540.0),
                EffectParamSpec::point2d("dest_center", "Destination Center", 1056.0, 540.0),
                EffectParamSpec::slider("source_radius", "Source Radius", 120.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("dest_radius", "Destination Radius", 150.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("percent", "Percent", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("elasticity", "Elasticity", 1, &["Stiff", "Normal", "Loose", "Liquid"]),
                EffectParamSpec::popup("interpolation_method", "Interpolation Method", 2, &["Discrete", "Linear", "Smooth"]),
            ],
        ),
        // 22. Ripple
        make(
            "ec.distort.ripple",
            "Ripple",
            true,
            vec![
                EffectParamSpec::slider("radius", "Radius", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::point2d("center_of_ripple", "Center of Ripple", 960.0, 540.0),
                EffectParamSpec::popup("type_of_conversion", "Type of Conversion", 0, &["Symmetric", "Asymmetric"]),
                EffectParamSpec::slider("wave_speed", "Wave Speed", 1.0, -10.0, 10.0, "Hz"),
                EffectParamSpec::slider("wave_width", "Wave Width", 25.0, 1.0, 200.0, "px"),
                EffectParamSpec::slider("wave_height", "Wave Height", 15.0, -100.0, 100.0, "px"),
                EffectParamSpec::angle("ripple_phase", "Ripple Phase", 0.0),
            ],
        ),
        // 23. Scaled Tiles
        make(
            "ec.distort.cctiler",
            "Scaled Tiles",
            true,
            vec![
                EffectParamSpec::slider("scale", "Scale", 50.0, 1.0, 500.0, "%"),
                EffectParamSpec::point2d("center", "Center", 960.0, 540.0),
                EffectParamSpec::slider("blend_w_original", "Blend w. Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 24. Slant
        make(
            "ec.distort.ccslant",
            "Slant",
            true,
            vec![
                EffectParamSpec::slider("slant", "Slant", 25.0, -500.0, 500.0, "%"),
                EffectParamSpec::slider("floor", "Floor", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("height", "Height", 100.0, 1.0, 500.0, "%"),
            ],
        ),
        // 25. Smear
        make(
            "ec.distort.smear",
            "Smear",
            true,
            vec![
                EffectParamSpec::point2d("source_point", "Source Point", 768.0, 540.0),
                EffectParamSpec::point2d("target_point", "Target Point", 1152.0, 540.0),
                EffectParamSpec::slider("radius", "Radius", 120.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("percent", "Percent", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("elasticity", "Elasticity", 1, &["Stiff", "Normal", "Loose", "Liquid"]),
            ],
        ),
        // 26. Spherize
        make(
            "ec.distort.spherize",
            "Spherize",
            true,
            vec![
                EffectParamSpec::slider("radius", "Radius", 200.0, 0.0, 2500.0, "px"),
                EffectParamSpec::point2d("center_of_sphere", "Center of Sphere", 960.0, 540.0),
            ],
        ),
        // 27. Split Warp
        make(
            "ec.distort.ccsplit",
            "Split Warp",
            true,
            vec![
                EffectParamSpec::point2d("point_a", "Point A", 576.0, 540.0),
                EffectParamSpec::point2d("point_b", "Point B", 1344.0, 540.0),
                EffectParamSpec::slider("split", "Split", 25.0, 0.0, 200.0, "%"),
            ],
        ),
        // 28. Tile Grid
        make(
            "ec.distort.ccgriddler",
            "Tile Grid",
            true,
            vec![
                EffectParamSpec::slider("horizontal_scale", "Horizontal Scale", 50.0, 1.0, 500.0, "%"),
                EffectParamSpec::slider("vertical_scale", "Vertical Scale", 50.0, 1.0, 500.0, "%"),
                EffectParamSpec::angle("rotation", "Rotation", 0.0),
                EffectParamSpec::slider("tile_size", "Tile Size", 64.0, 4.0, 500.0, "px"),
                EffectParamSpec::point2d("center", "Center", 960.0, 540.0),
            ],
        ),
        // 29. Transform
        make(
            "ec.distort.transform",
            "Transform",
            true,
            vec![
                EffectParamSpec::point2d("anchor_point", "Anchor Point", 960.0, 540.0),
                EffectParamSpec::point2d("position", "Position", 960.0, 540.0),
                EffectParamSpec::checkbox("uniform_scale", "Uniform Scale", true),
                EffectParamSpec::slider("scale_height", "Scale Height", 100.0, -1000.0, 1000.0, "%"),
                EffectParamSpec::slider("scale_width", "Scale Width", 100.0, -1000.0, 1000.0, "%"),
                EffectParamSpec::slider("skew", "Skew", 0.0, -85.0, 85.0, "deg"),
                EffectParamSpec::angle("skew_axis", "Skew Axis", 0.0),
                EffectParamSpec::angle("rotation", "Rotation", 0.0),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("sampling", "Sampling", 0, &["Bilinear", "Bicubic"]),
            ],
        ),
        // 30. Turbulent Displace
        make(
            "ec.distort.turbulentdisplace",
            "Turbulent Displace",
            true,
            vec![
                EffectParamSpec::popup(
                    "displacement",
                    "Displacement",
                    0,
                    &[
                        "Turbulent",
                        "Bulge",
                        "Twist",
                        "Turbulent Smoother",
                        "Bulge Smoother",
                        "Twist Smoother",
                        "Horizontal Displacement",
                        "Vertical Displacement",
                        "Cross Displacement",
                    ],
                ),
                EffectParamSpec::slider("amount", "Amount", 50.0, -1000.0, 1000.0, "px"),
                EffectParamSpec::slider("size", "Size", 100.0, 1.0, 1000.0, "px"),
                EffectParamSpec::point2d("offset", "Offset (Turbulence)", 0.0, 0.0),
                EffectParamSpec::slider("complexity", "Complexity", 1.0, 1.0, 10.0, ""),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
                EffectParamSpec::popup(
                    "pinning",
                    "Pinning",
                    0,
                    &[
                        "None",
                        "Pin All",
                        "Pin Horizontally",
                        "Pin Vertically",
                        "Pin All Except Top",
                        "Pin All Except Bottom",
                        "Pin All Except Left",
                        "Pin All Except Right",
                    ],
                ),
                EffectParamSpec::slider("random_seed", "Random Seed", 0.0, 0.0, 10000.0, ""),
            ],
        ),
        // 31. Twirl
        make(
            "ec.distort.twirl",
            "Twirl",
            true,
            vec![
                EffectParamSpec::angle("angle", "Angle", 0.0),
                EffectParamSpec::slider("twirl_radius", "Twirl Radius", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::point2d("twirl_center", "Twirl Center", 960.0, 540.0),
            ],
        ),
        // 32. Twirl (Legacy)
        make(
            "ec.distort.twirllegacy",
            "Twirl (Legacy)",
            true,
            vec![
                EffectParamSpec::angle("angle", "Angle", 0.0),
                EffectParamSpec::slider("twirl_radius", "Twirl Radius", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::point2d("twirl_center", "Twirl Center", 960.0, 540.0),
            ],
        ),
        // 33. Two-Point Bend
        make(
            "ec.distort.ccbendit",
            "Two-Point Bend",
            true,
            vec![
                EffectParamSpec::slider("bend", "Bend", 0.0, -500.0, 500.0, "%"),
                EffectParamSpec::point2d("start", "Start", 960.0, 972.0),
                EffectParamSpec::point2d("end", "End", 960.0, 108.0),
                EffectParamSpec::popup("render_prestart", "Render Prestart", 0, &["Static", "Bend", "Mirror", "Legal"]),
                EffectParamSpec::popup("render_postend", "Render Postend", 0, &["Extended", "Static", "Mirror", "Cut"]),
            ],
        ),
        // 34. Warp
        make(
            "ec.distort.warp",
            "Warp",
            true,
            vec![
                EffectParamSpec::popup(
                    "warp_style",
                    "Warp Style",
                    0,
                    &[
                        "Arc",
                        "Arc Lower",
                        "Arc Upper",
                        "Arch",
                        "Bulge",
                        "Shell Lower",
                        "Shell Upper",
                        "Flag",
                        "Wave",
                        "Fish",
                        "Rise",
                        "Fisheye",
                        "Inflate",
                        "Squeeze",
                        "Twist",
                    ],
                ),
                EffectParamSpec::popup("warp_axis", "Warp Axis", 0, &["Horizontal", "Vertical"]),
                EffectParamSpec::slider("bend", "Bend", 50.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("horizontal_distortion", "Horizontal Distortion", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("vertical_distortion", "Vertical Distortion", 0.0, -100.0, 100.0, "%"),
            ],
        ),
        // 35. Wave Warp
        make(
            "ec.distort.wavewarp",
            "Wave Warp",
            true,
            vec![
                EffectParamSpec::popup(
                    "wave_type",
                    "Wave Type",
                    0,
                    &["Sine", "Square", "Triangle", "Sawtooth", "Circle", "Semicircle", "Uncircle", "Noise", "Smooth Noise"],
                ),
                EffectParamSpec::slider("wave_height", "Wave Height", 10.0, -500.0, 500.0, "px"),
                EffectParamSpec::slider("wave_width", "Wave Width", 50.0, 1.0, 1000.0, "px"),
                EffectParamSpec::angle("direction", "Direction", 90.0),
                EffectParamSpec::slider("wave_speed", "Wave Speed", 1.0, -20.0, 20.0, "Hz"),
                EffectParamSpec::popup(
                    "pinning",
                    "Pinning",
                    0,
                    &["None", "All Edges", "Top Edge", "Bottom Edge", "Left Edge", "Right Edge", "Horizontal Edges", "Vertical Edges"],
                ),
                EffectParamSpec::angle("phase", "Phase", 0.0),
            ],
        ),
        // 36. Detail-preserving Upscale (GPU=false)
        make(
            "ec.distort.upscale",
            "Detail-preserving Upscale",
            false,
            vec![
                EffectParamSpec::slider("scale", "Scale", 100.0, 10.0, 1000.0, "%"),
                EffectParamSpec::slider("reduce_noise", "Reduce Noise", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("detail", "Detail", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("alpha", "Alpha", 1, &["Bicubic", "Detail-Preserving"]),
            ],
        ),
        // 37. Puppet (GPU=false)
        make(
            "ec.distort.puppet",
            "Puppet",
            false,
            vec![
                EffectParamSpec::point2d("pin_1_orig", "Pin 1 Origin", 480.0, 540.0),
                EffectParamSpec::point2d("pin_1_pos", "Pin 1 Position", 480.0, 540.0),
                EffectParamSpec::point2d("pin_2_orig", "Pin 2 Origin", 960.0, 540.0),
                EffectParamSpec::point2d("pin_2_pos", "Pin 2 Position", 960.0, 540.0),
                EffectParamSpec::point2d("pin_3_orig", "Pin 3 Origin", 1440.0, 540.0),
                EffectParamSpec::point2d("pin_3_pos", "Pin 3 Position", 1440.0, 540.0),
                EffectParamSpec::point2d("pin_4_orig", "Pin 4 Origin", 960.0, 270.0),
                EffectParamSpec::point2d("pin_4_pos", "Pin 4 Position", 960.0, 270.0),
                EffectParamSpec::slider("stiffness", "Stiffness", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("expansion", "Expansion", 3.0, -20.0, 100.0, "px"),
                EffectParamSpec::slider("density", "Density", 5.0, 1.0, 10.0, ""),
            ],
        ),
        // 38. Rolling Shutter Repair (GPU=false)
        make(
            "ec.distort.rollingshutterrepair",
            "Rolling Shutter Repair",
            false,
            vec![
                EffectParamSpec::slider("rolling_shutter_rate", "Rolling Shutter Rate", 50.0, 0.0, 200.0, "%"),
                EffectParamSpec::popup(
                    "scan_direction",
                    "Scan Direction",
                    0,
                    &["Top to Bottom", "Bottom to Top", "Left to Right", "Right to Left"],
                ),
                EffectParamSpec::popup("method", "Method", 0, &["Warp", "Pixel Motion"]),
                EffectParamSpec::slider("horizontal_motion", "Horizontal Motion", 0.0, -200.0, 200.0, "px"),
                EffectParamSpec::slider("vertical_motion", "Vertical Motion", 0.0, -200.0, 200.0, "px"),
            ],
        ),
        // 39. Warp Stabilizer (GPU=false)
        make(
            "ec.distort.warpstabilizer",
            "Warp Stabilizer",
            false,
            vec![
                EffectParamSpec::popup("result", "Result", 0, &["Smooth Motion", "No Motion"]),
                EffectParamSpec::slider("smoothness", "Smoothness", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup(
                    "method",
                    "Method",
                    3,
                    &["Position", "Position, Scale, Rotation", "Perspective", "Subspace Warp"],
                ),
                EffectParamSpec::popup(
                    "framing",
                    "Framing",
                    2,
                    &["Stabilize Only", "Stabilize, Crop", "Stabilize, Crop, Auto-Scale", "Stabilize, Synthesize Edges"],
                ),
                EffectParamSpec::slider("additional_scale", "Additional Scale", 100.0, 50.0, 200.0, "%"),
                EffectParamSpec::popup("rolling_shutter_ripple", "Rolling Shutter Ripple", 0, &["Automatic Reduction", "Enhanced Reduction"]),
            ],
        ),
    ]
}

// ---------------------------------------------------------------------------
// Individual effect implementations
// ---------------------------------------------------------------------------

fn apply_bezier_warp(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);

    let tl = resolve_point(params, &["top_left_vertex", "Top Left Vertex"], 0.0, 0.0, max_x, max_y);
    let tlt = resolve_point(params, &["top_left_tangent", "Top Left Tangent"], 1.0 / 3.0, 0.0, max_x, max_y);
    let trt = resolve_point(params, &["top_right_tangent", "Top Right Tangent"], 2.0 / 3.0, 0.0, max_x, max_y);
    let tr = resolve_point(params, &["top_right_vertex", "Top Right Vertex"], 1.0, 0.0, max_x, max_y);
    let rtt = resolve_point(params, &["right_top_tangent", "Right Top Tangent"], 1.0, 1.0 / 3.0, max_x, max_y);
    let rbt = resolve_point(params, &["right_bottom_tangent", "Right Bottom Tangent"], 1.0, 2.0 / 3.0, max_x, max_y);
    let br = resolve_point(params, &["bottom_right_vertex", "Bottom Right Vertex"], 1.0, 1.0, max_x, max_y);
    let brt = resolve_point(params, &["bottom_right_tangent", "Bottom Right Tangent"], 2.0 / 3.0, 1.0, max_x, max_y);
    let blt = resolve_point(params, &["bottom_left_tangent", "Bottom Left Tangent"], 1.0 / 3.0, 1.0, max_x, max_y);
    let bl = resolve_point(params, &["bottom_left_vertex", "Bottom Left Vertex"], 0.0, 1.0, max_x, max_y);
    let lbt = resolve_point(params, &["left_bottom_tangent", "Left Bottom Tangent"], 0.0, 2.0 / 3.0, max_x, max_y);
    let ltt = resolve_point(params, &["left_top_tangent", "Left Top Tangent"], 0.0, 1.0 / 3.0, max_x, max_y);

    let iters = (pf32(params, &["quality", "Quality"], 5.0).round() as usize).clamp(3, 12);

    let eval_patch = |u: f32, v: f32| -> ([f32; 2], [f32; 2], [f32; 2]) {
        let top = cubic_bezier_2d(tl, tlt, trt, tr, u);
        let dtop = cubic_bezier_deriv_2d(tl, tlt, trt, tr, u);
        let bot = cubic_bezier_2d(bl, blt, brt, br, u);
        let dbot = cubic_bezier_deriv_2d(bl, blt, brt, br, u);
        let left = cubic_bezier_2d(tl, ltt, lbt, bl, v);
        let dleft = cubic_bezier_deriv_2d(tl, ltt, lbt, bl, v);
        let right = cubic_bezier_2d(tr, rtt, rbt, br, v);
        let dright = cubic_bezier_deriv_2d(tr, rtt, rbt, br, v);

        let om_u = 1.0 - u;
        let om_v = 1.0 - v;

        let px = om_v * top[0] + v * bot[0] + om_u * left[0] + u * right[0]
            - (om_u * om_v * tl[0] + u * om_v * tr[0] + om_u * v * bl[0] + u * v * br[0]);
        let py = om_v * top[1] + v * bot[1] + om_u * left[1] + u * right[1]
            - (om_u * om_v * tl[1] + u * om_v * tr[1] + om_u * v * bl[1] + u * v * br[1]);

        let dp_du_x = om_v * dtop[0] + v * dbot[0] + (right[0] - left[0])
            - (om_v * (tr[0] - tl[0]) + v * (br[0] - bl[0]));
        let dp_du_y = om_v * dtop[1] + v * dbot[1] + (right[1] - left[1])
            - (om_v * (tr[1] - tl[1]) + v * (br[1] - bl[1]));

        let dp_dv_x = (bot[0] - top[0]) + om_u * dleft[0] + u * dright[0]
            - (om_u * (bl[0] - tl[0]) + u * (br[0] - tr[0]));
        let dp_dv_y = (bot[1] - top[1]) + om_u * dleft[1] + u * dright[1]
            - (om_u * (bl[1] - tl[1]) + u * (br[1] - tr[1]));

        ([px, py], [dp_du_x, dp_du_y], [dp_dv_x, dp_dv_y])
    };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let mut u = xf / max_x;
            let mut v = yf / max_y;
            let mut converged = false;
            for _ in 0..iters {
                let (p, du, dv) = eval_patch(u, v);
                let ex = p[0] - xf;
                let ey = p[1] - yf;
                if ex * ex + ey * ey < 1e-4 {
                    converged = true;
                    break;
                }
                let det = du[0] * dv[1] - du[1] * dv[0];
                if det.abs() < 1e-6 {
                    break;
                }
                let inv_det = 1.0 / det;
                let step_u = (dv[1] * ex - dv[0] * ey) * inv_det;
                let step_v = (-du[1] * ex + du[0] * ey) * inv_det;
                u = (u - step_u.clamp(-0.5, 0.5)).clamp(-0.5, 1.5);
                v = (v - step_v.clamp(-0.5, 0.5)).clamp(-0.5, 1.5);
            }
            if !converged {
                let (p, _, _) = eval_patch(u, v);
                let err2 = (p[0] - xf) * (p[0] - xf) + (p[1] - yf) * (p[1] - yf);
                converged = err2 < 4.0;
            }
            if converged && (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                out.set_pixel(x, y, input.sample_bilinear(u * max_x, v * max_y));
            }
        }
    }
    out
}

fn apply_bulge(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let rx = pf32(params, &["horizontal_radius", "Horizontal Radius"], w * 0.25).max(1e-4);
    let ry = pf32(params, &["vertical_radius", "Vertical Radius"], h * 0.25).max(1e-4);
    let center = resolve_point(params, &["bulge_center", "Bulge Center"], 0.5, 0.5, w, h);
    let height = pf32(params, &["bulge_height", "Bulge Height"], 1.0).clamp(-4.0, 4.0);
    let taper = pf32(params, &["taper_radius", "Taper Radius"], 0.0).clamp(0.0, 100.0) * 0.01;
    let pinning = pbool(params, &["pinning", "Pin All Edges"], false);

    let power = 1.0 + taper * 2.5;
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        let ny = dy / ry;
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let nx = dx / rx;
            let r2 = nx * nx + ny * ny;
            if r2 < 1.0 {
                let r = r2.sqrt();
                let env = (1.0 - r2).powf(power);
                let pin = if pinning { pin_mask(x as f32, y as f32, w, h, 1) } else { 1.0 };
                let k = height * 0.5 * env * pin;
                // Smooth radial distortion: positive bulges outward (samples closer to center)
                let scale = if r > 1e-6 {
                    if k >= 0.0 {
                        1.0 / (1.0 + k * 1.5)
                    } else {
                        1.0 + (-k) * 1.25
                    }
                } else {
                    1.0
                };
                let sx = center[0] + dx * scale;
                let sy = center[1] + dy * scale;
                out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
            } else {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
            }
        }
    }
    out
}

fn apply_corner_pin(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);
    let ul = resolve_point(params, &["upper_left", "Upper Left"], 0.0, 0.0, max_x, max_y);
    let ur = resolve_point(params, &["upper_right", "Upper Right"], 1.0, 0.0, max_x, max_y);
    let ll = resolve_point(params, &["lower_left", "Lower Left"], 0.0, 1.0, max_x, max_y);
    let lr = resolve_point(params, &["lower_right", "Lower Right"], 1.0, 1.0, max_x, max_y);

    let dst = [
        [ul[0] as f64, ul[1] as f64],
        [ur[0] as f64, ur[1] as f64],
        [lr[0] as f64, lr[1] as f64],
        [ll[0] as f64, ll[1] as f64],
    ];
    let src = [
        [0.0, 0.0],
        [max_x as f64, 0.0],
        [max_x as f64, max_y as f64],
        [0.0, max_y as f64],
    ];

    let mut out = ImageF32::new(input.width, input.height);
    let Some(h_inv) = solve_homography(dst, src) else {
        return out;
    };

    for y in 0..input.height {
        let yf = y as f64;
        for x in 0..input.width {
            if let Some((sx, sy)) = apply_homography(&h_inv, x as f64, yf) {
                if sx >= -0.5 && sy >= -0.5 && sx <= max_x + 0.5 && sy <= max_y + 0.5 {
                    out.set_pixel(x, y, input.sample_bilinear(sx, sy));
                }
            }
        }
    }
    out
}

fn apply_cc_smear(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let from = resolve_point(params, &["from", "From"], 0.4, 0.5, w, h);
    let to = resolve_point(params, &["to", "To"], 0.6, 0.5, w, h);
    let reach = pf32(params, &["reach", "Reach"], 100.0).clamp(0.0, 1000.0) * 0.01;
    let radius = pf32(params, &["radius", "Radius"], w.min(h) * 0.25).max(1.0);

    let vx = (to[0] - from[0]) * reach;
    let vy = (to[1] - from[1]) * reach;
    let seg_dx = to[0] - from[0];
    let seg_dy = to[1] - from[1];
    let seg_len2 = seg_dx * seg_dx + seg_dy * seg_dy;
    let inv_r2 = 1.0 / (radius * radius);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let px = xf - from[0];
            let py = yf - from[1];
            let t = if seg_len2 > 1e-6 { ((px * seg_dx + py * seg_dy) / seg_len2).clamp(0.0, 1.0) } else { 0.0 };
            let cx = from[0] + seg_dx * t;
            let cy = from[1] + seg_dy * t;
            let d2 = (xf - cx) * (xf - cx) + (yf - cy) * (yf - cy);
            let weight = (-d2 * inv_r2 * 1.5).exp();
            let sx = xf - vx * weight;
            let sy = yf - vy * weight;
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_displacement_map(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let map_img = player_ref(params, &["displacement_map_layer", "Displacement Map Layer"])
        .and_then(|id| ctx.aux_layers.get(&id))
        .filter(|img| !img.is_empty())
        .unwrap_or(input);

    let h_ch = pi32(params, &["use_for_horizontal", "Use For Horizontal Displacement"], 0);
    let v_ch = pi32(params, &["use_for_vertical", "Use For Vertical Displacement"], 1);
    let max_h = pf32(params, &["max_horizontal_displacement", "Max Horizontal Displacement"], 5.0);
    let max_v = pf32(params, &["max_vertical_displacement", "Max Vertical Displacement"], 5.0);
    let map_behavior = pi32(params, &["displacement_map_behavior", "Displacement Map Behavior"], 1);
    let edge_behavior = pi32(params, &["edge_behavior", "Edge Behavior"], 2);

    let edge_mode = match edge_behavior {
        0 => EdgeMode::Transparent,
        1 => EdgeMode::Wrap,
        _ => EdgeMode::Clamp,
    };

    let w = input.width as f32;
    let h = input.height as f32;
    let mw = map_img.width as f32;
    let mh = map_img.height as f32;
    let off_x = (mw - w) * 0.5;
    let off_y = (mh - h) * 0.5;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let mpx = match map_behavior {
                0 => map_img.sample_bilinear(xf + off_x, yf + off_y), // Center Map
                2 => sample_wrapped(map_img, xf, yf),                 // Tile Map
                _ => map_img.sample_bilinear_clamped(
                    xf * (mw - 1.0) / (w - 1.0).max(1.0),
                    yf * (mh - 1.0) / (h - 1.0).max(1.0),
                ), // Stretch Map to Fit
            };
            let hv = (channel_value(mpx, h_ch) - 0.5) * 2.0;
            let vv = (channel_value(mpx, v_ch) - 0.5) * 2.0;
            let sx = xf - hv * max_h;
            let sy = yf - vv * max_v;
            out.set_pixel(x, y, sample_edge(input, sx, sy, edge_mode));
        }
    }
    out
}

fn apply_dual_lens_warp(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let k1 = resolve_point(params, &["knot_1", "Knot 1"], 0.3, 0.5, w, h);
    let a1 = pf32(params, &["amount_1", "Amount 1"], 25.0).clamp(-100.0, 100.0) * 0.01;
    let k2 = resolve_point(params, &["knot_2", "Knot 2"], 0.7, 0.5, w, h);
    let a2 = pf32(params, &["amount_2", "Amount 2"], 25.0).clamp(-100.0, 100.0) * 0.01;
    let falloff = pi32(params, &["falloff", "Falloff"], 1);
    let antispill = pbool(params, &["antispill", "Antispill"], false);

    let diag = w.hypot(h).max(1.0);
    let scale = diag * 0.35;

    let knot_pull = |xf: f32, yf: f32, knot: [f32; 2], amt: f32| -> (f32, f32, bool) {
        let dx = xf - knot[0];
        let dy = yf - knot[1];
        let d = dx.hypot(dy);
        if d < 1e-4 || amt.abs() < 1e-5 {
            return (0.0, 0.0, false);
        }
        let nd = (d / scale).min(4.0);
        let f = match falloff {
            0 => (1.0 - nd * 0.5).max(0.0),
            2 => (-nd * 2.0).exp(),
            _ => 1.0 / (1.0 + nd * nd),
        };
        let pull = amt * scale * 0.65 * f;
        let spilled = antispill && amt > 0.0 && d < pull * 0.35;
        (dx / d * pull, dy / d * pull, spilled)
    };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let (dx1, dy1, s1) = knot_pull(xf, yf, k1, a1);
            let (dx2, dy2, s2) = knot_pull(xf, yf, k2, a2);
            if s1 || s2 {
                continue;
            }
            out.set_pixel(x, y, input.sample_bilinear(xf + dx1 + dx2, yf + dy1 + dy2));
        }
    }
    out
}

fn apply_split_warp(params: &HashMap<String, PropValue>, input: &ImageF32, dual: bool) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let pa = resolve_point(params, &["point_a", "Point A"], 0.3, 0.5, w, h);
    let pb = resolve_point(params, &["point_b", "Point B"], 0.7, 0.5, w, h);
    let (s1, s2) = if dual {
        (
            pf32(params, &["split_1", "Split 1"], 25.0).max(0.0) * 0.01,
            pf32(params, &["split_2", "Split 2"], 25.0).max(0.0) * 0.01,
        )
    } else {
        let s = pf32(params, &["split", "Split"], 25.0).max(0.0) * 0.01;
        (s, s)
    };

    let abx = pb[0] - pa[0];
    let aby = pb[1] - pa[1];
    let seg_len = abx.hypot(aby);
    if seg_len < 1e-4 {
        return input.clone();
    }
    let tx = abx / seg_len;
    let ty = aby / seg_len;
    let nx = -ty;
    let ny = tx;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let px = xf - pa[0];
            let py = yf - pa[1];
            let u = (px * tx + py * ty) / seg_len;
            let d = px * nx + py * ny;
            if (0.0..=1.0).contains(&u) {
                let arch = (PI * u).sin();
                let gap = (if d >= 0.0 { s1 } else { s2 }) * seg_len * 0.35 * arch;
                if d.abs() < gap {
                    continue;
                }
                let shift = if d >= 0.0 { gap } else { -gap };
                let sx = xf - nx * shift;
                let sy = yf - ny * shift;
                out.set_pixel(x, y, input.sample_bilinear(sx, sy));
            } else {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
            }
        }
    }
    out
}

fn apply_flexible_bend(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let amount = pf32(params, &["amount", "Amount"], 25.0) * 0.01;
    let top = resolve_point(params, &["top", "Top"], 0.5, 0.1, w, h);
    let base = resolve_point(params, &["base", "Base"], 0.5, 0.9, w, h);
    let style = pi32(params, &["style", "Style"], 0);
    let area = pi32(params, &["area", "Area"], 0);

    let ax = top[0] - base[0];
    let ay = top[1] - base[1];
    let len = ax.hypot(ay).max(1.0);
    let ux = ax / len;
    let uy = ay / len;
    let nx = -uy;
    let ny = ux;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let rx = xf - base[0];
            let ry = yf - base[1];
            let t = (rx * ux + ry * uy) / len;
            let active = match area {
                1 => t >= 0.0,                  // Above Base
                2 => (0.0..=1.0).contains(&t),  // Between
                _ => true,                      // Complete
            };
            if !active {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }
            let tc = t.clamp(-1.0, 2.0);
            let shape = match style {
                1 => (PI * tc.clamp(0.0, 1.0)).sin(),                    // Boxer
                2 => 1.0 - (2.0 * tc.clamp(0.0, 1.0) - 1.0).abs(),       // Sharp
                3 => (TAU * tc).sin() * 0.5,                             // Mariner
                4 => tc * tc * (3.0 - 2.0 * tc.clamp(0.0, 1.0)),         // Boxer (2)
                _ => tc * tc,                                            // Marilyn
            };
            let disp = amount * len * 0.35 * shape;
            let sx = xf - nx * disp;
            let sy = yf - ny * disp;
            out.set_pixel(x, y, input.sample_bilinear(sx, sy));
        }
    }
    out
}

fn apply_lens_distortion(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let size = pf32(params, &["size", "Size"], 100.0).clamp(0.0, 500.0) * 0.01;
    let convergence = pf32(params, &["convergence", "Convergence"], 0.0).clamp(-200.0, 200.0) * 0.01;
    let center = resolve_point(params, &["center", "Center"], 0.5, 0.5, w, h);

    let radius = w.min(h) * 0.5 * size;
    if radius < 1e-3 {
        return ImageF32::new(input.width, input.height);
    }

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let r = dx.hypot(dy);
            let nr = r / radius;
            if nr <= 1.0 {
                // Spherical dome mapping modulated by convergence
                let angle = nr.clamp(0.0, 1.0).asin();
                let sphere_r = angle / FRAC_PI_2;
                let k = convergence.clamp(-1.9, 1.9);
                let warped_nr = (sphere_r * (1.0 - 0.35 * k) + nr * (0.35 * k)).max(0.0);
                let scale = if r > 1e-5 { (warped_nr * radius) / r } else { 1.0 };
                let sx = center[0] + dx * scale;
                let sy = center[1] + dy * scale;
                out.set_pixel(x, y, input.sample_bilinear(sx, sy));
            }
        }
    }
    out
}

fn apply_liquify(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let tool = pi32(params, &["warp_tool", "Warp Tool"], 0);
    let pos = resolve_point(params, &["brush_position", "Brush Position"], 0.5, 0.5, w, h);
    let dir = pvec2(params, &["brush_direction", "Brush Direction"], [w * 0.08, 0.0]);
    let brush_r = (pf32(params, &["brush_size", "Brush Size"], w.min(h) * 0.35) * 0.5).max(1.0);
    let pressure = pf32(params, &["brush_pressure", "Brush Pressure"], 50.0).clamp(0.0, 100.0) * 0.01;
    let pct = pf32(params, &["distortion_percentage", "Distortion Percentage"], 100.0).clamp(0.0, 100.0) * 0.01;
    let jitter = pf32(params, &["turbulence_jitter", "Turbulence Jitter"], 25.0).clamp(0.0, 100.0) * 0.01;

    let strength = pressure * pct;
    if strength <= 1e-5 {
        return input.clone();
    }

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        let dy = yf - pos[1];
        for x in 0..input.width {
            let xf = x as f32;
            let dx = xf - pos[0];
            let r = dx.hypot(dy);
            if r >= brush_r {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }
            let nr = r / brush_r;
            let falloff = (1.0 - nr * nr).powi(2) * strength;
            let (sx, sy) = match tool {
                // 1: Turbulence
                1 => {
                    let nx = fbm_3d(xf / (brush_r * 0.4), yf / (brush_r * 0.4), 0.3, 3.0, 17, true);
                    let ny = fbm_3d(xf / (brush_r * 0.4) + 11.3, yf / (brush_r * 0.4) + 5.7, 0.3, 3.0, 53, true);
                    let amp = brush_r * (0.35 + jitter * 0.5) * falloff;
                    (xf - nx * amp, yf - ny * amp)
                }
                // 2: Twirl Clockwise
                2 => {
                    let ang = PI * falloff;
                    let (s, c) = ang.sin_cos();
                    (pos[0] + dx * c - dy * s, pos[1] + dx * s + dy * c)
                }
                // 3: Twirl Counterclockwise
                3 => {
                    let ang = -PI * falloff;
                    let (s, c) = ang.sin_cos();
                    (pos[0] + dx * c - dy * s, pos[1] + dx * s + dy * c)
                }
                // 4: Pucker (pull inward -> sample further outward)
                4 => {
                    let scale = 1.0 + 0.85 * falloff;
                    (pos[0] + dx * scale, pos[1] + dy * scale)
                }
                // 5: Bloat (push outward -> sample closer inward)
                5 => {
                    let scale = 1.0 / (1.0 + 0.85 * falloff);
                    (pos[0] + dx * scale, pos[1] + dy * scale)
                }
                // 6: Shift Pixels (perpendicular to brush stroke)
                6 => (xf + dir[1] * falloff, yf - dir[0] * falloff),
                // 0: Warp (push along brush_direction)
                _ => (xf - dir[0] * falloff, yf - dir[1] * falloff),
            };
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_magnify(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let shape = pi32(params, &["shape", "Shape"], 0);
    let center = resolve_point(params, &["center", "Center"], 0.5, 0.5, w, h);
    let mag = (pf32(params, &["magnification", "Magnification"], 150.0).max(1.0)) * 0.01;
    let link = pi32(params, &["link", "Link"], 0);
    let base_size = pf32(params, &["size", "Size"], w.min(h) * 0.25).max(0.0);
    let base_feather = pf32(params, &["feather", "Feather"], 0.0).max(0.0);
    let opacity = pf32(params, &["opacity", "Opacity"], 100.0).clamp(0.0, 100.0) * 0.01;
    let scaling = pi32(params, &["scaling", "Scaling"], 0);
    let blend_mode = pi32(params, &["blending_mode", "Blending Mode"], 1);

    let size = if link >= 1 { base_size * mag } else { base_size };
    let feather = if link == 2 { base_feather * mag } else { base_feather };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let orig = input.get_pixel(x as i32, y as i32);
            let dist = if shape == 1 { dx.abs().max(dy.abs()) } else { dx.hypot(dy) };
            let mask = if size <= 1e-4 {
                0.0
            } else if feather <= 1e-4 {
                if dist <= size { 1.0 } else { 0.0 }
            } else {
                1.0 - smoothstep((size - feather).max(0.0), size, dist)
            };

            if mask <= 0.0 {
                if blend_mode == 0 {
                    out.set_pixel(x, y, [0.0; 4]);
                } else {
                    out.set_pixel(x, y, orig);
                }
                continue;
            }

            let nr = (dist / size.max(1.0)).clamp(0.0, 1.0);
            let eff_mag = match scaling {
                1 => 1.0 + (mag - 1.0) * (1.0 - nr * nr), // Soft
                2 => {
                    let n = hash3(x as i32, y as i32, 7, 19) * 0.08 - 0.04;
                    (mag + n).max(0.1)
                } // Scatter
                _ => mag,
            };
            let sx = center[0] + dx / eff_mag;
            let sy = center[1] + dy / eff_mag;
            let mag_px = input.sample_bilinear(sx, sy);

            let alpha = mask * opacity;
            let blended = match blend_mode {
                0 => [mag_px[0], mag_px[1], mag_px[2], mag_px[3] * alpha], // None (lens only)
                2 => lerp_px(orig, [orig[0] * mag_px[0], orig[1] * mag_px[1], orig[2] * mag_px[2], orig[3].max(mag_px[3])], alpha), // Multiply
                3 => lerp_px(
                    orig,
                    [
                        1.0 - (1.0 - orig[0]) * (1.0 - mag_px[0]),
                        1.0 - (1.0 - orig[1]) * (1.0 - mag_px[1]),
                        1.0 - (1.0 - orig[2]) * (1.0 - mag_px[2]),
                        orig[3].max(mag_px[3]),
                    ],
                    alpha,
                ), // Screen
                4 => lerp_px(orig, [orig[0] + mag_px[0], orig[1] + mag_px[1], orig[2] + mag_px[2], orig[3].max(mag_px[3])], alpha), // Add
                _ => lerp_px(orig, mag_px, alpha), // Normal
            };
            out.set_pixel(x, y, blended);
        }
    }
    out
}

fn apply_mesh_warp(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let rows = (pf32(params, &["rows", "Rows"], 4.0).round() as usize).clamp(1, 31);
    let cols = (pf32(params, &["columns", "Columns"], 4.0).round() as usize).clamp(1, 31);
    let bend = pf32(params, &["bend_amount", "Bend Amount"], 0.0) * 0.01;
    let wave_x = pf32(params, &["wave_x", "Wave X"], 0.0) * 0.01;
    let wave_y = pf32(params, &["wave_y", "Wave Y"], 0.0) * 0.01;
    let pinch = pf32(params, &["pinch", "Pinch"], 0.0) * 0.01;
    let seed = pf32(params, &["distortion_seed", "Distortion Seed"], 0.0).round() as u32;

    let gx = cols + 1;
    let gy = rows + 1;
    let mut disp_x = vec![0.0_f32; gx * gy];
    let mut disp_y = vec![0.0_f32; gx * gy];

    for j in 0..gy {
        let v = j as f32 / rows as f32;
        let nv = v * 2.0 - 1.0;
        let edge_v = (PI * v).sin();
        for i in 0..gx {
            let u = i as f32 / cols as f32;
            let nu = u * 2.0 - 1.0;
            let edge_u = (PI * u).sin();
            let env = edge_u * edge_v;

            let mut dx = 0.0_f32;
            let mut dy = 0.0_f32;
            dy += bend * h * 0.25 * (1.0 - nu * nu) * edge_v;
            dx += wave_x * w * 0.15 * (TAU * v).sin() * edge_u;
            dy += wave_y * h * 0.15 * (TAU * u).sin() * edge_v;
            dx += pinch * w * 0.2 * nu * env;
            dy += pinch * h * 0.2 * nv * env;

            if seed > 0 {
                let rx = hash3(i as i32, j as i32, 1, seed) * 2.0 - 1.0;
                let ry = hash3(i as i32, j as i32, 2, seed) * 2.0 - 1.0;
                dx += rx * w * 0.08 * env;
                dy += ry * h * 0.08 * env;
            }

            disp_x[j * gx + i] = dx;
            disp_y[j * gx + i] = dy;
        }
    }

    let sample_grid = |grid: &[f32], u: f32, v: f32| -> f32 {
        let fx = (u * cols as f32).clamp(0.0, cols as f32);
        let fy = (v * rows as f32).clamp(0.0, rows as f32);
        let x0 = (fx.floor() as usize).min(cols.saturating_sub(1));
        let y0 = (fy.floor() as usize).min(rows.saturating_sub(1));
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        // Smooth Hermite cell interpolation
        let sx = tx * tx * (3.0 - 2.0 * tx);
        let sy = ty * ty * (3.0 - 2.0 * ty);
        let a = grid[y0 * gx + x0];
        let b = grid[y0 * gx + x0 + 1];
        let c = grid[(y0 + 1) * gx + x0];
        let d = grid[(y0 + 1) * gx + x0 + 1];
        (a * (1.0 - sx) + b * sx) * (1.0 - sy) + (c * (1.0 - sx) + d * sx) * sy
    };

    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let v = y as f32 / max_y;
        for x in 0..input.width {
            let u = x as f32 / max_x;
            let dx = sample_grid(&disp_x, u, v);
            let dy = sample_grid(&disp_y, u, v);
            out.set_pixel(x, y, input.sample_bilinear(x as f32 - dx, y as f32 - dy));
        }
    }
    out
}

fn apply_mirror(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let center = resolve_point(params, &["reflection_center", "Reflection Center"], 0.5, 0.5, w, h);
    let angle = pf32(params, &["reflection_angle", "Reflection Angle"], 0.0).to_radians();
    // Normal pointing into the reflected half-plane; angle=0 mirrors left onto right.
    let (sa, ca) = angle.sin_cos();
    let nx = ca;
    let ny = sa;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let d = (xf - center[0]) * nx + (yf - center[1]) * ny;
            if d > 0.0 {
                let sx = xf - 2.0 * d * nx;
                let sy = yf - 2.0 * d * ny;
                out.set_pixel(x, y, input.sample_bilinear(sx, sy));
            } else {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
            }
        }
    }
    out
}

fn apply_offset(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let shift = resolve_point(params, &["shift_center_to", "Shift Center To"], 0.5, 0.5, w, h);
    let blend = pf32(params, &["blend_with_original", "Blend With Original"], 0.0).clamp(0.0, 100.0) * 0.01;
    let dx = shift[0] - w * 0.5;
    let dy = shift[1] - h * 0.5;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let sy = y as f32 - dy;
        for x in 0..input.width {
            let sx = x as f32 - dx;
            let shifted = sample_wrapped(input, sx, sy);
            if blend > 0.0 {
                let orig = input.get_pixel(x as i32, y as i32);
                out.set_pixel(x, y, lerp_px(shifted, orig, blend));
            } else {
                out.set_pixel(x, y, shifted);
            }
        }
    }
    out
}

fn apply_optics_compensation(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let fov_deg = pf32(params, &["fov", "Field Of View (FOV)"], 0.0).clamp(0.0, 179.0);
    if fov_deg <= 1e-3 {
        return input.clone();
    }
    let reverse = pbool(params, &["reverse_lens_distortion", "Reverse Lens Distortion"], false);
    let orient = pi32(params, &["fov_orientation", "FOV Orientation"], 0);
    let optimal = pbool(params, &["optimal_pixels", "Optimal Pixels"], false);
    let center = resolve_point(params, &["view_center", "View Center"], 0.5, 0.5, w, h);

    let ref_dim = match orient {
        1 => h,
        2 => w.hypot(h),
        _ => w,
    }
    .max(1.0);

    let half_fov = (fov_deg * 0.5).to_radians();
    let focal = ref_dim * 0.5 / half_fov.tan().max(1e-5);
    let max_r = (w * 0.5).hypot(h * 0.5);
    let opt_scale = if optimal {
        if reverse {
            let t = (max_r / focal).min(FRAC_PI_2 - 0.05);
            (focal * t.tan()) / max_r.max(1.0)
        } else {
            (focal * (max_r / focal).atan()) / max_r.max(1.0)
        }
    } else {
        1.0
    };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let r = dx.hypot(dy);
            if r < 1e-5 {
                out.set_pixel(x, y, input.sample_bilinear(center[0], center[1]));
                continue;
            }
            let r_eff = r / opt_scale.max(1e-4);
            let r_src = if reverse {
                let theta = r_eff / focal;
                if theta >= FRAC_PI_2 - 0.02 {
                    continue;
                }
                focal * theta.tan()
            } else {
                focal * (r_eff / focal).atan()
            };
            let s = r_src / r;
            let sx = center[0] + dx * s;
            let sy = center[1] + dy * s;
            out.set_pixel(x, y, input.sample_bilinear(sx, sy));
        }
    }
    out
}

fn apply_organic_displacement(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as usize;
    let h = input.height as usize;
    let blob_img = player_ref(params, &["blob_layer", "Blob Layer"])
        .and_then(|id| ctx.aux_layers.get(&id))
        .filter(|img| !img.is_empty());
    let prop = pi32(params, &["property", "Property"], 0);
    let softness = pf32(params, &["softness", "Softness"], 5.0).clamp(0.0, 30.0);
    let cut_away = pf32(params, &["cut_away", "Cut Away"], 0.0).clamp(0.0, 100.0) * 0.01;
    let light_h = pf32(params, &["light_height", "Light Height"], 50.0).clamp(0.0, 100.0) * 0.01;
    let light_dir = pf32(params, &["light_direction", "Light Direction"], 45.0).to_radians();
    let ambient = pf32(params, &["ambient", "Ambient"], 30.0).clamp(0.0, 100.0) * 0.01;
    let diffuse = pf32(params, &["diffuse", "Diffuse"], 70.0).clamp(0.0, 100.0) * 0.01;
    let specular = pf32(params, &["specular", "Specular"], 50.0).clamp(0.0, 100.0) * 0.01;
    let roughness = pf32(params, &["roughness", "Roughness"], 0.25).clamp(0.01, 1.0);
    let refraction = pf32(params, &["refraction", "Refraction"], 20.0);

    // Build heightfield
    let mut height = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let val = if let Some(bimg) = blob_img {
                let u = x as f32 * (bimg.width - 1) as f32 / (w as f32 - 1.0).max(1.0);
                let v = y as f32 * (bimg.height - 1) as f32 / (h as f32 - 1.0).max(1.0);
                let px = bimg.sample_bilinear_clamped(u, v);
                match prop {
                    1 => px[0],
                    2 => px[1],
                    3 => px[2],
                    4 => px[3],
                    _ => luma(px),
                }
            } else {
                let px = input.get_pixel(x as i32, y as i32);
                let base = match prop {
                    1 => px[0],
                    2 => px[1],
                    3 => px[2],
                    4 => px[3],
                    _ => luma(px),
                };
                let n = fbm_3d(x as f32 * 0.035, y as f32 * 0.035, 0.25, 3.0, 71, true) * 0.5 + 0.5;
                (0.5 * base + 0.5 * n).clamp(0.0, 2.0)
            };
            height[y * w + x] = val;
        }
    }

    // Separable box-blur smoothing of heightfield
    let rad = (softness * 0.5).round() as i32;
    if rad > 0 {
        let mut tmp = vec![0.0_f32; w * h];
        let wi = w as i32;
        let hi = h as i32;
        for y in 0..hi {
            for x in 0..wi {
                let mut acc = 0.0_f32;
                let mut cnt = 0.0_f32;
                for k in -rad..=rad {
                    let sx = (x + k).clamp(0, wi - 1) as usize;
                    acc += height[y as usize * w + sx];
                    cnt += 1.0;
                }
                tmp[y as usize * w + x as usize] = acc / cnt;
            }
        }
        for y in 0..hi {
            for x in 0..wi {
                let mut acc = 0.0_f32;
                let mut cnt = 0.0_f32;
                for k in -rad..=rad {
                    let sy = (y + k).clamp(0, hi - 1) as usize;
                    acc += tmp[sy * w + x as usize];
                    cnt += 1.0;
                }
                height[y as usize * w + x as usize] = acc / cnt;
            }
        }
    }

    let lz = (0.15 + light_h * 0.85).clamp(0.1, 1.0);
    let lxy = (1.0 - lz * lz).max(0.0).sqrt();
    let lx = light_dir.cos() * lxy;
    let ly = light_dir.sin() * lxy;
    // Blinn-Phong half-vector with view = (0, 0, 1)
    let h_len = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt().max(1e-5);
    let hx = lx / h_len;
    let hy = ly / h_len;
    let hz = (lz + 1.0) / h_len;
    let shininess = (2.0 / (roughness * roughness)).clamp(2.0, 256.0);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..h {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(h - 1);
        for x in 0..w {
            let h_val = height[y * w + x];
            if h_val < cut_away {
                continue;
            }
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            let gx = (height[y * w + x1] - height[y * w + x0]) * 4.0;
            let gy = (height[y1 * w + x] - height[y0 * w + x]) * 4.0;
            let nlen = (gx * gx + gy * gy + 1.0).sqrt();
            let nx = -gx / nlen;
            let ny = -gy / nlen;
            let nz = 1.0 / nlen;

            let sx = x as f32 + nx * refraction;
            let sy = y as f32 + ny * refraction;
            let p = input.sample_bilinear_clamped(sx, sy);

            let ndotl = (nx * lx + ny * ly + nz * lz).max(0.0);
            let ndoth = (nx * hx + ny * hy + nz * hz).max(0.0);
            let spec = specular * ndoth.powf(shininess);
            let shade = ambient + diffuse * ndotl;

            out.set_pixel(
                x as u32,
                y as u32,
                [p[0] * shade + spec, p[1] * shade + spec, p[2] * shade + spec, p[3]],
            );
        }
    }
    out
}

fn apply_page_curl(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let fold_pos = resolve_point(params, &["fold_position", "Fold Position"], 0.75, 0.75, w, h);
    let fold_dir = pf32(params, &["fold_direction", "Fold Direction"], -45.0).to_radians();
    let radius = pf32(params, &["fold_radius", "Fold Radius"], w.min(h) * 0.12).clamp(1.0, 2000.0);
    let light_dir = pf32(params, &["light_direction", "Light Direction"], 45.0).to_radians();
    let render_mode = pi32(params, &["render", "Render"], 0);
    let back_opacity = pf32(params, &["back_opacity", "Back Opacity"], 85.0).clamp(0.0, 100.0) * 0.01;
    let paper = pcolor(params, &["paper_color", "Paper Color"], [0.92, 0.90, 0.85, 1.0]);
    let back_img = player_ref(params, &["back_page", "Back Page"])
        .and_then(|id| ctx.aux_layers.get(&id))
        .filter(|img| !img.is_empty());

    // Normal points from fold line toward curled-away corner
    let nx = fold_dir.cos();
    let ny = fold_dir.sin();
    let tx = -ny;
    let ty = nx;
    let ldx = light_dir.cos();
    let ldy = light_dir.sin();

    let sample_back = |bx: f32, by: f32, shade: f32| -> [f32; 4] {
        let base = if let Some(bi) = back_img {
            let u = bx * (bi.width - 1) as f32 / (w - 1.0).max(1.0);
            let v = by * (bi.height - 1) as f32 / (h - 1.0).max(1.0);
            bi.sample_bilinear_clamped(u, v)
        } else {
            let fp = input.sample_bilinear(bx, by);
            lerp_px(paper, fp, 1.0 - back_opacity * 0.65)
        };
        [base[0] * shade, base[1] * shade, base[2] * shade, base[3]]
    };

    let render_front = render_mode == 0 || render_mode == 1;
    let render_back = render_mode == 0 || render_mode == 2;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let rx = xf - fold_pos[0];
            let ry = yf - fold_pos[1];
            let d = rx * nx + ry * ny;
            let s = rx * tx + ry * ty;

            if d > radius {
                // Curled completely past cylinder
                continue;
            }

            if d >= 0.0 {
                // Cylinder region [0, radius]
                let sin_th = (d / radius).clamp(0.0, 1.0);
                let theta = sin_th.asin();
                let cos_th = (1.0 - sin_th * sin_th).max(0.0).sqrt();

                // Check upper curled-over back page first
                let arc_back = radius * (PI - theta);
                let bx = fold_pos[0] + s * tx + arc_back * nx;
                let by = fold_pos[1] + s * ty + arc_back * ny;
                if render_back && bx >= 0.0 && bx <= w - 1.0 && by >= 0.0 && by <= h - 1.0 {
                    // Cylinder outer normal along back side
                    let cnx = sin_th * nx;
                    let cny = sin_th * ny;
                    let cnz = cos_th;
                    let lit = (0.45 + 0.65 * (cnx * ldx * 0.5 + cny * ldy * 0.5 + cnz * 0.85).max(0.0)).min(1.35);
                    out.set_pixel(x, y, sample_back(bx, by, lit));
                    continue;
                }

                // Otherwise lower curving front surface
                if render_front {
                    let arc_front = radius * theta;
                    let fx = fold_pos[0] + s * tx + arc_front * nx;
                    let fy = fold_pos[1] + s * ty + arc_front * ny;
                    if fx >= 0.0 && fx <= w - 1.0 && fy >= 0.0 && fy <= h - 1.0 {
                        let p = input.sample_bilinear(fx, fy);
                        let shade = 0.55 + 0.45 * cos_th;
                        out.set_pixel(x, y, [p[0] * shade, p[1] * shade, p[2] * shade, p[3]]);
                    }
                }
            } else {
                // Flat region d < 0: flat front page possibly covered by flat back flap
                let arc_flat = PI * radius - d;
                let bx = fold_pos[0] + s * tx + arc_flat * nx;
                let by = fold_pos[1] + s * ty + arc_flat * ny;
                let back_hit = bx >= 0.0 && bx <= w - 1.0 && by >= 0.0 && by <= h - 1.0;

                let mut px = [0.0_f32; 4];
                if render_front {
                    let mut fp = input.get_pixel(x as i32, y as i32);
                    // Soft cast shadow from the cylinder onto the flat page
                    let shadow_t = (-d / (radius * 1.4)).clamp(0.0, 1.0);
                    let shadow = 0.65 + 0.35 * smoothstep(0.0, 1.0, shadow_t);
                    fp[0] *= shadow;
                    fp[1] *= shadow;
                    fp[2] *= shadow;
                    px = fp;
                }
                if render_back && back_hit {
                    let bp = sample_back(bx, by, 0.92);
                    px = composite_over(px, bp);
                }
                out.set_pixel(x, y, px);
            }
        }
    }
    out
}

fn apply_perspective_pin(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);

    let tl = resolve_point(params, &["top_left", "Top Left"], 0.0, 0.0, max_x, max_y);
    let tr = resolve_point(params, &["top_right", "Top Right"], 1.0, 0.0, max_x, max_y);
    let bl = resolve_point(params, &["bottom_left", "Bottom Left"], 0.0, 1.0, max_x, max_y);
    let br = resolve_point(params, &["bottom_right", "Bottom Right"], 1.0, 1.0, max_x, max_y);

    let exp_t = pf32(params, &["expansion_top", "Expansion Top"], 0.0) * 0.01;
    let exp_b = pf32(params, &["expansion_bottom", "Expansion Bottom"], 0.0) * 0.01;
    let exp_l = pf32(params, &["expansion_left", "Expansion Left"], 0.0) * 0.01;
    let exp_r = pf32(params, &["expansion_right", "Expansion Right"], 0.0) * 0.01;
    let persp = pf32(params, &["perspective", "Perspective"], 100.0).clamp(0.0, 100.0) * 0.01;
    let unstretch = pbool(params, &["unstretch", "Unstretch"], false);

    let u_min = (-exp_l * max_x) as f64;
    let u_max = ((1.0 + exp_r) * max_x) as f64;
    let v_min = (-exp_t * max_y) as f64;
    let v_max = ((1.0 + exp_b) * max_y) as f64;

    let quad = [
        [tl[0] as f64, tl[1] as f64],
        [tr[0] as f64, tr[1] as f64],
        [br[0] as f64, br[1] as f64],
        [bl[0] as f64, bl[1] as f64],
    ];
    let rect = [
        [u_min, v_min],
        [u_max, v_min],
        [u_max, v_max],
        [u_min, v_max],
    ];

    let (dst_pts, src_pts) = if unstretch { (rect, quad) } else { (quad, rect) };
    let mut out = ImageF32::new(input.width, input.height);
    let Some(h_inv) = solve_homography(dst_pts, src_pts) else {
        return out;
    };

    for y in 0..input.height {
        let yf = y as f64;
        for x in 0..input.width {
            let xf = x as f64;
            if let Some((pu, pv)) = apply_homography(&h_inv, xf, yf) {
                let (sx, sy) = if persp < 0.999 {
                    // Blend projective coordinates with linear approximation
                    let lu = (h_inv[0] * xf + h_inv[1] * yf + h_inv[2]) as f32;
                    let lv = (h_inv[3] * xf + h_inv[4] * yf + h_inv[5]) as f32;
                    (lu + (pu - lu) * persp, lv + (pv - lv) * persp)
                } else {
                    (pu, pv)
                };
                if sx >= -0.5 && sy >= -0.5 && sx <= max_x + 0.5 && sy <= max_y + 0.5 {
                    out.set_pixel(x, y, input.sample_bilinear(sx, sy));
                }
            }
        }
    }
    out
}

fn apply_polar_coordinates(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);
    let interp = pf32(params, &["interpolation", "Interpolation"], 100.0).clamp(0.0, 100.0) * 0.01;
    let conv = pi32(params, &["type_of_conversion", "Type of Conversion"], 0);

    let cx = w * 0.5;
    let cy = h * 0.5;
    let max_r = w.min(h) * 0.5;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let (tx, ty) = if conv == 0 {
                // Rect to Polar
                let dx = xf - cx;
                let dy = yf - cy;
                let r = dx.hypot(dy);
                let theta = dy.atan2(dx) + FRAC_PI_2;
                let u = (theta / TAU).rem_euclid(1.0);
                let v = (r / max_r.max(1.0)).clamp(0.0, 1.5);
                (u * max_x, v * max_y)
            } else {
                // Polar to Rect
                let u = xf / max_x;
                let v = yf / max_y;
                let theta = u * TAU - FRAC_PI_2;
                let r = v * max_r;
                (cx + r * theta.cos(), cy + r * theta.sin())
            };
            let sx = xf + (tx - xf) * interp;
            let sy = yf + (ty - yf) * interp;
            if conv == 0 {
                if sy <= max_y + 0.5 && sy >= -0.5 {
                    out.set_pixel(x, y, sample_wrapped(input, sx, sy.clamp(0.0, max_y)));
                }
            } else {
                out.set_pixel(x, y, input.sample_bilinear(sx, sy));
            }
        }
    }
    out
}

fn apply_pulsed_ripple(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let center = resolve_point(params, &["birth_center", "Birth Center"], 0.5, 0.5, w, h);
    let level = pf32(params, &["pulse_level", "Pulse Level"], 50.0).clamp(0.0, 100.0) * 0.01;
    let span = pf32(params, &["time_span", "Time Span"], 1.0).max(0.05);
    let amp = pf32(params, &["amplitude", "Amplitude"], 20.0);
    let wl = pf32(params, &["wavelength", "Wavelength"], 40.0).max(1.0);
    let phase = pf32(params, &["phase", "Phase"], 0.0).to_radians();

    let diag = w.hypot(h).max(1.0);
    let prog = ((ctx.time as f32 / span) + level * 0.5).rem_euclid(1.5);
    let front_r = prog * diag * 0.55;
    let band = (wl * 1.5).max(12.0);
    let inv_2b2 = 1.0 / (2.0 * band * band);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let r = dx.hypot(dy);
            if r < 1e-4 {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }
            let dr = r - front_r;
            let env = (-dr * dr * inv_2b2).exp();
            let disp = amp * env * (TAU * dr / wl + phase).sin();
            let sx = x as f32 - (dx / r) * disp;
            let sy = y as f32 - (dy / r) * disp;
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_reshape(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let src_c = resolve_point(params, &["source_center", "Source Center"], 0.45, 0.5, w, h);
    let dst_c = resolve_point(params, &["dest_center", "Destination Center"], 0.55, 0.5, w, h);
    let src_r = pf32(params, &["source_radius", "Source Radius"], w.min(h) * 0.25).max(1.0);
    let dst_r = pf32(params, &["dest_radius", "Destination Radius"], w.min(h) * 0.30).max(1.0);
    let pct = pf32(params, &["percent", "Percent"], 50.0).clamp(0.0, 100.0) * 0.01;
    let elasticity = pi32(params, &["elasticity", "Elasticity"], 1);
    let interp = pi32(params, &["interpolation_method", "Interpolation Method"], 2);

    let t = match interp {
        0 => if pct >= 0.5 { 1.0 } else { 0.0 },
        1 => pct,
        _ => pct * pct * (3.0 - 2.0 * pct),
    };
    let cur_c = [src_c[0] + (dst_c[0] - src_c[0]) * t, src_c[1] + (dst_c[1] - src_c[1]) * t];
    let cur_r = (src_r + (dst_r - src_r) * t).max(1.0);
    let falloff_pow = match elasticity {
        0 => 1.0, // Stiff (broad)
        2 => 2.5, // Loose
        3 => 4.0, // Liquid (localized)
        _ => 1.75,
    };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let dx = xf - cur_c[0];
            let dy = yf - cur_c[1];
            let d = dx.hypot(dy);
            let influence = (1.0 / (1.0 + (d / (cur_r * 1.6)).powf(falloff_pow))).clamp(0.0, 1.0);
            let ratio = 1.0 + (src_r / cur_r - 1.0) * influence;
            let sx = src_c[0] + (xf - cur_c[0]) * ratio + (cur_c[0] - src_c[0]) * (1.0 - influence);
            let sy = src_c[1] + (yf - cur_c[1]) * ratio + (cur_c[1] - src_c[1]) * (1.0 - influence);
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_ripple(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let radius_pct = pf32(params, &["radius", "Radius"], 10.0).clamp(0.0, 100.0);
    let center = resolve_point(params, &["center_of_ripple", "Center of Ripple"], 0.5, 0.5, w, h);
    let conv = pi32(params, &["type_of_conversion", "Type of Conversion"], 0);
    let speed = pf32(params, &["wave_speed", "Wave Speed"], 1.0);
    let width = pf32(params, &["wave_width", "Wave Width"], 25.0).max(1.0);
    let height = pf32(params, &["wave_height", "Wave Height"], 15.0);
    let phase = pf32(params, &["ripple_phase", "Ripple Phase"], 0.0).to_radians();

    if radius_pct <= 1e-4 || height.abs() <= 1e-5 {
        return input.clone();
    }
    let max_r = w.hypot(h) * 0.5 * (radius_pct * 0.01);
    let time_phase = (ctx.time as f32) * speed * TAU;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let r = dx.hypot(dy);
            if r < 1e-4 || r >= max_r {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }
            let nr = r / max_r;
            let env = (1.0 - nr) * (1.0 - nr);
            let asym = if conv == 1 { 1.0 + 0.3 * (3.0 * dy.atan2(dx)).sin() } else { 1.0 };
            let disp = height * env * asym * (TAU * r / width - time_phase + phase).sin();
            let sx = x as f32 - (dx / r) * disp;
            let sy = y as f32 - (dy / r) * disp;
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_scaled_tiles(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let scale = (pf32(params, &["scale", "Scale"], 50.0).max(0.5)) * 0.01;
    let center = resolve_point(params, &["center", "Center"], 0.5, 0.5, w, h);
    let blend = pf32(params, &["blend_w_original", "Blend w. Original"], 0.0).clamp(0.0, 100.0) * 0.01;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let sy = (y as f32 - center[1]) / scale + h * 0.5;
        for x in 0..input.width {
            let sx = (x as f32 - center[0]) / scale + w * 0.5;
            let tiled = sample_wrapped(input, sx, sy);
            if blend > 0.0 {
                let orig = input.get_pixel(x as i32, y as i32);
                out.set_pixel(x, y, lerp_px(tiled, orig, blend));
            } else {
                out.set_pixel(x, y, tiled);
            }
        }
    }
    out
}

fn apply_slant(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let h = input.height as f32;
    let slant = pf32(params, &["slant", "Slant"], 25.0) * 0.01;
    let floor_y = pf32(params, &["floor", "Floor"], 100.0).clamp(0.0, 100.0) * 0.01 * (h - 1.0).max(1.0);
    let height_scale = (pf32(params, &["height", "Height"], 100.0).max(1.0)) * 0.01;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - floor_y;
        let sy = floor_y + dy / height_scale;
        let shear = -dy * slant;
        for x in 0..input.width {
            let sx = x as f32 - shear;
            out.set_pixel(x, y, input.sample_bilinear(sx, sy));
        }
    }
    out
}

fn apply_smear(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let src_pt = resolve_point(params, &["source_point", "Source Point"], 0.4, 0.5, w, h);
    let dst_pt = resolve_point(params, &["target_point", "Target Point"], 0.6, 0.5, w, h);
    let radius = pf32(params, &["radius", "Radius"], w.min(h) * 0.25).max(1.0);
    let pct = pf32(params, &["percent", "Percent"], 50.0).clamp(0.0, 100.0) * 0.01;
    let elasticity = pi32(params, &["elasticity", "Elasticity"], 1);

    let vx = (dst_pt[0] - src_pt[0]) * pct;
    let vy = (dst_pt[1] - src_pt[1]) * pct;
    let anchor = [src_pt[0] + vx * 0.5, src_pt[1] + vy * 0.5];
    let sharpness = match elasticity {
        0 => 0.8,
        2 => 2.2,
        3 => 3.5,
        _ => 1.5,
    };
    let inv_r2 = sharpness / (radius * radius);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let dx = xf - anchor[0];
            let dy = yf - anchor[1];
            let weight = (-(dx * dx + dy * dy) * inv_r2).exp();
            out.set_pixel(x, y, input.sample_bilinear_clamped(xf - vx * weight, yf - vy * weight));
        }
    }
    out
}

fn apply_spherize(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let radius = pf32(params, &["radius", "Radius"], w.min(h) * 0.35).max(0.0);
    let center = resolve_point(params, &["center_of_sphere", "Center of Sphere"], 0.5, 0.5, w, h);
    if radius < 1e-4 {
        return input.clone();
    }

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let r = dx.hypot(dy);
            if r < radius && r > 1e-5 {
                let nr = (r / radius).clamp(0.0, 1.0);
                // Hemisphere projection: magnifies center smoothly and joins C0 at r == radius
                let r_src = radius * (nr.asin() / FRAC_PI_2);
                let s = r_src / r;
                out.set_pixel(x, y, input.sample_bilinear_clamped(center[0] + dx * s, center[1] + dy * s));
            } else {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
            }
        }
    }
    out
}

fn apply_tile_grid(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let hs = (pf32(params, &["horizontal_scale", "Horizontal Scale"], 50.0).max(0.5)) * 0.01;
    let vs = (pf32(params, &["vertical_scale", "Vertical Scale"], 50.0).max(0.5)) * 0.01;
    let rot = pf32(params, &["rotation", "Rotation"], 0.0).to_radians();
    let tile = pf32(params, &["tile_size", "Tile Size"], (w.min(h) * 0.15).max(8.0)).max(2.0);
    let center = resolve_point(params, &["center", "Center"], 0.5, 0.5, w, h);

    let (sr, cr) = (-rot).sin_cos();
    let half = tile * 0.5;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let ry = y as f32 - center[1];
        let cell_y = (ry / tile).floor();
        let cy = center[1] + (cell_y + 0.5) * tile;
        let ly = y as f32 - cy;
        for x in 0..input.width {
            let rx = x as f32 - center[0];
            let cell_x = (rx / tile).floor();
            let cx = center[0] + (cell_x + 0.5) * tile;
            let lx = x as f32 - cx;

            let tx = (lx * cr - ly * sr) / hs;
            let ty = (lx * sr + ly * cr) / vs;
            if tx.abs() <= half && ty.abs() <= half {
                out.set_pixel(x, y, input.sample_bilinear(cx + tx, cy + ty));
            }
        }
    }
    out
}

fn apply_transform(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let anchor = resolve_point(params, &["anchor_point", "Anchor Point"], 0.5, 0.5, w, h);
    let pos = resolve_point(params, &["position", "Position"], 0.5, 0.5, w, h);
    let uniform = pbool(params, &["uniform_scale", "Uniform Scale"], true);
    let sh = pf32(params, &["scale_height", "Scale Height"], 100.0) * 0.01;
    let sw = if uniform {
        sh
    } else {
        pf32(params, &["scale_width", "Scale Width"], 100.0) * 0.01
    };
    let skew_deg = pf32(params, &["skew", "Skew"], 0.0).clamp(-85.0, 85.0);
    let skew_axis = pf32(params, &["skew_axis", "Skew Axis"], 0.0).to_radians();
    let rot = pf32(params, &["rotation", "Rotation"], 0.0).to_radians();
    let opacity = pf32(params, &["opacity", "Opacity"], 100.0).clamp(0.0, 100.0) * 0.01;
    let sampling = pi32(params, &["sampling", "Sampling"], 0);

    if sw.abs() < 1e-6 || sh.abs() < 1e-6 || opacity <= 0.0 {
        return ImageF32::new(input.width, input.height);
    }

    // Forward 2x2 linear matrix: R(rot) * R(skew_axis) * ShearX(tan(skew)) * R(-skew_axis) * Scale(sw, sh)
    let mat_mul = |a: [f32; 4], b: [f32; 4]| -> [f32; 4] {
        [
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
        ]
    };
    let (sr, cr) = rot.sin_cos();
    let (sa, ca) = skew_axis.sin_cos();
    let k = skew_deg.to_radians().tan();
    let r_rot = [cr, -sr, sr, cr];
    let r_sa = [ca, -sa, sa, ca];
    let r_nsa = [ca, sa, -sa, ca];
    let shear = [1.0, k, 0.0, 1.0];
    let scale = [sw, 0.0, 0.0, sh];

    let m = mat_mul(r_rot, mat_mul(r_sa, mat_mul(shear, mat_mul(r_nsa, scale))));
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-8 {
        return ImageF32::new(input.width, input.height);
    }
    let inv_det = 1.0 / det;
    let inv = [m[3] * inv_det, -m[1] * inv_det, -m[2] * inv_det, m[0] * inv_det];

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - pos[1];
        for x in 0..input.width {
            let dx = x as f32 - pos[0];
            let sx = inv[0] * dx + inv[1] * dy + anchor[0];
            let sy = inv[2] * dx + inv[3] * dy + anchor[1];
            let mut px = if sampling == 1 {
                sample_bicubic_transparent(input, sx, sy)
            } else {
                input.sample_bilinear(sx, sy)
            };
            px[3] *= opacity;
            out.set_pixel(x, y, px);
        }
    }
    out
}

fn apply_turbulent_displace(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let style = pi32(params, &["displacement", "Displacement"], 0);
    let amount = pf32(params, &["amount", "Amount"], 50.0);
    let size = pf32(params, &["size", "Size"], 100.0).max(1.0);
    let offset = pvec2(params, &["offset", "Offset (Turbulence)"], [0.0, 0.0]);
    let complexity = pf32(params, &["complexity", "Complexity"], 1.0).clamp(1.0, 10.0);
    let evo = pf32(params, &["evolution", "Evolution"], 0.0) / 360.0 + (ctx.time as f32) * 0.0;
    let pinning = pi32(params, &["pinning", "Pinning"], 0);
    let seed = pf32(params, &["random_seed", "Random Seed"], 0.0).round() as u32;

    if amount.abs() < 1e-5 {
        return input.clone();
    }

    let quintic = matches!(style, 3..=5);
    let inv_size = 1.0 / size;
    let eps = 0.05_f32;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        let ny = (yf - offset[1]) * inv_size;
        for x in 0..input.width {
            let xf = x as f32;
            let nx = (xf - offset[0]) * inv_size;
            let pm = pin_mask(xf, yf, w, h, pinning);
            let (dx, dy) = match style {
                // Bulge / Bulge Smoother (gradient of potential field)
                1 | 4 => {
                    let gx = (fbm_3d(nx + eps, ny, evo, complexity, seed, quintic)
                        - fbm_3d(nx - eps, ny, evo, complexity, seed, quintic))
                        / (2.0 * eps);
                    let gy = (fbm_3d(nx, ny + eps, evo, complexity, seed, quintic)
                        - fbm_3d(nx, ny - eps, evo, complexity, seed, quintic))
                        / (2.0 * eps);
                    (gx * 0.5, gy * 0.5)
                }
                // Twist / Twist Smoother (curl of stream function)
                2 | 5 => {
                    let gx = (fbm_3d(nx + eps, ny, evo, complexity, seed, quintic)
                        - fbm_3d(nx - eps, ny, evo, complexity, seed, quintic))
                        / (2.0 * eps);
                    let gy = (fbm_3d(nx, ny + eps, evo, complexity, seed, quintic)
                        - fbm_3d(nx, ny - eps, evo, complexity, seed, quintic))
                        / (2.0 * eps);
                    (gy * 0.5, -gx * 0.5)
                }
                // Horizontal Displacement
                6 => (fbm_3d(nx, ny, evo, complexity, seed, false), 0.0),
                // Vertical Displacement
                7 => (0.0, fbm_3d(nx, ny, evo, complexity, seed.wrapping_add(31), false)),
                // Cross Displacement
                8 => {
                    let a = fbm_3d(nx, ny, evo, complexity, seed, false);
                    let b = fbm_3d(nx + 7.1, ny - 4.3, evo, complexity, seed.wrapping_add(13), false);
                    (if a.abs() >= b.abs() { a } else { 0.0 }, if b.abs() > a.abs() { b } else { 0.0 })
                }
                // Turbulent / Turbulent Smoother
                _ => (
                    fbm_3d(nx, ny, evo, complexity, seed, quintic),
                    fbm_3d(nx + 13.7, ny + 29.3, evo, complexity, seed.wrapping_add(101), quintic),
                ),
            };
            let sx = xf - dx * amount * pm;
            let sy = yf - dy * amount * pm;
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_twirl(params: &HashMap<String, PropValue>, input: &ImageF32, legacy: bool) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let angle = pf32(params, &["angle", "Angle"], 0.0).to_radians();
    let radius_pct = pf32(params, &["twirl_radius", "Twirl Radius"], 25.0).clamp(0.0, 100.0) * 0.01;
    let center = resolve_point(params, &["twirl_center", "Twirl Center"], 0.5, 0.5, w, h);

    let radius = w.hypot(h) * 0.5 * radius_pct;
    if radius < 1e-4 || angle.abs() < 1e-5 {
        return input.clone();
    }

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = y as f32 - center[1];
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let r = dx.hypot(dy);
            if r < radius {
                let t = 1.0 - r / radius;
                let rot = if legacy { angle * t } else { angle * t * t };
                let (s, c) = (-rot).sin_cos();
                let sx = center[0] + dx * c - dy * s;
                let sy = center[1] + dx * s + dy * c;
                out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
            } else {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
            }
        }
    }
    out
}

fn apply_two_point_bend(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let bend = pf32(params, &["bend", "Bend"], 0.0);
    let start = resolve_point(params, &["start", "Start"], 0.5, 0.9, w, h);
    let end = resolve_point(params, &["end", "End"], 0.5, 0.1, w, h);
    let prestart = pi32(params, &["render_prestart", "Render Prestart"], 0);
    let postend = pi32(params, &["render_postend", "Render Postend"], 0);

    let ax = end[0] - start[0];
    let ay = end[1] - start[1];
    let len = ax.hypot(ay);
    let phi = bend * 0.01 * PI;
    if len < 1e-4 || phi.abs() < 1e-4 {
        return input.clone();
    }

    let ux = ax / len;
    let uy = ay / len;
    let nx = -uy;
    let ny = ux;

    // Circular arc center of curvature along normal from start
    let rad = len / phi;
    let abs_rad = rad.abs();
    let sign = phi.signum();
    let cx = start[0] + nx * rad;
    let cy = start[1] + ny * rad;

    // Precompute bent end frame for tangential extension
    let (sp, cp) = phi.sin_cos();
    let end_p = [
        cx - nx * rad * cp + ux * abs_rad * sp.abs(),
        cy - ny * rad * cp + uy * abs_rad * sp.abs(),
    ];
    let end_u = [ux * cp + nx * sp, uy * cp + ny * sp];
    let end_n = [-end_u[1], end_u[0]];

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let px = xf - start[0];
            let py = yf - start[1];
            let t_lin = px * ux + py * uy;
            let s_lin = px * nx + py * ny;

            if t_lin < 0.0 && prestart == 0 {
                // Static prestart: rigid unbent region behind start
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }

            // Polar coordinates relative to center of curvature
            let vx = xf - cx;
            let vy = yf - cy;
            let comp_n = -(vx * nx + vy * ny) * sign;
            let comp_u = vx * ux + vy * uy;
            let alpha = comp_u.atan2(comp_n);
            let r_dist = comp_u.hypot(comp_n);
            let t_arc = alpha * abs_rad;
            let s_arc = (abs_rad - r_dist) * sign;

            let (src_t, src_s) = if t_arc < 0.0 {
                match prestart {
                    1 => (t_arc, s_arc),           // Bend continuously
                    2 => (-t_arc, s_arc),          // Mirror
                    _ => (t_lin, s_lin),           // Static / Legal
                }
            } else if t_arc > len {
                match postend {
                    3 => continue, // Cut
                    2 => (2.0 * len - t_arc, s_arc), // Mirror
                    1 => (t_lin, s_lin), // Static
                    _ => {
                        // Extended tangentially past bent end frame
                        let ex = xf - end_p[0];
                        let ey = yf - end_p[1];
                        let et = ex * end_u[0] + ey * end_u[1];
                        let es = ex * end_n[0] + ey * end_n[1];
                        if et >= 0.0 { (len + et, es) } else { (t_arc, s_arc) }
                    }
                }
            } else {
                (t_arc, s_arc)
            };

            let sx = start[0] + ux * src_t + nx * src_s;
            let sy = start[1] + uy * src_t + ny * src_s;
            out.set_pixel(x, y, input.sample_bilinear(sx, sy));
        }
    }
    out
}

fn apply_warp(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);
    let style = pi32(params, &["warp_style", "Warp Style"], 0);
    let axis = pi32(params, &["warp_axis", "Warp Axis"], 0);
    let bend = pf32(params, &["bend", "Bend"], 50.0).clamp(-100.0, 100.0) * 0.01;
    let h_dist = pf32(params, &["horizontal_distortion", "Horizontal Distortion"], 0.0).clamp(-100.0, 100.0) * 0.01;
    let v_dist = pf32(params, &["vertical_distortion", "Vertical Distortion"], 0.0).clamp(-100.0, 100.0) * 0.01;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let ny0 = (y as f32 / max_y) * 2.0 - 1.0;
        for x in 0..input.width {
            let nx0 = (x as f32 / max_x) * 2.0 - 1.0;

            // Optional axis swap
            let (mut u, mut v) = if axis == 1 { (ny0, nx0) } else { (nx0, ny0) };

            // Perspective trapezoid distortion
            let h_scale = (1.0 + h_dist * 0.5 * v).max(0.15);
            let v_scale = (1.0 + v_dist * 0.5 * u).max(0.15);
            u /= h_scale;
            v /= v_scale;

            let (su, sv) = match style {
                // 0: Arc
                0 => {
                    let shift = bend * 0.5 * (1.0 - u * u);
                    (u, v + shift)
                }
                // 1: Arc Lower
                1 => {
                    let w_bot = ((v + 1.0) * 0.5).clamp(0.0, 1.0);
                    (u, v + bend * 0.5 * (1.0 - u * u) * w_bot)
                }
                // 2: Arc Upper
                2 => {
                    let w_top = ((1.0 - v) * 0.5).clamp(0.0, 1.0);
                    (u, v - bend * 0.5 * (1.0 - u * u) * w_top)
                }
                // 3: Arch
                3 => (u, v + bend * 0.45 * (u * FRAC_PI_2).cos()),
                // 4: Bulge
                4 => {
                    let s = 1.0 / (1.0 + bend * 0.6 * (1.0 - u * u));
                    (u, v * s)
                }
                // 5: Shell Lower
                5 => {
                    let w_bot = ((v + 1.0) * 0.5).clamp(0.0, 1.0);
                    let s = 1.0 / (1.0 + bend * 0.55 * (1.0 - u * u) * w_bot);
                    (u, v * s + bend * 0.25 * (1.0 - u * u) * w_bot)
                }
                // 6: Shell Upper
                6 => {
                    let w_top = ((1.0 - v) * 0.5).clamp(0.0, 1.0);
                    let s = 1.0 / (1.0 + bend * 0.55 * (1.0 - u * u) * w_top);
                    (u, v * s - bend * 0.25 * (1.0 - u * u) * w_top)
                }
                // 7: Flag
                7 => (u, v + bend * 0.35 * (PI * u).sin()),
                // 8: Wave
                8 => (u + bend * 0.2 * (PI * v).sin(), v + bend * 0.35 * (PI * u).sin()),
                // 9: Fish
                9 => {
                    let env = (PI * (u + 1.0) * 0.5).sin() * (PI * u).cos();
                    let s = 1.0 / (1.0 + bend * 0.55 * env).max(0.2);
                    (u, v * s)
                }
                // 10: Rise
                10 => (u, v + bend * 0.4 * u),
                // 11: Fisheye
                11 => {
                    let r2 = (u * u + v * v).min(2.0);
                    let s = 1.0 / (1.0 + bend * 0.65 * (1.0 - r2 * 0.5).max(0.0)).max(0.2);
                    (u * s, v * s)
                }
                // 12: Inflate
                12 => {
                    let r2 = (u * u + v * v).min(2.0);
                    let s = 1.0 / (1.0 + bend * 0.45 * (1.0 - 0.35 * r2)).max(0.2);
                    (u * s, v * s)
                }
                // 13: Squeeze
                13 => {
                    let sx = 1.0 / (1.0 - bend * 0.4 * (1.0 - v * v)).max(0.2);
                    let sy = 1.0 / (1.0 + bend * 0.4 * (1.0 - u * u)).max(0.2);
                    (u * sx, v * sy)
                }
                // 14: Twist
                _ => {
                    let r = u.hypot(v);
                    let ang = bend * PI * (1.0 - (r * 0.7).min(1.0));
                    let (s, c) = (-ang).sin_cos();
                    (u * c - v * s, u * s + v * c)
                }
            };

            let (fu, fv) = if axis == 1 { (sv, su) } else { (su, sv) };
            let sx = (fu + 1.0) * 0.5 * max_x;
            let sy = (fv + 1.0) * 0.5 * max_y;
            if sx >= -0.5 && sy >= -0.5 && sx <= max_x + 0.5 && sy <= max_y + 0.5 {
                out.set_pixel(x, y, input.sample_bilinear(sx, sy));
            }
        }
    }
    out
}

fn apply_wave_warp(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let wave_type = pi32(params, &["wave_type", "Wave Type"], 0);
    let height = pf32(params, &["wave_height", "Wave Height"], 10.0);
    let width = pf32(params, &["wave_width", "Wave Width"], 50.0).max(1.0);
    let dir = pf32(params, &["direction", "Direction"], 90.0).to_radians();
    let speed = pf32(params, &["wave_speed", "Wave Speed"], 1.0);
    let pinning = pi32(params, &["pinning", "Pinning"], 0);
    let phase = pf32(params, &["phase", "Phase"], 0.0) / 360.0;

    if height.abs() < 1e-5 {
        return input.clone();
    }

    let dx = dir.cos();
    let dy = dir.sin();
    let px = -dy;
    let py = dx;
    let time_shift = (ctx.time as f32) * speed + phase;

    let pin_w = |xf: f32, yf: f32| -> f32 {
        let u = (xf / (w - 1.0).max(1.0)).clamp(0.0, 1.0);
        let v = (yf / (h - 1.0).max(1.0)).clamp(0.0, 1.0);
        match pinning {
            1 => smoothstep(0.0, 0.12, u) * smoothstep(0.0, 0.12, 1.0 - u) * smoothstep(0.0, 0.12, v) * smoothstep(0.0, 0.12, 1.0 - v),
            2 => smoothstep(0.0, 0.15, v),        // Top Edge
            3 => smoothstep(0.0, 0.15, 1.0 - v),  // Bottom Edge
            4 => smoothstep(0.0, 0.15, u),        // Left Edge
            5 => smoothstep(0.0, 0.15, 1.0 - u),  // Right Edge
            6 => smoothstep(0.0, 0.15, v) * smoothstep(0.0, 0.15, 1.0 - v),
            7 => smoothstep(0.0, 0.15, u) * smoothstep(0.0, 0.15, 1.0 - u),
            _ => 1.0,
        }
    };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let coord = (xf * dx + yf * dy) / width - time_shift;
            let f = coord.rem_euclid(1.0);
            let wave = match wave_type {
                1 => if f < 0.5 { 1.0 } else { -1.0 }, // Square
                2 => 1.0 - 4.0 * (f - 0.5).abs(),      // Triangle
                3 => 2.0 * f - 1.0,                    // Sawtooth
                4 => {
                    // Circle
                    let t = if f < 0.5 { (f * 4.0 - 1.0).clamp(-1.0, 1.0) } else { ((f - 0.5) * 4.0 - 1.0).clamp(-1.0, 1.0) };
                    let s = (1.0 - t * t).max(0.0).sqrt();
                    if f < 0.5 { s } else { -s }
                }
                5 => {
                    // Semicircle
                    let t = (f * 2.0 - 1.0).clamp(-1.0, 1.0);
                    (1.0 - t * t).max(0.0).sqrt() * 2.0 - 1.0
                }
                6 => {
                    // Uncircle
                    let t = (f * 2.0 - 1.0).clamp(-1.0, 1.0);
                    1.0 - (1.0 - t * t).max(0.0).sqrt() * 2.0
                }
                7 => hash3(coord.floor() as i32, 0, 1, 41) * 2.0 - 1.0, // Noise
                8 => value_noise_3d(coord * 2.0, 0.5, 0.25, 41, true),  // Smooth Noise
                _ => (f * TAU).sin(),                                    // Sine
            };
            let disp = height * wave * pin_w(xf, yf);
            let sx = xf - px * disp;
            let sy = yf - py * disp;
            out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
        }
    }
    out
}

fn apply_upscale(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let scale = (pf32(params, &["scale", "Scale"], 100.0).clamp(10.0, 1000.0)) * 0.01;
    let reduce_noise = pf32(params, &["reduce_noise", "Reduce Noise"], 0.0).clamp(0.0, 100.0) * 0.01;
    let detail = pf32(params, &["detail", "Detail"], 50.0).clamp(0.0, 100.0) * 0.01;
    let alpha_mode = pi32(params, &["alpha", "Alpha"], 1);

    let cx = (w - 1.0) * 0.5;
    let cy = (h - 1.0) * 0.5;

    // Step 1: Catmull-Rom bicubic resample centered in frame
    let mut base = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let sy = cy + (y as f32 - cy) / scale;
        for x in 0..input.width {
            let sx = cx + (x as f32 - cx) / scale;
            base.set_pixel(x, y, sample_bicubic_transparent(input, sx, sy));
        }
    }

    if reduce_noise <= 1e-4 && detail <= 1e-4 {
        return base;
    }

    // Step 2: Optional edge-preserving bilateral denoise + adaptive unsharp detail enhancement
    let mut out = ImageF32::new(input.width, input.height);
    let wi = input.width as i32;
    let hi = input.height as i32;
    let sigma_r = 0.08 + reduce_noise * 0.25;
    let inv_2sr2 = 1.0 / (2.0 * sigma_r * sigma_r);
    let sharp_gain = detail * (0.35 + (scale - 1.0).max(0.0) * 0.45).min(1.8);

    for y in 0..hi {
        for x in 0..wi {
            let c = base.get_pixel(x, y);
            let mut mean = [0.0_f32; 4];
            let mut bilat = [0.0_f32; 4];
            let mut bsum = 0.0_f32;
            let mut gsum = 0.0_f32;

            for ky in -1_i32..=1 {
                for kx in -1_i32..=1 {
                    let gw = match (kx.abs(), ky.abs()) {
                        (0, 0) => 4.0,
                        (1, 0) | (0, 1) => 2.0,
                        _ => 1.0,
                    };
                    let n = base.get_pixel_clamped(x + kx, y + ky);
                    mean[0] += n[0] * gw;
                    mean[1] += n[1] * gw;
                    mean[2] += n[2] * gw;
                    mean[3] += n[3] * gw;
                    gsum += gw;

                    if reduce_noise > 1e-4 {
                        let dr = n[0] - c[0];
                        let dg = n[1] - c[1];
                        let db = n[2] - c[2];
                        let bw = gw * (-(dr * dr + dg * dg + db * db) * inv_2sr2).exp();
                        bilat[0] += n[0] * bw;
                        bilat[1] += n[1] * bw;
                        bilat[2] += n[2] * bw;
                        bilat[3] += n[3] * bw;
                        bsum += bw;
                    }
                }
            }

            let blur = [mean[0] / gsum, mean[1] / gsum, mean[2] / gsum, mean[3] / gsum];
            let src_c = if reduce_noise > 1e-4 && bsum > 1e-6 {
                let bpx = [bilat[0] / bsum, bilat[1] / bsum, bilat[2] / bsum, bilat[3] / bsum];
                lerp_px(c, bpx, reduce_noise)
            } else {
                c
            };

            // Edge-adaptive detail boost (softly limits overshoot to prevent ringing)
            let d0 = src_c[0] - blur[0];
            let d1 = src_c[1] - blur[1];
            let d2 = src_c[2] - blur[2];
            let edge_mag = (d0 * d0 + d1 * d1 + d2 * d2).sqrt();
            let halo_damp = 1.0 / (1.0 + edge_mag * 2.0);
            let boost = sharp_gain * halo_damp;
            let out_a = if alpha_mode == 1 {
                (src_c[3] + (src_c[3] - blur[3]) * boost * 0.5).clamp(0.0, 1.0)
            } else {
                src_c[3]
            };

            out.set_pixel(
                x as u32,
                y as u32,
                [src_c[0] + d0 * boost, src_c[1] + d1 * boost, src_c[2] + d2 * boost, out_a],
            );
        }
    }
    out
}

fn apply_puppet(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;

    let o1 = resolve_point(params, &["pin_1_orig", "Pin 1 Origin"], 0.25, 0.5, w, h);
    let p1 = resolve_point(params, &["pin_1_pos", "Pin 1 Position"], 0.25, 0.5, w, h);
    let o2 = resolve_point(params, &["pin_2_orig", "Pin 2 Origin"], 0.50, 0.5, w, h);
    let p2 = resolve_point(params, &["pin_2_pos", "Pin 2 Position"], 0.50, 0.5, w, h);
    let o3 = resolve_point(params, &["pin_3_orig", "Pin 3 Origin"], 0.75, 0.5, w, h);
    let p3 = resolve_point(params, &["pin_3_pos", "Pin 3 Position"], 0.75, 0.5, w, h);
    let o4 = resolve_point(params, &["pin_4_orig", "Pin 4 Origin"], 0.50, 0.25, w, h);
    let p4 = resolve_point(params, &["pin_4_pos", "Pin 4 Position"], 0.50, 0.25, w, h);

    let pins_orig = [o1, o2, o3, o4];
    let pins_dest = [p1, p2, p3, p4];
    let moved = pins_orig
        .iter()
        .zip(pins_dest.iter())
        .any(|(o, d)| (o[0] - d[0]).abs() > 1e-4 || (o[1] - d[1]).abs() > 1e-4);
    if !moved {
        return input.clone();
    }

    let stiffness = pf32(params, &["stiffness", "Stiffness"], 50.0).clamp(0.0, 100.0) * 0.01;
    let alpha_exp = 1.0 + stiffness * 1.5;

    // Inverse Moving Least Squares (Similarity MLS): maps destination pixel v -> source pixel
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let vy = y as f32;
        for x in 0..input.width {
            let vx = x as f32;
            let mut weights = [0.0_f32; 4];
            let mut w_sum = 0.0_f32;
            let mut exact = None;

            for i in 0..4 {
                let dx = vx - pins_dest[i][0];
                let dy = vy - pins_dest[i][1];
                let d2 = dx * dx + dy * dy;
                if d2 < 1e-4 {
                    exact = Some(pins_orig[i]);
                    break;
                }
                let wi = 1.0 / d2.powf(alpha_exp);
                weights[i] = wi;
                w_sum += wi;
            }

            let (sx, sy) = if let Some(pt) = exact {
                (pt[0], pt[1])
            } else {
                let inv_w = 1.0 / w_sum.max(1e-12);
                let mut qx = 0.0_f32;
                let mut qy = 0.0_f32;
                let mut px = 0.0_f32;
                let mut py = 0.0_f32;
                for i in 0..4 {
                    let wn = weights[i] * inv_w;
                    qx += wn * pins_dest[i][0];
                    qy += wn * pins_dest[i][1];
                    px += wn * pins_orig[i][0];
                    py += wn * pins_orig[i][1];
                }

                // Similarity matrix A mapping (v - q*) -> (s - p*)
                let mut mu = 0.0_f32;
                let mut a00 = 0.0_f32;
                let mut a01 = 0.0_f32;
                let mut a10 = 0.0_f32;
                let mut a11 = 0.0_f32;
                for i in 0..4 {
                    let qhx = pins_dest[i][0] - qx;
                    let qhy = pins_dest[i][1] - qy;
                    let phx = pins_orig[i][0] - px;
                    let phy = pins_orig[i][1] - py;
                    let wi = weights[i];
                    mu += wi * (qhx * qhx + qhy * qhy);
                    a00 += wi * (phx * qhx + phy * qhy);
                    a01 += wi * (phx * qhy - phy * qhx);
                    a10 += wi * (phy * qhx - phx * qhy);
                    a11 += wi * (phy * qhy + phx * qhx);
                }
                if mu > 1e-6 {
                    let inv_mu = 1.0 / mu;
                    let dvx = vx - qx;
                    let dvy = vy - qy;
                    (
                        px + (a00 * dvx + a01 * dvy) * inv_mu,
                        py + (a10 * dvx + a11 * dvy) * inv_mu,
                    )
                } else {
                    (vx + px - qx, vy + py - qy)
                }
            };

            out.set_pixel(x, y, input.sample_bilinear(sx, sy));
        }
    }
    out
}

fn apply_rolling_shutter_repair(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let rate = pf32(params, &["rolling_shutter_rate", "Rolling Shutter Rate"], 50.0).clamp(0.0, 200.0) * 0.01;
    let scan_dir = pi32(params, &["scan_direction", "Scan Direction"], 0);
    let method = pi32(params, &["method", "Method"], 0);
    let mut vx = pf32(params, &["horizontal_motion", "Horizontal Motion"], 0.0);
    let mut vy = pf32(params, &["vertical_motion", "Vertical Motion"], 0.0);

    if vx.abs() < 1e-4 && vy.abs() < 1e-4 {
        if let Some(prev) = ctx.prev_frames.last() {
            let (est_x, est_y, _, _) = estimate_global_motion(prev, input);
            vx = est_x;
            vy = est_y;
        }
    }

    if rate <= 1e-4 || (vx.abs() < 1e-4 && vy.abs() < 1e-4) {
        return input.clone();
    }

    let max_x = (w - 1.0).max(1.0);
    let max_y = (h - 1.0).max(1.0);
    let mut out = ImageF32::new(input.width, input.height);

    for y in 0..input.height {
        let yf = y as f32;
        for x in 0..input.width {
            let xf = x as f32;
            let tau = match scan_dir {
                1 => (0.5 - yf / max_y) * rate, // Bottom to Top
                2 => (xf / max_x - 0.5) * rate, // Left to Right
                3 => (0.5 - xf / max_x) * rate, // Right to Left
                _ => (yf / max_y - 0.5) * rate, // Top to Bottom
            };
            // Pixel Motion method adds slight local non-linear scanline curvature compensation
            let nl = if method == 1 { 1.0 + 0.1 * (tau * PI).sin() } else { 1.0 };
            let sx = xf - vx * tau * nl;
            let sy = yf - vy * tau * nl;
            out.set_pixel(x, y, input.sample_bicubic(sx, sy));
        }
    }
    out
}

fn apply_warp_stabilizer(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let w = input.width as f32;
    let h = input.height as f32;
    let result_mode = pi32(params, &["result", "Result"], 0);
    let smoothness = pf32(params, &["smoothness", "Smoothness"], 50.0).clamp(0.0, 100.0) * 0.01;
    let method = pi32(params, &["method", "Method"], 3);
    let framing = pi32(params, &["framing", "Framing"], 2);
    let add_scale = (pf32(params, &["additional_scale", "Additional Scale"], 100.0).clamp(50.0, 200.0)) * 0.01;

    let (raw_dx, raw_dy, raw_rot, raw_scale) = if let Some(prev) = ctx.prev_frames.last() {
        estimate_global_motion(prev, input)
    } else {
        (0.0, 0.0, 0.0, 1.0)
    };

    let gain = if result_mode == 1 { 1.0 } else { smoothness };
    let corr_dx = -raw_dx * gain;
    let corr_dy = -raw_dy * gain;
    let corr_rot = if method >= 1 { -raw_rot * gain } else { 0.0 };
    let corr_scale = if method >= 1 { 1.0 + (1.0 / raw_scale.max(0.5) - 1.0) * gain } else { 1.0 };

    // Auto-scale margin to cover border gaps introduced by stabilization
    let auto_scale = if framing == 2 {
        let sx = 1.0 + (corr_dx.abs() * 2.0) / w.max(1.0);
        let sy = 1.0 + (corr_dy.abs() * 2.0) / h.max(1.0);
        let srot = 1.0 + corr_rot.abs() * 0.5;
        sx.max(sy).max(srot)
    } else {
        1.0
    };
    let final_scale = (corr_scale * auto_scale * add_scale).max(0.1);

    let cx = w * 0.5;
    let cy = h * 0.5;
    let (sr, cr) = (-corr_rot).sin_cos();

    let edge_mode = match framing {
        0 => EdgeMode::Transparent, // Stabilize Only
        3 => EdgeMode::Mirror,      // Stabilize, Synthesize Edges
        _ => EdgeMode::Clamp,       // Stabilize, Crop / Auto-Scale
    };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let dy = (y as f32 - cy) / final_scale;
        for x in 0..input.width {
            let dx = (x as f32 - cx) / final_scale;
            let mut sx = cx + dx * cr - dy * sr - corr_dx;
            let mut sy = cy + dx * sr + dy * cr - corr_dy;

            // Perspective / Subspace Warp subtle keystone compensation when motion is detected
            if method >= 2 && (corr_dx.abs() > 1e-3 || corr_dy.abs() > 1e-3) {
                let nu = dx / (w * 0.5).max(1.0);
                let nv = dy / (h * 0.5).max(1.0);
                let persp = 1.0 + (nu * corr_dx / w.max(1.0) + nv * corr_dy / h.max(1.0)) * 0.15;
                sx = cx + (sx - cx) / persp.max(0.5);
                sy = cy + (sy - cy) / persp.max(0.5);
            }

            let px = if framing == 3 && (sx < 0.0 || sy < 0.0 || sx > w - 1.0 || sy > h - 1.0) {
                if let Some(prev) = ctx.prev_frames.last() {
                    let rx = reflect_coord(sx, (w - 1.0).max(0.0));
                    let ry = reflect_coord(sy, (h - 1.0).max(0.0));
                    lerp_px(input.sample_bilinear_clamped(rx, ry), prev.sample_bilinear_clamped(rx, ry), 0.5)
                } else {
                    sample_edge(input, sx, sy, EdgeMode::Mirror)
                }
            } else {
                sample_edge(input, sx, sy, edge_mode)
            };
            out.set_pixel(x, y, px);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Public dispatch entry point
// ---------------------------------------------------------------------------

/// Applies any of the 39 built-in Distort effects (`ec.distort.*`) in 32-bit float HDR.
/// Returns `Some(ImageF32)` for all 39 Distort IDs and `None` otherwise.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    let is_known = matches!(
        effect_id,
        "ec.distort.bezierwarp"
            | "ec.distort.bulge"
            | "ec.distort.cornerpin"
            | "ec.distort.ccsmear"
            | "ec.distort.displacementmap"
            | "ec.distort.ccflomotion"
            | "ec.distort.ccsplit2"
            | "ec.distort.ccbender"
            | "ec.distort.cclens"
            | "ec.distort.liquify"
            | "ec.distort.magnify"
            | "ec.distort.meshwarp"
            | "ec.distort.mirror"
            | "ec.distort.offset"
            | "ec.distort.opticscompensation"
            | "ec.distort.ccblobbylize"
            | "ec.distort.ccpageturn"
            | "ec.distort.ccpowerpin"
            | "ec.distort.polar"
            | "ec.distort.ccripplepulse"
            | "ec.distort.reshape"
            | "ec.distort.ripple"
            | "ec.distort.cctiler"
            | "ec.distort.ccslant"
            | "ec.distort.smear"
            | "ec.distort.spherize"
            | "ec.distort.ccsplit"
            | "ec.distort.ccgriddler"
            | "ec.distort.transform"
            | "ec.distort.turbulentdisplace"
            | "ec.distort.twirl"
            | "ec.distort.twirllegacy"
            | "ec.distort.ccbendit"
            | "ec.distort.warp"
            | "ec.distort.wavewarp"
            | "ec.distort.upscale"
            | "ec.distort.puppet"
            | "ec.distort.rollingshutterrepair"
            | "ec.distort.warpstabilizer"
    );
    if !is_known {
        return None;
    }
    if input.is_empty() {
        return Some(input.clone());
    }

    let out = match effect_id {
        "ec.distort.bezierwarp" => apply_bezier_warp(params, input),
        "ec.distort.bulge" => apply_bulge(params, input),
        "ec.distort.cornerpin" => apply_corner_pin(params, input),
        "ec.distort.ccsmear" => apply_cc_smear(params, input),
        "ec.distort.displacementmap" => apply_displacement_map(params, input, ctx),
        "ec.distort.ccflomotion" => apply_dual_lens_warp(params, input),
        "ec.distort.ccsplit2" => apply_split_warp(params, input, true),
        "ec.distort.ccbender" => apply_flexible_bend(params, input),
        "ec.distort.cclens" => apply_lens_distortion(params, input),
        "ec.distort.liquify" => apply_liquify(params, input),
        "ec.distort.magnify" => apply_magnify(params, input),
        "ec.distort.meshwarp" => apply_mesh_warp(params, input),
        "ec.distort.mirror" => apply_mirror(params, input),
        "ec.distort.offset" => apply_offset(params, input),
        "ec.distort.opticscompensation" => apply_optics_compensation(params, input),
        "ec.distort.ccblobbylize" => apply_organic_displacement(params, input, ctx),
        "ec.distort.ccpageturn" => apply_page_curl(params, input, ctx),
        "ec.distort.ccpowerpin" => apply_perspective_pin(params, input),
        "ec.distort.polar" => apply_polar_coordinates(params, input),
        "ec.distort.ccripplepulse" => apply_pulsed_ripple(params, input, ctx),
        "ec.distort.reshape" => apply_reshape(params, input),
        "ec.distort.ripple" => apply_ripple(params, input, ctx),
        "ec.distort.cctiler" => apply_scaled_tiles(params, input),
        "ec.distort.ccslant" => apply_slant(params, input),
        "ec.distort.smear" => apply_smear(params, input),
        "ec.distort.spherize" => apply_spherize(params, input),
        "ec.distort.ccsplit" => apply_split_warp(params, input, false),
        "ec.distort.ccgriddler" => apply_tile_grid(params, input),
        "ec.distort.transform" => apply_transform(params, input),
        "ec.distort.turbulentdisplace" => apply_turbulent_displace(params, input, ctx),
        "ec.distort.twirl" => apply_twirl(params, input, false),
        "ec.distort.twirllegacy" => apply_twirl(params, input, true),
        "ec.distort.ccbendit" => apply_two_point_bend(params, input),
        "ec.distort.warp" => apply_warp(params, input),
        "ec.distort.wavewarp" => apply_wave_warp(params, input, ctx),
        "ec.distort.upscale" => apply_upscale(params, input),
        "ec.distort.puppet" => apply_puppet(params, input),
        "ec.distort.rollingshutterrepair" => apply_rolling_shutter_repair(params, input, ctx),
        "ec.distort.warpstabilizer" => apply_warp_stabilizer(params, input, ctx),
        _ => return None,
    };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RenderFrame;

    fn make_hdr_checker(w: u32, h: u32) -> ImageF32 {
        let mut img = ImageF32::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let cx = (x / 4) % 2;
                let cy = (y / 4) % 2;
                let hdr_r = (x as f32 / w as f32) * 2.5;
                let hdr_g = (y as f32 / h as f32) * 2.0;
                let b = if (cx ^ cy) == 0 { 0.85 } else { 0.15 };
                img.set_pixel(x, y, [hdr_r, hdr_g, b, 1.0]);
            }
        }
        img
    }

    fn images_differ(a: &ImageF32, b: &ImageF32) -> bool {
        if a.width != b.width || a.height != b.height {
            return true;
        }
        a.data.iter().zip(b.data.iter()).any(|(x, y)| (x - y).abs() > 1e-4)
    }

    #[test]
    fn specs_match_exact_39_distort_effects() {
        let all = specs();
        assert_eq!(all.len(), 39);
        let gpu_count = all.iter().filter(|s| s.ae_supports_gpu).count();
        let cpu_count = all.iter().filter(|s| !s.ae_supports_gpu).count();
        assert_eq!(all.iter().filter(|s| s.gpu_accelerated).count(), 0);
        assert_eq!(gpu_count, 35);
        assert_eq!(cpu_count, 4);
        for s in &all {
            assert_eq!(s.category, "Distort");
            assert!(s.supports_32bpc);
            assert!(!s.is_audio);
            assert!(s.id.starts_with("ec.distort."));
            assert!(!s.params.is_empty());
        }
        let cpu_ids: Vec<&str> = all.iter().filter(|s| !s.ae_supports_gpu).map(|s| s.id.as_str()).collect();
        assert_eq!(
            cpu_ids,
            vec![
                "ec.distort.upscale",
                "ec.distort.puppet",
                "ec.distort.rollingshutterrepair",
                "ec.distort.warpstabilizer",
            ]
        );
    }

    #[test]
    fn all_39_effects_apply_and_unknown_returns_none() {
        let img = make_hdr_checker(32, 32);
        let frame = RenderFrame::from_image(img.clone());
        let aux = HashMap::new();
        let ctx = EffectContext::simple(0.5, 30.0, &frame, &aux);
        let empty = HashMap::new();

        assert!(apply("ec.distort.does_not_exist", &empty, &img, &ctx).is_none());
        assert!(apply("ec.blur.gaussian", &empty, &img, &ctx).is_none());

        for spec in specs() {
            let res = apply(&spec.id, &empty, &img, &ctx)
                .unwrap_or_else(|| panic!("expected Some for {}", spec.id));
            assert_eq!(res.width, img.width);
            assert_eq!(res.height, img.height);
            assert!(res.data.iter().all(|v| v.is_finite()), "non-finite output in {}", spec.id);
        }

        // Empty input returns Some(empty) for known IDs and None for unknown
        let zero = ImageF32::new(0, 0);
        assert!(apply("ec.distort.bulge", &empty, &zero, &ctx).is_some());
        assert!(apply("ec.distort.unknown", &empty, &zero, &ctx).is_none());
    }

    #[test]
    fn spatial_warps_produce_real_hdr_distortion() {
        let img = make_hdr_checker(32, 32);
        let shifted_prev = {
            let mut p = ImageF32::new(32, 32);
            for y in 0..32 {
                for x in 0..32 {
                    p.set_pixel(x, y, img.sample_bilinear_clamped(x as f32 - 3.0, y as f32 - 2.0));
                }
            }
            p
        };
        let frame = RenderFrame::from_image(img.clone());
        let aux = HashMap::new();
        let prevs = [shifted_prev];
        let ctx = EffectContext {
            time: 0.5,
            fps: 30.0,
            comp_width: 32,
            comp_height: 32,
            layer_index: 0,
            frame: &frame,
            aux_layers: &aux,
            prev_frames: &prevs,
            seed: 42,
        };

        // Corner Pin homography shrinks quad inside frame and preserves HDR > 1.0
        let mut p_cp = HashMap::new();
        p_cp.insert("upper_left".into(), PropValue::Vec2([4.0, 4.0]));
        p_cp.insert("upper_right".into(), PropValue::Vec2([28.0, 2.0]));
        p_cp.insert("lower_left".into(), PropValue::Vec2([2.0, 28.0]));
        p_cp.insert("lower_right".into(), PropValue::Vec2([27.0, 29.0]));
        let cp = apply("ec.distort.cornerpin", &p_cp, &img, &ctx).unwrap();
        assert!(images_differ(&img, &cp));
        assert!(cp.data.iter().copied().fold(0.0_f32, f32::max) > 1.5);
        assert_eq!(cp.get_pixel(0, 0)[3], 0.0);

        // Transform rotation + scale
        let mut p_tr = HashMap::new();
        p_tr.insert("rotation".into(), PropValue::Scalar(35.0));
        p_tr.insert("scale_height".into(), PropValue::Scalar(80.0));
        let tr = apply("ec.distort.transform", &p_tr, &img, &ctx).unwrap();
        assert!(images_differ(&img, &tr));

        // Bezier Warp Coons patch
        let mut p_bz = HashMap::new();
        p_bz.insert("top_left_tangent".into(), PropValue::Vec2([10.0, 8.0]));
        p_bz.insert("top_right_tangent".into(), PropValue::Vec2([21.0, 8.0]));
        let bz = apply("ec.distort.bezierwarp", &p_bz, &img, &ctx).unwrap();
        assert!(images_differ(&img, &bz));

        // Turbulent Displace
        let mut p_td = HashMap::new();
        p_td.insert("amount".into(), PropValue::Scalar(12.0));
        p_td.insert("size".into(), PropValue::Scalar(10.0));
        let td = apply("ec.distort.turbulentdisplace", &p_td, &img, &ctx).unwrap();
        assert!(images_differ(&img, &td));

        // Page Curl 3D cylinder
        let mut p_pc = HashMap::new();
        p_pc.insert("fold_position".into(), PropValue::Vec2([18.0, 18.0]));
        p_pc.insert("fold_radius".into(), PropValue::Scalar(6.0));
        let pc = apply("ec.distort.ccpageturn", &p_pc, &img, &ctx).unwrap();
        assert!(images_differ(&img, &pc));

        // Puppet MLS pin deformation
        let mut p_pup = HashMap::new();
        p_pup.insert("pin_2_pos".into(), PropValue::Vec2([22.0, 12.0]));
        let pup = apply("ec.distort.puppet", &p_pup, &img, &ctx).unwrap();
        assert!(images_differ(&img, &pup));

        // Twirl vs Twirl Legacy both distort and differ from each other
        let mut p_tw = HashMap::new();
        p_tw.insert("angle".into(), PropValue::Scalar(120.0));
        p_tw.insert("twirl_radius".into(), PropValue::Scalar(60.0));
        let tw = apply("ec.distort.twirl", &p_tw, &img, &ctx).unwrap();
        let twl = apply("ec.distort.twirllegacy", &p_tw, &img, &ctx).unwrap();
        assert!(images_differ(&img, &tw));
        assert!(images_differ(&tw, &twl));

        // Optics Compensation, Rolling Shutter, Warp Stabilizer, Upscale, Mesh Warp, Two-Point Bend
        let mut p_opt = HashMap::new();
        p_opt.insert("fov".into(), PropValue::Scalar(90.0));
        assert!(images_differ(&img, &apply("ec.distort.opticscompensation", &p_opt, &img, &ctx).unwrap()));

        let mut p_rs = HashMap::new();
        p_rs.insert("horizontal_motion".into(), PropValue::Scalar(8.0));
        assert!(images_differ(&img, &apply("ec.distort.rollingshutterrepair", &p_rs, &img, &ctx).unwrap()));

        let ws = apply("ec.distort.warpstabilizer", &HashMap::new(), &img, &ctx).unwrap();
        assert!(images_differ(&img, &ws));

        let mut p_up = HashMap::new();
        p_up.insert("scale".into(), PropValue::Scalar(150.0));
        p_up.insert("detail".into(), PropValue::Scalar(80.0));
        assert!(images_differ(&img, &apply("ec.distort.upscale", &p_up, &img, &ctx).unwrap()));

        let mut p_mw = HashMap::new();
        p_mw.insert("bend_amount".into(), PropValue::Scalar(40.0));
        assert!(images_differ(&img, &apply("ec.distort.meshwarp", &p_mw, &img, &ctx).unwrap()));

        let mut p_bi = HashMap::new();
        p_bi.insert("bend".into(), PropValue::Scalar(45.0));
        assert!(images_differ(&img, &apply("ec.distort.ccbendit", &p_bi, &img, &ctx).unwrap()));
    }
}
