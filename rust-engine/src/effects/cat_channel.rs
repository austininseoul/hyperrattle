//! Channel effects (13 built-in 32-bit float HDR channel/matte/composite effects: `ec.channel.*`).

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::effects::types::{
    EffectContext, EffectParamSpec, EffectSpec, param_bool, param_color, param_f32, param_i32,
};
use crate::model::{ImageF32, PropValue};

const CAT: &str = "Channel";

fn make_spec(id: &str, name: &str, params: Vec<EffectParamSpec>) -> EffectSpec {
    EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: CAT.to_string(),
        ae_supports_gpu: true,
        gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated(id),
        supports_32bpc: true,
        is_audio: false,
        params,
    }
}

/// Returns all 13 Channel effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    let chan_opts = &[
        "Red", "Green", "Blue", "Alpha", "Luminance", "Full", "Off",
        "Inverted Red", "Inverted Green", "Inverted Blue", "Inverted Alpha",
    ];
    let blend_opts = &[
        "Normal", "Multiply", "Screen", "Overlay", "Add", "Subtract", "Difference", "Darken", "Lighten",
    ];
    vec![
        make_spec(
            "ec.channel.arithmetic",
            "Arithmetic",
            vec![
                EffectParamSpec::popup(
                    "operator",
                    "Operator",
                    0,
                    &["Add", "Subtract", "Multiply", "Difference", "Min", "Max", "Screen", "Block Above", "Block Below", "Slice"],
                ),
                EffectParamSpec::slider("red_value", "Red Value", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("green_value", "Green Value", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("blue_value", "Blue Value", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::checkbox("clip_result", "Clip Result Values", false),
            ],
        ),
        make_spec(
            "ec.channel.blend",
            "Blend",
            vec![
                EffectParamSpec::layer_ref("blend_with_layer", "Blend With Layer"),
                EffectParamSpec::popup("mode", "Mode", 0, &["Crossfade", "Color Only", "Tint Only", "Darken Only", "Lighten Only"]),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("if_sizes_differ", "If Layer Sizes Differ", 0, &["Stretch to Fit", "Center"]),
            ],
        ),
        make_spec(
            "ec.channel.calculations",
            "Calculations",
            vec![
                EffectParamSpec::popup("input_channel", "Input Channel", 0, &["RGB", "Red", "Green", "Blue", "Alpha", "Gray"]),
                EffectParamSpec::checkbox("input_invert", "Input Invert", false),
                EffectParamSpec::layer_ref("second_layer", "Second Layer"),
                EffectParamSpec::popup("second_channel", "Second Layer Channel", 0, &["RGB", "Red", "Green", "Blue", "Alpha", "Gray"]),
                EffectParamSpec::checkbox("second_invert", "Second Layer Invert", false),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 0, blend_opts),
                EffectParamSpec::slider("second_opacity", "Second Layer Opacity", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("preserve_transparency", "Preserve Transparency", true),
                EffectParamSpec::checkbox("stretch_to_fit", "Stretch Second Layer to Fit", true),
            ],
        ),
        make_spec(
            "ec.channel.combiner",
            "Channel Combiner",
            vec![
                EffectParamSpec::popup(
                    "from",
                    "From",
                    0,
                    &["Max RGB", "Min RGB", "RGB to HLS", "HLS to RGB", "RGB to YUV", "YUV to RGB", "Lightness", "Saturation", "Alpha", "Luminance"],
                ),
                EffectParamSpec::popup("to", "To", 0, &["RGB", "Red", "Green", "Blue", "Alpha", "Lightness Only", "Saturation Only"]),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::checkbox("solid_alpha", "Solid Alpha", false),
                EffectParamSpec::checkbox("use_second_layer", "Use Second Layer", false),
                EffectParamSpec::layer_ref("second_layer", "Second Layer"),
            ],
        ),
        make_spec(
            "ec.channel.compoundarithmetic",
            "Compound Arithmetic",
            vec![
                EffectParamSpec::layer_ref("second_source_layer", "Second Source Layer"),
                EffectParamSpec::popup(
                    "operator",
                    "Operator",
                    0,
                    &["Add", "Subtract", "Multiply", "Screen", "Difference", "Minimum", "Maximum", "Divide", "Copy"],
                ),
                EffectParamSpec::popup("operate_on_channels", "Operate On Channels", 1, &["ARGB", "RGB", "Red", "Green", "Blue", "Alpha"]),
                EffectParamSpec::popup("overflow_behavior", "Overflow Behavior", 0, &["Unclamped (HDR)", "Clip", "Wrap"]),
                EffectParamSpec::checkbox("stretch_second_source", "Stretch Second Source to Fit", true),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.channel.invert",
            "Invert",
            vec![
                EffectParamSpec::popup(
                    "channel",
                    "Channel",
                    0,
                    &["RGB", "Red", "Green", "Blue", "HLS", "Hue", "Lightness", "Saturation", "YIQ", "Y", "I", "Q", "Alpha"],
                ),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.channel.minimax",
            "Minimax",
            vec![
                EffectParamSpec::popup("operation", "Operation", 0, &["Maximum", "Minimum", "Minimum then Maximum", "Maximum then Minimum"]),
                EffectParamSpec::slider("radius", "Radius", 2.0, 0.0, 100.0, "px"),
                EffectParamSpec::popup("channel", "Channel", 0, &["Color", "Alpha", "Color & Alpha", "Alpha & Color"]),
                EffectParamSpec::popup("direction", "Direction", 0, &["Horizontal & Vertical", "Horizontal", "Vertical"]),
                EffectParamSpec::checkbox("preserve_hdr", "Preserve HDR", true),
            ],
        ),
        make_spec(
            "ec.channel.removecolormatting",
            "Remove Color Matting",
            vec![
                EffectParamSpec::color("background_color", "Background Color", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::slider("blend", "Blend", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.channel.setchannels",
            "Set Channels",
            vec![
                EffectParamSpec::layer_ref("source_layer_1", "Source Layer 1"),
                EffectParamSpec::popup("set_red_to", "Set Red To Source 1's", 0, chan_opts),
                EffectParamSpec::layer_ref("source_layer_2", "Source Layer 2"),
                EffectParamSpec::popup("set_green_to", "Set Green To Source 2's", 1, chan_opts),
                EffectParamSpec::layer_ref("source_layer_3", "Source Layer 3"),
                EffectParamSpec::popup("set_blue_to", "Set Blue To Source 3's", 2, chan_opts),
                EffectParamSpec::layer_ref("source_layer_4", "Source Layer 4"),
                EffectParamSpec::popup("set_alpha_to", "Set Alpha To Source 4's", 3, chan_opts),
                EffectParamSpec::checkbox("stretch_to_fit", "If Layer Sizes Differ: Stretch", true),
            ],
        ),
        make_spec(
            "ec.channel.setmatte",
            "Set Matte",
            vec![
                EffectParamSpec::layer_ref("take_matte_from_layer", "Take Matte From Layer"),
                EffectParamSpec::popup(
                    "use_for_matte",
                    "Use For Matte",
                    0,
                    &["Alpha", "Luminance", "Red", "Green", "Blue", "Hue", "Lightness", "Saturation", "Full", "Off"],
                ),
                EffectParamSpec::checkbox("invert_matte", "Invert Matte", false),
                EffectParamSpec::checkbox("stretch_matte_to_fit", "Stretch Matte to Fit", true),
                EffectParamSpec::checkbox("composite_with_original", "Composite Matte with Original", true),
                EffectParamSpec::checkbox("premultiply_matte", "Premultiply Matte Layer", false),
            ],
        ),
        make_spec(
            "ec.channel.shiftchannels",
            "Shift Channels",
            vec![
                EffectParamSpec::popup("take_alpha_from", "Take Alpha From", 3, &["Red", "Green", "Blue", "Alpha", "Luminance", "Full On", "Full Off"]),
                EffectParamSpec::popup("take_red_from", "Take Red From", 0, &["Red", "Green", "Blue", "Alpha", "Luminance", "Full On", "Full Off"]),
                EffectParamSpec::popup("take_green_from", "Take Green From", 1, &["Red", "Green", "Blue", "Alpha", "Luminance", "Full On", "Full Off"]),
                EffectParamSpec::popup("take_blue_from", "Take Blue From", 2, &["Red", "Green", "Blue", "Alpha", "Luminance", "Full On", "Full Off"]),
            ],
        ),
        make_spec(
            "ec.channel.solidcomposite",
            "Solid Composite",
            vec![
                EffectParamSpec::slider("source_opacity", "Source Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("color", "Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 0, blend_opts),
            ],
        ),
        make_spec(
            "ec.channel.cccomposite",
            "Source Composite",
            vec![
                EffectParamSpec::popup(
                    "composite_original",
                    "Composite Original",
                    0,
                    &["In Front", "Behind", "Multiply", "Screen", "Add", "Overlay", "Stencil Alpha", "Silhouette Alpha"],
                ),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("rgb_only", "RGB Only", false),
                EffectParamSpec::checkbox("invert", "Invert", false),
            ],
        ),
    ]
}

/// Applies one of the 13 Channel effects in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() {
        return match effect_id {
            "ec.channel.arithmetic"
            | "ec.channel.blend"
            | "ec.channel.calculations"
            | "ec.channel.combiner"
            | "ec.channel.compoundarithmetic"
            | "ec.channel.invert"
            | "ec.channel.minimax"
            | "ec.channel.removecolormatting"
            | "ec.channel.setchannels"
            | "ec.channel.setmatte"
            | "ec.channel.shiftchannels"
            | "ec.channel.solidcomposite"
            | "ec.channel.cccomposite" => Some(input.clone()),
            _ => None,
        };
    }

    match effect_id {
        "ec.channel.arithmetic" => Some(apply_arithmetic(params, input)),
        "ec.channel.blend" => Some(apply_blend(params, input, ctx)),
        "ec.channel.calculations" => Some(apply_calculations(params, input, ctx)),
        "ec.channel.combiner" => Some(apply_combiner(params, input, ctx)),
        "ec.channel.compoundarithmetic" => Some(apply_compound_arithmetic(params, input, ctx)),
        "ec.channel.invert" => Some(apply_invert(params, input)),
        "ec.channel.minimax" => Some(apply_minimax(params, input)),
        "ec.channel.removecolormatting" => Some(apply_remove_color_matting(params, input)),
        "ec.channel.setchannels" => Some(apply_set_channels(params, input, ctx)),
        "ec.channel.setmatte" => Some(apply_set_matte(params, input, ctx)),
        "ec.channel.shiftchannels" => Some(apply_shift_channels(params, input)),
        "ec.channel.solidcomposite" => Some(apply_solid_composite(params, input)),
        "ec.channel.cccomposite" => Some(apply_source_composite(params, input, ctx)),
        _ => None,
    }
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
    if d <= 1e-6 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 { d / (2.0 - max - min).max(1e-6) } else { d / (max + min).max(1e-6) };
    let mut h = if (max - r).abs() <= 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    [h.rem_euclid(1.0), s.clamp(0.0, 1.0), l]
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> f32 {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue2rgb(h + 1.0 / 3.0), hue2rgb(h), hue2rgb(h - 1.0 / 3.0)]
}

fn sample_aux(
    params: &HashMap<String, PropValue>,
    key: &str,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
    stretch: bool,
    x: u32,
    y: u32,
) -> [f32; 4] {
    if let Some(uid) = params.get(key).and_then(|v| v.as_layer_ref())
        && let Some(aux) = ctx.aux_layers.get(&uid)
        && !aux.is_empty()
    {
        if stretch {
            let sx = (x as f32 + 0.5) * (aux.width as f32 / input.width.max(1) as f32) - 0.5;
            let sy = (y as f32 + 0.5) * (aux.height as f32 / input.height.max(1) as f32) - 0.5;
            return aux.sample_bilinear_clamped(sx, sy);
        }
        let ox = (input.width as i32 - aux.width as i32) / 2;
        let oy = (input.height as i32 - aux.height as i32) / 2;
        return aux.get_pixel(x as i32 - ox, y as i32 - oy);
    }
    input.get_pixel(x as i32, y as i32)
}

#[inline]
fn blend_channel(base: f32, top: f32, mode: i32) -> f32 {
    match mode {
        1 => base * top,
        2 => 1.0 - (1.0 - base) * (1.0 - top),
        3 => if base < 0.5 { 2.0 * base * top } else { 1.0 - 2.0 * (1.0 - base) * (1.0 - top) },
        4 => base + top,
        5 => base - top,
        6 => (base - top).abs(),
        7 => base.min(top),
        8 => base.max(top),
        _ => top,
    }
}

fn apply_arithmetic(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let op = param_i32(params, "operator", 0);
    let rv = param_f32(params, "red_value", 0.0) / 255.0;
    let gv = param_f32(params, "green_value", 0.0) / 255.0;
    let bv = param_f32(params, "blue_value", 0.0) / 255.0;
    let clip = param_bool(params, "clip_result", false);
    let vals = [rv, gv, bv];

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        for c in 0..3 {
            let a = px[c];
            let b = vals[c];
            let mut r = match op {
                0 => a + b,
                1 => a - b,
                2 => a * b,
                3 => (a - b).abs(),
                4 => a.min(b),
                5 => a.max(b),
                6 => 1.0 - (1.0 - a) * (1.0 - b),
                7 => if a > b { b } else { a },
                8 => if a < b { b } else { a },
                _ => if a >= b { 1.0 } else { 0.0 },
            };
            if clip {
                r = r.clamp(0.0, 1.0);
            }
            px[c] = r;
        }
    }
    out
}

fn apply_blend(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let mode = param_i32(params, "mode", 0);
    let orig_amt = (param_f32(params, "blend_with_original", 50.0) / 100.0).clamp(0.0, 1.0);
    let stretch = param_i32(params, "if_sizes_differ", 0) == 0;
    let t = 1.0 - orig_amt;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let a = input.get_pixel(x as i32, y as i32);
            let b = sample_aux(params, "blend_with_layer", input, ctx, stretch, x, y);
            let blended = match mode {
                1 => {
                    let ha = rgb_to_hsl(a[0], a[1], a[2]);
                    let hb = rgb_to_hsl(b[0], b[1], b[2]);
                    let rgb = hsl_to_rgb(hb[0], hb[1], ha[2]);
                    [rgb[0], rgb[1], rgb[2], a[3]]
                }
                2 => {
                    let ha = rgb_to_hsl(a[0], a[1], a[2]);
                    let hb = rgb_to_hsl(b[0], b[1], b[2]);
                    let rgb = hsl_to_rgb(hb[0], ha[1], ha[2]);
                    [rgb[0], rgb[1], rgb[2], a[3]]
                }
                3 => [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2]), a[3].max(b[3])],
                4 => [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2]), a[3].max(b[3])],
                _ => b,
            };
            out.set_pixel(
                x,
                y,
                [
                    a[0] * orig_amt + blended[0] * t,
                    a[1] * orig_amt + blended[1] * t,
                    a[2] * orig_amt + blended[2] * t,
                    a[3] * orig_amt + blended[3] * t,
                ],
            );
        }
    }
    out
}

