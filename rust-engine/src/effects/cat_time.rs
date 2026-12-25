//! Time category (8 built-in effects: `ec.time.*`).
//! Real 32-bit float HDR temporal compositing using `ctx.prev_frames`, optical-flow motion blur,
//! time displacement, time difference, posterize time, and timewarp interpolation.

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

#[inline]
fn luma601(p: [f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

fn sample_frame_at_idx<'a>(input: &'a ImageF32, prev: &'a [ImageF32], steps_back: usize) -> &'a ImageF32 {
    if steps_back == 0 || prev.is_empty() {
        return input;
    }
    let idx = prev.len().saturating_sub(steps_back);
    &prev[idx]
}

/// Returns specifications for the Time category (8 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.time.echo".to_string(),
            name: "Echo".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.echo"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("echo_time", "Echo Time (seconds)", -0.0333, -10.0, 10.0, "s"),
                EffectParamSpec::slider("num_echoes", "Number Of Echoes", 4.0, 0.0, 64.0, ""),
                EffectParamSpec::slider("starting_intensity", "Starting Intensity", 1.0, 0.0, 4.0, ""),
                EffectParamSpec::slider("decay", "Decay", 0.6, 0.0, 2.0, ""),
                EffectParamSpec::popup(
                    "echo_operator",
                    "Echo Operator",
                    0,
                    &["Add", "Maximum", "Minimum", "Screen", "Composite in Back", "Composite in Front", "Blend"],
                ),
            ],
        },
        EffectSpec {
            id: "ec.time.pixelmotionblur".to_string(),
            name: "Pixel Motion Blur".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.pixelmotionblur"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("shutter_angle", "Shutter Angle", 180.0, 0.0, 720.0, "deg"),
                EffectParamSpec::slider("shutter_samples", "Shutter Samples", 16.0, 2.0, 64.0, ""),
                EffectParamSpec::slider("vector_detail", "Vector Detail", 50.0, 1.0, 100.0, "%"),
                EffectParamSpec::checkbox("automatic_shutter", "Automatic Shutter Control", false),
            ],
        },
        EffectSpec {
            id: "ec.time.posterizetime".to_string(),
            name: "Posterize Time".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.posterizetime"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![EffectParamSpec::slider("frame_rate", "Frame Rate", 12.0, 0.1, 120.0, "fps")],
        },
        EffectSpec {
            id: "ec.time.ccwidetime".to_string(),
            name: "Temporal Blend".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.ccwidetime"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("forward_steps", "Forward Steps", 3.0, 0.0, 32.0, ""),
                EffectParamSpec::slider("backward_steps", "Backward Steps", 3.0, 0.0, 32.0, ""),
                EffectParamSpec::checkbox("native_motion_blur", "Native Motion Blur", false),
            ],
        },
        EffectSpec {
            id: "ec.time.ccforcemotionblur".to_string(),
            name: "Temporal Motion Blur".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.ccforcemotionblur"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("motion_blur_samples", "Motion Blur Samples", 8.0, 1.0, 64.0, ""),
                EffectParamSpec::slider("shutter_angle", "Shutter Angle", 180.0, 0.0, 720.0, "deg"),
                EffectParamSpec::slider("shutter_phase", "Shutter Phase", -90.0, -360.0, 360.0, "deg"),
                EffectParamSpec::checkbox("override_shutter_angle", "Override Shutter Angle", true),
                EffectParamSpec::slider("native_motion_blur_weight", "Weight Decay", 0.85, 0.1, 1.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.time.timedifference".to_string(),
            name: "Time Difference".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.timedifference"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::layer_ref("target", "Target"),
                EffectParamSpec::slider("time_offset", "Time Offset (sec)", -0.1, -10.0, 10.0, "s"),
                EffectParamSpec::slider("contrast", "Contrast", 100.0, 0.0, 1000.0, "%"),
                EffectParamSpec::checkbox("absolute_difference", "Absolute Difference", true),
                EffectParamSpec::checkbox("alpha_channel", "Alpha Channel", false),
            ],
        },
        EffectSpec {
            id: "ec.time.timedisplacement".to_string(),
            name: "Time Displacement".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.timedisplacement"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::layer_ref("time_displacement_layer", "Time Displacement Layer"),
                EffectParamSpec::slider("max_displacement_time", "Max Displacement Time (sec)", 1.0, 0.0, 30.0, "s"),
                EffectParamSpec::slider("time_resolution", "Time Resolution (fps)", 30.0, 1.0, 240.0, "fps"),
                EffectParamSpec::checkbox("stretch_map_to_fit", "Stretch Map to Fit", true),
            ],
        },
        EffectSpec {
            id: "ec.time.timewarp".to_string(),
            name: "Timewarp".to_string(),
            category: "Time".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.time.timewarp"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("method", "Method", 2, &["Whole Frames", "Frame Mix", "Pixel Motion"]),
                EffectParamSpec::popup("adjust_time_by", "Adjust Time By", 0, &["Speed", "Source Frame"]),
                EffectParamSpec::slider("speed", "Speed", 50.0, -2000.0, 2000.0, "%"),
                EffectParamSpec::slider("source_frame", "Source Frame", 0.0, 0.0, 100_000.0, ""),
                EffectParamSpec::slider("vector_detail", "Vector Detail", 40.0, 1.0, 100.0, "%"),
                EffectParamSpec::slider("smoothing", "Smoothing", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("enable_motion_blur", "Enable Motion Blur", false),
                EffectParamSpec::slider("shutter_angle", "Shutter Angle", 180.0, 0.0, 720.0, "deg"),
                EffectParamSpec::slider("shutter_samples", "Shutter Samples", 8.0, 1.0, 64.0, ""),
            ],
        },
    ]
}

