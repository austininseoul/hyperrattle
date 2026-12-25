//! Noise & Grain category (13 built-in effects: `ec.noise.*`).
//! Real 32-bit float HDR multi-octave Fractal Noise, Turbulent Noise, Curl Noise (divergence-free),
//! Noise, Noise Alpha, Noise HLS, Noise HLS Auto, Add Grain, Match Grain, Remove Grain,
//! Median, Median (Legacy), and Dust & Scratches.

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
fn hash3(ix: i32, iy: i32, iz: i32) -> f32 {
    let mut n = (ix.wrapping_mul(374_761_393))
        .wrapping_add(iy.wrapping_mul(668_265_263))
        .wrapping_add(iz.wrapping_mul(2_147_483_647)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn smooth3(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn smooth5(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn value_noise_2d_evol(x: f32, y: f32, z: f32, interp: i32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let fz = z - iz as f32;
    let (u, v, w) = match interp {
        0 => (0.0, 0.0, smooth3(fz)),                  // Block
        1 => (fx, fy, fz),                             // Linear
        2 => (smooth3(fx), smooth3(fy), smooth3(fz)),  // Soft Linear
        _ => (smooth5(fx), smooth5(fy), smooth5(fz)),  // Spline
    };
    let c000 = hash3(ix, iy, iz);
    let c100 = hash3(ix + 1, iy, iz);
    let c010 = hash3(ix, iy + 1, iz);
    let c110 = hash3(ix + 1, iy + 1, iz);
    let c001 = hash3(ix, iy, iz + 1);
    let c101 = hash3(ix + 1, iy, iz + 1);
    let c011 = hash3(ix, iy + 1, iz + 1);
    let c111 = hash3(ix + 1, iy + 1, iz + 1);
    let x00 = c000 + (c100 - c000) * u;
    let x10 = c010 + (c110 - c010) * u;
    let x01 = c001 + (c101 - c001) * u;
    let x11 = c011 + (c111 - c011) * u;
    let y0 = x00 + (x10 - x00) * v;
    let y1 = x01 + (x11 - x01) * v;
    y0 + (y1 - y0) * w
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d.abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min).max(1e-6) } else { d / (max + min).max(1e-6) };
    let h = if max == r {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 1e-6 {
        return (l, l, l);
    }
    let hue2rgb = |p: f32, q: f32, mut t: f32| -> f32 {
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
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    (hue2rgb(p, q, h + 1.0 / 3.0), hue2rgb(p, q, h), hue2rgb(p, q, h - 1.0 / 3.0))
}

fn median_filter(input: &ImageF32, radius: i32, operate_alpha: bool) -> ImageF32 {
    if radius <= 0 {
        return input.clone();
    }
    let r = radius.clamp(1, 6);
    let wi = input.width as i32;
    let hi = input.height as i32;
    let cap = ((2 * r + 1) * (2 * r + 1)) as usize;
    let mut rs = Vec::with_capacity(cap);
    let mut gs = Vec::with_capacity(cap);
    let mut bs = Vec::with_capacity(cap);
    let mut al = Vec::with_capacity(cap);
    let mut out = ImageF32::new(input.width, input.height);

    for y in 0..hi {
        for x in 0..wi {
            rs.clear();
            gs.clear();
            bs.clear();
            al.clear();
            for dy in -r..=r {
                for dx in -r..=r {
                    let p = input.get_pixel_clamped(x + dx, y + dy);
                    rs.push(p[0]);
                    gs.push(p[1]);
                    bs.push(p[2]);
                    al.push(p[3]);
                }
            }
            let mid = rs.len() / 2;
            rs.sort_by(|a, b| a.total_cmp(b));
            gs.sort_by(|a, b| a.total_cmp(b));
            bs.sort_by(|a, b| a.total_cmp(b));
            let a_out = if operate_alpha {
                al.sort_by(|a, b| a.total_cmp(b));
                al[mid]
            } else {
                input.get_pixel(x, y)[3]
            };
            out.set_pixel(x as u32, y as u32, [rs[mid], gs[mid], bs[mid], a_out]);
        }
    }
    out
}

/// Returns specifications for the Noise & Grain category (13 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.noise.addgrain".to_string(),
            name: "Add Grain".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.addgrain"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("viewing_mode", "Viewing Mode", 2, &["Preview", "Noise Samples", "Final Output"]),
                EffectParamSpec::slider("intensity", "Intensity", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("size", "Size", 1.0, 0.25, 16.0, "px"),
                EffectParamSpec::slider("softness", "Softness", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("saturation", "Saturation", 1.0, 0.0, 2.0, ""),
                EffectParamSpec::checkbox("monochromatic", "Monochromatic", false),
                EffectParamSpec::slider("animation_speed", "Animation Speed", 1.0, 0.0, 10.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.noise.curlnoise".to_string(),
            name: "Curl Noise".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.curlnoise"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("scale", "Scale", 100.0, 1.0, 4000.0, "px"),
                EffectParamSpec::slider("complexity", "Complexity", 4.0, 1.0, 12.0, ""),
                EffectParamSpec::slider("contrast", "Contrast", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
                EffectParamSpec::slider("displacement", "Advection Strength", 24.0, 0.0, 500.0, "px"),
                EffectParamSpec::popup("output_mode", "Output", 0, &["Curl Field", "Advect Source", "Flow Vectors RG"]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.noise.dustscratches".to_string(),
            name: "Dust & Scratches".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.dustscratches"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("radius", "Radius", 2.0, 1.0, 16.0, "px"),
                EffectParamSpec::slider("threshold", "Threshold", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::checkbox("operate_on_alpha", "Operate on Alpha", false),
            ],
        },
        EffectSpec {
            id: "ec.noise.fractal".to_string(),
            name: "Fractal Noise".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.fractal"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("fractal_type", "Fractal Type", 0, &["Basic", "Turbulent Smooth", "Turbulent Basic", "Turbulent Sharp", "Dynamic", "Swirly"]),
                EffectParamSpec::popup("noise_type", "Noise Type", 2, &["Block", "Linear", "Soft Linear", "Spline"]),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("contrast", "Contrast", 100.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("brightness", "Brightness", 0.0, -200.0, 200.0, ""),
                EffectParamSpec::slider("scale", "Scale", 100.0, 1.0, 10000.0, "%"),
                EffectParamSpec::slider("complexity", "Complexity", 6.0, 1.0, 20.0, ""),
                EffectParamSpec::slider("sub_influence", "Sub Influence", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("sub_scaling", "Sub Scaling", 50.0, 10.0, 10000.0, "%"),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 0, &["None", "Multiply", "Screen", "Overlay", "Add"]),
            ],
        },
        EffectSpec {
            id: "ec.noise.matchgrain".to_string(),
            name: "Match Grain".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: false,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.matchgrain"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::layer_ref("noise_source_layer", "Noise Source Layer"),
                EffectParamSpec::slider("compensation", "Compensation", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("size", "Grain Size", 1.2, 0.25, 16.0, "px"),
                EffectParamSpec::checkbox("monochromatic", "Monochromatic", false),
            ],
        },
        EffectSpec {
            id: "ec.noise.median".to_string(),
            name: "Median".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.median"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("radius", "Radius", 2.0, 0.0, 20.0, "px"),
                EffectParamSpec::checkbox("operate_on_alpha", "Operate on Alpha Channel", false),
            ],
        },
        EffectSpec {
            id: "ec.noise.medianlegacy".to_string(),
            name: "Median (Legacy)".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.medianlegacy"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("radius", "Radius", 2.0, 0.0, 20.0, "px"),
                EffectParamSpec::checkbox("operate_on_alpha", "Operate on Alpha Channel", false),
            ],
        },
        EffectSpec {
            id: "ec.noise.noise".to_string(),
            name: "Noise".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.noise"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("amount", "Amount of Noise", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("use_color_noise", "Use Color Noise", true),
                EffectParamSpec::checkbox("clip_result_values", "Clip Result Values", false),
            ],
        },
        EffectSpec {
            id: "ec.noise.noisealpha".to_string(),
            name: "Noise Alpha".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.noisealpha"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("noise_type", "Noise", 0, &["Uniform", "Gaussian", "Fractal"]),
                EffectParamSpec::slider("amount", "Amount", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("random_seed", "Random Seed", 0.0, 0.0, 10000.0, ""),
                EffectParamSpec::checkbox("overflow", "Clip Overflow", true),
            ],
        },
        EffectSpec {
            id: "ec.noise.noisehls".to_string(),
            name: "Noise HLS".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.noisehls"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("noise_type", "Noise", 0, &["Uniform", "Grain", "Squared"]),
                EffectParamSpec::slider("hue", "Hue", 10.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("lightness", "Lightness", 15.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("saturation", "Saturation", 10.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("grain_size", "Grain Size", 1.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("noise_phase", "Noise Phase", 0.0, 0.0, 10000.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.noise.noisehlsauto".to_string(),
            name: "Noise HLS Auto".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.noisehlsauto"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("noise_type", "Noise", 0, &["Uniform", "Grain", "Squared"]),
                EffectParamSpec::slider("hue", "Hue", 10.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("lightness", "Lightness", 15.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("saturation", "Saturation", 10.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("grain_size", "Grain Size", 1.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("noise_animation_speed", "Noise Animation Speed", 24.0, 0.0, 120.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.noise.removegrain".to_string(),
            name: "Remove Grain".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.removegrain"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("noise_reduction", "Noise Reduction", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("passes", "Passes", 1.0, 1.0, 4.0, ""),
                EffectParamSpec::slider("sharpness", "Unsharp Mask Amount", 0.15, 0.0, 2.0, ""),
                EffectParamSpec::slider("radius", "Filter Radius", 2.0, 1.0, 6.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.noise.turbulent".to_string(),
            name: "Turbulent Noise".to_string(),
            category: "Noise & Grain".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.noise.turbulent"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("fractal_type", "Fractal Type", 1, &["Basic", "Turbulent Smooth", "Turbulent Basic", "Turbulent Sharp", "Dynamic", "Swirly"]),
                EffectParamSpec::popup("noise_type", "Noise Type", 3, &["Block", "Linear", "Soft Linear", "Spline"]),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("contrast", "Contrast", 120.0, 0.0, 1000.0, "%"),
                EffectParamSpec::slider("brightness", "Brightness", 0.0, -200.0, 200.0, ""),
                EffectParamSpec::slider("scale", "Scale", 100.0, 1.0, 10000.0, "%"),
                EffectParamSpec::slider("complexity", "Complexity", 6.0, 1.0, 20.0, ""),
                EffectParamSpec::slider("sub_influence", "Sub Influence", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("sub_scaling", "Sub Scaling", 50.0, 10.0, 10000.0, "%"),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 0, &["None", "Multiply", "Screen", "Overlay", "Add"]),
            ],
        },
    ]
}

fn eval_fractal_fbm(
    input: &ImageF32,
    params: &HashMap<String, PropValue>,
    ctx: &EffectContext<'_>,
    default_type: i32,
    default_interp: i32,
) -> ImageF32 {
    let ftype = pi32(params, &["fractal_type", "Fractal Type"], default_type);
    let ntype = pi32(params, &["noise_type", "Noise Type"], default_interp);
    let invert = pbool(params, &["invert", "Invert"], false);
    let contrast = pf32(params, &["contrast", "Contrast"], 100.0) / 100.0;
    let brightness = pf32(params, &["brightness", "Brightness"], 0.0) / 100.0;
    let scale = pf32(params, &["scale", "Scale"], 100.0).max(0.5);
    let complexity = pf32(params, &["complexity", "Complexity"], 6.0).clamp(1.0, 20.0);
    let sub_inf = (pf32(params, &["sub_influence", "Sub Influence"], 50.0) / 100.0).clamp(0.0, 1.0);
    let sub_scale = (pf32(params, &["sub_scaling", "Sub Scaling"], 50.0) / 100.0).clamp(0.1, 100.0);
    let evol = pf32(params, &["evolution", "Evolution"], 0.0) / 180.0 + ctx.time as f32 * 0.2;
    let opacity = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
    let blend = pi32(params, &["blending_mode", "Blending Mode"], 0);

    // AE parity: lattice cell = Scale * 2/3 px (66.67 px at Scale 100)
    let base_cell = (scale * (2.0 / 3.0)).max(1.0);
    let whole_oct = complexity.floor() as i32;
    let frac_oct = complexity - whole_oct as f32;
    let mut out = ImageF32::new(input.width, input.height);

    for y in 0..input.height {
        for x in 0..input.width {
            let mut sum = 0.0_f32;
            let mut norm = 0.0_f32;
            let mut amp = 1.0_f32;
            let mut cell = base_cell;
            let total_oct = if frac_oct > 1e-4 { whole_oct + 1 } else { whole_oct };

            for o in 0..total_oct {
                let w_oct = if o == whole_oct { frac_oct } else { 1.0 };
                let sx = x as f32 / cell.max(1e-3);
                let sy = y as f32 / cell.max(1e-3);
                let raw = value_noise_2d_evol(sx, sy, evol + o as f32 * 1.73, ntype);
                let sample = match ftype {
                    1 => (raw * 2.0 - 1.0).abs().powf(1.35), // Turbulent Smooth
                    2 => (raw * 2.0 - 1.0).abs(),            // Turbulent Basic
                    3 => (raw * 2.0 - 1.0).abs().sqrt(),     // Turbulent Sharp
                    4 => (raw * std::f32::consts::PI).sin().abs(),
                    5 => {
                        let wv = value_noise_2d_evol(sx + 5.2, sy + 1.3, evol, ntype) * 1.5;
                        value_noise_2d_evol(sx + wv, sy - wv, evol + o as f32, ntype)
                    }
                    _ => raw,
                };
                sum += sample * amp * w_oct;
                norm += amp * w_oct;
                amp *= sub_inf.max(0.05);
                cell = (cell * sub_scale).clamp(1e-3, 1e6);
            }

            let mut val = sum / norm.max(1e-5);
            if invert {
                val = 1.0 - val;
            }
            val = (val - 0.5) * contrast + 0.5 + brightness;

            let bg = input.get_pixel(x as i32, y as i32);
            let res = match blend {
                1 => [bg[0] * (1.0 - opacity + val * opacity), bg[1] * (1.0 - opacity + val * opacity), bg[2] * (1.0 - opacity + val * opacity), bg[3]],
                2 => [
                    bg[0] + (1.0 - (1.0 - bg[0].min(1.0)) * (1.0 - val.clamp(0.0, 1.0)) - bg[0]) * opacity,
                    bg[1] + (1.0 - (1.0 - bg[1].min(1.0)) * (1.0 - val.clamp(0.0, 1.0)) - bg[1]) * opacity,
                    bg[2] + (1.0 - (1.0 - bg[2].min(1.0)) * (1.0 - val.clamp(0.0, 1.0)) - bg[2]) * opacity,
                    bg[3].max(opacity),
                ],
                3 => {
                    let ov = |b: f32| if b < 0.5 { 2.0 * b * val } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - val) };
                    [bg[0] + (ov(bg[0]) - bg[0]) * opacity, bg[1] + (ov(bg[1]) - bg[1]) * opacity, bg[2] + (ov(bg[2]) - bg[2]) * opacity, bg[3]]
                }
                4 => [bg[0] + val * opacity, bg[1] + val * opacity, bg[2] + val * opacity, bg[3].max(opacity)],
                _ => [
                    bg[0] * (1.0 - opacity) + val * opacity,
                    bg[1] * (1.0 - opacity) + val * opacity,
                    bg[2] * (1.0 - opacity) + val * opacity,
                    (bg[3] * (1.0 - opacity) + opacity).clamp(0.0, 1.0),
                ],
            };
            out.set_pixel(x, y, res);
        }
    }
    out
}

fn apply_noise_hls_impl(
    input: &ImageF32,
    params: &HashMap<String, PropValue>,
    phase: i32,
) -> ImageF32 {
    let hue_amt = pf32(params, &["hue", "Hue"], 10.0) / 100.0;
    let light_amt = pf32(params, &["lightness", "Lightness"], 15.0) / 100.0;
    let sat_amt = pf32(params, &["saturation", "Saturation"], 10.0) / 100.0;
    let grain_size = pf32(params, &["grain_size", "Grain Size"], 1.0).max(0.25);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let gy = (y as f32 / grain_size).floor() as i32;
        for x in 0..input.width {
            let gx = (x as f32 / grain_size).floor() as i32;
            let p = input.get_pixel(x as i32, y as i32);
            let (mut h, mut s, mut l) = rgb_to_hsl(p[0], p[1], p[2]);
            let nh = (hash3(gx, gy, phase) - 0.5) * 2.0 * hue_amt * 0.25;
            let nl = (hash3(gx, gy, phase + 17) - 0.5) * 2.0 * light_amt * 0.5;
            let ns = (hash3(gx, gy, phase + 53) - 0.5) * 2.0 * sat_amt * 0.5;
            h = (h + nh).rem_euclid(1.0);
            s = (s + ns).clamp(0.0, 1.0);
            l = (l + nl).max(0.0);
            let (r, g, b) = hsl_to_rgb(h, s, l);
            out.set_pixel(x, y, [r, g, b, p[3]]);
        }
    }
    out
}

/// Applies Noise & Grain category effects (`ec.noise.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.noise.") {
        return Some(input.clone());
    }
    let frame_seed = (ctx.time * ctx.fps.max(1.0)).floor() as i32 + (ctx.seed as i32 & 0xFFFF);

    match effect_id {
        "ec.noise.fractal" => Some(eval_fractal_fbm(input, params, ctx, 0, 2)),
        "ec.noise.turbulent" => Some(eval_fractal_fbm(input, params, ctx, 1, 3)),
        "ec.noise.curlnoise" => {
            let scale = pf32(params, &["scale", "Scale"], 100.0).max(2.0);
            let octaves = pi32(params, &["complexity", "Complexity"], 4).clamp(1, 10);
            let contrast = pf32(params, &["contrast", "Contrast"], 100.0) / 100.0;
            let evol = pf32(params, &["evolution", "Evolution"], 0.0) / 180.0 + ctx.time as f32 * 0.25;
            let disp = pf32(params, &["displacement", "Advection Strength"], 24.0);
            let mode = pi32(params, &["output_mode", "Output"], 0);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);

            let psi = |px: f32, py: f32| -> f32 {
                let mut s = 0.0;
                let mut a = 0.5;
                let mut f = 1.0 / scale;
                for o in 0..octaves {
                    s += value_noise_2d_evol(px * f, py * f, evol + o as f32 * 1.9, 3) * a;
                    f *= 2.0;
                    a *= 0.5;
                }
                s
            };
            let eps = (scale * 0.02).max(0.5);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let fx = x as f32;
                    let fy = y as f32;
                    // Curl of 2D scalar potential psi: (dpsi/dy, -dpsi/dx)
                    let dpsi_dy = (psi(fx, fy + eps) - psi(fx, fy - eps)) / (2.0 * eps) * scale;
                    let dpsi_dx = (psi(fx + eps, fy) - psi(fx - eps, fy)) / (2.0 * eps) * scale;
                    let cx = dpsi_dy;
                    let cy = -dpsi_dx;
                    let res = match mode {
                        1 => input.sample_bilinear_clamped(fx + cx * disp, fy + cy * disp),
                        2 => [(cx * 0.5 * contrast + 0.5).clamp(0.0, 2.0), (cy * 0.5 * contrast + 0.5).clamp(0.0, 2.0), 0.5, 1.0],
                        _ => {
                            let mag = (cx.hypot(cy) * contrast).clamp(0.0, 2.0);
                            let bg = input.get_pixel(x as i32, y as i32);
                            [
                                bg[0] * (1.0 - op) + mag * op,
                                bg[1] * (1.0 - op) + (mag * 0.9 + (cx * 0.25).abs()) * op,
                                bg[2] * (1.0 - op) + (mag * 1.1 + (cy * 0.25).abs()) * op,
                                bg[3].max(op),
                            ]
                        }
                    };
                    out.set_pixel(x, y, res);
                }
            }
            Some(out)
        }
        "ec.noise.noise" => {
            let amt = (pf32(params, &["amount", "Amount of Noise"], 15.0) / 100.0).max(0.0);
            let color_noise = pbool(params, &["use_color_noise", "Use Color Noise"], true);
            let clip = pbool(params, &["clip_result_values", "Clip Result Values"], false);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let p = input.get_pixel(x as i32, y as i32);
                    let n0 = (hash3(x as i32, y as i32, frame_seed) - 0.5) * 2.0 * amt;
                    let (nr, ng, nb) = if color_noise {
                        (
                            n0,
                            (hash3(x as i32, y as i32, frame_seed + 101) - 0.5) * 2.0 * amt,
                            (hash3(x as i32, y as i32, frame_seed + 211) - 0.5) * 2.0 * amt,
                        )
                    } else {
                        (n0, n0, n0)
                    };
                    let mut c = [p[0] + nr, p[1] + ng, p[2] + nb, p[3]];
                    if clip {
                        c[0] = c[0].clamp(0.0, 1.0);
                        c[1] = c[1].clamp(0.0, 1.0);
                        c[2] = c[2].clamp(0.0, 1.0);
                    }
                    out.set_pixel(x, y, c);
                }
            }
            Some(out)
        }
        "ec.noise.noisealpha" => {
            let ntype = pi32(params, &["noise_type", "Noise"], 0);
            let amt = (pf32(params, &["amount", "Amount"], 25.0) / 100.0).max(0.0);
            let seed = pf32(params, &["random_seed", "Random Seed"], 0.0) as i32 + frame_seed;
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let p = input.get_pixel(x as i32, y as i32);
                    let n = match ntype {
                        1 => {
                            // Box-Muller approximate Gaussian from 3 uniforms
                            let u = hash3(x as i32, y as i32, seed)
                                + hash3(x as i32, y as i32, seed + 13)
                                + hash3(x as i32, y as i32, seed + 29);
                            (u / 3.0 - 0.5) * 2.4
                        }
                        2 => (value_noise_2d_evol(x as f32 / 12.0, y as f32 / 12.0, seed as f32 * 0.1, 2) - 0.5) * 2.0,
                        _ => (hash3(x as i32, y as i32, seed) - 0.5) * 2.0,
                    };
                    out.set_pixel(x, y, [p[0], p[1], p[2], (p[3] + n * amt).clamp(0.0, 1.0)]);
                }
            }
            Some(out)
        }
        "ec.noise.noisehls" => {
            let phase = pf32(params, &["noise_phase", "Noise Phase"], 0.0) as i32;
            Some(apply_noise_hls_impl(input, params, phase))
        }
        "ec.noise.noisehlsauto" => {
            let speed = pf32(params, &["noise_animation_speed", "Noise Animation Speed"], 24.0);
            let phase = (ctx.time as f32 * speed).floor() as i32;
            Some(apply_noise_hls_impl(input, params, phase))
        }
        "ec.noise.addgrain" => {
            let intensity = pf32(params, &["intensity", "Intensity"], 1.0).max(0.0) * 0.12;
            let size = pf32(params, &["size", "Size"], 1.0).clamp(0.25, 16.0);
            let mono = pbool(params, &["monochromatic", "Monochromatic"], false);
            let sat = pf32(params, &["saturation", "Saturation"], 1.0);
            let speed = pf32(params, &["animation_speed", "Animation Speed"], 1.0);
            let seed = ((ctx.time * ctx.fps.max(1.0) * speed as f64).floor() as i32).wrapping_add(77);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let p = input.get_pixel(x as i32, y as i32);
                    // Organic film grain peaks in midtones and tapers off in pure black / highlight
                    let luma = (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]).clamp(0.0, 1.0);
                    let response = 4.0 * luma * (1.0 - luma) + 0.25;
                    let gx = x as f32 / size;
                    let gy = y as f32 / size;
                    let g0 = (value_noise_2d_evol(gx, gy, seed as f32, 1) - 0.5) * 2.0;
                    let (gr, gg, gb) = if mono {
                        (g0, g0, g0)
                    } else {
                        let g1 = (value_noise_2d_evol(gx + 17.3, gy + 5.1, seed as f32 + 3.0, 1) - 0.5) * 2.0;
                        let g2 = (value_noise_2d_evol(gx + 31.7, gy + 11.9, seed as f32 + 7.0, 1) - 0.5) * 2.0;
                        (g0 * (1.0 - sat * 0.5) + g0 * sat * 0.5, g0 * (1.0 - sat * 0.5) + g1 * sat * 0.5, g0 * (1.0 - sat * 0.5) + g2 * sat * 0.5)
                    };
                    let scale = intensity * response;
                    out.set_pixel(x, y, [p[0] + gr * scale, p[1] + gg * scale, p[2] + gb * scale, p[3]]);
                }
            }
            Some(out)
        }
        "ec.noise.matchgrain" => {
            let comp = (pf32(params, &["compensation", "Compensation"], 100.0) / 100.0).max(0.0);
            let size = pf32(params, &["size", "Grain Size"], 1.2).clamp(0.25, 16.0);
            let mono = pbool(params, &["monochromatic", "Monochromatic"], false);
            // Measure high-frequency noise variance of source layer (or input)
            let src = params
                .get("noise_source_layer")
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id))
                .unwrap_or(input);
            let mut var_acc = 0.0_f32;
            let mut samples = 0_u32;
            let step = (src.width / 32).max(1);
            for y in (1..src.height.saturating_sub(1)).step_by(step as usize) {
                for x in (1..src.width.saturating_sub(1)).step_by(step as usize) {
                    let c = src.get_pixel(x as i32, y as i32);
                    let r = src.get_pixel(x as i32 + 1, y as i32);
                    var_acc += (c[0] - r[0]).abs() + (c[1] - r[1]).abs() + (c[2] - r[2]).abs();
                    samples += 3;
                }
            }
            let sigma = ((var_acc / samples.max(1) as f32).clamp(0.015, 0.25)) * comp;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let p = input.get_pixel(x as i32, y as i32);
                    let gx = (x as f32 / size).floor() as i32;
                    let gy = (y as f32 / size).floor() as i32;
                    let n0 = (hash3(gx, gy, frame_seed) - 0.5) * 2.0 * sigma;
                    let (nr, ng, nb) = if mono {
                        (n0, n0, n0)
                    } else {
                        (
                            n0,
                            (hash3(gx, gy, frame_seed + 41) - 0.5) * 2.0 * sigma,
                            (hash3(gx, gy, frame_seed + 83) - 0.5) * 2.0 * sigma,
                        )
                    };
                    out.set_pixel(x, y, [p[0] + nr, p[1] + ng, p[2] + nb, p[3]]);
                }
            }
            Some(out)
        }
        "ec.noise.removegrain" => {
            // Edge-preserving bilateral denoiser with optional unsharp pass
            let strength = pf32(params, &["noise_reduction", "Noise Reduction"], 1.0).clamp(0.0, 10.0);
            let passes = pi32(params, &["passes", "Passes"], 1).clamp(1, 4);
            let sharp = pf32(params, &["sharpness", "Unsharp Mask Amount"], 0.15).clamp(0.0, 2.0);
            let r = pi32(params, &["radius", "Filter Radius"], 2).clamp(1, 4);
            let sigma_r = (0.04 + strength * 0.08).max(0.02);
            let inv2sr = 1.0 / (2.0 * sigma_r * sigma_r);
            let wi = input.width as i32;
            let hi = input.height as i32;

            let mut cur = input.clone();
            for _ in 0..passes {
                let mut next = ImageF32::new(cur.width, cur.height);
                for y in 0..hi {
                    for x in 0..wi {
                        let c = cur.get_pixel(x, y);
                        let mut acc = [0.0_f32; 3];
                        let mut wsum = 0.0_f32;
                        for dy in -r..=r {
                            for dx in -r..=r {
                                let s = cur.get_pixel_clamped(x + dx, y + dy);
                                let dc = (s[0] - c[0]).powi(2) + (s[1] - c[1]).powi(2) + (s[2] - c[2]).powi(2);
                                let wt = (-dc * inv2sr - (dx * dx + dy * dy) as f32 * 0.12).exp();
                                acc[0] += s[0] * wt;
                                acc[1] += s[1] * wt;
                                acc[2] += s[2] * wt;
                                wsum += wt;
                            }
                        }
                        let inv = 1.0 / wsum.max(1e-6);
                        next.set_pixel(x as u32, y as u32, [acc[0] * inv, acc[1] * inv, acc[2] * inv, c[3]]);
                    }
                }
                cur = next;
            }
            if sharp > 1e-4 {
                for i in 0..cur.pixel_count() {
                    let b = i * 4;
                    for c in 0..3 {
                        cur.data[b + c] += (cur.data[b + c] - input.data[b + c]) * (-sharp * 0.25);
                    }
                }
            }
            Some(cur)
        }
        "ec.noise.median" | "ec.noise.medianlegacy" => {
            let radius = pf32(params, &["radius", "Radius"], 2.0).round() as i32;
            let alpha = pbool(params, &["operate_on_alpha", "Operate on Alpha Channel"], false);
            Some(median_filter(input, radius, alpha))
        }
        "ec.noise.dustscratches" => {
            let radius = pf32(params, &["radius", "Radius"], 2.0).round().clamp(1.0, 8.0) as i32;
            let thresh = (pf32(params, &["threshold", "Threshold"], 0.0) / 255.0).clamp(0.0, 1.0);
            let alpha = pbool(params, &["operate_on_alpha", "Operate on Alpha"], false);
            let med = median_filter(input, radius, alpha);
            let mut out = input.clone();
            for i in 0..out.pixel_count() {
                let b = i * 4;
                let diff = ((input.data[b] - med.data[b]).abs())
                    .max((input.data[b + 1] - med.data[b + 1]).abs())
                    .max((input.data[b + 2] - med.data[b + 2]).abs());
                if diff > thresh {
                    out.data[b] = med.data[b];
                    out.data[b + 1] = med.data[b + 1];
                    out.data[b + 2] = med.data[b + 2];
                    if alpha {
                        out.data[b + 3] = med.data[b + 3];
                    }
                }
            }
            Some(out)
        }
        _ => None,
    }
}