fn extract_calc_rgb(px: [f32; 4], ch: i32, inv: bool) -> [f32; 4] {
    let mut rgb = match ch {
        1 => [px[0], px[0], px[0]],
        2 => [px[1], px[1], px[1]],
        3 => [px[2], px[2], px[2]],
        4 => [px[3], px[3], px[3]],
        5 => {
            let y = luma(px);
            [y, y, y]
        }
        _ => [px[0], px[1], px[2]],
    };
    if inv {
        rgb = [1.0 - rgb[0], 1.0 - rgb[1], 1.0 - rgb[2]];
    }
    [rgb[0], rgb[1], rgb[2], px[3]]
}

fn apply_calculations(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let in_ch = param_i32(params, "input_channel", 0);
    let in_inv = param_bool(params, "input_invert", false);
    let sec_ch = param_i32(params, "second_channel", 0);
    let sec_inv = param_bool(params, "second_invert", false);
    let mode = param_i32(params, "blending_mode", 0);
    let sec_op = (param_f32(params, "second_opacity", 50.0) / 100.0).clamp(0.0, 1.0);
    let preserve_t = param_bool(params, "preserve_transparency", true);
    let stretch = param_bool(params, "stretch_to_fit", true);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let a_raw = input.get_pixel(x as i32, y as i32);
            let b_raw = sample_aux(params, "second_layer", input, ctx, stretch, x, y);
            let a = extract_calc_rgb(a_raw, in_ch, in_inv);
            let b = extract_calc_rgb(b_raw, sec_ch, sec_inv);
            let t = sec_op * b[3].clamp(0.0, 1.0);
            let r = a[0] * (1.0 - t) + blend_channel(a[0], b[0], mode) * t;
            let g = a[1] * (1.0 - t) + blend_channel(a[1], b[1], mode) * t;
            let bl = a[2] * (1.0 - t) + blend_channel(a[2], b[2], mode) * t;
            let alpha = if preserve_t { a[3] } else { (a[3] + t * (1.0 - a[3])).clamp(0.0, 1.0) };
            out.set_pixel(x, y, [r, g, bl, alpha]);
        }
    }
    out
}