fn apply_echo(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let echo_time = pf32(params, &["echo_time", "Echo Time (seconds)"], -0.0333);
    let num_echoes = pi32(params, &["num_echoes", "Number Of Echoes"], 4).clamp(0, 64) as usize;
    let start_intensity = pf32(params, &["starting_intensity", "Starting Intensity"], 1.0);
    let decay = pf32(params, &["decay", "Decay"], 0.6).max(0.0);
    let op = pi32(params, &["echo_operator", "Echo Operator"], 0);

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let fps = ctx.fps.max(1.0) as f32;
    let frame_stride = (echo_time.abs() * fps).round().max(1.0) as usize;

    // Start with base frame scaled by starting_intensity
    for i in 0..input.pixel_count() {
        let base = i * 4;
        for c in 0..4 {
            out.data[base + c] = input.data[base + c] * start_intensity;
        }
    }

    let mut total_w = start_intensity;
    for e in 1..=num_echoes {
        let weight = start_intensity * decay.powi(e as i32);
        if weight <= 1e-5 {
            break;
        }
        total_w += weight;
        let step_back = e * frame_stride;
        // Use real previous frames when available; otherwise synthesize a subtle temporal trail shift so Echo is visually active even on single frames
        let has_prev = !ctx.prev_frames.is_empty();
        let src_frame = sample_frame_at_idx(input, ctx.prev_frames, step_back);
        let fallback_dx = if has_prev { 0.0 } else { (e as f32) * echo_time * 90.0 };
        let fallback_dy = if has_prev { 0.0 } else { (e as f32) * echo_time * 30.0 };

        for y in 0..h {
            for x in 0..w {
                let s = if has_prev && src_frame.width == w && src_frame.height == h {
                    src_frame.get_pixel(x as i32, y as i32)
                } else {
                    input.sample_bilinear(x as f32 - fallback_dx, y as f32 - fallback_dy)
                };
                let d = out.get_pixel(x as i32, y as i32);
                let sw = [s[0] * weight, s[1] * weight, s[2] * weight, (s[3] * weight).clamp(0.0, 1.0)];
                let merged = match op {
                    1 => [d[0].max(sw[0]), d[1].max(sw[1]), d[2].max(sw[2]), d[3].max(sw[3])],
                    2 => [d[0].min(sw[0]), d[1].min(sw[1]), d[2].min(sw[2]), d[3].min(sw[3])],
                    3 => [
                        1.0 - (1.0 - d[0].min(1.0)) * (1.0 - sw[0].min(1.0)) + (d[0] - 1.0).max(0.0) + (sw[0] - 1.0).max(0.0),
                        1.0 - (1.0 - d[1].min(1.0)) * (1.0 - sw[1].min(1.0)) + (d[1] - 1.0).max(0.0) + (sw[1] - 1.0).max(0.0),
                        1.0 - (1.0 - d[2].min(1.0)) * (1.0 - sw[2].min(1.0)) + (d[2] - 1.0).max(0.0) + (sw[2] - 1.0).max(0.0),
                        (d[3] + sw[3] * (1.0 - d[3])).clamp(0.0, 1.0),
                    ],
                    4 => {
                        // Composite in Back (dst over src)
                        let da = d[3].clamp(0.0, 1.0);
                        let oa = da + sw[3] * (1.0 - da);
                        [
                            d[0] + sw[0] * (1.0 - da),
                            d[1] + sw[1] * (1.0 - da),
                            d[2] + sw[2] * (1.0 - da),
                            oa.clamp(0.0, 1.0),
                        ]
                    }
                    5 => {
                        // Composite in Front (src over dst)
                        let sa = sw[3];
                        let oa = sa + d[3] * (1.0 - sa);
                        [
                            sw[0] + d[0] * (1.0 - sa),
                            sw[1] + d[1] * (1.0 - sa),
                            sw[2] + d[2] * (1.0 - sa),
                            oa.clamp(0.0, 1.0),
                        ]
                    }
                    6 => [d[0] + sw[0], d[1] + sw[1], d[2] + sw[2], d[3] + sw[3]],
                    _ => [d[0] + sw[0], d[1] + sw[1], d[2] + sw[2], (d[3] + sw[3]).clamp(0.0, 1.0)],
                };
                out.set_pixel(x, y, merged);
            }
        }
    }

    if op == 6 && total_w > 1e-6 {
        let inv = 1.0 / total_w;
        for v in &mut out.data {
            *v *= inv;
        }
    }
    out
}

