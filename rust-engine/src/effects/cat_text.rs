//! Text category (2 built-in effects: `ec.text.numbers`, `ec.text.timecode`).
//! Real 32-bit float HDR bitmap-rasterized Numbers & SMPTE Timecode overlays with stroke, fill,
//! drop-box, tracking, and composite-on-original controls.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::model::{ImageF32, PropValue};

use super::types::{EffectContext, EffectParamSpec, EffectSpec};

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

fn pf64(params: &HashMap<String, PropValue>, keys: &[&str], default: f64) -> f64 {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_f64()) {
            if v.is_finite() {
                return v;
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

fn pcolor(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 4]) -> [f32; 4] {
    for &k in keys {
        if let Some(c) = params.get(k).and_then(|v| v.as_color()) {
            return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
        }
    }
    default
}

fn pvec2(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 2]) -> [f32; 2] {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_vec2()) {
            return [v[0] as f32, v[1] as f32];
        }
    }
    default
}

/// Crisp 5x7 bitmap glyph table covering digits, punctuation, and uppercase letters.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        ';' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b01000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00100, 0b00100, 0b01000, 0b10000, 0b00000],
        '%' => [0b11001, 0b11010, 0b00100, 0b00100, 0b01011, 0b10011, 0b00000],
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        _ => [0; 7],
    }
}

fn blend_over(dst: [f32; 4], src: [f32; 4], alpha_mul: f32) -> [f32; 4] {
    let sa = (src[3] * alpha_mul).clamp(0.0, 1.0);
    if sa <= 1e-6 {
        return dst;
    }
    let da = dst[3].clamp(0.0, 1.0);
    let oa = sa + da * (1.0 - sa);
    if oa <= 1e-6 {
        return [0.0; 4];
    }
    let inv = 1.0 / oa;
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) * inv,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) * inv,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) * inv,
        oa,
    ]
}

fn draw_bitmap_string(
    img: &mut ImageF32,
    text: &str,
    center: [f32; 2],
    size_px: f32,
    tracking: f32,
    fill: [f32; 4],
    stroke: Option<([f32; 4], f32)>,
    box_bg: Option<[f32; 4]>,
) {
    if text.is_empty() || img.is_empty() {
        return;
    }
    let cell = (size_px / 7.0).max(1.0);
    let glyph_w = cell * 5.0;
    let glyph_h = cell * 7.0;
    let advance = glyph_w + cell * (1.2 + tracking * 0.08);
    let total_w = (text.chars().count() as f32) * advance - cell * 1.2;
    let origin_x = center[0] - total_w * 0.5;
    let origin_y = center[1] - glyph_h * 0.5;

    if let Some(bg) = box_bg {
        let pad_x = cell * 2.0;
        let pad_y = cell * 1.4;
        let bx0 = ((origin_x - pad_x).floor() as i32).max(0) as u32;
        let bx1 = ((origin_x + total_w + pad_x).ceil() as i32).min(img.width as i32 - 1).max(0) as u32;
        let by0 = ((origin_y - pad_y).floor() as i32).max(0) as u32;
        let by1 = ((origin_y + glyph_h + pad_y).ceil() as i32).min(img.height as i32 - 1).max(0) as u32;
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let d = img.get_pixel(x as i32, y as i32);
                img.set_pixel(x, y, blend_over(d, bg, 1.0));
            }
        }
    }

    let stroke_px = stroke.map(|(_, w)| w.max(0.0)).unwrap_or(0.0);
    for (ci, ch) in text.chars().enumerate() {
        let rows = glyph_5x7(ch);
        let gx0 = origin_x + (ci as f32) * advance;
        let gy0 = origin_y;

        // Optional outline pass first
        if let Some((scolor, sw)) = stroke {
            if sw > 0.25 {
                let r_i = sw.ceil() as i32;
                for row in 0..7 {
                    for col in 0..5 {
                        if (rows[row] >> (4 - col)) & 1 == 0 {
                            continue;
                        }
                        let px0 = (gx0 + col as f32 * cell).floor() as i32 - r_i;
                        let px1 = (gx0 + (col + 1) as f32 * cell).ceil() as i32 + r_i;
                        let py0 = (gy0 + row as f32 * cell).floor() as i32 - r_i;
                        let py1 = (gy0 + (row + 1) as f32 * cell).ceil() as i32 + r_i;
                        for py in py0.max(0)..=py1.min(img.height as i32 - 1) {
                            for px in px0.max(0)..=px1.min(img.width as i32 - 1) {
                                let d = img.get_pixel(px, py);
                                img.set_pixel(px as u32, py as u32, blend_over(d, scolor, 1.0));
                            }
                        }
                    }
                }
            }
        }

        // Fill pass
        let _ = stroke_px;
        for row in 0..7 {
            for col in 0..5 {
                if (rows[row] >> (4 - col)) & 1 == 0 {
                    continue;
                }
                let px0 = (gx0 + col as f32 * cell).floor() as i32;
                let px1 = (gx0 + (col + 1) as f32 * cell).ceil() as i32;
                let py0 = (gy0 + row as f32 * cell).floor() as i32;
                let py1 = (gy0 + (row + 1) as f32 * cell).ceil() as i32;
                for py in py0.max(0)..py1.min(img.height as i32) {
                    for px in px0.max(0)..px1.min(img.width as i32) {
                        let d = img.get_pixel(px, py);
                        img.set_pixel(px as u32, py as u32, blend_over(d, fill, 1.0));
                    }
                }
            }
        }
    }
}

