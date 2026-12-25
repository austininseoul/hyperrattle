//! Paint category (1 built-in effect: `ec.paint.paint`).
//! Real 32-bit float HDR procedural vector/brush stroke painting & clone stamp compositing.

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

fn pbool(params: &HashMap<String, PropValue>, keys: &[&str], default: bool) -> bool {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_bool()) {
            return v;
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

/// Returns specifications for the Paint category (1 effect).
pub fn specs() -> Vec<EffectSpec> {
    vec![EffectSpec {
        id: "ec.paint.paint".to_string(),
        name: "Paint".to_string(),
        category: "Paint".to_string(),
        ae_supports_gpu: false,
        gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.paint.paint"),
        supports_32bpc: true,
        is_audio: false,
        params: vec![
            EffectParamSpec::checkbox("paint_on_transparent", "Paint on Transparent", false),
            EffectParamSpec::popup("channels", "Channels", 0, &["RGBA", "RGB", "Alpha"]),
            EffectParamSpec::color("brush_color", "Brush Color", [1.0, 0.25, 0.15, 1.0]),
            EffectParamSpec::slider("brush_diameter", "Brush Diameter", 24.0, 1.0, 500.0, "px"),
            EffectParamSpec::slider("brush_hardness", "Brush Hardness", 75.0, 0.0, 100.0, "%"),
            EffectParamSpec::slider("brush_opacity", "Brush Opacity", 100.0, 0.0, 100.0, "%"),
            EffectParamSpec::slider("brush_spacing", "Brush Spacing", 15.0, 1.0, 200.0, "%"),
            EffectParamSpec::point2d("stroke_start", "Stroke Start", 0.2, 0.5),
            EffectParamSpec::point2d("stroke_end", "Stroke End", 0.8, 0.5),
            EffectParamSpec::slider("stroke_progress", "Stroke End Progress", 100.0, 0.0, 100.0, "%"),
            EffectParamSpec::popup("stroke_mode", "Stroke Mode", 0, &["Brush", "Eraser", "Clone Stamp"]),
        ],
    }]
}

/// Applies the Paint effect in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if effect_id != "ec.paint.paint" {
        return None;
    }
    if input.is_empty() {
        return Some(input.clone());
    }

    let paint_on_transparent = pbool(params, &["paint_on_transparent", "Paint on Transparent"], false);
    let channels = pi32(params, &["channels", "Channels"], 0);
    let color = pcolor(params, &["brush_color", "Brush Color"], [1.0, 0.25, 0.15, 1.0]);
    let diameter = pf32(params, &["brush_diameter", "Brush Diameter"], 24.0).clamp(1.0, 500.0);
    let hardness = (pf32(params, &["brush_hardness", "Brush Hardness"], 75.0) / 100.0).clamp(0.0, 1.0);
    let opacity = (pf32(params, &["brush_opacity", "Brush Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
    let spacing = (pf32(params, &["brush_spacing", "Brush Spacing"], 15.0) / 100.0).clamp(0.02, 2.0);
    let mode = pi32(params, &["stroke_mode", "Stroke Mode"], 0);
    let progress = (pf32(params, &["stroke_progress", "Stroke End Progress"], 100.0) / 100.0).clamp(0.0, 1.0);

    let w = input.width as f32;
    let h = input.height as f32;

    let raw_start = pvec2(params, &["stroke_start", "Stroke Start"], [0.2 * w, 0.5 * h]);
    let raw_end = pvec2(params, &["stroke_end", "Stroke End"], [0.8 * w, 0.5 * h]);
    let start = if raw_start[0].abs() <= 1.0 && raw_start[1].abs() <= 1.0 {
        [raw_start[0] * w, raw_start[1] * h]
    } else {
        raw_start
    };
    let end = if raw_end[0].abs() <= 1.0 && raw_end[1].abs() <= 1.0 {
        [raw_end[0] * w, raw_end[1] * h]
    } else {
        raw_end
    };

    let mut out = if paint_on_transparent {
        ImageF32::new(input.width, input.height)
    } else {
        input.clone()
    };

    // Collect stroke control points from Custom JSON strokes if supplied, else synthesize a smooth S-curve stroke.
    let mut points: Vec<[f32; 2]> = Vec::new();
    if let Some(PropValue::Custom(val)) = params.get("strokes").or_else(|| params.get("Strokes")) {
        if let Some(arr) = val.as_array() {
            for pt in arr {
                if let (Some(x), Some(y)) = (
                    pt.get(0).and_then(|v| v.as_f64()),
                    pt.get(1).and_then(|v| v.as_f64()),
                ) {
                    points.push([x as f32, y as f32]);
                }
            }
        }
    }

    let radius = (diameter * 0.5).max(0.5);
    let step_px = (diameter * spacing).max(1.0);

    if points.len() < 2 {
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let dist = (dx * dx + dy * dy).sqrt().max(1.0);
        let steps = ((dist * progress) / step_px).ceil().max(1.0) as usize;
        let phase = (ctx.time as f32) * 1.5;
        let amp = (h * 0.04).min(diameter * 1.5);
        for i in 0..=steps {
            let t = if steps == 0 { 0.0 } else { (i as f32 / steps as f32) * progress };
            let px = start[0] + dx * t;
            let py = start[1] + dy * t + (t * std::f32::consts::TAU + phase).sin() * amp * (t * (1.0 - t) * 4.0);
            points.push([px, py]);
        }
    }

    let clone_offset = [diameter * 1.5, -diameter * 0.75];

    for pt in &points {
        let min_x = ((pt[0] - radius - 1.0).floor() as i32).max(0) as u32;
        let max_x = ((pt[0] + radius + 1.0).ceil() as i32).min(input.width as i32 - 1).max(0) as u32;
        let min_y = ((pt[1] - radius - 1.0).floor() as i32).max(0) as u32;
        let max_y = ((pt[1] + radius + 1.0).ceil() as i32).min(input.height as i32 - 1).max(0) as u32;

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let ddx = (x as f32 + 0.5) - pt[0];
                let ddy = (y as f32 + 0.5) - pt[1];
                let d = (ddx * ddx + ddy * ddy).sqrt() / radius;
                if d >= 1.0 {
                    continue;
                }
                let falloff = if d <= hardness {
                    1.0
                } else {
                    let u = ((d - hardness) / (1.0 - hardness).max(1e-4)).clamp(0.0, 1.0);
                    let s = 1.0 - u * u * (3.0 - 2.0 * u);
                    s
                };
                let dab_a = (falloff * opacity * color[3]).clamp(0.0, 1.0);
                if dab_a <= 1e-6 {
                    continue;
                }

                let dst = out.get_pixel(x as i32, y as i32);
                let next = match mode {
                    1 => {
                        // Eraser
                        [dst[0], dst[1], dst[2], (dst[3] * (1.0 - dab_a)).max(0.0)]
                    }
                    2 => {
                        // Clone Stamp
                        let src_px = input.sample_bilinear_clamped(x as f32 + clone_offset[0], y as f32 + clone_offset[1]);
                        let a = (dab_a * src_px[3]).clamp(0.0, 1.0);
                        let oa = a + dst[3] * (1.0 - a);
                        if oa > 1e-6 {
                            let inv = 1.0 / oa;
                            [
                                (src_px[0] * a + dst[0] * dst[3] * (1.0 - a)) * inv,
                                (src_px[1] * a + dst[1] * dst[3] * (1.0 - a)) * inv,
                                (src_px[2] * a + dst[2] * dst[3] * (1.0 - a)) * inv,
                                oa,
                            ]
                        } else {
                            dst
                        }
                    }
                    _ => {
                        // Brush
                        match channels {
                            1 => [
                                dst[0] * (1.0 - dab_a) + color[0] * dab_a,
                                dst[1] * (1.0 - dab_a) + color[1] * dab_a,
                                dst[2] * (1.0 - dab_a) + color[2] * dab_a,
                                dst[3],
                            ],
                            2 => [dst[0], dst[1], dst[2], (dst[3] + dab_a * (1.0 - dst[3])).clamp(0.0, 1.0)],
                            _ => {
                                let oa = dab_a + dst[3] * (1.0 - dab_a);
                                if oa > 1e-6 {
                                    let inv = 1.0 / oa;
                                    [
                                        (color[0] * dab_a + dst[0] * dst[3] * (1.0 - dab_a)) * inv,
                                        (color[1] * dab_a + dst[1] * dst[3] * (1.0 - dab_a)) * inv,
                                        (color[2] * dab_a + dst[2] * dst[3] * (1.0 - dab_a)) * inv,
                                        oa,
                                    ]
                                } else {
                                    dst
                                }
                            }
                        }
                    }
                };
                out.set_pixel(x, y, next);
            }
        }
    }

    Some(out)
}