fn apply_combiner(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let from = param_i32(params, "from", 0);
    let to = param_i32(params, "to", 0);
    let invert = param_bool(params, "invert", false);
    let solid_alpha = param_bool(params, "solid_alpha", false);
    let use_second = param_bool(params, "use_second_layer", false);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let dst = input.get_pixel(x as i32, y as i32);
            let src = if use_second {
                sample_aux(params, "second_layer", input, ctx, true, x, y)
            } else {
                dst
            };
            let mut v = match from {
                0 => {
                    let m = src[0].max(src[1]).max(src[2]);
                    [m, m, m]
                }
                1 => {
                    let m = src[0].min(src[1]).min(src[2]);
                    [m, m, m]
                }
                2 => {
                    let hls = rgb_to_hsl(src[0], src[1], src[2]);
                    [hls[0], hls[2], hls[1]] // H, L, S
                }
                3 => hsl_to_rgb(src[0], src[2], src[1]),
                4 => {
                    let y_v = 0.299 * src[0] + 0.587 * src[1] + 0.114 * src[2];
                    let u_v = -0.14713 * src[0] - 0.28886 * src[1] + 0.436 * src[2] + 0.5;
                    let v_v = 0.615 * src[0] - 0.51499 * src[1] - 0.10001 * src[2] + 0.5;
                    [y_v, u_v, v_v]
                }
                5 => {
                    let y_v = src[0];
                    let u_v = src[1] - 0.5;
                    let v_v = src[2] - 0.5;
                    [
                        y_v + 1.13983 * v_v,
                        y_v - 0.39465 * u_v - 0.58060 * v_v,
                        y_v + 2.03211 * u_v,
                    ]
                }
                6 => {
                    let l = rgb_to_hsl(src[0], src[1], src[2])[2];
                    [l, l, l]
                }
                7 => {
                    let s = rgb_to_hsl(src[0], src[1], src[2])[1];
                    [s, s, s]
                }
                8 => [src[3], src[3], src[3]],
                _ => {
                    let lum = luma(src);
                    [lum, lum, lum]
                }
            };
            if invert {
                v = [1.0 - v[0], 1.0 - v[1], 1.0 - v[2]];
            }
            let mut px = dst;
            match to {
                0 => {
                    px[0] = v[0];
                    px[1] = v[1];
                    px[2] = v[2];
                }
                1 => px[0] = v[0],
                2 => px[1] = v[1],
                3 => px[2] = v[2],
                4 => px[3] = v[0].clamp(0.0, 1.0),
                5 => {
                    let h = rgb_to_hsl(dst[0], dst[1], dst[2]);
                    let rgb = hsl_to_rgb(h[0], h[1], v[0]);
                    px[0] = rgb[0];
                    px[1] = rgb[1];
                    px[2] = rgb[2];
                }
                _ => {
                    let h = rgb_to_hsl(dst[0], dst[1], dst[2]);
                    let rgb = hsl_to_rgb(h[0], v[0].clamp(0.0, 1.0), h[2]);
                    px[0] = rgb[0];
                    px[1] = rgb[1];
                    px[2] = rgb[2];
                }
            }
            if solid_alpha {
                px[3] = 1.0;
            }
            out.set_pixel(x, y, px);
        }
    }
    out
}