/// Returns specifications for the Text category (2 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.text.numbers".to_string(),
            name: "Numbers".to_string(),
            category: "Text".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.text.numbers"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup(
                    "type",
                    "Type",
                    0,
                    &["Number", "Number [Leading Zeros]", "Timecode [30]", "Timecode [24]", "Hexadecimal", "Current Time"],
                ),
                EffectParamSpec::checkbox("random_values", "Random Values", false),
                EffectParamSpec::slider("value_offset", "Value/Offset/Random Max", 0.0, -1_000_000.0, 1_000_000.0, ""),
                EffectParamSpec::slider("decimal_places", "Decimal Places", 2.0, 0.0, 6.0, ""),
                EffectParamSpec::point2d("position", "Position", 0.5, 0.5),
                EffectParamSpec::popup("display_options", "Display Options", 0, &["Fill Only", "Stroke Only", "Fill Over Stroke", "Stroke Over Fill"]),
                EffectParamSpec::color("fill_color", "Fill Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::color("stroke_color", "Stroke Color", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::slider("stroke_width", "Stroke Width", 2.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("size", "Size", 48.0, 7.0, 400.0, "px"),
                EffectParamSpec::slider("tracking", "Tracking", 0.0, -10.0, 50.0, ""),
                EffectParamSpec::checkbox("proportional_spacing", "Proportional Spacing", false),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
                EffectParamSpec::slider("seed", "Random Seed", 1.0, 0.0, 10000.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.text.timecode".to_string(),
            name: "Timecode".to_string(),
            category: "Text".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.text.timecode"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("display_format", "Display Format", 0, &["SMPTE", "Frames", "Feet + Frames 35mm"]),
                EffectParamSpec::popup("time_units", "Time Units", 2, &["24", "25", "30", "60", "29.97 DF"]),
                EffectParamSpec::slider("starting_frame", "Starting Frame", 0.0, 0.0, 1_000_000.0, ""),
                EffectParamSpec::point2d("text_position", "Text Position", 0.5, 0.88),
                EffectParamSpec::slider("text_size", "Text Size", 36.0, 7.0, 300.0, "px"),
                EffectParamSpec::checkbox("show_box", "Show Box", true),
                EffectParamSpec::color("text_color", "Text Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::color("box_color", "Box Color", [0.0, 0.0, 0.0, 0.72]),
                EffectParamSpec::slider("box_opacity", "Box Opacity", 72.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("use_layer_source", "Use Layer Source", true),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
                EffectParamSpec::slider("tracking", "Tracking", 0.0, -10.0, 40.0, ""),
            ],
        },
    ]
}

