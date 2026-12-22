//! Keying effects (12 built-in 32-bit float HDR chroma/luma/difference keyers & spill suppressors: `ec.key.*` & `ec.keying.keylight`).

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::effects::types::{
    EffectContext, EffectParamSpec, EffectSpec, param_bool, param_color, param_f32, param_i32,
    param_vec2,
};
use crate::model::{ImageF32, PropValue};

const CAT: &str = "Keying";

fn make_spec(id: &str, name: &str, params: Vec<EffectParamSpec>) -> EffectSpec {
    EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: CAT.to_string(),
        supports_gpu: true,
        supports_32bpc: true,
        is_audio: false,
        params,
    }
}

/// Returns all 12 Keying effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    vec![
        make_spec(
            "ec.key.advancedspill",
            "Advanced Spill Suppressor",
            vec![
                EffectParamSpec::popup("method", "Method", 0, &["Standard", "Ultra"]),
                EffectParamSpec::color("key_color", "Key Color", [0.0, 0.7, 0.2, 1.0]),
                EffectParamSpec::slider("spill_range", "Spill Range", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("suppression", "Suppression", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("tolerance", "Tolerance", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("spill_luminance", "Luminance Preservation", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("replace_tint", "Replace Tint", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::slider("replace_amount", "Replace Amount", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.key.colordifference",
            "Color Difference Key",
            vec![
                EffectParamSpec::color("key_color", "Key Color", [0.0, 0.7, 0.2, 1.0]),
                EffectParamSpec::popup("view", "View", 0, &["Final Output", "Matte Corrected", "Partial A", "Partial B"]),
                EffectParamSpec::slider("matte_in_black", "Matte In Black", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("matte_in_white", "Matte In White", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("matte_gamma", "Matte Gamma", 1.0, 0.1, 5.0, ""),
                EffectParamSpec::slider("partial_a_black", "Partial A In Black", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("partial_a_white", "Partial A In White", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("partial_b_black", "Partial B In Black", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("partial_b_white", "Partial B In White", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("despill", "Despill", 50.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.key.colorrange",
            "Color Range",
            vec![
                EffectParamSpec::popup("color_space", "Color Space", 0, &["Lab", "YUV", "RGB"]),
                EffectParamSpec::slider("fuzziness", "Fuzziness", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("min_c1", "Min L / Y / R", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("max_c1", "Max L / Y / R", 1.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("min_c2", "Min a / U / G", 0.35, 0.0, 1.0, ""),
                EffectParamSpec::slider("max_c2", "Max a / U / G", 1.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("min_c3", "Min b / V / B", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("max_c3", "Max b / V / B", 0.5, 0.0, 1.0, ""),
            ],
        ),
        make_spec(
            "ec.key.differencematte",
            "Difference Matte",
            vec![
                EffectParamSpec::layer_ref("difference_layer", "Difference Layer"),
                EffectParamSpec::popup("view", "View", 0, &["Final Output", "Matte Only"]),
                EffectParamSpec::slider("matching_tolerance", "Matching Tolerance", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("matching_softness", "Matching Softness", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("blur_before_diff", "Blur Before Difference", 0.0, 0.0, 20.0, "px"),
                EffectParamSpec::checkbox("invert", "Invert", false),
            ],
        ),
        make_spec(
            "ec.key.extract",
            "Extract",
            vec![
                EffectParamSpec::popup("channel", "Channel", 0, &["Luminance", "Red", "Green", "Blue", "Alpha"]),
                EffectParamSpec::slider("black_point", "Black Point", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("white_point", "White Point", 255.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("black_softness", "Black Softness", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("white_softness", "White Softness", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::checkbox("invert", "Invert", false),
            ],
        ),
        make_spec(
            "ec.key.innerouter",
            "Inner/Outer Key",
            vec![
                EffectParamSpec::color("foreground_color", "Foreground Sample", [0.8, 0.4, 0.3, 1.0]),
                EffectParamSpec::color("background_color", "Background Sample", [0.0, 0.7, 0.2, 1.0]),
                EffectParamSpec::slider("edge_thin", "Edge Thin", 0.0, -50.0, 50.0, "px"),
                EffectParamSpec::slider("edge_feather", "Edge Feather", 1.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("edge_threshold", "Edge Threshold", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("cleanup_foreground", "Cleanup Foreground", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("cleanup_background", "Cleanup Background", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.key.keycleaner",
            "Key Cleaner",
            vec![
                EffectParamSpec::slider("additional_edge_radius", "Additional Edge Radius", 10.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("strength", "Strength", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("reduce_chatter", "Reduce Chatter", false),
                EffectParamSpec::slider("alpha_contrast", "Alpha Contrast", 20.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.key.ccsimplewireremoval",
            "Line Removal",
            vec![
                EffectParamSpec::point2d("point_a", "Point A", 0.2, 0.5),
                EffectParamSpec::point2d("point_b", "Point B", 0.8, 0.5),
                EffectParamSpec::slider("thickness", "Thickness", 4.0, 0.5, 100.0, "px"),
                EffectParamSpec::slider("slope", "Slope", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::popup("removal_mode", "Removal Mode", 0, &["Fade", "Clone", "Mirror"]),
                EffectParamSpec::slider("feather", "Feather", 1.5, 0.0, 20.0, "px"),
                EffectParamSpec::slider("blend", "Blend", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.key.linearcolor",
            "Linear Color Key",
            vec![
                EffectParamSpec::popup("view", "View", 0, &["Final Output", "Matte Only", "Source Only"]),
                EffectParamSpec::color("key_color", "Key Color", [0.0, 0.7, 0.2, 1.0]),
                EffectParamSpec::popup("match_colors", "Match Colors", 0, &["Using RGB", "Using Hue", "Using Chroma"]),
                EffectParamSpec::slider("matching_tolerance", "Matching Tolerance", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("matching_softness", "Matching Softness", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("key_operation", "Key Operation", 0, &["Key Out", "Keep Only"]),
            ],
        ),
        make_spec(
            "ec.keying.keylight",
            "Screen Color Key",
            vec![
                EffectParamSpec::popup("view", "View", 0, &["Final Result", "Screen Matte", "Intermediate Result", "Status", "Source"]),
                EffectParamSpec::color("screen_color", "Screen Colour", [0.0, 0.7, 0.2, 1.0]),
                EffectParamSpec::slider("screen_gain", "Screen Gain", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("screen_balance", "Screen Balance", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("despill_bias", "Despill Bias", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::slider("clip_black", "Clip Black", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("clip_white", "Clip White", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("clip_rollback", "Clip Rollback", 0.0, 0.0, 20.0, "px"),
                EffectParamSpec::slider("screen_grow_shrink", "Screen Shrink/Grow", 0.0, -50.0, 50.0, "px"),
                EffectParamSpec::slider("screen_softness", "Screen Softness", 0.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("screen_despot_black", "Screen Despot Black", 0.0, 0.0, 10.0, "px"),
                EffectParamSpec::slider("screen_despot_white", "Screen Despot White", 0.0, 0.0, 10.0, "px"),
                EffectParamSpec::popup("replace_method", "Replace Method", 1, &["None", "Soft Colour", "Hard Colour", "Source"]),
                EffectParamSpec::color("replace_color", "Replace Colour", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::slider("despill_strength", "Despill Strength", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.key.screen",
            "Screen Key",
            vec![
                EffectParamSpec::color("screen_color", "Screen Color", [0.0, 0.7, 0.2, 1.0]),
                EffectParamSpec::slider("screen_strength", "Screen Strength", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("balance", "Balance", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("clip_black", "Clip Black", 5.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("clip_white", "Clip White", 95.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("despill_strength", "Despill Strength", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("edge_feather", "Edge Feather", 0.0, 0.0, 50.0, "px"),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::popup("view", "View", 0, &["Final Result", "Matte Only"]),
            ],
        ),
        make_spec(
            "ec.key.unmult",
            "Unmult",
            vec![
                EffectParamSpec::popup("mode", "Alpha Source", 0, &["Max RGB", "Luminance"]),
                EffectParamSpec::slider("threshold", "Black Threshold", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("softness", "Softness", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("gamma", "Alpha Gamma", 1.0, 0.1, 5.0, ""),
                EffectParamSpec::checkbox("unpremultiply_rgb", "Unpremultiply RGB", true),
                EffectParamSpec::checkbox("invert", "Invert Alpha", false),
            ],
        ),
    ]
}

/// Applies one of the 12 Keying effects in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() {
        return match effect_id {
            "ec.key.advancedspill"
            | "ec.key.colordifference"
            | "ec.key.colorrange"
            | "ec.key.differencematte"
            | "ec.key.extract"
            | "ec.key.innerouter"
            | "ec.key.keycleaner"
            | "ec.key.ccsimplewireremoval"
            | "ec.key.linearcolor"
            | "ec.keying.keylight"
            | "ec.key.screen"
            | "ec.key.unmult" => Some(input.clone()),
            _ => None,
        };
    }

    match effect_id {
        "ec.key.advancedspill" => Some(apply_advanced_spill(params, input)),
        "ec.key.colordifference" => Some(apply_color_difference(params, input)),
        "ec.key.colorrange" => Some(apply_color_range(params, input)),
        "ec.key.differencematte" => Some(apply_difference_matte(params, input, ctx)),
        "ec.key.extract" => Some(apply_extract(params, input)),
        "ec.key.innerouter" => Some(apply_inner_outer(params, input)),
        "ec.key.keycleaner" => Some(apply_key_cleaner(params, input)),
        "ec.key.ccsimplewireremoval" => Some(apply_line_removal(params, input)),
        "ec.key.linearcolor" => Some(apply_linear_color_key(params, input)),
        "ec.keying.keylight" => Some(apply_keylight(params, input)),
        "ec.key.screen" => Some(apply_screen_key(params, input)),
        "ec.key.unmult" => Some(apply_unmult(params, input)),
        _ => None,
    }
}

#[inline]
fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

fn dominant_channel(c: [f32; 4]) -> usize {
    if c[1] >= c[0] && c[1] >= c[2] {
        1 // Green screen
    } else if c[2] >= c[0] && c[2] >= c[1] {
        2 // Blue screen
    } else {
        0 // Red screen
    }
}

fn despill_pixel(px: [f32; 4], primary: usize, balance: f32, strength: f32, preserve_luma: f32) -> [f32; 4] {
    if strength <= 1e-4 {
        return px;
    }
    let (c_a, c_b) = match primary {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let limit = px[c_a] * balance + px[c_b] * (1.0 - balance);
    let spill = (px[primary] - limit).max(0.0);
    if spill <= 1e-6 {
        return px;
    }
    let orig_luma = luma(px);
    let mut out = px;
    out[primary] -= spill * strength;
    if preserve_luma > 0.0 {
        let new_luma = luma(out);
        let dl = (orig_luma - new_luma) * preserve_luma;
        out[0] += dl;
        out[1] += dl;
        out[2] += dl;
    }
    out
}

fn blur_alpha(alpha: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let r = radius.ceil() as i32;
    if r <= 0 || radius <= 0.1 {
        return alpha.to_vec();
    }
    let sigma = (radius * 0.5).max(0.4);
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut wt = Vec::with_capacity((2 * r + 1) as usize);
    let mut wsum = 0.0_f32;
    for k in -r..=r {
        let v = (-(k * k) as f32 * inv_2s2).exp();
        wt.push(v);
        wsum += v;
    }
    for v in &mut wt {
        *v /= wsum;
    }
    let mut tmp = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0_f32;
            for (ki, &weight) in wt.iter().enumerate() {
                let sx = (x as i32 + ki as i32 - r).clamp(0, w as i32 - 1) as usize;
                acc += alpha[y * w + sx] * weight;
            }
            tmp[y * w + x] = acc;
        }
    }
    let mut out = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0_f32;
            for (ki, &weight) in wt.iter().enumerate() {
                let sy = (y as i32 + ki as i32 - r).clamp(0, h as i32 - 1) as usize;
                acc += tmp[sy * w + x] * weight;
            }
            out[y * w + x] = acc.clamp(0.0, 1.0);
        }
    }
    out
}

fn morph_alpha(alpha: &[f32], w: usize, h: usize, radius: i32, dilate: bool) -> Vec<f32> {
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

fn apply_advanced_spill(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let method = param_i32(params, "method", 0);
    let key_color = param_color(params, "key_color", [0.0, 0.7, 0.2, 1.0]);
    let spill_range = (param_f32(params, "spill_range", 50.0) / 100.0).clamp(0.0, 1.0);
    let suppression = (param_f32(params, "suppression", 100.0) / 100.0).clamp(0.0, 1.0);
    let preserve_luma = (param_f32(params, "spill_luminance", 100.0) / 100.0).clamp(0.0, 1.0);
    let replace_tint = param_color(params, "replace_tint", [0.5, 0.5, 0.5, 1.0]);
    let replace_amt = (param_f32(params, "replace_amount", 0.0) / 100.0).clamp(0.0, 1.0);

    let primary = if method == 0 {
        // Auto-detect dominant green vs blue screen from border pixels
        let mut g_dom = 0.0_f32;
        let mut b_dom = 0.0_f32;
        for x in 0..input.width {
            let p = input.get_pixel(x as i32, 0);
            g_dom += (p[1] - p[0].max(p[2])).max(0.0);
            b_dom += (p[2] - p[0].max(p[1])).max(0.0);
        }
        if b_dom > g_dom { 2 } else { 1 }
    } else {
        dominant_channel(key_color)
    };

    let balance = 0.5 + (spill_range - 0.5) * 0.5;
    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let src = [px[0], px[1], px[2], px[3]];
        let mut res = despill_pixel(src, primary, balance, suppression, preserve_luma);
        if replace_amt > 1e-4 {
            let spill_delta = (src[primary] - res[primary]).max(0.0);
            let t = (spill_delta * replace_amt).clamp(0.0, 1.0);
            res[0] = res[0] * (1.0 - t) + replace_tint[0] * t;
            res[1] = res[1] * (1.0 - t) + replace_tint[1] * t;
            res[2] = res[2] * (1.0 - t) + replace_tint[2] * t;
        }
        px.copy_from_slice(&res);
    }
    out
}

fn apply_color_difference(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let key = param_color(params, "key_color", [0.0, 0.7, 0.2, 1.0]);
    let view = param_i32(params, "view", 0);
    let m_blk = (param_f32(params, "matte_in_black", 0.0) / 100.0).clamp(0.0, 0.99);
    let m_wht = (param_f32(params, "matte_in_white", 100.0) / 100.0).clamp(m_blk + 0.01, 1.0);
    let m_gam = param_f32(params, "matte_gamma", 1.0).clamp(0.1, 5.0);
    let pa_blk = (param_f32(params, "partial_a_black", 0.0) / 100.0).clamp(0.0, 0.99);
    let pa_wht = (param_f32(params, "partial_a_white", 100.0) / 100.0).clamp(pa_blk + 0.01, 1.0);
    let pb_blk = (param_f32(params, "partial_b_black", 0.0) / 100.0).clamp(0.0, 0.99);
    let pb_wht = (param_f32(params, "partial_b_white", 100.0) / 100.0).clamp(pb_blk + 0.01, 1.0);
    let despill = (param_f32(params, "despill", 50.0) / 100.0).clamp(0.0, 1.0);

    let primary = dominant_channel(key);
    let (ca, cb) = match primary {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let screen_strength = (key[primary] - 0.5 * (key[ca] + key[cb])).max(0.15);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let src = [px[0], px[1], px[2], px[3]];
        let diff_a = ((src[primary] - src[ca]) / screen_strength).clamp(0.0, 1.0);
        let diff_b = ((src[primary] - src[cb]) / screen_strength).clamp(0.0, 1.0);
        let part_a = (1.0 - ((diff_a - pa_blk) / (pa_wht - pa_blk)).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let part_b = (1.0 - ((diff_b - pb_blk) / (pb_wht - pb_blk)).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let raw_m = part_a.max(part_b);
        let m = (((raw_m - m_blk) / (m_wht - m_blk)).clamp(0.0, 1.0)).powf(1.0 / m_gam);
        match view {
            1 => px.copy_from_slice(&[m, m, m, 1.0]),
            2 => px.copy_from_slice(&[part_a, part_a, part_a, 1.0]),
            3 => px.copy_from_slice(&[part_b, part_b, part_b, 1.0]),
            _ => {
                let mut res = despill_pixel(src, primary, 0.5, despill, 0.85);
                res[3] = (src[3] * m).clamp(0.0, 1.0);
                px.copy_from_slice(&res);
            }
        }
    }
    out
}

fn apply_color_range(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let space = param_i32(params, "color_space", 0);
    let fuzz = (param_f32(params, "fuzziness", 15.0) / 100.0).max(0.005);
    let min1 = param_f32(params, "min_c1", 0.0);
    let max1 = param_f32(params, "max_c1", 1.0);
    let min2 = param_f32(params, "min_c2", 0.35);
    let max2 = param_f32(params, "max_c2", 1.0);
    let min3 = param_f32(params, "min_c3", 0.0);
    let max3 = param_f32(params, "max_c3", 0.5);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let [c1, c2, c3] = match space {
            1 => {
                // YUV normalized to [0, 1]
                let y = 0.299 * px[0] + 0.587 * px[1] + 0.114 * px[2];
                let u = -0.14713 * px[0] - 0.28886 * px[1] + 0.436 * px[2] + 0.5;
                let v = 0.615 * px[0] - 0.51499 * px[1] - 0.10001 * px[2] + 0.5;
                [y, u, v]
            }
            2 => [px[0], px[1], px[2]],
            _ => {
                // Approximate CIE Lab mapped into [0, 1]
                let l = luma([px[0], px[1], px[2], 1.0]).clamp(0.0, 1.0);
                let a = ((px[0] - px[1]) * 0.5 + 0.5).clamp(0.0, 1.0);
                let b = ((0.5 * (px[0] + px[1]) - px[2]) * 0.5 + 0.5).clamp(0.0, 1.0);
                [l, a, b]
            }
        };
        let d1 = (min1 - c1).max(0.0).max(c1 - max1);
        let d2 = (min2 - c2).max(0.0).max(c2 - max2);
        let d3 = (min3 - c3).max(0.0).max(c3 - max3);
        let dist = (d1 * d1 + d2 * d2 + d3 * d3).sqrt();
        let alpha_keep = (dist / fuzz).clamp(0.0, 1.0);
        px[3] = (px[3] * alpha_keep).clamp(0.0, 1.0);
    }
    out
}

fn apply_difference_matte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let view = param_i32(params, "view", 0);
    let tol = (param_f32(params, "matching_tolerance", 15.0) / 100.0).clamp(0.0, 1.0);
    let soft = (param_f32(params, "matching_softness", 10.0) / 100.0).max(0.005);
    let pre_blur = param_f32(params, "blur_before_diff", 0.0).max(0.0);
    let invert = param_bool(params, "invert", false);

    let bg = params
        .get("difference_layer")
        .and_then(|v| v.as_layer_ref())
        .and_then(|uid| ctx.aux_layers.get(&uid));

    let w = input.width as usize;
    let h = input.height as usize;
    let mut matte = vec![0.0_f32; w * h];

    for y in 0..input.height {
        for x in 0..input.width {
            let fg = input.get_pixel(x as i32, y as i32);
            let clean = if let Some(b) = bg
                && !b.is_empty()
            {
                let sx = (x as f32 + 0.5) * (b.width as f32 / input.width.max(1) as f32) - 0.5;
                let sy = (y as f32 + 0.5) * (b.height as f32 / input.height.max(1) as f32) - 0.5;
                b.sample_bilinear_clamped(sx, sy)
            } else {
                [0.0, 0.0, 0.0, 1.0]
            };
            let diff = ((fg[0] - clean[0]).powi(2) + (fg[1] - clean[1]).powi(2) + (fg[2] - clean[2]).powi(2)).sqrt() / 1.732_050_8;
            let mut m = ((diff - tol) / soft).clamp(0.0, 1.0);
            if invert {
                m = 1.0 - m;
            }
            matte[(y as usize) * w + (x as usize)] = m;
        }
    }

    if pre_blur > 0.2 {
        matte = blur_alpha(&matte, w, h, pre_blur);
    }

    let mut out = input.clone();
    for (i, &m) in matte.iter().enumerate() {
        let p = i * 4;
        if view == 1 {
            out.data[p] = m;
            out.data[p + 1] = m;
            out.data[p + 2] = m;
            out.data[p + 3] = 1.0;
        } else {
            out.data[p + 3] = (out.data[p + 3] * m).clamp(0.0, 1.0);
        }
    }
    out
}

fn apply_extract(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let ch = param_i32(params, "channel", 0);
    let bp = param_f32(params, "black_point", 0.0) / 255.0;
    let wp = param_f32(params, "white_point", 255.0) / 255.0;
    let bs = (param_f32(params, "black_softness", 0.0) / 255.0).max(1e-4);
    let ws = (param_f32(params, "white_softness", 0.0) / 255.0).max(1e-4);
    let invert = param_bool(params, "invert", false);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let v = match ch {
            1 => px[0],
            2 => px[1],
            3 => px[2],
            4 => px[3],
            _ => luma([px[0], px[1], px[2], px[3]]),
        };
        let lo = if v < bp - bs {
            0.0
        } else if v < bp {
            (v - (bp - bs)) / bs
        } else {
            1.0
        };
        let hi = if v > wp + ws {
            0.0
        } else if v > wp {
            1.0 - (v - wp) / ws
        } else {
            1.0
        };
        let mut m = (lo * hi).clamp(0.0, 1.0);
        if invert {
            m = 1.0 - m;
        }
        px[3] = (px[3] * m).clamp(0.0, 1.0);
    }
    out
}

fn apply_inner_outer(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let fg_col = param_color(params, "foreground_color", [0.8, 0.4, 0.3, 1.0]);
    let bg_col = param_color(params, "background_color", [0.0, 0.7, 0.2, 1.0]);
    let edge_thin = param_f32(params, "edge_thin", 0.0);
    let edge_feather = param_f32(params, "edge_feather", 1.0).max(0.0);
    let thresh = (param_f32(params, "edge_threshold", 50.0) / 100.0).clamp(0.05, 0.95);
    let clean_fg = (param_f32(params, "cleanup_foreground", 20.0) / 100.0).clamp(0.0, 0.49);
    let clean_bg = (param_f32(params, "cleanup_background", 20.0) / 100.0).clamp(0.0, 0.49);
    let invert = param_bool(params, "invert", false);
    let blend_orig = (param_f32(params, "blend_with_original", 0.0) / 100.0).clamp(0.0, 1.0);

    let w = input.width as usize;
    let h = input.height as usize;
    let mut alpha = vec![0.0_f32; w * h];

    for i in 0..(w * h) {
        let p = i * 4;
        let dfg = ((input.data[p] - fg_col[0]).powi(2)
            + (input.data[p + 1] - fg_col[1]).powi(2)
            + (input.data[p + 2] - fg_col[2]).powi(2))
        .sqrt();
        let dbg = ((input.data[p] - bg_col[0]).powi(2)
            + (input.data[p + 1] - bg_col[1]).powi(2)
            + (input.data[p + 2] - bg_col[2]).powi(2))
        .sqrt();
        let raw = dbg / (dfg + dbg).max(1e-5);
        let lo = (thresh - 0.5 + clean_bg).clamp(0.0, 0.95);
        let hi = (thresh + 0.5 - clean_fg).clamp(lo + 0.02, 1.0);
        let mut m = ((raw - lo) / (hi - lo)).clamp(0.0, 1.0);
        if invert {
            m = 1.0 - m;
        }
        alpha[i] = m;
    }

    if edge_thin.abs() >= 0.5 {
        alpha = morph_alpha(&alpha, w, h, edge_thin.abs().round() as i32, edge_thin < 0.0);
    }
    if edge_feather > 0.2 {
        alpha = blur_alpha(&alpha, w, h, edge_feather);
    }

    let mut out = input.clone();
    for (i, &m) in alpha.iter().enumerate() {
        let p = i * 4;
        let keyed_a = (input.data[p + 3] * m).clamp(0.0, 1.0);
        out.data[p + 3] = keyed_a * (1.0 - blend_orig) + input.data[p + 3] * blend_orig;
    }
    out
}

fn apply_key_cleaner(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let radius = param_f32(params, "additional_edge_radius", 10.0).clamp(0.0, 24.0);
    let strength = (param_f32(params, "strength", 50.0) / 100.0).clamp(0.0, 1.0);
    let reduce_chatter = param_bool(params, "reduce_chatter", false);
    let contrast = (param_f32(params, "alpha_contrast", 20.0) / 100.0).clamp(0.0, 0.95);

    let w = input.width as usize;
    let h = input.height as usize;
    let orig: Vec<f32> = input.data.chunks_exact(4).map(|p| p[3].clamp(0.0, 1.0)).collect();
    let soft = blur_alpha(&orig, w, h, (radius * 0.35).max(1.0));
    let slope = 1.0 / (1.0 - contrast);

    let mut cleaned = vec![0.0_f32; w * h];
    for i in 0..(w * h) {
        let a = orig[i];
        // Edge-band factor peaks at alpha == 0.5
        let edge_band = (4.0 * soft[i] * (1.0 - soft[i])).clamp(0.0, 1.0);
        let recovered = a * (1.0 - strength * edge_band) + soft[i] * (strength * edge_band);
        let mut c = ((recovered - 0.5) * slope + 0.5).clamp(0.0, 1.0);
        if reduce_chatter && c < 0.05 {
            c = 0.0;
        } else if reduce_chatter && c > 0.95 {
            c = 1.0;
        }
        cleaned[i] = c;
    }

    let mut out = input.clone();
    for (i, &a) in cleaned.iter().enumerate() {
        out.data[i * 4 + 3] = a;
    }
    out
}

fn apply_line_removal(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let p_a = param_vec2(params, "point_a", [0.2, 0.5]);
    let p_b = param_vec2(params, "point_b", [0.8, 0.5]);
    let thickness = param_f32(params, "thickness", 4.0).max(0.5);
    let slope = param_f32(params, "slope", 0.0) / 100.0;
    let mode = param_i32(params, "removal_mode", 0);
    let feather = param_f32(params, "feather", 1.5).max(0.1);
    let blend = (param_f32(params, "blend", 100.0) / 100.0).clamp(0.0, 1.0);

    let w = input.width as f32;
    let h = input.height as f32;
    let ax = if p_a[0] <= 1.5 && p_a[1] <= 1.5 { p_a[0] * w } else { p_a[0] };
    let ay = if p_a[0] <= 1.5 && p_a[1] <= 1.5 { p_a[1] * h } else { p_a[1] };
    let bx = if p_b[0] <= 1.5 && p_b[1] <= 1.5 { p_b[0] * w } else { p_b[0] };
    let by = if p_b[0] <= 1.5 && p_b[1] <= 1.5 { p_b[1] * h } else { p_b[1] };

    let abx = bx - ax;
    let aby = by - ay;
    let len2 = (abx * abx + aby * aby).max(1e-4);
    let len = len2.sqrt();
    let nx = -aby / len;
    let ny = abx / len;

    let mut out = input.clone();
    for y in 0..input.height {
        for x in 0..input.width {
            let px = x as f32 - ax;
            let py = y as f32 - ay;
            let t = (px * abx + py * aby) / len2;
            if !(0.0..=1.0).contains(&t) {
                continue;
            }
            let signed_d = px * nx + py * ny;
            let local_half = (thickness * (1.0 + slope * (t - 0.5))).max(0.5) * 0.5;
            let dist = signed_d.abs();
            if dist > local_half + feather {
                continue;
            }
            let mask = (1.0 - ((dist - local_half).max(0.0) / feather)).clamp(0.0, 1.0) * blend;
            let offset = local_half + feather + 1.5;
            let side_pos = input.sample_bilinear_clamped(x as f32 + nx * (offset - signed_d), y as f32 + ny * (offset - signed_d));
            let side_neg = input.sample_bilinear_clamped(x as f32 - nx * (offset + signed_d), y as f32 - ny * (offset + signed_d));
            let fill = match mode {
                1 => side_pos,
                2 => if signed_d >= 0.0 { side_pos } else { side_neg },
                _ => {
                    let frac = ((signed_d + offset) / (2.0 * offset)).clamp(0.0, 1.0);
                    [
                        side_neg[0] * (1.0 - frac) + side_pos[0] * frac,
                        side_neg[1] * (1.0 - frac) + side_pos[1] * frac,
                        side_neg[2] * (1.0 - frac) + side_pos[2] * frac,
                        side_neg[3] * (1.0 - frac) + side_pos[3] * frac,
                    ]
                }
            };
            let orig = input.get_pixel(x as i32, y as i32);
            out.set_pixel(
                x,
                y,
                [
                    orig[0] * (1.0 - mask) + fill[0] * mask,
                    orig[1] * (1.0 - mask) + fill[1] * mask,
                    orig[2] * (1.0 - mask) + fill[2] * mask,
                    orig[3] * (1.0 - mask) + fill[3] * mask,
                ],
            );
        }
    }
    out
}

fn rgb_hue(r: f32, g: f32, b: f32) -> f32 {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d <= 1e-6 {
        return 0.0;
    }
    let h = if (max - r).abs() <= 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0).rem_euclid(1.0)
}

fn apply_linear_color_key(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let view = param_i32(params, "view", 0);
    let key = param_color(params, "key_color", [0.0, 0.7, 0.2, 1.0]);
    let match_mode = param_i32(params, "match_colors", 0);
    let tol = (param_f32(params, "matching_tolerance", 15.0) / 100.0).clamp(0.0, 1.0);
    let soft = (param_f32(params, "matching_softness", 10.0) / 100.0).max(0.005);
    let keep_only = param_i32(params, "key_operation", 0) == 1;

    let key_h = rgb_hue(key[0], key[1], key[2]);
    let key_u = -0.14713 * key[0] - 0.28886 * key[1] + 0.436 * key[2];
    let key_v = 0.615 * key[0] - 0.51499 * key[1] - 0.10001 * key[2];

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let dist = match match_mode {
            1 => {
                let h = rgb_hue(px[0], px[1], px[2]);
                let dh = (h - key_h).abs();
                dh.min(1.0 - dh) * 2.0
            }
            2 => {
                let u = -0.14713 * px[0] - 0.28886 * px[1] + 0.436 * px[2];
                let v = 0.615 * px[0] - 0.51499 * px[1] - 0.10001 * px[2];
                ((u - key_u).powi(2) + (v - key_v).powi(2)).sqrt() * 1.4
            }
            _ => ((px[0] - key[0]).powi(2) + (px[1] - key[1]).powi(2) + (px[2] - key[2]).powi(2)).sqrt() / 1.732_050_8,
        };
        let mut m = ((dist - tol) / soft).clamp(0.0, 1.0);
        if keep_only {
            m = 1.0 - m;
        }
        match view {
            1 => px.copy_from_slice(&[m, m, m, 1.0]),
            2 => {}
            _ => px[3] = (px[3] * m).clamp(0.0, 1.0),
        }
    }
    out
}

fn apply_keylight(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let view = param_i32(params, "view", 0);
    let screen = param_color(params, "screen_color", [0.0, 0.7, 0.2, 1.0]);
    let gain = (param_f32(params, "screen_gain", 100.0) / 100.0).max(0.0);
    let balance = (param_f32(params, "screen_balance", 50.0) / 100.0).clamp(0.0, 1.0);
    let clip_black = (param_f32(params, "clip_black", 0.0) / 100.0).clamp(0.0, 0.99);
    let clip_white = (param_f32(params, "clip_white", 100.0) / 100.0).clamp(clip_black + 0.005, 1.0);
    let grow_shrink = param_f32(params, "screen_grow_shrink", 0.0);
    let softness = param_f32(params, "screen_softness", 0.0).max(0.0);
    let replace_method = param_i32(params, "replace_method", 1);
    let replace_color = param_color(params, "replace_color", [0.5, 0.5, 0.5, 1.0]);
    let despill_str = (param_f32(params, "despill_strength", 100.0) / 100.0).clamp(0.0, 1.0);

    if view == 4 {
        return input.clone();
    }

    let primary = dominant_channel(screen);
    let (ca, cb) = match primary {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let screen_ref = (screen[primary] - (screen[ca] * balance + screen[cb] * (1.0 - balance))).max(0.05);

    let w = input.width as usize;
    let h = input.height as usize;
    let mut matte = vec![0.0_f32; w * h];

    for i in 0..(w * h) {
        let p = i * 4;
        let px = [input.data[p], input.data[p + 1], input.data[p + 2], input.data[p + 3]];
        let other = px[ca] * balance + px[cb] * (1.0 - balance);
        let screen_presence = ((px[primary] - other) / screen_ref) * gain;
        let raw_a = (1.0 - screen_presence).clamp(0.0, 1.0);
        matte[i] = ((raw_a - clip_black) / (clip_white - clip_black)).clamp(0.0, 1.0);
    }

    if grow_shrink.abs() >= 0.5 {
        matte = morph_alpha(&matte, w, h, grow_shrink.abs().round() as i32, grow_shrink > 0.0);
    }
    if softness > 0.2 {
        matte = blur_alpha(&matte, w, h, softness);
    }

    let mut out = input.clone();
    for (i, &m) in matte.iter().enumerate() {
        let p = i * 4;
        let src = [input.data[p], input.data[p + 1], input.data[p + 2], input.data[p + 3]];
        match view {
            1 => {
                out.data[p] = m;
                out.data[p + 1] = m;
                out.data[p + 2] = m;
                out.data[p + 3] = 1.0;
            }
            3 => {
                // Status view: pure black = transparent, pure white = opaque, grey = partial
                let status = if m <= 0.01 { 0.0 } else if m >= 0.99 { 1.0 } else { 0.5 };
                out.data[p] = status;
                out.data[p + 1] = status;
                out.data[p + 2] = status;
                out.data[p + 3] = 1.0;
            }
            _ => {
                let mut res = if view == 2 {
                    src
                } else {
                    despill_pixel(src, primary, balance, despill_str, 0.9)
                };
                if view == 0 && (replace_method == 1 || replace_method == 2) {
                    let spill_amt = (src[primary] - res[primary]).max(0.0);
                    let t = (spill_amt * if replace_method == 2 { 1.0 } else { 0.5 }).clamp(0.0, 1.0);
                    res[0] = res[0] * (1.0 - t) + replace_color[0] * t;
                    res[1] = res[1] * (1.0 - t) + replace_color[1] * t;
                    res[2] = res[2] * (1.0 - t) + replace_color[2] * t;
                }
                res[3] = (src[3] * m).clamp(0.0, 1.0);
                out.data[p] = res[0];
                out.data[p + 1] = res[1];
                out.data[p + 2] = res[2];
                out.data[p + 3] = res[3];
            }
        }
    }
    out
}

fn apply_screen_key(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let screen = param_color(params, "screen_color", [0.0, 0.7, 0.2, 1.0]);
    let strength = (param_f32(params, "screen_strength", 100.0) / 100.0).max(0.0);
    let balance = (param_f32(params, "balance", 50.0) / 100.0).clamp(0.0, 1.0);
    let clip_b = (param_f32(params, "clip_black", 5.0) / 100.0).clamp(0.0, 0.99);
    let clip_w = (param_f32(params, "clip_white", 95.0) / 100.0).clamp(clip_b + 0.01, 1.0);
    let despill = (param_f32(params, "despill_strength", 80.0) / 100.0).clamp(0.0, 1.0);
    let feather = param_f32(params, "edge_feather", 0.0).max(0.0);
    let invert = param_bool(params, "invert", false);
    let view = param_i32(params, "view", 0);

    let primary = dominant_channel(screen);
    let (ca, cb) = match primary {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let screen_ref = (screen[primary] - (screen[ca] * balance + screen[cb] * (1.0 - balance))).max(0.05);

    let w = input.width as usize;
    let h = input.height as usize;
    let mut matte = vec![0.0_f32; w * h];
    for i in 0..(w * h) {
        let p = i * 4;
        let other = input.data[p + ca] * balance + input.data[p + cb] * (1.0 - balance);
        let raw = (1.0 - ((input.data[p + primary] - other) / screen_ref) * strength).clamp(0.0, 1.0);
        let mut m = ((raw - clip_b) / (clip_w - clip_b)).clamp(0.0, 1.0);
        if invert {
            m = 1.0 - m;
        }
        matte[i] = m;
    }
    if feather > 0.2 {
        matte = blur_alpha(&matte, w, h, feather);
    }

    let mut out = input.clone();
    for (i, &m) in matte.iter().enumerate() {
        let p = i * 4;
        if view == 1 {
            out.data[p] = m;
            out.data[p + 1] = m;
            out.data[p + 2] = m;
            out.data[p + 3] = 1.0;
        } else {
            let src = [input.data[p], input.data[p + 1], input.data[p + 2], input.data[p + 3]];
            let mut res = despill_pixel(src, primary, balance, despill, 0.85);
            res[3] = (src[3] * m).clamp(0.0, 1.0);
            out.data[p] = res[0];
            out.data[p + 1] = res[1];
            out.data[p + 2] = res[2];
            out.data[p + 3] = res[3];
        }
    }
    out
}

fn apply_unmult(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let mode = param_i32(params, "mode", 0);
    let thresh = param_f32(params, "threshold", 0.0).clamp(0.0, 0.99);
    let soft = param_f32(params, "softness", 0.0).max(0.0);
    let gamma = param_f32(params, "gamma", 1.0).clamp(0.1, 5.0);
    let unpremult = param_bool(params, "unpremultiply_rgb", true);
    let invert = param_bool(params, "invert", false);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let base = if mode == 1 {
            luma([px[0], px[1], px[2], 1.0])
        } else {
            px[0].max(px[1]).max(px[2])
        };
        let span = (1.0 - thresh).max(1e-4);
        let mut a = if soft > 1e-4 {
            ((base - thresh) / soft.min(span)).clamp(0.0, 1.0)
        } else {
            ((base - thresh) / span).clamp(0.0, 1.0)
        };
        a = a.powf(1.0 / gamma);
        if unpremult && a > 1e-4 {
            let inv = 1.0 / a;
            px[0] *= inv;
            px[1] *= inv;
            px[2] *= inv;
        }
        if invert {
            a = 1.0 - a;
        }
        px[3] = (px[3] * a).clamp(0.0, 1.0);
    }
    out
}