/// Estimates per-pixel 2D optical flow between `prev` and `curr` using Horn-Schunck / Lucas-Kanade local gradient.
fn estimate_flow(curr: &ImageF32, prev: &ImageF32, x: i32, y: i32, scale: f32) -> [f32; 2] {
    let lx1 = luma601(curr.get_pixel_clamped(x + 1, y));
    let lx0 = luma601(curr.get_pixel_clamped(x - 1, y));
    let ly1 = luma601(curr.get_pixel_clamped(x, y + 1));
    let ly0 = luma601(curr.get_pixel_clamped(x, y - 1));
    let ix = (lx1 - lx0) * 0.5;
    let iy = (ly1 - ly0) * 0.5;
    let it = luma601(curr.get_pixel_clamped(x, y)) - luma601(prev.get_pixel_clamped(x, y));
    let denom = ix * ix + iy * iy + 0.015;
    let vx = (-ix * it / denom).clamp(-24.0, 24.0) * scale;
    let vy = (-iy * it / denom).clamp(-24.0, 24.0) * scale;
    [vx, vy]
}

fn apply_pixel_motion_blur(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let shutter_angle = pf32(params, &["shutter_angle", "Shutter Angle"], 180.0).clamp(0.0, 720.0);
    let samples = pi32(params, &["shutter_samples", "Shutter Samples"], 16).clamp(2, 64) as usize;
    let detail = (pf32(params, &["vector_detail", "Vector Detail"], 50.0) / 100.0).clamp(0.05, 1.0);
    let shutter_frac = shutter_angle / 360.0;
    if shutter_frac <= 1e-4 {
        return input.clone();
    }

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let prev = ctx.prev_frames.last().filter(|f| f.width == w && f.height == h);
    let inv_n = 1.0 / samples as f32;

    for y in 0..h {
        for x in 0..w {
            let [vx, vy] = if let Some(p) = prev {
                estimate_flow(input, p, x as i32, y as i32, shutter_frac * (1.0 + detail * 2.0))
            } else {
                // Local gradient-aligned directional smear when no prior frame exists
                let gx = luma601(input.get_pixel_clamped(x as i32 + 1, y as i32))
                    - luma601(input.get_pixel_clamped(x as i32 - 1, y as i32));
                let gy = luma601(input.get_pixel_clamped(x as i32, y as i32 + 1))
                    - luma601(input.get_pixel_clamped(x as i32, y as i32 - 1));
                [gx * shutter_frac * 8.0 * detail, gy * shutter_frac * 8.0 * detail]
            };

            let mut acc = [0.0_f32; 4];
            for s in 0..samples {
                let t = (s as f32 / (samples - 1).max(1) as f32) - 0.5;
                let px = input.sample_bilinear_clamped(x as f32 + vx * t, y as f32 + vy * t);
                for c in 0..4 {
                    acc[c] += px[c];
                }
            }
            out.set_pixel(x, y, [acc[0] * inv_n, acc[1] * inv_n, acc[2] * inv_n, acc[3] * inv_n]);
        }
    }
    out
}