fn apply_compound_arithmetic(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let op = param_i32(params, "operator", 0);
    let ch_mode = param_i32(params, "operate_on_channels", 1);
    let overflow = param_i32(params, "overflow_behavior", 0);
    let stretch = param_bool(params, "stretch_second_source", true);
    let blend_orig = (param_f32(params, "blend_with_original", 0.0) / 100.0).clamp(0.0, 1.0);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let a = input.get_pixel(x as i32, y as i32);
            let b = sample_aux(params, "second_source_layer", input, ctx, stretch, x, y);
            let mut r = a;
            for c in 0..4 {
                let active = match ch_mode {
                    0 => true,
                    1 => c < 3,
                    2 => c == 0,
                    3 => c == 1,
                    4 => c == 2,
                    _ => c == 3,
                };
                if !active {
                    continue;
                }
                let mut val = match op {
                    0 => a[c] + b[c],
                    1 => a[c] - b[c],
                    2 => a[c] * b[c],
                    3 => 1.0 - (1.0 - a[c]) * (1.0 - b[c]),
                    4 => (a[c] - b[c]).abs(),
                    5 => a[c].min(b[c]),
                    6 => a[c].max(b[c]),
                    7 => if b[c].abs() > 1e-5 { a[c] / b[c] } else { a[c] },
                    _ => b[c],
                };
                match overflow {
                    1 => val = val.clamp(0.0, 1.0),
                    2 => val = val.rem_euclid(1.0),
                    _ => {}
                }
                if c == 3 {
                    val = val.clamp(0.0, 1.0);
                }
                r[c] = val * (1.0 - blend_orig) + a[c] * blend_orig;
            }
            out.set_pixel(x, y, r);
        }
    }
    out
}

