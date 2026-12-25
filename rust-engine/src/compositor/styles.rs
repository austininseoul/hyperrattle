//! All 9 Photoshop / EffectCraft Layer Styles with composition Global Light support.
//!
//! Supported styles:
//! 1. Drop Shadow
//! 2. Inner Shadow
//! 3. Outer Glow
//! 4. Inner Glow
//! 5. Bevel & Emboss (OuterBevel, InnerBevel, Emboss, PillowEmboss, StrokeEmboss)
//! 6. Satin
//! 7. Color Overlay
//! 8. Gradient Overlay (Linear & Radial)
//! 9. Stroke (Outside, Inside, Center)

#![forbid(unsafe_code)]

use rayon::prelude::*;

use crate::model::{
    BevelStyle, BevelTechnique, BlendMode, GlobalLight, GlowSource, GlowTechnique, GradientKind,
    GradientStop, ImageF32, LayerStyle, StrokePosition,
};

use super::blend38::blend_pixel_f32;
use super::masks::{expand_mask_buffer, gaussian_blur_mask};

#[inline]
fn style_hash(x: u32, y: u32, salt: u32) -> f32 {
    let mut h = x.wrapping_mul(0x27D4_EB2D) ^ y.wrapping_mul(0x1656_67B1) ^ salt.wrapping_mul(0x9E37_79B9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    (h as f32) / (u32::MAX as f32)
}

#[inline]
fn extract_alpha(img: &ImageF32) -> Vec<f32> {
    img.data.chunks_exact(4).map(|p| p[3].clamp(0.0, 1.0)).collect()
}

/// Evaluates gradient stops at normalized parameter `t` in `[0.0, 1.0]`.
pub fn eval_gradient_stops(stops: &[GradientStop], t: f32) -> [f32; 4] {
    if stops.is_empty() {
        return [1.0, 1.0, 1.0, 1.0];
    }
    if stops.len() == 1 {
        let c = stops[0].color;
        return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
    }
    let tc = (t.clamp(0.0, 1.0)) as f64;
    // Assume stops may be unsorted; find bounding stops safely.
    let mut sorted: Vec<GradientStop> = stops.to_vec();
    sorted.sort_by(|a, b| a.offset.total_cmp(&b.offset));

    if tc <= sorted[0].offset {
        let c = sorted[0].color;
        return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
    }
    if tc >= sorted[sorted.len() - 1].offset {
        let c = sorted[sorted.len() - 1].color;
        return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
    }
    for win in sorted.windows(2) {
        let a = win[0];
        let b = win[1];
        if tc >= a.offset && tc <= b.offset {
            let span = (b.offset - a.offset).max(1e-9);
            let f = ((tc - a.offset) / span) as f32;
            return [
                a.color[0] as f32 + (b.color[0] as f32 - a.color[0] as f32) * f,
                a.color[1] as f32 + (b.color[1] as f32 - a.color[1] as f32) * f,
                a.color[2] as f32 + (b.color[2] as f32 - a.color[2] as f32) * f,
                a.color[3] as f32 + (b.color[3] as f32 - a.color[3] as f32) * f,
            ];
        }
    }
    let c = sorted[sorted.len() - 1].color;
    [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32]
}

fn shift_mask_bilinear(mask: &[f32], width: u32, height: u32, dx: f32, dy: f32, oob: f32) -> Vec<f32> {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![oob; w * h];
    let sample = |x: i32, y: i32| -> f32 {
        if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
            oob
        } else {
            mask[y as usize * w + x as usize]
        }
    };
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let sy = y as f32 - dy;
        let y0 = sy.floor() as i32;
        let fy = sy - y0 as f32;
        for x in 0..w {
            let sx = x as f32 - dx;
            let x0 = sx.floor() as i32;
            let fx = sx - x0 as f32;
            let p00 = sample(x0, y0);
            let p10 = sample(x0 + 1, y0);
            let p01 = sample(x0, y0 + 1);
            let p11 = sample(x0 + 1, y0 + 1);
            row[x] = p00 * (1.0 - fx) * (1.0 - fy)
                + p10 * fx * (1.0 - fy)
                + p01 * (1.0 - fx) * fy
                + p11 * fx * fy;
        }
    });
    out
}

/// Fast approximate Chamfer distance transform from pixels where `inside(alpha)` is false.
/// Returns distance in pixels (capped at `max_dist`).
fn distance_field(alpha: &[f32], width: u32, height: u32, inside_opaque: bool, max_dist: f32) -> Vec<f32> {
    let w = width as usize;
    let h = height as usize;
    let cap = max_dist.max(1.0);
    let mut dist = vec![cap; w * h];
    for i in 0..w * h {
        let is_seed = if inside_opaque { alpha[i] < 0.5 } else { alpha[i] >= 0.5 };
        if is_seed {
            dist[i] = 0.0;
        }
    }
    const DIAG: f32 = std::f32::consts::SQRT_2;
    // Forward pass.
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut d = dist[i];
            if x > 0 {
                d = d.min(dist[i - 1] + 1.0);
            }
            if y > 0 {
                d = d.min(dist[i - w] + 1.0);
                if x > 0 {
                    d = d.min(dist[i - w - 1] + DIAG);
                }
                if x + 1 < w {
                    d = d.min(dist[i - w + 1] + DIAG);
                }
            }
            dist[i] = d.min(cap);
        }
    }
    // Backward pass.
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut d = dist[i];
            if x + 1 < w {
                d = d.min(dist[i + 1] + 1.0);
            }
            if y + 1 < h {
                d = d.min(dist[i + w] + 1.0);
                if x > 0 {
                    d = d.min(dist[i + w - 1] + DIAG);
                }
                if x + 1 < w {
                    d = d.min(dist[i + w + 1] + DIAG);
                }
            }
            dist[i] = d.min(cap);
        }
    }
    dist
}