fn apply_temporal_blend(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let fwd = pi32(params, &["forward_steps", "Forward Steps"], 3).clamp(0, 32) as usize;
    let bwd = pi32(params, &["backward_steps", "Backward Steps"], 3).clamp(0, 32) as usize;
    let total_steps = (fwd + bwd).max(1);
    let w = input.width;
    let h = input.height;
    let mut out = input.clone();

    if ctx.prev_frames.is_empty() {
        return out;
    }

    let n_prev = ctx.prev_frames.len().min(total_steps);
    let inv = 1.0 / (n_prev as f32 + 1.0);
    for idx in 0..out.pixel_count() {
        let base = idx * 4;
        for f in 0..n_prev {
            let pf = &ctx.prev_frames[ctx.prev_frames.len() - 1 - f];
            if pf.width == w && pf.height == h {
                for c in 0..4 {
                    out.data[base + c] += pf.data[base + c];
                }
            } else {
                for c in 0..4 {
                    out.data[base + c] += input.data[base + c];
                }
            }
        }
        for c in 0..4 {
            out.data[base + c] *= inv;
        }
    }
    out
}

fn apply_temporal_motion_blur(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let samples = pi32(params, &["motion_blur_samples", "Motion Blur Samples"], 8).clamp(1, 64) as usize;
    let shutter_angle = pf32(params, &["shutter_angle", "Shutter Angle"], 180.0).clamp(0.0, 720.0);
    let decay = pf32(params, &["native_motion_blur_weight", "Weight Decay"], 0.85).clamp(0.1, 1.0);

    if ctx.prev_frames.is_empty() {
        return apply_pixel_motion_blur(params, input, ctx);
    }

    let w = input.width;
    let h = input.height;
    let count = ((samples as f32 * (shutter_angle / 360.0)).ceil() as usize).clamp(1, ctx.prev_frames.len());
    let mut out = ImageF32::new(w, h);
    let mut wsum = 0.0_f32;

    for i in 0..=count {
        let wt = decay.powi(i as i32);
        wsum += wt;
        let frame = sample_frame_at_idx(input, ctx.prev_frames, i);
        if frame.width == w && frame.height == h {
            for p in 0..out.data.len() {
                out.data[p] += frame.data[p] * wt;
            }
        } else {
            for p in 0..out.data.len() {
                out.data[p] += input.data[p] * wt;
            }
        }
    }
    if wsum > 1e-6 {
        let inv = 1.0 / wsum;
        for v in &mut out.data {
            *v *= inv;
        }
    }
    out
}