fn apply_invert(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let ch = param_i32(params, "channel", 0);
    let blend_orig = (param_f32(params, "blend_with_original", 0.0) / 100.0).clamp(0.0, 1.0);
    let t = 1.0 - blend_orig;

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let orig = [px[0], px[1], px[2], px[3]];
        let inv = match ch {
            0 => [1.0 - orig[0], 1.0 - orig[1], 1.0 - orig[2], orig[3]],
            1 => [1.0 - orig[0], orig[1], orig[2], orig[3]],
            2 => [orig[0], 1.0 - orig[1], orig[2], orig[3]],
            3 => [orig[0], orig[1], 1.0 - orig[2], orig[3]],
            4 => {
                let h = rgb_to_hsl(orig[0], orig[1], orig[2]);
                let rgb = hsl_to_rgb((h[0] + 0.5).fract(), 1.0 - h[1], 1.0 - h[2]);
                [rgb[0], rgb[1], rgb[2], orig[3]]
            }
            5 => {
                let h = rgb_to_hsl(orig[0], orig[1], orig[2]);
                let rgb = hsl_to_rgb((h[0] + 0.5).fract(), h[1], h[2]);
                [rgb[0], rgb[1], rgb[2], orig[3]]
            }
            6 => {
                let h = rgb_to_hsl(orig[0], orig[1], orig[2]);
                let rgb = hsl_to_rgb(h[0], h[1], 1.0 - h[2]);
                [rgb[0], rgb[1], rgb[2], orig[3]]
            }
            7 => {
                let h = rgb_to_hsl(orig[0], orig[1], orig[2]);
                let rgb = hsl_to_rgb(h[0], 1.0 - h[1], h[2]);
                [rgb[0], rgb[1], rgb[2], orig[3]]
            }
            8..=11 => {
                let mut y = 0.299 * orig[0] + 0.587 * orig[1] + 0.114 * orig[2];
                let mut i = 0.596 * orig[0] - 0.274 * orig[1] - 0.322 * orig[2];
                let mut q = 0.211 * orig[0] - 0.523 * orig[1] + 0.312 * orig[2];
                match ch {
                    8 => {
                        y = 1.0 - y;
                        i = -i;
                        q = -q;
                    }
                    9 => y = 1.0 - y,
                    10 => i = -i,
                    _ => q = -q,
                }
                [
                    y + 0.956 * i + 0.621 * q,
                    y - 0.272 * i - 0.647 * q,
                    y - 1.106 * i + 1.703 * q,
                    orig[3],
                ]
            }
            _ => [orig[0], orig[1], orig[2], 1.0 - orig[3].clamp(0.0, 1.0)],
        };
        for c in 0..4 {
            px[c] = orig[c] * blend_orig + inv[c] * t;
        }
    }
    out
}

