//! Matte effects (7 built-in 32-bit float HDR matte refinement & choker effects: `ec.matte.*` + `ec.obsolete.mochashape`).

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::effects::types::{
    EffectContext, EffectParamSpec, EffectSpec, param_bool, param_color, param_f32, param_i32,
    param_vec2,
};
use crate::model::{ImageF32, PropValue};

const CAT: &str = "Matte";

fn make_spec(id: &str, name: &str, supports_gpu: bool, params: Vec<EffectParamSpec>) -> EffectSpec {
    EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: CAT.to_string(),
        supports_gpu,
        supports_32bpc: true,
        is_audio: false,
        params,
    }
}

/// Returns all 7 Matte effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    vec![
        make_spec(
            "ec.matte.mattechoker",
            "Matte Choker",
            true,
            vec![
                EffectParamSpec::slider("geometric_softness_1", "Geometric Softness 1", 3.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("choke_1", "Choke 1", 0.0, -127.0, 127.0, ""),
                EffectParamSpec::slider("gray_level_softness_1", "Gray Level Softness 1", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("geometric_softness_2", "Geometric Softness 2", 3.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("choke_2", "Choke 2", 0.0, -127.0, 127.0, ""),
                EffectParamSpec::slider("gray_level_softness_2", "Gray Level Softness 2", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("iterations", "Iterations", 1.0, 1.0, 10.0, ""),
            ],
        ),
        make_spec(
            "ec.matte.objectmatte",
            "Object Matte",
            false,
            vec![
                EffectParamSpec::slider("object_id", "Object ID", 1.0, 0.0, 1_000_000.0, ""),
                EffectParamSpec::point2d("pick_point", "Pick Point", 0.0, 0.0),
                EffectParamSpec::slider("tolerance", "Color Tolerance", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("feather", "Feather", 1.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("expansion", "Matte Expansion", 0.0, -50.0, 50.0, "px"),
                EffectParamSpec::slider("contrast", "Contrast", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("invert", "Invert Matte", false),
                EffectParamSpec::popup("view", "View", 0, &["Final Result", "Matte Only", "Overlay"]),
                EffectParamSpec::color("overlay_color", "Overlay Color", [1.0, 0.0, 0.5, 0.5]),
            ],
        ),
        make_spec(
            "ec.matte.refinehard",
            "Refine Hard Matte",
            true,
            vec![
                EffectParamSpec::slider("feather", "Feather", 2.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("contrast", "Contrast", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("shift_edge", "Shift Edge", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("smooth", "Smooth", 0.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("chatter_reduction", "Reduce Chatter", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("decontaminate", "Decontaminate Edge Colors", false),
                EffectParamSpec::slider("decontaminate_amount", "Decontaminate Amount", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("decontaminate_extend", "Extend Beyond Edge", 0.0, 0.0, 20.0, "px"),
                EffectParamSpec::popup("view", "View", 0, &["Final Result", "Matte Only"]),
            ],
        ),
        make_spec(
            "ec.matte.refinesoft",
            "Refine Soft Matte",
            true,
            vec![
                EffectParamSpec::slider("additional_edge_radius", "Additional Edge Radius", 2.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("smooth", "Smooth", 1.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("feather", "Feather", 2.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("contrast", "Contrast", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("shift_edge", "Shift Edge", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("chatter_reduction", "Reduce Chatter", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("decontaminate", "Decontaminate Edge Colors", true),
                EffectParamSpec::slider("decontaminate_amount", "Decontaminate Amount", 75.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("decontaminate_extend", "Extend Beyond Edge", 1.0, 0.0, 20.0, "px"),
                EffectParamSpec::popup("view", "View", 0, &["Final Result", "Matte Only"]),
            ],
        ),
        make_spec(
            "ec.matte.rotobrush",
            "Roto Brush & Refine Edge",
            false,
            vec![
                EffectParamSpec::slider("feather", "Feather", 2.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("contrast", "Contrast", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("shift_edge", "Shift Edge", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("chatter_reduction", "Reduce Chatter", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("use_refine_edge", "Use Refine Edge Matte", true),
                EffectParamSpec::slider("refine_edge_radius", "Refine Edge Radius", 3.0, 0.0, 50.0, "px"),
                EffectParamSpec::checkbox("decontaminate", "Decontaminate Edge Colors", false),
                EffectParamSpec::slider("decontaminate_amount", "Decontaminate Amount", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("invert_foreground", "Invert Foreground/Background", false),
                EffectParamSpec::layer_ref("matte_layer", "Reference Matte Layer"),
                EffectParamSpec::popup("view", "View", 0, &["Final Result", "Matte Only"]),
            ],
        ),
        make_spec(
            "ec.matte.simplechoker",
            "Simple Choker",
            true,
            vec![
                EffectParamSpec::popup("view", "View", 0, &["Final Output", "Matte"]),
                EffectParamSpec::slider("choke_matte", "Choke Matte", 0.0, -100.0, 100.0, "px"),
            ],
        ),
        make_spec(
            "ec.obsolete.mochashape",
            "Tracked Shape Matte",
            false,
            vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("radius_x", "Radius X", 0.35, 0.0, 2.0, ""),
                EffectParamSpec::slider("radius_y", "Radius Y", 0.35, 0.0, 2.0, ""),
                EffectParamSpec::angle("rotation", "Rotation", 0.0),
                EffectParamSpec::slider("feather", "Feather", 4.0, 0.0, 200.0, "px"),
                EffectParamSpec::checkbox("invert", "Invert", false),
            ],
        ),
    ]
}

/// Applies one of the 7 Matte effects in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() {
        return match effect_id {
            "ec.matte.mattechoker"
            | "ec.matte.objectmatte"
            | "ec.matte.refinehard"
            | "ec.matte.refinesoft"
            | "ec.matte.rotobrush"
            | "ec.matte.simplechoker"
            | "ec.obsolete.mochashape" => Some(input.clone()),
            _ => None,
        };
    }
    match effect_id {
        "ec.matte.mattechoker" => Some(apply_matte_choker(params, input)),
        "ec.matte.objectmatte" => Some(apply_object_matte(params, input, ctx)),
        "ec.matte.refinehard" => Some(apply_refine_matte(params, input, false)),
        "ec.matte.refinesoft" => Some(apply_refine_matte(params, input, true)),
        "ec.matte.rotobrush" => Some(apply_rotobrush(params, input, ctx)),
        "ec.matte.simplechoker" => Some(apply_simple_choker(params, input)),
        "ec.obsolete.mochashape" => Some(apply_tracked_shape_matte(params, input)),
        _ => None,
    }
}

fn extract_alpha(img: &ImageF32) -> Vec<f32> {
    let n = img.pixel_count();
    let mut a = Vec::with_capacity(n);
    for px in img.data.chunks_exact(4) {
        a.push(px[3].clamp(0.0, 1.0));
    }
    a
}

fn morph_alpha_separable(alpha: &[f32], w: usize, h: usize, radius: i32, dilate: bool) -> Vec<f32> {
    if radius <= 0 {
        return alpha.to_vec();
    }
    let mut tmp = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let x0 = (x as i32 - radius).max(0) as usize;
            let x1 = (x as i32 + radius).min(w as i32 - 1) as usize;
            let mut best = if dilate { 0.0_f32 } else { 1.0_f32 };
            for sx in x0..=x1 {
                let v = alpha[y * w + sx];
                best = if dilate { best.max(v) } else { best.min(v) };
            }
            tmp[y * w + x] = best;
        }
    }
    let mut out = vec![0.0_f32; w * h];
    for y in 0..h {
        let y0 = (y as i32 - radius).max(0) as usize;
        let y1 = (y as i32 + radius).min(h as i32 - 1) as usize;
        for x in 0..w {
            let mut best = if dilate { 0.0_f32 } else { 1.0_f32 };
            for sy in y0..=y1 {
                let v = tmp[sy * w + x];
                best = if dilate { best.max(v) } else { best.min(v) };
            }
            out[y * w + x] = best;
        }
    }
    out
}

fn choke_alpha_subpixel(alpha: &[f32], w: usize, h: usize, amount_px: f32) -> Vec<f32> {
    let abs_r = amount_px.abs();
    if abs_r <= 1e-4 {
        return alpha.to_vec();
    }
    let dilate = amount_px < 0.0; // positive choke shrinks (erodes), negative expands (dilates)
    let r_lo = abs_r.floor() as i32;
    let r_hi = abs_r.ceil() as i32;
    let frac = abs_r - r_lo as f32;
    let a_lo = morph_alpha_separable(alpha, w, h, r_lo, dilate);
    if r_hi == r_lo || frac <= 1e-4 {
        return a_lo;
    }
    let a_hi = morph_alpha_separable(alpha, w, h, r_hi, dilate);
    a_lo.into_iter()
        .zip(a_hi)
        .map(|(lo, hi)| lo + (hi - lo) * frac)
        .collect()
}

fn gaussian_blur_channel(buf: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let r = radius.ceil() as i32;
    if r <= 0 || radius <= 0.1 {
        return buf.to_vec();
    }
    let sigma = (radius * 0.5).max(0.4);
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut weights = Vec::with_capacity((2 * r + 1) as usize);
    let mut wsum = 0.0_f32;
    for k in -r..=r {
        let wt = (-(k * k) as f32 * inv_2s2).exp();
        weights.push(wt);
        wsum += wt;
    }
    for wt in &mut weights {
        *wt /= wsum;
    }
    let mut tmp = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0_f32;
            for (ki, &wt) in weights.iter().enumerate() {
                let sx = (x as i32 + ki as i32 - r).clamp(0, w as i32 - 1) as usize;
                acc += buf[y * w + sx] * wt;
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut out = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0_f32;
            for (ki, &wt) in weights.iter().enumerate() {
                let sy = (y as i32 + ki as i32 - r).clamp(0, h as i32 - 1) as usize;
                acc += tmp[sy * w + x] * wt;
            }
            out[y * w + x] = acc.clamp(0.0, 1.0);
        }
    }
    out
}

fn apply_contrast_and_shift(alpha: &mut [f32], contrast_pct: f32, shift_pct: f32) {
    let shift = shift_pct / 100.0;
    let c = (contrast_pct / 100.0).clamp(0.0, 0.995);
    let slope = 1.0 / (1.0 - c);
    for a in alpha.iter_mut() {
        let shifted = (*a + shift * 0.5).clamp(0.0, 1.0);
        *a = ((shifted - 0.5) * slope + 0.5).clamp(0.0, 1.0);
    }
}

/// Decontaminates semi-transparent edge RGB by pulling nearby solid-foreground RGB outward.
fn decontaminate_edges(img: &mut ImageF32, alpha: &[f32], amount: f32, extend_px: f32) {
    if amount <= 1e-4 {
        return;
    }
    let w = img.width as usize;
    let h = img.height as usize;
    let rad = (extend_px.ceil() as i32).clamp(1, 8);
    let src = img.data.clone();

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let a = alpha[idx];
            if !(0.005..0.98).contains(&a) {
                continue;
            }
            let mut sum_r = 0.0_f32;
            let mut sum_g = 0.0_f32;
            let mut sum_b = 0.0_f32;
            let mut wsum = 0.0_f32;
            for dy in -rad..=rad {
                let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                for dx in -rad..=rad {
                    let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                    let nidx = ny * w + nx;
                    let na = alpha[nidx];
                    if na > a + 0.15 {
                        let dist2 = (dx * dx + dy * dy).max(1) as f32;
                        let wt = (na * na) / dist2;
                        let p = nidx * 4;
                        sum_r += src[p] * wt;
                        sum_g += src[p + 1] * wt;
                        sum_b += src[p + 2] * wt;
                        wsum += wt;
                    }
                }
            }
            if wsum > 1e-5 {
                let p = idx * 4;
                let blend = (amount * (1.0 - a)).clamp(0.0, 1.0);
                img.data[p] = src[p] * (1.0 - blend) + (sum_r / wsum) * blend;
                img.data[p + 1] = src[p + 1] * (1.0 - blend) + (sum_g / wsum) * blend;
                img.data[p + 2] = src[p + 2] * (1.0 - blend) + (sum_b / wsum) * blend;
            }
        }
    }
}

fn apply_simple_choker(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let view = param_i32(params, "view", 0);
    let choke = param_f32(params, "choke_matte", 0.0);
    let w = input.width as usize;
    let h = input.height as usize;

    let alpha = extract_alpha(input);
    let choked = choke_alpha_subpixel(&alpha, w, h, choke);
    let mut out = input.clone();
    for (i, &a) in choked.iter().enumerate() {
        let p = i * 4;
        if view == 1 {
            out.data[p] = a;
            out.data[p + 1] = a;
            out.data[p + 2] = a;
            out.data[p + 3] = 1.0;
        } else {
            out.data[p + 3] = a;
        }
    }
    out
}

fn apply_matte_choker(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let soft1 = param_f32(params, "geometric_softness_1", 3.0).max(0.0);
    let choke1 = param_f32(params, "choke_1", 0.0) / 127.0;
    let gray1 = (param_f32(params, "gray_level_softness_1", 50.0) / 100.0).clamp(0.01, 1.0);
    let soft2 = param_f32(params, "geometric_softness_2", 3.0).max(0.0);
    let choke2 = param_f32(params, "choke_2", 0.0) / 127.0;
    let gray2 = (param_f32(params, "gray_level_softness_2", 50.0) / 100.0).clamp(0.01, 1.0);
    let iterations = param_f32(params, "iterations", 1.0).round().clamp(1.0, 10.0) as usize;

    let w = input.width as usize;
    let h = input.height as usize;
    let mut alpha = extract_alpha(input);

    let stage = |buf: Vec<f32>, softness: f32, choke: f32, gray_soft: f32| -> Vec<f32> {
        let blurred = if softness > 0.1 {
            gaussian_blur_channel(&buf, w, h, softness)
        } else {
            buf
        };
        let threshold = 0.5 + choke * 0.48;
        let half_width = (gray_soft * 0.5).max(0.005);
        blurred
            .into_iter()
            .map(|v| ((v - (threshold - half_width)) / (2.0 * half_width)).clamp(0.0, 1.0))
            .collect()
    };

    for _ in 0..iterations {
        alpha = stage(alpha, soft1, choke1, gray1);
        alpha = stage(alpha, soft2, choke2, gray2);
    }

    let mut out = input.clone();
    for (i, &a) in alpha.iter().enumerate() {
        out.data[i * 4 + 3] = a;
    }
    out
}

fn apply_refine_matte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    soft_mode: bool,
) -> ImageF32 {
    let edge_radius = if soft_mode {
        param_f32(params, "additional_edge_radius", 2.0).max(0.0)
    } else {
        0.0
    };
    let smooth = param_f32(params, "smooth", if soft_mode { 1.0 } else { 0.0 }).max(0.0);
    let feather = param_f32(params, "feather", 2.0).max(0.0);
    let contrast = param_f32(params, "contrast", if soft_mode { 25.0 } else { 80.0 });
    let shift_edge = param_f32(params, "shift_edge", 0.0);
    let chatter = (param_f32(params, "chatter_reduction", 0.0) / 100.0).clamp(0.0, 1.0);
    let decontam = param_bool(params, "decontaminate", soft_mode);
    let decontam_amt = (param_f32(params, "decontaminate_amount", 75.0) / 100.0).clamp(0.0, 1.0);
    let decontam_ext = param_f32(params, "decontaminate_extend", 1.0).max(0.0);
    let view = param_i32(params, "view", 0);

    let w = input.width as usize;
    let h = input.height as usize;
    let orig_alpha = extract_alpha(input);
    let mut alpha = orig_alpha.clone();

    if smooth > 0.1 {
        alpha = gaussian_blur_channel(&alpha, w, h, smooth);
    }
    if shift_edge.abs() > 0.5 {
        let shift_px = -shift_edge * 0.05; // positive shifts outward (dilate)
        alpha = choke_alpha_subpixel(&alpha, w, h, shift_px);
    }
    if feather > 0.1 {
        alpha = gaussian_blur_channel(&alpha, w, h, feather);
    }
    if soft_mode && edge_radius > 0.1 {
        // Soft edge band preserves detail within semi-transparent fringe while hardening interior/exterior.
        let blurred_band = gaussian_blur_channel(&orig_alpha, w, h, edge_radius);
        for i in 0..alpha.len() {
            let edge_weight = (4.0 * blurred_band[i] * (1.0 - blurred_band[i])).clamp(0.0, 1.0);
            alpha[i] = alpha[i] * (1.0 - edge_weight * 0.5) + orig_alpha[i] * (edge_weight * 0.5);
        }
    }
    if chatter > 0.01 {
        let stabilized = gaussian_blur_channel(&alpha, w, h, 1.5 * chatter);
        for i in 0..alpha.len() {
            alpha[i] = alpha[i] * (1.0 - chatter * 0.35) + stabilized[i] * (chatter * 0.35);
        }
    }
    apply_contrast_and_shift(&mut alpha, contrast, 0.0);

    let mut out = input.clone();
    if decontam {
        decontaminate_edges(&mut out, &alpha, decontam_amt, decontam_ext + 2.0);
    }
    for (i, &a) in alpha.iter().enumerate() {
        let p = i * 4;
        if view == 1 {
            out.data[p] = a;
            out.data[p + 1] = a;
            out.data[p + 2] = a;
            out.data[p + 3] = 1.0;
        } else {
            out.data[p + 3] = a;
        }
    }
    out
}

fn apply_rotobrush(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let invert_fg = param_bool(params, "invert_foreground", false);
    let use_refine_edge = param_bool(params, "use_refine_edge", true);

    let mut seeded = input.clone();
    // If an auxiliary matte layer is linked, seed alpha from its luminance/alpha.
    if let Some(uid) = params.get("matte_layer").and_then(|v| v.as_layer_ref())
        && let Some(aux) = ctx.aux_layers.get(&uid)
        && !aux.is_empty()
    {
        let m_img = if aux.width == input.width && aux.height == input.height {
            aux.clone()
        } else {
            aux.resize_bilinear(input.width, input.height)
        };
        for i in 0..seeded.pixel_count() {
            let p = i * 4;
            let lum = 0.2126 * m_img.data[p] + 0.7152 * m_img.data[p + 1] + 0.0722 * m_img.data[p + 2];
            seeded.data[p + 3] = (lum * m_img.data[p + 3]).clamp(0.0, 1.0);
        }
    }
    if invert_fg {
        for px in seeded.data.chunks_exact_mut(4) {
            px[3] = 1.0 - px[3].clamp(0.0, 1.0);
        }
    }
    apply_refine_matte(params, &seeded, use_refine_edge)
}

fn apply_object_matte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let target_id = param_f32(params, "object_id", 1.0).round().max(0.0) as u32;
    let pick = param_vec2(params, "pick_point", [0.0, 0.0]);
    let tolerance = (param_f32(params, "tolerance", 20.0) / 100.0).clamp(0.005, 1.0);
    let feather = param_f32(params, "feather", 1.0).max(0.0);
    let expansion = param_f32(params, "expansion", 0.0);
    let contrast = param_f32(params, "contrast", 0.0);
    let invert = param_bool(params, "invert", false);
    let view = param_i32(params, "view", 0);
    let overlay = param_color(params, "overlay_color", [1.0, 0.0, 0.5, 0.5]);

    let w = input.width as usize;
    let h = input.height as usize;
    let mut alpha = vec![0.0_f32; w * h];

    if let Some(ids) = ctx.frame.object_ids.as_ref()
        && ids.len() >= w * h
    {
        for i in 0..(w * h) {
            alpha[i] = if ids[i] == target_id { 1.0 } else { 0.0 };
        }
    } else {
        // Color similarity matte seeded at pick_point (or image center if unset)
        let sx = if pick[0] > 0.0 || pick[1] > 0.0 {
            (pick[0].round() as i32).clamp(0, w as i32 - 1)
        } else {
            (w / 2) as i32
        };
        let sy = if pick[0] > 0.0 || pick[1] > 0.0 {
            (pick[1].round() as i32).clamp(0, h as i32 - 1)
        } else {
            (h / 2) as i32
        };
        let seed = input.get_pixel(sx, sy);
        for y in 0..h {
            for x in 0..w {
                let p = input.get_pixel(x as i32, y as i32);
                let dr = p[0] - seed[0];
                let dg = p[1] - seed[1];
                let db = p[2] - seed[2];
                let dist = (dr * dr + dg * dg + db * db).sqrt();
                let m = (1.0 - dist / (tolerance * 1.732)).clamp(0.0, 1.0);
                alpha[y * w + x] = m;
            }
        }
    }

    if expansion.abs() > 0.05 {
        alpha = choke_alpha_subpixel(&alpha, w, h, -expansion);
    }
    if feather > 0.1 {
        alpha = gaussian_blur_channel(&alpha, w, h, feather);
    }
    apply_contrast_and_shift(&mut alpha, contrast, 0.0);
    if invert {
        for a in &mut alpha {
            *a = 1.0 - *a;
        }
    }

    let mut out = input.clone();
    for (i, &a) in alpha.iter().enumerate() {
        let p = i * 4;
        match view {
            1 => {
                out.data[p] = a;
                out.data[p + 1] = a;
                out.data[p + 2] = a;
                out.data[p + 3] = 1.0;
            }
            2 => {
                let t = a * overlay[3].clamp(0.0, 1.0);
                out.data[p] = out.data[p] * (1.0 - t) + overlay[0] * t;
                out.data[p + 1] = out.data[p + 1] * (1.0 - t) + overlay[1] * t;
                out.data[p + 2] = out.data[p + 2] * (1.0 - t) + overlay[2] * t;
            }
            _ => {
                out.data[p + 3] *= a;
            }
        }
    }
    out
}

fn apply_tracked_shape_matte(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let center = param_vec2(params, "center", [0.5, 0.5]);
    let rx = param_f32(params, "radius_x", 0.35).max(1e-4);
    let ry = param_f32(params, "radius_y", 0.35).max(1e-4);
    let rot = param_f32(params, "rotation", 0.0).to_radians();
    let feather = param_f32(params, "feather", 4.0).max(0.0);
    let invert = param_bool(params, "invert", false);

    let w = input.width as f32;
    let h = input.height as f32;
    // Support both normalized [0..1] and pixel coordinates for center
    let cx = if center[0] <= 1.5 && center[1] <= 1.5 { center[0] * w } else { center[0] };
    let cy = if center[0] <= 1.5 && center[1] <= 1.5 { center[1] * h } else { center[1] };
    let rpx = if rx <= 2.0 { rx * w } else { rx };
    let rpy = if ry <= 2.0 { ry * h } else { ry };
    let cos_r = rot.cos();
    let sin_r = rot.sin();

    let mut out = input.clone();
    let edge_px = feather.max(1.0);
    for y in 0..input.height {
        for x in 0..input.width {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let lx = dx * cos_r + dy * sin_r;
            let ly = -dx * sin_r + dy * cos_r;
            let norm = ((lx / rpx) * (lx / rpx) + (ly / rpy) * (ly / rpy)).sqrt();
            // Approximate signed distance in pixels for smooth feathering
            let avg_r = 0.5 * (rpx + rpy);
            let dist_px = (1.0 - norm) * avg_r;
            let t = ((dist_px + edge_px * 0.5) / edge_px).clamp(0.0, 1.0);
            let mut m = t * t * (3.0 - 2.0 * t);
            if invert {
                m = 1.0 - m;
            }
            let idx = ((y as usize) * (input.width as usize) + (x as usize)) * 4;
            out.data[idx + 3] *= m;
        }
    }
    out
}