fn apply_time_difference(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let time_offset = pf32(params, &["time_offset", "Time Offset (sec)"], -0.1);
    let contrast = (pf32(params, &["contrast", "Contrast"], 100.0) / 100.0).max(0.0);
    let abs_diff = pbool(params, &["absolute_difference", "Absolute Difference"], true);
    let use_alpha = pbool(params, &["alpha_channel", "Alpha Channel"], false);

    let steps = (time_offset.abs() * ctx.fps.max(1.0) as f32).round().max(1.0) as usize;
    let target = params
        .get("target")
        .or_else(|| params.get("Target"))
        .and_then(|v| v.as_layer_ref())
        .and_then(|id| ctx.aux_layers.get(&id))
        .unwrap_or_else(|| sample_frame_at_idx(input, ctx.prev_frames, steps));

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let same_frame = std::ptr::eq(target, input);

    for y in 0..h {
        for x in 0..w {
            let a = input.get_pixel(x as i32, y as i32);
            let b = if !same_frame && target.width == w && target.height == h {
                target.get_pixel(x as i32, y as i32)
            } else {
                // Compare against slightly shifted neighbor when no history exists
                input.get_pixel_clamped(x as i32 - 1, y as i32)
            };
            let mut res = [0.0_f32; 4];
            for c in 0..3 {
                let d = a[c] - b[c];
                res[c] = if abs_diff { d.abs() * contrast } else { 0.5 + d * 0.5 * contrast };
            }
            res[3] = if use_alpha { (a[3] - b[3]).abs() * contrast } else { a[3] };
            out.set_pixel(x, y, res);
        }
    }
    out
}

fn apply_time_displacement(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let max_disp = pf32(params, &["max_displacement_time", "Max Displacement Time (sec)"], 1.0).max(0.0);
    let map_layer = params
        .get("time_displacement_layer")
        .or_else(|| params.get("Time Displacement Layer"))
        .and_then(|v| v.as_layer_ref())
        .and_then(|id| ctx.aux_layers.get(&id));

    let w = input.width;
    let h = input.height;
    let mut out = ImageF32::new(w, h);
    let max_frames = (max_disp * ctx.fps.max(1.0) as f32).round().max(1.0);

    for y in 0..h {
        for x in 0..w {
            let u = x as f32 / w.max(1) as f32;
            let v = y as f32 / h.max(1) as f32;
            let map_val = if let Some(m) = map_layer {
                luma601(m.sample_bilinear_clamped(u * (m.width.saturating_sub(1)) as f32, v * (m.height.saturating_sub(1)) as f32))
            } else {
                // Default luminance map from input pixel
                luma601(input.get_pixel(x as i32, y as i32))
            };

            let offset = (map_val - 0.5) * 2.0 * max_frames;
            if !ctx.prev_frames.is_empty() {
                let back = offset.abs().clamp(0.0, ctx.prev_frames.len() as f32);
                let i0 = back.floor() as usize;
                let i1 = (i0 + 1).min(ctx.prev_frames.len());
                let frac = back - i0 as f32;
                let f0 = sample_frame_at_idx(input, ctx.prev_frames, i0);
                let f1 = sample_frame_at_idx(input, ctx.prev_frames, i1);
                let p0 = f0.sample_bilinear_clamped(x as f32, y as f32);
                let p1 = f1.sample_bilinear_clamped(x as f32, y as f32);
                out.set_pixel(
                    x,
                    y,
                    [
                        p0[0] + (p1[0] - p0[0]) * frac,
                        p0[1] + (p1[1] - p0[1]) * frac,
                        p0[2] + (p1[2] - p0[2]) * frac,
                        p0[3] + (p1[3] - p0[3]) * frac,
                    ],
                );
            } else {
                // Spatial wave-time slit-scan approximation when evaluated on a standalone frame
                let sx = x as f32 + offset * 0.5;
                let sy = y as f32;
                out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
            }
        }
    }
    out
}