fn morph_image_pass(src: &ImageF32, radius: i32, is_max: bool, dir: i32, do_color: bool, do_alpha: bool) -> ImageF32 {
    if radius <= 0 {
        return src.clone();
    }
    let w = src.width as usize;
    let h = src.height as usize;

    let mut mid = src.clone();
    if dir == 0 || dir == 1 {
        for y in 0..h {
            for x in 0..w {
                let x0 = (x as i32 - radius).max(0) as usize;
                let x1 = (x as i32 + radius).min(w as i32 - 1) as usize;
                let mut best = src.get_pixel(x as i32, y as i32);
                for sx in x0..=x1 {
                    let p = src.get_pixel(sx as i32, y as i32);
                    if do_color {
                        for c in 0..3 {
                            best[c] = if is_max { best[c].max(p[c]) } else { best[c].min(p[c]) };
                        }
                    }
                    if do_alpha {
                        best[3] = if is_max { best[3].max(p[3]) } else { best[3].min(p[3]) };
                    }
                }
                mid.set_pixel(x as u32, y as u32, best);
            }
        }
    }
    if dir == 1 {
        return mid;
    }
    let mut out = mid.clone();
    for y in 0..h {
        let y0 = (y as i32 - radius).max(0) as usize;
        let y1 = (y as i32 + radius).min(h as i32 - 1) as usize;
        for x in 0..w {
            let mut best = mid.get_pixel(x as i32, y as i32);
            for sy in y0..=y1 {
                let p = mid.get_pixel(x as i32, sy as i32);
                if do_color {
                    for c in 0..3 {
                        best[c] = if is_max { best[c].max(p[c]) } else { best[c].min(p[c]) };
                    }
                }
                if do_alpha {
                    best[3] = if is_max { best[3].max(p[3]) } else { best[3].min(p[3]) };
                }
            }
            out.set_pixel(x as u32, y as u32, best);
        }
    }
    out
}