/// Computes the tight alpha bounding box `[min_x, min_y, max_x, max_y]` of an `ImageF32`.
fn alpha_bounds(alpha: &[f32], width: u32, height: u32) -> [f32; 4] {
    let w = width as usize;
    let h = height as usize;
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut found = false;
    for y in 0..h {
        for x in 0..w {
            if alpha[y * w + x] > 1e-3 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if !found {
        [0.0, 0.0, width.max(1) as f32, height.max(1) as f32]
    } else {
        [min_x as f32, min_y as f32, (max_x + 1) as f32, (max_y + 1) as f32]
    }
}

/// Applies all enabled `LayerStyle`s to `layer_image` at `time`, respecting `global_light`.
///
/// The returned image has the same dimensions as `layer_image` and contains behind-layer styles
/// (Drop Shadow, Outer Glow, Outer Bevel) composited underneath the styled layer pixels (Color/Gradient
/// Overlay, Satin, Inner Glow, Inner Shadow, Bevel & Emboss, Stroke).
pub fn apply_layer_styles(
    layer_image: &ImageF32,
    styles: &[LayerStyle],
    global_light: GlobalLight,
    time: f64,
) -> ImageF32 {
    apply_layer_styles_scaled(layer_image, styles, global_light, time, 1.0)
}

/// Applies all enabled `LayerStyle`s to `layer_image` at `time`, scaling pixel distances/sizes
/// by `scale` for native reduced-resolution preview evaluation.
pub(crate) fn max_style_pad(styles: &[LayerStyle], time: f64, scale: f32) -> Option<usize> {
    let mut pad: f32 = 0.0;
    for s in styles {
        if !s.enabled() {
            continue;
        }
        match s {
            LayerStyle::DropShadow { distance, size, spread, .. } => {
                let d = distance.eval_at(time).as_f64().unwrap_or(10.0).abs() as f32 * scale;
                let sz = size.eval_at(time).as_f64().unwrap_or(10.0).abs() as f32 * scale;
                let sp = (spread.eval_at(time).as_f64().unwrap_or(0.0).clamp(0.0, 100.0) * 0.01) as f32;
                pad = pad.max(d + sz * (2.5 + sp) + 8.0);
            }
            LayerStyle::OuterGlow { size, spread, .. } => {
                let sz = size.eval_at(time).as_f64().unwrap_or(10.0).abs() as f32 * scale;
                let sp = (spread.eval_at(time).as_f64().unwrap_or(0.0).clamp(0.0, 100.0) * 0.01) as f32;
                pad = pad.max(sz * (2.5 + sp) + 8.0);
            }
            LayerStyle::Stroke { size, .. } => {
                let sz = size.eval_at(time).as_f64().unwrap_or(3.0).abs() as f32 * scale;
                pad = pad.max(sz + 6.0);
            }
            LayerStyle::BevelEmboss { size, soften, .. } => {
                let sz = size.eval_at(time).as_f64().unwrap_or(5.0).abs() as f32 * scale;
                let sf = soften.eval_at(time).as_f64().unwrap_or(0.0).abs() as f32 * scale;
                pad = pad.max(sz * 2.0 + sf * 2.0 + 8.0);
            }
            LayerStyle::GradientOverlay { align_with_layer, .. } if !*align_with_layer => {
                // Non-aligned gradient depends on full canvas coordinates.
                return None;
            }
            LayerStyle::InnerShadow { .. }
            | LayerStyle::InnerGlow { .. }
            | LayerStyle::Satin { .. }
            | LayerStyle::ColorOverlay { .. }
            | LayerStyle::GradientOverlay { .. } => {
                pad = pad.max(4.0);
            }
        }
    }
    Some(pad.ceil() as usize)
}

pub fn apply_layer_styles_scaled(
    layer_image: &ImageF32,
    styles: &[LayerStyle],
    global_light: GlobalLight,
    time: f64,
    scale: f32,
) -> ImageF32 {
    if layer_image.is_empty() || !styles.iter().any(|s| s.enabled()) {
        return layer_image.clone();
    }
    // Tight-ROI fast path: crop sparse layer canvases (e.g. a 440x260 card on a 1920x1080 frame)
    // to their non-empty alpha bounds + conservative blur/offset pad before running Gaussian blurs.
    let w = layer_image.width as usize;
    let h = layer_image.height as usize;
    if w * h >= 262_144
        && let Some(pad) = max_style_pad(styles, time, scale)
    {
        let mut min_x = w;
        let mut max_x = 0usize;
        let mut min_y = h;
        let mut max_y = 0usize;
        for y in 0..h {
            let row = &layer_image.data[y * w * 4..(y + 1) * w * 4];
            let mut hit = false;
            for x in 0..w {
                if row[x * 4 + 3] > 1e-6 {
                    if x < min_x { min_x = x; }
                    if x > max_x { max_x = x; }
                    hit = true;
                }
            }
            if hit {
                if y < min_y { min_y = y; }
                if y > max_y { max_y = y; }
            }
        }
        if min_x > max_x || min_y > max_y {
            return ImageF32::new(layer_image.width, layer_image.height);
        }
        let rx0 = min_x.saturating_sub(pad);
        let ry0 = min_y.saturating_sub(pad);
        let rx1 = (max_x + 1 + pad).min(w);
        let ry1 = (max_y + 1 + pad).min(h);
        let rw = rx1 - rx0;
        let rh = ry1 - ry0;
        if rw * rh * 100 < w * h * 70 {
            let mut roi = ImageF32::new(rw as u32, rh as u32);
            for ly in 0..rh {
                let src_off = ((ry0 + ly) * w + rx0) * 4;
                let dst_off = ly * rw * 4;
                roi.data[dst_off..dst_off + rw * 4].copy_from_slice(&layer_image.data[src_off..src_off + rw * 4]);
            }
            let styled_roi = apply_layer_styles_scaled_inner(&roi, styles, global_light, time, scale);
            let mut out = ImageF32::new(layer_image.width, layer_image.height);
            for ly in 0..rh {
                let src_off = ly * rw * 4;
                let dst_off = ((ry0 + ly) * w + rx0) * 4;
                out.data[dst_off..dst_off + rw * 4].copy_from_slice(&styled_roi.data[src_off..src_off + rw * 4]);
            }
            return out;
        }
    }
    apply_layer_styles_scaled_inner(layer_image, styles, global_light, time, scale)
}

fn apply_layer_styles_scaled_inner(
    layer_image: &ImageF32,
    styles: &[LayerStyle],
    global_light: GlobalLight,
    time: f64,
    scale: f32,
) -> ImageF32 {

    let w = layer_image.width;
    let h = layer_image.height;
    let wu = w as usize;
    let hu = h as usize;
    let orig_alpha = extract_alpha(layer_image);

    // 1. Background buffer for styles that live BEHIND the layer (Drop Shadow, Outer Glow, Outer Bevel).
    let mut behind = ImageF32::new(w, h);
    // 2. Foreground buffer starting from the original layer pixels (for inside styles).
    let mut fg = layer_image.clone();
    // 3. Top overlay buffer (for Stroke / Outer Bevel highlights if needed).
    let mut top_overlays: Vec<(ImageF32, BlendMode, f32)> = Vec::new();

    // Pass A: Behind-layer styles (DropShadow, OuterGlow).
    for style in styles {
        if !style.enabled() {
            continue;
        }
        match style {
            LayerStyle::DropShadow {
                blend_mode,
                color,
                opacity,
                use_global_light,
                angle,
                distance,
                spread,
                size,
                noise,
                layer_knocks_out,
                ..
            } => {
                let col = color.eval_at(time).as_color().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(75.0) * 0.01).clamp(0.0, 1.0) as f32;
                let ang_deg = if *use_global_light {
                    global_light.angle
                } else {
                    angle.eval_at(time).as_f64().unwrap_or(120.0)
                };
                let dist_raw = distance.eval_at(time).as_f64().unwrap_or(5.0) as f32 * scale;
                let dist = if dist_raw.is_finite() { dist_raw.clamp(-4096.0, 4096.0) } else { 0.0 };
                let spread_frac = (spread.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(0.0, 1.0) as f32;
                let sz_raw = size.eval_at(time).as_f64().unwrap_or(5.0) as f32 * scale;
                let sz = if sz_raw.is_finite() { sz_raw.clamp(0.0, 4096.0) } else { 0.0 };
                let noise_amt = (noise.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(0.0, 1.0) as f32;

                let rad = (ang_deg as f32).to_radians();
                // Light originates from `ang_deg` (90° = top, 120° = upper-left), shadow shifts opposite.
                let dx = -rad.cos() * dist;
                let dy = rad.sin() * dist;

                let mut mask = shift_mask_bilinear(&orig_alpha, w, h, dx, dy, 0.0);
                let expand_px = sz * spread_frac;
                let blur_px = sz * (1.0 - spread_frac);
                if expand_px >= 0.1 {
                    mask = expand_mask_buffer(&mask, w, h, expand_px);
                }
                if blur_px >= 0.1 {
                    mask = gaussian_blur_mask(&mask, w, h, blur_px, blur_px);
                }

                let mut sh_img = ImageF32::new(w, h);
                sh_img.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let idx = y * wu + x;
                        let mut a = mask[idx];
                        if *layer_knocks_out {
                            a *= 1.0 - orig_alpha[idx];
                        }
                        if noise_amt > 0.0 && a > 0.0 {
                            let n = style_hash(x as u32, y as u32, 11);
                            a = (a * (1.0 - noise_amt + noise_amt * n)).clamp(0.0, 1.0);
                        }
                        let i = x * 4;
                        row[i] = col[0] as f32;
                        row[i + 1] = col[1] as f32;
                        row[i + 2] = col[2] as f32;
                        row[i + 3] = (a * col[3] as f32).clamp(0.0, 1.0);
                    }
                });
                super::blend38::composite_image_blend(&mut behind, &sh_img, *blend_mode, op, 101);
            }
            LayerStyle::OuterGlow {
                blend_mode,
                opacity,
                noise,
                color,
                technique,
                spread,
                size,
                range,
                jitter,
                ..
            } => {
                let col = color.eval_at(time).as_color().unwrap_or([1.0, 1.0, 0.75, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(75.0) * 0.01).clamp(0.0, 1.0) as f32;
                let sz = (size.eval_at(time).as_f64().unwrap_or(10.0).max(0.0)) as f32 * scale;
                let spread_frac = (spread.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(0.0, 1.0) as f32;
                let rng = (range.eval_at(time).as_f64().unwrap_or(50.0) * 0.01).clamp(0.05, 1.0) as f32;
                let noise_amt = ((noise.eval_at(time).as_f64().unwrap_or(0.0)
                    + jitter.eval_at(time).as_f64().unwrap_or(0.0))
                    * 0.01)
                    .clamp(0.0, 1.0) as f32;

                let mask = match technique {
                    GlowTechnique::Softer => {
                        let expand_px = sz * spread_frac;
                        let blur_px = sz * (1.0 - spread_frac * 0.7);
                        let mut m = orig_alpha.clone();
                        if expand_px >= 0.1 {
                            m = expand_mask_buffer(&m, w, h, expand_px);
                        }
                        if blur_px >= 0.1 {
                            m = gaussian_blur_mask(&m, w, h, blur_px, blur_px);
                        }
                        m
                    }
                    GlowTechnique::Precise => {
                        let df = distance_field(&orig_alpha, w, h, false, sz.max(1.0));
                        let inner_solid = sz * spread_frac;
                        df.par_iter()
                            .map(|&d| {
                                if d <= inner_solid {
                                    1.0
                                } else {
                                    let span = (sz - inner_solid).max(1e-3);
                                    (1.0 - (d - inner_solid) / span).clamp(0.0, 1.0)
                                }
                            })
                            .collect()
                    }
                };

                let mut glow_img = ImageF32::new(w, h);
                glow_img.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let idx = y * wu + x;
                        let mut a = (mask[idx] / rng.max(0.1)).clamp(0.0, 1.0) * (1.0 - orig_alpha[idx]);
                        if noise_amt > 0.0 && a > 0.0 {
                            let n = style_hash(x as u32, y as u32, 23);
                            a = (a * (1.0 - noise_amt + noise_amt * n)).clamp(0.0, 1.0);
                        }
                        let i = x * 4;
                        row[i] = col[0] as f32;
                        row[i + 1] = col[1] as f32;
                        row[i + 2] = col[2] as f32;
                        row[i + 3] = (a * col[3] as f32).clamp(0.0, 1.0);
                    }
                });
                super::blend38::composite_image_blend(&mut behind, &glow_img, *blend_mode, op, 102);
            }
            _ => {}
        }
    }

    // Pass B: Surface-interior styles (ColorOverlay, GradientOverlay, Satin, InnerGlow, InnerShadow, BevelEmboss).
    let bounds = alpha_bounds(&orig_alpha, w, h);

    for style in styles {
        if !style.enabled() {
            continue;
        }
        match style {
            LayerStyle::ColorOverlay { blend_mode, color, opacity, .. } => {
                let col = color.eval_at(time).as_color().unwrap_or([1.0, 0.0, 0.0, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;
                let src = [col[0] as f32, col[1] as f32, col[2] as f32, col[3] as f32];
                fg.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let a_orig = orig_alpha[y * wu + x];
                        if a_orig <= 1e-5 {
                            continue;
                        }
                        let i = x * 4;
                        let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                        let out = blend_pixel_f32(dst, [src[0], src[1], src[2], src[3] * a_orig], *blend_mode, op, (x + y * wu) as u32);
                        row[i] = out[0];
                        row[i + 1] = out[1];
                        row[i + 2] = out[2];
                        row[i + 3] = a_orig;
                    }
                });
            }
            LayerStyle::GradientOverlay {
                blend_mode,
                opacity,
                kind,
                stops,
                angle,
                scale,
                offset,
                reverse,
                align_with_layer,
                ..
            } => {
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;
                let ang = (angle.eval_at(time).as_f64().unwrap_or(90.0) as f32).to_radians();
                let sc = (scale.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).max(0.01) as f32;
                let off = offset.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                let [bx0, by0, bx1, by1] = if *align_with_layer {
                    bounds
                } else {
                    [0.0, 0.0, w as f32, h as f32]
                };
                let cx = (bx0 + bx1) * 0.5 + off[0] as f32;
                let cy = (by0 + by1) * 0.5 + off[1] as f32;
                let bw = (bx1 - bx0).max(1.0);
                let bh = (by1 - by0).max(1.0);
                let dir_x = ang.cos();
                let dir_y = -ang.sin();
                let span = ((bw * dir_x.abs() + bh * dir_y.abs()) * sc).max(1.0);
                let rad_r = (0.5 * (bw * bw + bh * bh).sqrt() * sc).max(1.0);

                fg.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let a_orig = orig_alpha[y * wu + x];
                        if a_orig <= 1e-5 {
                            continue;
                        }
                        let rx = x as f32 + 0.5 - cx;
                        let ry = y as f32 + 0.5 - cy;
                        let mut t = match kind {
                            GradientKind::Linear => (rx * dir_x + ry * dir_y) / span + 0.5,
                            GradientKind::Radial => (rx * rx + ry * ry).sqrt() / rad_r,
                        };
                        t = t.clamp(0.0, 1.0);
                        if *reverse {
                            t = 1.0 - t;
                        }
                        let gc = eval_gradient_stops(stops, t);
                        let i = x * 4;
                        let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                        let out = blend_pixel_f32(dst, [gc[0], gc[1], gc[2], gc[3] * a_orig], *blend_mode, op, (x + y * wu) as u32);
                        row[i] = out[0];
                        row[i + 1] = out[1];
                        row[i + 2] = out[2];
                        row[i + 3] = a_orig;
                    }
                });
            }
            LayerStyle::Satin { blend_mode, color, opacity, angle, distance, size, invert, .. } => {
                let col = color.eval_at(time).as_color().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(50.0) * 0.01).clamp(0.0, 1.0) as f32;
                let ang = (angle.eval_at(time).as_f64().unwrap_or(19.0) as f32).to_radians();
                let dist = distance.eval_at(time).as_f64().unwrap_or(11.0) as f32 * scale;
                let sz = size.eval_at(time).as_f64().unwrap_or(14.0).max(0.0) as f32 * scale;

                let dx = ang.cos() * dist;
                let dy = -ang.sin() * dist;
                let blurred = if sz >= 0.1 {
                    gaussian_blur_mask(&orig_alpha, w, h, sz, sz)
                } else {
                    orig_alpha.clone()
                };
                let s1 = shift_mask_bilinear(&blurred, w, h, dx, dy, 0.0);
                let s2 = shift_mask_bilinear(&blurred, w, h, -dx, -dy, 0.0);

                fg.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let idx = y * wu + x;
                        let a_orig = orig_alpha[idx];
                        if a_orig <= 1e-5 {
                            continue;
                        }
                        let mut m = (s1[idx] - s2[idx]).abs().clamp(0.0, 1.0);
                        if *invert {
                            m = 1.0 - m;
                        }
                        let i = x * 4;
                        let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                        let out = blend_pixel_f32(
                            dst,
                            [col[0] as f32, col[1] as f32, col[2] as f32, m * col[3] as f32 * a_orig],
                            *blend_mode,
                            op,
                            idx as u32,
                        );
                        row[i] = out[0];
                        row[i + 1] = out[1];
                        row[i + 2] = out[2];
                        row[i + 3] = a_orig;
                    }
                });
            }
            LayerStyle::InnerGlow {
                blend_mode,
                opacity,
                noise,
                color,
                technique,
                source,
                choke,
                size,
                range,
                jitter,
                ..
            } => {
                let col = color.eval_at(time).as_color().unwrap_or([1.0, 1.0, 0.75, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(75.0) * 0.01).clamp(0.0, 1.0) as f32;
                let sz = (size.eval_at(time).as_f64().unwrap_or(10.0) as f32 * scale).max(0.1);
                let choke_frac = (choke.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(0.0, 1.0) as f32;
                let rng = (range.eval_at(time).as_f64().unwrap_or(50.0) * 0.01).clamp(0.05, 1.0) as f32;
                let noise_amt = ((noise.eval_at(time).as_f64().unwrap_or(0.0)
                    + jitter.eval_at(time).as_f64().unwrap_or(0.0))
                    * 0.01)
                    .clamp(0.0, 1.0) as f32;

                let mask = match technique {
                    GlowTechnique::Softer => {
                        let inv: Vec<f32> = orig_alpha.iter().map(|&a| 1.0 - a).collect();
                        let expand_px = sz * choke_frac;
                        let blur_px = sz * (1.0 - choke_frac * 0.7);
                        let mut m = inv;
                        if expand_px >= 0.1 {
                            m = expand_mask_buffer(&m, w, h, expand_px);
                        }
                        if blur_px >= 0.1 {
                            m = gaussian_blur_mask(&m, w, h, blur_px, blur_px);
                        }
                        m
                    }
                    GlowTechnique::Precise => {
                        let df = distance_field(&orig_alpha, w, h, true, sz);
                        let solid = sz * choke_frac;
                        df.par_iter()
                            .map(|&d| {
                                if d <= solid {
                                    1.0
                                } else {
                                    (1.0 - (d - solid) / (sz - solid).max(1e-3)).clamp(0.0, 1.0)
                                }
                            })
                            .collect()
                    }
                };

                fg.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let idx = y * wu + x;
                        let a_orig = orig_alpha[idx];
                        if a_orig <= 1e-5 {
                            continue;
                        }
                        let mut m = (mask[idx] / rng.max(0.1)).clamp(0.0, 1.0);
                        if *source == GlowSource::Center {
                            m = 1.0 - m;
                        }
                        if noise_amt > 0.0 {
                            let n = style_hash(x as u32, y as u32, 37);
                            m = (m * (1.0 - noise_amt + noise_amt * n)).clamp(0.0, 1.0);
                        }
                        let i = x * 4;
                        let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                        let out = blend_pixel_f32(
                            dst,
                            [col[0] as f32, col[1] as f32, col[2] as f32, m * col[3] as f32 * a_orig],
                            *blend_mode,
                            op,
                            idx as u32,
                        );
                        row[i] = out[0];
                        row[i + 1] = out[1];
                        row[i + 2] = out[2];
                        row[i + 3] = a_orig;
                    }
                });
            }
            LayerStyle::InnerShadow {
                blend_mode,
                color,
                opacity,
                use_global_light,
                angle,
                distance,
                choke,
                size,
                noise,
                ..
            } => {
                let col = color.eval_at(time).as_color().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(75.0) * 0.01).clamp(0.0, 1.0) as f32;
                let ang_deg = if *use_global_light {
                    global_light.angle
                } else {
                    angle.eval_at(time).as_f64().unwrap_or(120.0)
                };
                let dist = distance.eval_at(time).as_f64().unwrap_or(5.0) as f32 * scale;
                let choke_frac = (choke.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(0.0, 1.0) as f32;
                let sz = size.eval_at(time).as_f64().unwrap_or(5.0).max(0.0) as f32;
                let noise_amt = (noise.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(0.0, 1.0) as f32;

                let rad = (ang_deg as f32).to_radians();
                let dx = -rad.cos() * dist;
                let dy = rad.sin() * dist;

                let inv: Vec<f32> = orig_alpha.iter().map(|&a| 1.0 - a).collect();
                let mut mask = shift_mask_bilinear(&inv, w, h, dx, dy, 1.0);
                let expand_px = sz * choke_frac;
                let blur_px = sz * (1.0 - choke_frac);
                if expand_px >= 0.1 {
                    mask = expand_mask_buffer(&mask, w, h, expand_px);
                }
                if blur_px >= 0.1 {
                    mask = gaussian_blur_mask(&mask, w, h, blur_px, blur_px);
                }

                fg.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let idx = y * wu + x;
                        let a_orig = orig_alpha[idx];
                        if a_orig <= 1e-5 {
                            continue;
                        }
                        let mut m = mask[idx].clamp(0.0, 1.0);
                        if noise_amt > 0.0 {
                            let n = style_hash(x as u32, y as u32, 53);
                            m = (m * (1.0 - noise_amt + noise_amt * n)).clamp(0.0, 1.0);
                        }
                        let i = x * 4;
                        let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                        let out = blend_pixel_f32(
                            dst,
                            [col[0] as f32, col[1] as f32, col[2] as f32, m * col[3] as f32 * a_orig],
                            *blend_mode,
                            op,
                            idx as u32,
                        );
                        row[i] = out[0];
                        row[i + 1] = out[1];
                        row[i + 2] = out[2];
                        row[i + 3] = a_orig;
                    }
                });
            }
            LayerStyle::BevelEmboss {
                style: bevel_style,
                technique,
                depth,
                direction_up,
                size,
                soften,
                use_global_light,
                angle,
                altitude,
                highlight_mode,
                highlight_color,
                highlight_opacity,
                shadow_mode,
                shadow_color,
                shadow_opacity,
                ..
            } => {
                let sz = (size.eval_at(time).as_f64().unwrap_or(5.0) as f32 * scale).max(1.0);
                let soft = soften.eval_at(time).as_f64().unwrap_or(0.0).max(0.0) as f32;
                let depth_scale = (depth.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).max(0.01) as f32;
                let ang_deg = if *use_global_light {
                    global_light.angle
                } else {
                    angle.eval_at(time).as_f64().unwrap_or(120.0)
                };
                let alt_deg = if *use_global_light {
                    global_light.altitude
                } else {
                    altitude.eval_at(time).as_f64().unwrap_or(30.0)
                };
                let hi_col = highlight_color.eval_at(time).as_color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
                let hi_op = (highlight_opacity.eval_at(time).as_f64().unwrap_or(75.0) * 0.01).clamp(0.0, 1.0) as f32;
                let sh_col = shadow_color.eval_at(time).as_color().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let sh_op = (shadow_opacity.eval_at(time).as_f64().unwrap_or(75.0) * 0.01).clamp(0.0, 1.0) as f32;

                // Build signed heightfield based on bevel style & technique.
                let inner_df = distance_field(&orig_alpha, w, h, true, sz);
                let outer_df = distance_field(&orig_alpha, w, h, false, sz);

                let mut height_map = vec![0.0_f32; wu * hu];
                for i in 0..wu * hu {
                    let h_val = match bevel_style {
                        BevelStyle::InnerBevel | BevelStyle::StrokeEmboss => (inner_df[i] / sz).clamp(0.0, 1.0),
                        BevelStyle::OuterBevel => (1.0 - outer_df[i] / sz).clamp(0.0, 1.0),
                        BevelStyle::Emboss => {
                            if orig_alpha[i] >= 0.5 {
                                0.5 + 0.5 * (inner_df[i] / sz).clamp(0.0, 1.0)
                            } else {
                                0.5 - 0.5 * (outer_df[i] / sz).clamp(0.0, 1.0)
                            }
                        }
                        BevelStyle::PillowEmboss => {
                            if orig_alpha[i] >= 0.5 {
                                (inner_df[i] / sz).clamp(0.0, 1.0)
                            } else {
                                (outer_df[i] / sz).clamp(0.0, 1.0)
                            }
                        }
                    };
                    height_map[i] = match technique {
                        BevelTechnique::Smooth => {
                            // Smoothstep curve for rounded bevel profile.
                            h_val * h_val * (3.0 - 2.0 * h_val)
                        }
                        BevelTechnique::ChiselHard => h_val,
                        BevelTechnique::ChiselSoft => h_val.powf(0.8),
                    };
                }
                let blur_r = match technique {
                    BevelTechnique::Smooth => (sz * 0.35 + soft).max(0.5),
                    BevelTechnique::ChiselSoft => (sz * 0.15 + soft).max(0.25),
                    BevelTechnique::ChiselHard => soft,
                };
                if blur_r >= 0.1 {
                    height_map = gaussian_blur_mask(&height_map, w, h, blur_r, blur_r);
                }

                // 3D light direction from angle & altitude.
                let az = (ang_deg as f32).to_radians();
                let el = (alt_deg as f32).to_radians();
                let lx = az.cos() * el.cos();
                let ly = -az.sin() * el.cos();
                let lz = el.sin();
                let dir_sign = if *direction_up { 1.0_f32 } else { -1.0_f32 };
                let slope_scale = sz * 0.5 * depth_scale * dir_sign;

                let is_outer = matches!(bevel_style, BevelStyle::OuterBevel | BevelStyle::Emboss | BevelStyle::PillowEmboss);
                let mut outer_bevel_img = if is_outer { Some(ImageF32::new(w, h)) } else { None };

                // Compute bevel lighting on foreground (inside alpha) and optionally outer ring.
                let mut hi_amt = vec![0.0_f32; wu * hu];
                let mut sh_amt = vec![0.0_f32; wu * hu];
                hi_amt
                    .par_chunks_mut(wu)
                    .zip(sh_amt.par_chunks_mut(wu))
                    .enumerate()
                    .for_each(|(y, (h_row, s_row))| {
                        let ym = y.saturating_sub(1);
                        let yp = (y + 1).min(hu - 1);
                        for x in 0..wu {
                            let xm = x.saturating_sub(1);
                            let xp = (x + 1).min(wu - 1);
                            let gx = (height_map[y * wu + xp] - height_map[y * wu + xm]) * 0.5 * slope_scale;
                            let gy = (height_map[yp * wu + x] - height_map[ym * wu + x]) * 0.5 * slope_scale;
                            if gx.abs() < 1e-4 && gy.abs() < 1e-4 {
                                continue;
                            }
                            let nx = -gx;
                            let ny = -gy;
                            let nz = 1.0_f32;
                            let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();
                            let ndotl = (nx * lx + ny * ly + nz * lz) * inv_len;
                            let flat_dot = lz;
                            let delta = ndotl - flat_dot;
                            if delta > 0.0 {
                                h_row[x] = (delta / (1.0 - flat_dot).max(0.1)).clamp(0.0, 1.0);
                            } else {
                                s_row[x] = (-delta / (1.0 + flat_dot).max(0.1)).clamp(0.0, 1.0);
                            }
                        }
                    });

                fg.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let idx = y * wu + x;
                        let a_orig = orig_alpha[idx];
                        if a_orig <= 1e-5 {
                            continue;
                        }
                        let i = x * 4;
                        let mut px = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                        let ha = hi_amt[idx];
                        if ha > 1e-4 {
                            px = blend_pixel_f32(
                                px,
                                [hi_col[0] as f32, hi_col[1] as f32, hi_col[2] as f32, ha * hi_col[3] as f32 * a_orig],
                                *highlight_mode,
                                hi_op,
                                idx as u32,
                            );
                        }
                        let sa = sh_amt[idx];
                        if sa > 1e-4 {
                            px = blend_pixel_f32(
                                px,
                                [sh_col[0] as f32, sh_col[1] as f32, sh_col[2] as f32, sa * sh_col[3] as f32 * a_orig],
                                *shadow_mode,
                                sh_op,
                                idx as u32,
                            );
                        }
                        row[i] = px[0];
                        row[i + 1] = px[1];
                        row[i + 2] = px[2];
                        row[i + 3] = a_orig;
                    }
                });

                if let Some(ref mut ob) = outer_bevel_img {
                    ob.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                        for x in 0..wu {
                            let idx = y * wu + x;
                            let outer_mask = 1.0 - orig_alpha[idx];
                            if outer_mask <= 1e-5 {
                                continue;
                            }
                            let ha = hi_amt[idx] * hi_op * outer_mask;
                            let sa = sh_amt[idx] * sh_op * outer_mask;
                            let i = x * 4;
                            if ha >= sa && ha > 1e-4 {
                                row[i] = hi_col[0] as f32;
                                row[i + 1] = hi_col[1] as f32;
                                row[i + 2] = hi_col[2] as f32;
                                row[i + 3] = (ha * hi_col[3] as f32).clamp(0.0, 1.0);
                            } else if sa > 1e-4 {
                                row[i] = sh_col[0] as f32;
                                row[i + 1] = sh_col[1] as f32;
                                row[i + 2] = sh_col[2] as f32;
                                row[i + 3] = (sa * sh_col[3] as f32).clamp(0.0, 1.0);
                            }
                        }
                    });
                    super::blend38::composite_image_blend(&mut behind, ob, BlendMode::Normal, 1.0, 103);
                }
            }
            LayerStyle::Stroke { blend_mode, color, size, position, opacity, .. } => {
                let col = color.eval_at(time).as_color().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                let sz = size.eval_at(time).as_f64().unwrap_or(3.0).max(0.0) as f32 * scale;
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;
                if sz < 0.05 || op <= 1e-5 {
                    continue;
                }
                let ring: Vec<f32> = match position {
                    StrokePosition::Outside => {
                        let dilated = expand_mask_buffer(&orig_alpha, w, h, sz);
                        dilated
                            .iter()
                            .zip(orig_alpha.iter())
                            .map(|(&d, &o)| (d - o).clamp(0.0, 1.0))
                            .collect()
                    }
                    StrokePosition::Inside => {
                        let eroded = expand_mask_buffer(&orig_alpha, w, h, -sz);
                        orig_alpha
                            .iter()
                            .zip(eroded.iter())
                            .map(|(&o, &e)| (o - e).clamp(0.0, 1.0))
                            .collect()
                    }
                    StrokePosition::Center => {
                        let half = sz * 0.5;
                        let dilated = expand_mask_buffer(&orig_alpha, w, h, half);
                        let eroded = expand_mask_buffer(&orig_alpha, w, h, -half);
                        dilated
                            .iter()
                            .zip(eroded.iter())
                            .map(|(&d, &e)| (d - e).clamp(0.0, 1.0))
                            .collect()
                    }
                };
                let mut stroke_img = ImageF32::new(w, h);
                stroke_img.data.par_chunks_mut(wu * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..wu {
                        let a = ring[y * wu + x];
                        if a <= 1e-5 {
                            continue;
                        }
                        let i = x * 4;
                        row[i] = col[0] as f32;
                        row[i + 1] = col[1] as f32;
                        row[i + 2] = col[2] as f32;
                        row[i + 3] = (a * col[3] as f32).clamp(0.0, 1.0);
                    }
                });
                top_overlays.push((stroke_img, *blend_mode, op));
            }
            LayerStyle::DropShadow { .. } | LayerStyle::OuterGlow { .. } => {}
        }
    }

    // Final assembly: behind -> fg -> top overlays (Stroke).
    let mut result = behind;
    super::blend38::composite_image_blend(&mut result, &fg, BlendMode::Normal, 1.0, 104);
    for (ov, mode, op) in top_overlays {
        super::blend38::composite_image_blend(&mut result, &ov, mode, op, 105);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PropValue, Property};

    fn square_layer() -> ImageF32 {
        let mut img = ImageF32::new(64, 64);
        for y in 20..44 {
            for x in 20..44 {
                img.set_pixel(x, y, [0.2, 0.5, 0.8, 1.0]);
            }
        }
        img
    }

    #[test]
    fn drop_shadow_stroke_and_color_overlay_render_correctly() {
        let img = square_layer();
        let styles = vec![
            LayerStyle::DropShadow {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(1, "Color", "", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                opacity: Property::new(2, "Opacity", "", PropValue::Scalar(100.0)),
                use_global_light: true,
                angle: Property::new(3, "Angle", "", PropValue::Scalar(120.0)),
                distance: Property::new(4, "Distance", "", PropValue::Scalar(6.0)),
                spread: Property::new(5, "Spread", "", PropValue::Scalar(0.0)),
                size: Property::new(6, "Size", "", PropValue::Scalar(4.0)),
                noise: Property::new(7, "Noise", "", PropValue::Scalar(0.0)),
                layer_knocks_out: true,
            },
            LayerStyle::ColorOverlay {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(8, "Color", "", PropValue::Color([1.0, 0.0, 0.0, 1.0])),
                opacity: Property::new(9, "Opacity", "", PropValue::Scalar(100.0)),
            },
            LayerStyle::Stroke {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(10, "Color", "", PropValue::Color([0.0, 1.0, 0.0, 1.0])),
                size: Property::new(11, "Size", "", PropValue::Scalar(3.0)),
                position: StrokePosition::Outside,
                opacity: Property::new(12, "Opacity", "", PropValue::Scalar(100.0)),
            },
        ];

        let out = apply_layer_styles(&img, &styles, GlobalLight::default(), 0.0);
        // Center pixel should be red (ColorOverlay).
        let center = out.get_pixel(32, 32);
        assert!(center[0] > 0.95 && center[1] < 0.05 && center[3] > 0.99);
        // 2px outside top edge should be green (Outside Stroke).
        let edge = out.get_pixel(32, 18);
        assert!(edge[1] > 0.8 && edge[3] > 0.8);
        // Down-right shadow pixel (global light 120 deg -> dx=+3, dy=+5.2 -> around (46, 48)) should have shadow alpha!
        let sh = out.get_pixel(46, 48);
        assert!(sh[3] > 0.1, "Expected drop shadow alpha at (46, 48), got {sh:?}");
    }

    #[test]
    fn bevel_and_glow_and_satin_and_gradient_overlay_all_execute_cleanly() {
        let img = square_layer();
        let styles = vec![
            LayerStyle::OuterGlow {
                enabled: true,
                blend_mode: BlendMode::Screen,
                opacity: Property::new(1, "Op", "", PropValue::Scalar(80.0)),
                noise: Property::new(2, "N", "", PropValue::Scalar(0.0)),
                color: Property::new(3, "C", "", PropValue::Color([1.0, 0.9, 0.2, 1.0])),
                technique: GlowTechnique::Softer,
                spread: Property::new(4, "Sp", "", PropValue::Scalar(10.0)),
                size: Property::new(5, "Sz", "", PropValue::Scalar(6.0)),
                range: Property::new(6, "Rg", "", PropValue::Scalar(50.0)),
                jitter: Property::new(7, "Jt", "", PropValue::Scalar(0.0)),
            },
            LayerStyle::InnerGlow {
                enabled: true,
                blend_mode: BlendMode::Screen,
                opacity: Property::new(8, "Op", "", PropValue::Scalar(60.0)),
                noise: Property::new(9, "N", "", PropValue::Scalar(0.0)),
                color: Property::new(10, "C", "", PropValue::Color([0.3, 0.8, 1.0, 1.0])),
                technique: GlowTechnique::Precise,
                source: GlowSource::Edge,
                choke: Property::new(11, "Ch", "", PropValue::Scalar(0.0)),
                size: Property::new(12, "Sz", "", PropValue::Scalar(4.0)),
                range: Property::new(13, "Rg", "", PropValue::Scalar(50.0)),
                jitter: Property::new(14, "Jt", "", PropValue::Scalar(0.0)),
            },
            LayerStyle::InnerShadow {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: Property::new(15, "C", "", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                opacity: Property::new(16, "Op", "", PropValue::Scalar(50.0)),
                use_global_light: true,
                angle: Property::new(17, "A", "", PropValue::Scalar(120.0)),
                distance: Property::new(18, "D", "", PropValue::Scalar(3.0)),
                choke: Property::new(19, "Ch", "", PropValue::Scalar(0.0)),
                size: Property::new(20, "Sz", "", PropValue::Scalar(3.0)),
                noise: Property::new(21, "N", "", PropValue::Scalar(0.0)),
            },
            LayerStyle::BevelEmboss {
                enabled: true,
                style: BevelStyle::InnerBevel,
                technique: BevelTechnique::Smooth,
                depth: Property::new(22, "Dp", "", PropValue::Scalar(150.0)),
                direction_up: true,
                size: Property::new(23, "Sz", "", PropValue::Scalar(5.0)),
                soften: Property::new(24, "Sf", "", PropValue::Scalar(1.0)),
                use_global_light: true,
                angle: Property::new(25, "A", "", PropValue::Scalar(120.0)),
                altitude: Property::new(26, "Al", "", PropValue::Scalar(30.0)),
                highlight_mode: BlendMode::Screen,
                highlight_color: Property::new(27, "HC", "", PropValue::Color([1.0, 1.0, 1.0, 1.0])),
                highlight_opacity: Property::new(28, "HO", "", PropValue::Scalar(75.0)),
                shadow_mode: BlendMode::Multiply,
                shadow_color: Property::new(29, "SC", "", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                shadow_opacity: Property::new(30, "SO", "", PropValue::Scalar(75.0)),
            },
            LayerStyle::Satin {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: Property::new(31, "C", "", PropValue::Color([0.1, 0.1, 0.3, 1.0])),
                opacity: Property::new(32, "Op", "", PropValue::Scalar(40.0)),
                angle: Property::new(33, "A", "", PropValue::Scalar(30.0)),
                distance: Property::new(34, "D", "", PropValue::Scalar(6.0)),
                size: Property::new(35, "Sz", "", PropValue::Scalar(6.0)),
                invert: true,
            },
            LayerStyle::GradientOverlay {
                enabled: true,
                blend_mode: BlendMode::Overlay,
                opacity: Property::new(36, "Op", "", PropValue::Scalar(50.0)),
                kind: GradientKind::Linear,
                stops: vec![
                    GradientStop { offset: 0.0, color: [1.0, 0.0, 0.5, 1.0] },
                    GradientStop { offset: 1.0, color: [0.0, 0.5, 1.0, 1.0] },
                ],
                angle: Property::new(37, "A", "", PropValue::Scalar(45.0)),
                scale: Property::new(38, "Sc", "", PropValue::Scalar(100.0)),
                offset: Property::new(39, "Of", "", PropValue::Vec2([0.0, 0.0])),
                reverse: false,
                align_with_layer: true,
            },
        ];

        let out = apply_layer_styles(&img, &styles, GlobalLight::default(), 0.0);
        // Glow outside edge
        assert!(out.get_pixel(16, 32)[3] > 0.05);
        // Bevel lit top-left interior differs from shadowed bottom-right interior
        let tl = out.get_pixel(22, 22);
        let br = out.get_pixel(42, 42);
        assert!(tl[0].is_finite() && br[0].is_finite());
        assert!((tl[0] - br[0]).abs() + (tl[1] - br[1]).abs() + (tl[2] - br[2]).abs() > 0.01);
    }
}