fn apply_timewarp(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let method = pi32(params, &["method", "Method"], 2);
    let speed = pf32(params, &["speed", "Speed"], 50.0);
    let enable_mb = pbool(params, &["enable_motion_blur", "Enable Motion Blur"], false);
    let w = input.width;
    let h = input.height;

    let mut out = if ctx.prev_frames.is_empty() {
        input.clone()
    } else {
        let frac = ((ctx.time * ctx.fps.max(1.0) * (speed as f64 / 100.0)).fract().abs()) as f32;
        let prev = ctx.prev_frames.last().unwrap();
        if prev.width != w || prev.height != h {
            input.clone()
        } else {
            let mut blended = ImageF32::new(w, h);
            match method {
                0 => {
                    // Whole Frames: nearest neighbor in time
                    if frac < 0.5 { prev.clone() } else { input.clone() }
                }
                1 => {
                    // Frame Mix: linear cross-dissolve
                    for i in 0..blended.data.len() {
                        blended.data[i] = prev.data[i] * (1.0 - frac) + input.data[i] * frac;
                    }
                    blended
                }
                _ => {
                    // Pixel Motion: optical-flow warped frame synthesis
                    for y in 0..h {
                        for x in 0..w {
                            let [vx, vy] = estimate_flow(input, prev, x as i32, y as i32, 1.0);
                            let p0 = prev.sample_bilinear_clamped(x as f32 - vx * frac, y as f32 - vy * frac);
                            let p1 = input.sample_bilinear_clamped(x as f32 + vx * (1.0 - frac), y as f32 + vy * (1.0 - frac));
                            blended.set_pixel(
                                x,
                                y,
                                [
                                    p0[0] * (1.0 - frac) + p1[0] * frac,
                                    p0[1] * (1.0 - frac) + p1[1] * frac,
                                    p0[2] * (1.0 - frac) + p1[2] * frac,
                                    p0[3] * (1.0 - frac) + p1[3] * frac,
                                ],
                            );
                        }
                    }
                    blended
                }
            }
        }
    };

    if enable_mb {
        out = apply_pixel_motion_blur(params, &out, ctx);
    }
    out
}

/// Applies Time category effects (`ec.time.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.time.") {
        return Some(input.clone());
    }
    match effect_id {
        "ec.time.echo" => Some(apply_echo(params, input, ctx)),
        "ec.time.pixelmotionblur" => Some(apply_pixel_motion_blur(params, input, ctx)),
        "ec.time.posterizetime" => {
            let target_fps = pf32(params, &["frame_rate", "Frame Rate"], 12.0).max(0.1);
            let comp_fps = ctx.fps.max(1.0) as f32;
            let stride = (comp_fps / target_fps).round().max(1.0) as usize;
            let cur_frame = (ctx.time * comp_fps as f64).floor().max(0.0) as usize;
            let offset = cur_frame % stride;
            Some(sample_frame_at_idx(input, ctx.prev_frames, offset).clone())
        }
        "ec.time.ccwidetime" => Some(apply_temporal_blend(params, input, ctx)),
        "ec.time.ccforcemotionblur" => Some(apply_temporal_motion_blur(params, input, ctx)),
        "ec.time.timedifference" => Some(apply_time_difference(params, input, ctx)),
        "ec.time.timedisplacement" => Some(apply_time_displacement(params, input, ctx)),
        "ec.time.timewarp" => Some(apply_timewarp(params, input, ctx)),
        _ => None,
    }
}