fn apply_minimax(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let op = param_i32(params, "operation", 0);
    let radius = param_f32(params, "radius", 2.0).round().clamp(0.0, 64.0) as i32;
    let ch = param_i32(params, "channel", 0);
    let dir = param_i32(params, "direction", 0);
    let do_color = ch == 0 || ch == 2 || ch == 3;
    let do_alpha = ch == 1 || ch == 2 || ch == 3;

    match op {
        0 => morph_image_pass(input, radius, true, dir, do_color, do_alpha),
        1 => morph_image_pass(input, radius, false, dir, do_color, do_alpha),
        2 => {
            let tmp = morph_image_pass(input, radius, false, dir, do_color, do_alpha);
            morph_image_pass(&tmp, radius, true, dir, do_color, do_alpha)
        }
        _ => {
            let tmp = morph_image_pass(input, radius, true, dir, do_color, do_alpha);
            morph_image_pass(&tmp, radius, false, dir, do_color, do_alpha)
        }
    }
}

fn apply_remove_color_matting(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let bg = param_color(params, "background_color", [0.0, 0.0, 0.0, 1.0]);
    let blend = (param_f32(params, "blend", 100.0) / 100.0).clamp(0.0, 1.0);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let a = px[3].clamp(0.0, 1.0);
        if a > 1e-4 {
            let inv_a = 1.0 / a;
            for c in 0..3 {
                let unmatted = (px[c] - (1.0 - a) * bg[c]) * inv_a;
                px[c] = px[c] * (1.0 - blend) + unmatted * blend;
            }
        } else {
            for c in 0..3 {
                px[c] *= 1.0 - blend;
            }
        }
    }
    out
}

fn pick_channel_value(px: [f32; 4], mode: i32) -> f32 {
    match mode {
        0 => px[0],
        1 => px[1],
        2 => px[2],
        3 => px[3],
        4 => luma(px),
        5 => 1.0,
        6 => 0.0,
        7 => 1.0 - px[0],
        8 => 1.0 - px[1],
        9 => 1.0 - px[2],
        _ => 1.0 - px[3].clamp(0.0, 1.0),
    }
}

fn apply_set_channels(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let r_sel = param_i32(params, "set_red_to", 0);
    let g_sel = param_i32(params, "set_green_to", 1);
    let b_sel = param_i32(params, "set_blue_to", 2);
    let a_sel = param_i32(params, "set_alpha_to", 3);
    let stretch = param_bool(params, "stretch_to_fit", true);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let s1 = sample_aux(params, "source_layer_1", input, ctx, stretch, x, y);
            let s2 = sample_aux(params, "source_layer_2", input, ctx, stretch, x, y);
            let s3 = sample_aux(params, "source_layer_3", input, ctx, stretch, x, y);
            let s4 = sample_aux(params, "source_layer_4", input, ctx, stretch, x, y);
            out.set_pixel(
                x,
                y,
                [
                    pick_channel_value(s1, r_sel),
                    pick_channel_value(s2, g_sel),
                    pick_channel_value(s3, b_sel),
                    pick_channel_value(s4, a_sel).clamp(0.0, 1.0),
                ],
            );
        }
    }
    out
}

fn apply_set_matte(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let use_for = param_i32(params, "use_for_matte", 0);
    let invert = param_bool(params, "invert_matte", false);
    let stretch = param_bool(params, "stretch_matte_to_fit", true);
    let composite_orig = param_bool(params, "composite_with_original", true);
    let premult = param_bool(params, "premultiply_matte", false);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let src = input.get_pixel(x as i32, y as i32);
            let mut mpx = sample_aux(params, "take_matte_from_layer", input, ctx, stretch, x, y);
            if premult {
                let ma = mpx[3].clamp(0.0, 1.0);
                mpx[0] *= ma;
                mpx[1] *= ma;
                mpx[2] *= ma;
            }
            let mut m = match use_for {
                0 => mpx[3],
                1 => luma(mpx),
                2 => mpx[0],
                3 => mpx[1],
                4 => mpx[2],
                5 => rgb_to_hsl(mpx[0], mpx[1], mpx[2])[0],
                6 => rgb_to_hsl(mpx[0], mpx[1], mpx[2])[2],
                7 => rgb_to_hsl(mpx[0], mpx[1], mpx[2])[1],
                8 => 1.0,
                _ => 0.0,
            }
            .clamp(0.0, 1.0);
            if invert {
                m = 1.0 - m;
            }
            let alpha = if composite_orig { (src[3] * m).clamp(0.0, 1.0) } else { m };
            out.set_pixel(x, y, [src[0], src[1], src[2], alpha]);
        }
    }
    out
}