fn hash_u64(mut x: u64) -> u64 {
    x = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn format_smpte(total_frames: i64, fps_int: i64, drop_frame: bool) -> String {
    let f = total_frames.max(0);
    let fps = fps_int.max(1);
    let frames = f % fps;
    let total_secs = f / fps;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = (total_secs / 3600) % 24;
    let sep = if drop_frame { ';' } else { ':' };
    format!("{hours:02}:{mins:02}:{secs:02}{sep}{frames:02}")
}

/// Applies Text category effects (`ec.text.numbers`, `ec.text.timecode`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    match effect_id {
        "ec.text.numbers" => {
            if input.is_empty() {
                return Some(input.clone());
            }
            let num_type = pi32(params, &["type", "Type"], 0);
            let random_values = pbool(params, &["random_values", "Random Values"], false);
            let mut val = pf64(params, &["value_offset", "Value/Offset/Random Max", "value"], ctx.time * 100.0);
            let decimals = pi32(params, &["decimal_places", "Decimal Places"], 2).clamp(0, 6) as usize;
            let raw_pos = pvec2(params, &["position", "Position"], [0.5, 0.5]);
            let disp = pi32(params, &["display_options", "Display Options"], 0);
            let fill = pcolor(params, &["fill_color", "Fill Color"], [1.0, 1.0, 1.0, 1.0]);
            let stroke_col = pcolor(params, &["stroke_color", "Stroke Color"], [0.0, 0.0, 0.0, 1.0]);
            let stroke_w = pf32(params, &["stroke_width", "Stroke Width"], 2.0).clamp(0.0, 50.0);
            let size = pf32(params, &["size", "Size"], 48.0).clamp(7.0, 400.0);
            let tracking = pf32(params, &["tracking", "Tracking"], 0.0);
            let comp_orig = pbool(params, &["composite_on_original", "Composite On Original"], true);
            let seed = pf64(params, &["seed", "Random Seed"], 1.0) as u64;

            if random_values {
                let frame_idx = (ctx.time * ctx.fps.max(1.0)).floor() as u64;
                let h = hash_u64(frame_idx ^ seed ^ ctx.seed);
                let u = (h as f64) / (u64::MAX as f64);
                let max_v = if val.abs() < 1e-6 { 100.0 } else { val };
                val = u * max_v;
            }

            let text = match num_type {
                1 => format!("{:08.prec$}", val, prec = decimals),
                2 => format_smpte((ctx.time * 30.0).round() as i64 + val.round() as i64, 30, false),
                3 => format_smpte((ctx.time * 24.0).round() as i64 + val.round() as i64, 24, false),
                4 => format!("{:06X}", val.abs().round() as u64),
                5 => format!("{:.prec$}", ctx.time + val, prec = decimals),
                _ => format!("{:.prec$}", val, prec = decimals),
            };

            let w = input.width as f32;
            let h = input.height as f32;
            let pos = if raw_pos[0].abs() <= 1.0 && raw_pos[1].abs() <= 1.0 {
                [raw_pos[0] * w, raw_pos[1] * h]
            } else {
                raw_pos
            };

            let mut out = if comp_orig { input.clone() } else { ImageF32::new(input.width, input.height) };
            let (use_fill, use_stroke) = match disp {
                1 => ([0.0; 4], Some((stroke_col, stroke_w.max(1.0)))),
                2 | 3 => (fill, Some((stroke_col, stroke_w))),
                _ => (fill, None),
            };
            draw_bitmap_string(&mut out, &text, pos, size, tracking, use_fill, use_stroke, None);
            Some(out)
        }
        "ec.text.timecode" => {
            if input.is_empty() {
                return Some(input.clone());
            }
            let fmt = pi32(params, &["display_format", "Display Format"], 0);
            let units = pi32(params, &["time_units", "Time Units"], 2);
            let start_frame = pf64(params, &["starting_frame", "Starting Frame"], 0.0).round() as i64;
            let raw_pos = pvec2(params, &["text_position", "Text Position"], [0.5, 0.88]);
            let size = pf32(params, &["text_size", "Text Size"], 36.0).clamp(7.0, 300.0);
            let show_box = pbool(params, &["show_box", "Show Box"], true);
            let text_col = pcolor(params, &["text_color", "Text Color"], [1.0, 1.0, 1.0, 1.0]);
            let mut box_col = pcolor(params, &["box_color", "Box Color"], [0.0, 0.0, 0.0, 0.72]);
            let box_op = (pf32(params, &["box_opacity", "Box Opacity"], 72.0) / 100.0).clamp(0.0, 1.0);
            box_col[3] *= box_op;
            let comp_orig = pbool(params, &["composite_on_original", "Composite On Original"], true);
            let tracking = pf32(params, &["tracking", "Tracking"], 0.0);

            let (fps_val, fps_int, df) = match units {
                0 => (24.0, 24, false),
                1 => (25.0, 25, false),
                3 => (60.0, 60, false),
                4 => (29.97, 30, true),
                _ => (if ctx.fps > 0.0 { ctx.fps } else { 30.0 }, ctx.fps.round().max(1.0) as i64, false),
            };
            let cur_frame = (ctx.time * fps_val).round() as i64 + start_frame;

            let text = match fmt {
                1 => format!("{:06}", cur_frame.max(0)),
                2 => {
                    let f = cur_frame.max(0);
                    let feet = f / 16;
                    let rem = f % 16;
                    format!("{feet:04}+{rem:02}")
                }
                _ => format_smpte(cur_frame, fps_int, df),
            };

            let w = input.width as f32;
            let h = input.height as f32;
            let pos = if raw_pos[0].abs() <= 1.0 && raw_pos[1].abs() <= 1.0 {
                [raw_pos[0] * w, raw_pos[1] * h]
            } else {
                raw_pos
            };

            let mut out = if comp_orig { input.clone() } else { ImageF32::new(input.width, input.height) };
            draw_bitmap_string(
                &mut out,
                &text,
                pos,
                size,
                tracking,
                text_col,
                None,
                if show_box { Some(box_col) } else { None },
            );
            Some(out)
        }
        _ => None,
    }
}