fn apply_shift_channels(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let a_sel = param_i32(params, "take_alpha_from", 3);
    let r_sel = param_i32(params, "take_red_from", 0);
    let g_sel = param_i32(params, "take_green_from", 1);
    let b_sel = param_i32(params, "take_blue_from", 2);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let src = [px[0], px[1], px[2], px[3]];
        px[0] = pick_channel_value(src, r_sel);
        px[1] = pick_channel_value(src, g_sel);
        px[2] = pick_channel_value(src, b_sel);
        px[3] = pick_channel_value(src, a_sel).clamp(0.0, 1.0);
    }
    out
}

fn apply_solid_composite(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let src_op = (param_f32(params, "source_opacity", 100.0) / 100.0).clamp(0.0, 1.0);
    let solid = param_color(params, "color", [1.0, 1.0, 1.0, 1.0]);
    let solid_op = (param_f32(params, "opacity", 100.0) / 100.0).clamp(0.0, 1.0);
    let mode = param_i32(params, "blending_mode", 0);

    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let sa = (px[3] * src_op).clamp(0.0, 1.0);
        let da = (solid[3] * solid_op).clamp(0.0, 1.0);
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 1e-6 {
            px.copy_from_slice(&[0.0; 4]);
        } else {
            let inv = 1.0 / out_a;
            for c in 0..3 {
                let blended = blend_channel(solid[c], px[c], mode);
                px[c] = (blended * sa + solid[c] * da * (1.0 - sa)) * inv;
            }
            px[3] = out_a;
        }
    }
    out
}

fn apply_source_composite(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let mode = param_i32(params, "composite_original", 0);
    let opacity = (param_f32(params, "opacity", 100.0) / 100.0).clamp(0.0, 1.0);
    let rgb_only = param_bool(params, "rgb_only", false);
    let invert = param_bool(params, "invert", false);

    let has_orig = ctx.frame.color.width == input.width && ctx.frame.color.height == input.height;
    let mut out = ImageF32::new(input.width, input.height);

    for y in 0..input.height {
        for x in 0..input.width {
            let cur = input.get_pixel(x as i32, y as i32);
            let mut orig = if has_orig {
                ctx.frame.color.get_pixel(x as i32, y as i32)
            } else {
                cur
            };
            if invert {
                orig = [1.0 - orig[0], 1.0 - orig[1], 1.0 - orig[2], orig[3]];
            }
            let oa = (orig[3] * opacity).clamp(0.0, 1.0);
            let ca = cur[3].clamp(0.0, 1.0);
            let px = match mode {
                0 => {
                    // Original In Front
                    let a = oa + ca * (1.0 - oa);
                    if a <= 1e-6 {
                        [0.0; 4]
                    } else {
                        let inv = 1.0 / a;
                        [
                            (orig[0] * oa + cur[0] * ca * (1.0 - oa)) * inv,
                            (orig[1] * oa + cur[1] * ca * (1.0 - oa)) * inv,
                            (orig[2] * oa + cur[2] * ca * (1.0 - oa)) * inv,
                            if rgb_only { cur[3] } else { a },
                        ]
                    }
                }
                1 => {
                    // Original Behind
                    let a = ca + oa * (1.0 - ca);
                    if a <= 1e-6 {
                        [0.0; 4]
                    } else {
                        let inv = 1.0 / a;
                        [
                            (cur[0] * ca + orig[0] * oa * (1.0 - ca)) * inv,
                            (cur[1] * ca + orig[1] * oa * (1.0 - ca)) * inv,
                            (cur[2] * ca + orig[2] * oa * (1.0 - ca)) * inv,
                            if rgb_only { cur[3] } else { a },
                        ]
                    }
                }
                2..=5 => {
                    let bm = match mode {
                        2 => 1,
                        3 => 2,
                        4 => 4,
                        _ => 3,
                    };
                    [
                        cur[0] * (1.0 - oa) + blend_channel(cur[0], orig[0], bm) * oa,
                        cur[1] * (1.0 - oa) + blend_channel(cur[1], orig[1], bm) * oa,
                        cur[2] * (1.0 - oa) + blend_channel(cur[2], orig[2], bm) * oa,
                        if rgb_only { cur[3] } else { cur[3].max(oa) },
                    ]
                }
                6 => [cur[0], cur[1], cur[2], (cur[3] * oa).clamp(0.0, 1.0)],
                _ => [cur[0], cur[1], cur[2], (cur[3] * (1.0 - oa)).clamp(0.0, 1.0)],
            };
            out.set_pixel(x, y, px);
        }
    }
    out
}
