//! Generate category (26 built-in effects: `ec.generate.*`).
//! Real 32-bit float HDR procedural synthesis: Gradient Ramp, 4-Color Gradient (1/(d^2+Blend^2)),
//! Checkerboard, Grid, Circle, Ellipse, Fill, Beam, Lens Flare (halo + starburst + chromatic rings),
//! Light Rays, Light Sweep, Radial Light Burst, Advanced Lightning (recursive midpoint displacement),
//! Radio Waves, Cell Pattern (Worley/Voronoi), Fractal (Mandelbrot/Julia f64), Audio Spectrum,
//! Audio Waveform, Stroke, Vegas, Write-on, Scribble, Eyedropper Fill, Paint Bucket,
//! Paint Beads, Woven Threads.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use rayon::prelude::*;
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

#[inline]
fn resolve_pt(raw: [f32; 2], w: f32, h: f32) -> [f32; 2] {
    if raw[0].abs() <= 1.0 && raw[1].abs() <= 1.0 {
        [raw[0] * w, raw[1] * h]
    } else {
        raw
    }
}

#[inline]
fn hash2(x: i32, y: i32, seed: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393))
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_274_126_177)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn luma601(p: [f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

fn blend_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3].clamp(0.0, 1.0);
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

fn dist_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> (f32, f32) {
    let vx = bx - ax;
    let vy = by - ay;
    let l2 = vx * vx + vy * vy;
    if l2 <= 1e-6 {
        return ((px - ax).hypot(py - ay), 0.0);
    }
    let t = (((px - ax) * vx + (py - ay) * vy) / l2).clamp(0.0, 1.0);
    ((px - (ax + vx * t)).hypot(py - (ay + vy * t)), t)
}

/// Returns specifications for the Generate category (26 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.generate.fourcolor".to_string(),
            name: "4-Color Gradient".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.fourcolor"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("point_1", "Point 1", 0.1, 0.1),
                EffectParamSpec::color("color_1", "Color 1", [0.95, 0.78, 0.25, 1.0]),
                EffectParamSpec::point2d("point_2", "Point 2", 0.9, 0.1),
                EffectParamSpec::color("color_2", "Color 2", [0.18, 0.75, 0.85, 1.0]),
                EffectParamSpec::point2d("point_3", "Point 3", 0.1, 0.9),
                EffectParamSpec::color("color_3", "Color 3", [0.55, 0.18, 0.82, 1.0]),
                EffectParamSpec::point2d("point_4", "Point 4", 0.9, 0.9),
                EffectParamSpec::color("color_4", "Color 4", [0.95, 0.25, 0.45, 1.0]),
                EffectParamSpec::slider("blend", "Blend", 50.0, 0.0, 10000.0, ""),
                EffectParamSpec::slider("jitter", "Jitter", 0.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 0, &["None", "Add", "Screen", "Multiply"]),
            ],
        },
        EffectSpec {
            id: "ec.generate.advancedlightning".to_string(),
            name: "Advanced Lightning".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.advancedlightning"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("lightning_type", "Lightning Type", 0, &["Direction", "Strike", "Breaking", "Bounce", "Omni", "Two-Way Strike"]),
                EffectParamSpec::point2d("origin", "Origin", 0.15, 0.5),
                EffectParamSpec::point2d("direction", "Direction", 0.85, 0.5),
                EffectParamSpec::slider("conductivity_state", "Conductivity State", 0.0, 0.0, 1000.0, ""),
                EffectParamSpec::slider("core_radius", "Core Radius", 3.0, 0.5, 100.0, "px"),
                EffectParamSpec::color("core_color", "Core Color", [1.8, 1.9, 2.2, 1.0]),
                EffectParamSpec::slider("glow_radius", "Glow Radius", 18.0, 1.0, 200.0, "px"),
                EffectParamSpec::color("glow_color", "Glow Color", [0.25, 0.55, 1.9, 1.0]),
                EffectParamSpec::slider("forking", "Forking", 35.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("turbulence", "Turbulence", 1.2, 0.0, 5.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.audiospectrum".to_string(),
            name: "Audio Spectrum".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.audiospectrum"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("start_point", "Start Point", 0.08, 0.5),
                EffectParamSpec::point2d("end_point", "End Point", 0.92, 0.5),
                EffectParamSpec::slider("frequency_bands", "Frequency Bands", 48.0, 4.0, 256.0, ""),
                EffectParamSpec::slider("maximum_height", "Maximum Height", 220.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("thickness", "Thickness", 4.0, 1.0, 80.0, "px"),
                EffectParamSpec::color("inside_color", "Inside Color", [0.25, 0.92, 1.4, 1.0]),
                EffectParamSpec::color("outside_color", "Outside Color", [0.95, 0.22, 0.85, 1.0]),
                EffectParamSpec::popup("display_options", "Display Options", 0, &["Digital", "Analog Lines", "Analog Dots"]),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.audiowaveform".to_string(),
            name: "Audio Waveform".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.audiowaveform"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("start_point", "Start Point", 0.05, 0.5),
                EffectParamSpec::point2d("end_point", "End Point", 0.95, 0.5),
                EffectParamSpec::slider("displayed_samples", "Displayed Samples", 128.0, 8.0, 1024.0, ""),
                EffectParamSpec::slider("maximum_height", "Maximum Height", 180.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("thickness", "Thickness", 3.0, 1.0, 60.0, "px"),
                EffectParamSpec::color("inside_color", "Inside Color", [1.3, 1.4, 1.5, 1.0]),
                EffectParamSpec::color("outside_color", "Outside Color", [0.2, 0.85, 1.4, 1.0]),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.beam".to_string(),
            name: "Beam".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.beam"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("starting_point", "Starting Point", 0.15, 0.5),
                EffectParamSpec::point2d("ending_point", "Ending Point", 0.85, 0.5),
                EffectParamSpec::slider("length", "Length", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("time", "Time", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("starting_thickness", "Starting Thickness", 8.0, 0.0, 4000.0, "px"),
                EffectParamSpec::slider("ending_thickness", "Ending Thickness", 8.0, 0.0, 4000.0, "px"),
                EffectParamSpec::slider("softness", "Softness", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("inside_color", "Inside Color", [1.8, 1.9, 2.0, 1.0]),
                EffectParamSpec::color("outside_color", "Outside Color", [1.6, 0.15, 0.2, 1.0]),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.cellpattern".to_string(),
            name: "Cell Pattern".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.cellpattern"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("cell_pattern", "Cell Pattern", 0, &["Bubbles", "Crystals", "Pillow", "Mixed Crystals", "Tubular", "Plates"]),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("contrast", "Contrast", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("disperse", "Disperse", 1.0, 0.0, 2.0, ""),
                EffectParamSpec::slider("size", "Size", 60.0, 4.0, 1000.0, "px"),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
            ],
        },
        EffectSpec {
            id: "ec.generate.checkerboard".to_string(),
            name: "Checkerboard".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.checkerboard"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("anchor", "Anchor", 0.5, 0.5),
                EffectParamSpec::slider("width", "Width", 32.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("height", "Height", 32.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 200.0, "px"),
                EffectParamSpec::color("color", "Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 0, &["None", "Normal", "Add", "Multiply"]),
            ],
        },
        EffectSpec {
            id: "ec.generate.circle".to_string(),
            name: "Circle".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.circle"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("radius", "Radius", 120.0, 0.0, 4000.0, "px"),
                EffectParamSpec::popup("edge", "Edge", 0, &["None", "Edge Radius", "Thickness"]),
                EffectParamSpec::slider("thickness", "Thickness", 12.0, 0.0, 1000.0, "px"),
                EffectParamSpec::slider("feather", "Feather Outer Edge", 1.5, 0.0, 500.0, "px"),
                EffectParamSpec::checkbox("invert_circle", "Invert Circle", false),
                EffectParamSpec::color("color", "Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 1, &["None", "Normal", "Add", "Screen"]),
            ],
        },
        EffectSpec {
            id: "ec.generate.ellipse".to_string(),
            name: "Ellipse".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.ellipse"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("width", "Width", 260.0, 1.0, 4000.0, "px"),
                EffectParamSpec::slider("height", "Height", 160.0, 1.0, 4000.0, "px"),
                EffectParamSpec::slider("thickness", "Thickness", 6.0, 0.5, 500.0, "px"),
                EffectParamSpec::slider("softness", "Softness", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("inside_color", "Inside Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::color("outside_color", "Outside Color", [0.2, 0.7, 1.4, 1.0]),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.eyedropperfill".to_string(),
            name: "Eyedropper Fill".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.eyedropperfill"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("sample_point", "Sample Point", 0.5, 0.5),
                EffectParamSpec::slider("average_radius", "Average Radius", 4.0, 0.0, 100.0, "px"),
                EffectParamSpec::checkbox("maintain_original_alpha", "Maintain Original Alpha", true),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.generate.fill".to_string(),
            name: "Fill".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.fill"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("color", "Color", [1.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("horizontal_feather", "Horizontal Feather", 0.0, 0.0, 500.0, "px"),
                EffectParamSpec::slider("vertical_feather", "Vertical Feather", 0.0, 0.0, 500.0, "px"),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.generate.fractal".to_string(),
            name: "Fractal".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: false,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.fractal"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("set_choice", "Set Choice", 0, &["Mandelbrot", "Julia", "Burning Ship"]),
                EffectParamSpec::point2d("center", "Center", -0.5, 0.0),
                EffectParamSpec::slider("magnification", "Magnification", 1.0, 0.1, 100_000.0, "x"),
                EffectParamSpec::slider("escape_limit", "Escape Limit", 64.0, 8.0, 512.0, ""),
                EffectParamSpec::slider("julia_real", "Julia Real", -0.7269, -2.0, 2.0, ""),
                EffectParamSpec::slider("julia_imag", "Julia Imag", 0.1889, -2.0, 2.0, ""),
                EffectParamSpec::popup("palette", "Palette", 0, &["Electric Spectrum", "Deep Ocean", "Solar Fire", "Monochrome"]),
                EffectParamSpec::slider("cycle_offset", "Cycle Offset", 0.0, 0.0, 100.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.generate.gradientramp".to_string(),
            name: "Gradient Ramp".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.gradientramp"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("start_of_ramp", "Start of Ramp", 0.5, 0.0),
                EffectParamSpec::color("start_color", "Start Color", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::point2d("end_of_ramp", "End of Ramp", 0.5, 1.0),
                EffectParamSpec::color("end_color", "End Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::popup("ramp_shape", "Ramp Shape", 0, &["Linear Ramp", "Radial Ramp"]),
                EffectParamSpec::slider("ramp_scatter", "Ramp Scatter", 0.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.generate.grid".to_string(),
            name: "Grid".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.grid"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("anchor", "Anchor", 0.5, 0.5),
                EffectParamSpec::slider("width", "Width", 48.0, 2.0, 2000.0, "px"),
                EffectParamSpec::slider("height", "Height", 48.0, 2.0, 2000.0, "px"),
                EffectParamSpec::slider("border", "Border", 2.0, 0.5, 2000.0, "px"),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 100.0, "px"),
                EffectParamSpec::checkbox("invert_grid", "Invert Grid", false),
                EffectParamSpec::color("color", "Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blending_mode", "Blending Mode", 1, &["None", "Normal", "Add", "Screen"]),
            ],
        },
        EffectSpec {
            id: "ec.generate.lensflare".to_string(),
            name: "Lens Flare".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.lensflare"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("flare_center", "Flare Center", 0.35, 0.3),
                EffectParamSpec::slider("flare_brightness", "Flare Brightness", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::popup("lens_type", "Lens Type", 0, &["50-300mm Zoom", "35mm Prime", "105mm Prime", "Anamorphic Streak"]),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.generate.cclightrays".to_string(),
            name: "Light Rays".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.cclightrays"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("intensity", "Intensity", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("radius", "Radius", 35.0, 1.0, 500.0, "px"),
                EffectParamSpec::slider("warp_softness", "Warp Softness", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("color", "Color", [1.0, 0.92, 0.72, 1.0]),
                EffectParamSpec::checkbox("color_from_source", "Color from Source", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.cclightsweep".to_string(),
            name: "Light Sweep".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.cclightsweep"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::angle("direction", "Direction", -30.0),
                EffectParamSpec::popup("shape", "Shape", 1, &["Linear", "Smooth", "Sharp"]),
                EffectParamSpec::slider("width", "Width", 55.0, 1.0, 1000.0, "px"),
                EffectParamSpec::slider("sweep_intensity", "Sweep Intensity", 75.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("edge_intensity", "Edge Intensity", 60.0, 0.0, 500.0, "%"),
                EffectParamSpec::color("light_color", "Light Color", [1.4, 1.45, 1.6, 1.0]),
                EffectParamSpec::popup("light_reception", "Light Reception", 0, &["Add", "Composite", "Cutout"]),
            ],
        },
        EffectSpec {
            id: "ec.generate.ccgluegun".to_string(),
            name: "Paint Beads".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.ccgluegun"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("brush_position", "Brush Position", 0.5, 0.5),
                EffectParamSpec::slider("brush_width", "Brush Width", 18.0, 1.0, 200.0, "px"),
                EffectParamSpec::color("color", "Color", [0.95, 0.35, 0.15, 1.0]),
                EffectParamSpec::slider("bead_density", "Bead Density", 18.0, 2.0, 120.0, ""),
                EffectParamSpec::slider("specular", "Specular Gloss", 80.0, 0.0, 200.0, "%"),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.paintbucket".to_string(),
            name: "Paint Bucket".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.paintbucket"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("fill_point", "Fill Point", 0.5, 0.5),
                EffectParamSpec::popup("fill_selector", "Fill Selector", 0, &["Color & Alpha", "Straight Color", "Luminance", "Alpha"]),
                EffectParamSpec::slider("tolerance", "Tolerance", 32.0, 0.0, 255.0, ""),
                EffectParamSpec::color("color", "Color", [1.0, 0.2, 0.1, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("invert_fill", "Invert Fill", false),
            ],
        },
        EffectSpec {
            id: "ec.generate.cclightburst".to_string(),
            name: "Radial Light Burst".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.cclightburst"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("ray_length", "Ray Length", 45.0, 0.0, 300.0, ""),
                EffectParamSpec::slider("intensity", "Intensity", 120.0, 0.0, 500.0, "%"),
                EffectParamSpec::popup("burst", "Burst", 0, &["Fade", "Center", "Back"]),
                EffectParamSpec::slider("halo_alpha", "Halo Alpha", 100.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.generate.radiowaves".to_string(),
            name: "Radio Waves".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.radiowaves"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("producer_point", "Producer Point", 0.5, 0.5),
                EffectParamSpec::slider("sides", "Sides", 64.0, 3.0, 64.0, ""),
                EffectParamSpec::slider("frequency", "Frequency", 1.2, 0.05, 20.0, "Hz"),
                EffectParamSpec::slider("expansion", "Expansion", 0.35, 0.01, 4.0, ""),
                EffectParamSpec::slider("lifespan", "Lifespan (sec)", 4.0, 0.2, 30.0, "s"),
                EffectParamSpec::color("color", "Color", [0.3, 0.9, 1.6, 1.0]),
                EffectParamSpec::slider("start_width", "Start Width", 4.0, 0.5, 100.0, "px"),
                EffectParamSpec::slider("end_width", "End Width", 1.5, 0.5, 100.0, "px"),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.scribble".to_string(),
            name: "Scribble".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.scribble"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("color", "Color", [1.0, 0.92, 0.3, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::angle("angle", "Angle", 35.0),
                EffectParamSpec::slider("stroke_width", "Stroke Width", 2.5, 0.5, 50.0, "px"),
                EffectParamSpec::slider("spacing", "Spacing", 9.0, 1.0, 100.0, "px"),
                EffectParamSpec::slider("wiggle", "Wiggle", 12.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("start", "Start", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("end", "End", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.stroke".to_string(),
            name: "Stroke".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.stroke"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("color", "Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("brush_size", "Brush Size", 6.0, 0.5, 200.0, "px"),
                EffectParamSpec::slider("brush_hardness", "Brush Hardness", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("start", "Start", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("end", "End", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("paint_style", "Paint Style", 0, &["On Original Image", "On Transparent", "Reveal Original Image"]),
            ],
        },
        EffectSpec {
            id: "ec.generate.vegas".to_string(),
            name: "Vegas".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.vegas"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("segments", "Segments", 8.0, 1.0, 128.0, ""),
                EffectParamSpec::slider("length", "Length", 0.65, 0.01, 1.0, ""),
                EffectParamSpec::angle("rotation", "Rotation", 0.0),
                EffectParamSpec::color("color", "Color", [1.8, 0.75, 0.15, 1.0]),
                EffectParamSpec::slider("width", "Width", 4.0, 0.5, 64.0, "px"),
                EffectParamSpec::slider("hardness", "Hardness", 0.7, 0.0, 1.0, ""),
                EffectParamSpec::slider("threshold", "Edge Threshold", 0.2, 0.0, 1.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.generate.ccthreads".to_string(),
            name: "Woven Threads".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.ccthreads"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("thread_width", "Thread Width", 8.0, 1.0, 100.0, "px"),
                EffectParamSpec::slider("spacing", "Spacing", 2.0, 0.0, 50.0, "px"),
                EffectParamSpec::angle("angle", "Angle", 0.0),
                EffectParamSpec::slider("depth", "Weave Depth", 65.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("warp_tint", "Warp Tint", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::color("weft_tint", "Weft Tint", [0.85, 0.9, 1.0, 1.0]),
            ],
        },
        EffectSpec {
            id: "ec.generate.writeon".to_string(),
            name: "Write-on".to_string(),
            category: "Generate".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.generate.writeon"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("brush_position", "Brush Position", 0.5, 0.5),
                EffectParamSpec::color("color", "Color", [1.0, 0.95, 0.85, 1.0]),
                EffectParamSpec::slider("brush_size", "Brush Size", 8.0, 0.5, 200.0, "px"),
                EffectParamSpec::slider("brush_hardness", "Brush Hardness", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("stroke_length", "Stroke Length (secs)", 2.0, 0.0, 30.0, "s"),
                EffectParamSpec::popup("paint_style", "Paint Style", 0, &["On Original Image", "On Transparent", "Reveal Original Image"]),
            ],
        },
    ]
}

fn subdivide_lightning(a: [f32; 2], b: [f32; 2], depth: u32, amp: f32, seed: i32, out: &mut Vec<([f32; 2], [f32; 2], f32)>, weight: f32) {
    if depth == 0 {
        out.push((a, b, weight));
        return;
    }
    let mx = (a[0] + b[0]) * 0.5;
    let my = (a[1] + b[1]) * 0.5;
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy).max(1.0);
    let nx = -dy / len;
    let ny = dx / len;
    let r = (hash2(mx as i32, my as i32, seed + depth as i32 * 37) - 0.5) * 2.0;
    let mid = [mx + nx * r * amp, my + ny * r * amp];
    subdivide_lightning(a, mid, depth - 1, amp * 0.52, seed.wrapping_add(13), out, weight);
    subdivide_lightning(mid, b, depth - 1, amp * 0.52, seed.wrapping_add(29), out, weight);
    // Occasional branch fork
    if depth >= 2 && weight > 0.45 && hash2(mx as i32, my as i32, seed + 101) > 0.62 {
        let ang = (hash2(mx as i32, my as i32, seed + 157) - 0.5) * 1.1;
        let (sa, ca) = ang.sin_cos();
        let bx = mid[0] + (dx * ca - dy * sa) * 0.42;
        let by = mid[1] + (dx * sa + dy * ca) * 0.42;
        subdivide_lightning(mid, [bx, by], depth - 2, amp * 0.4, seed.wrapping_add(53), out, weight * 0.55);
    }
}

/// Applies Generate category effects (`ec.generate.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.generate.") {
        return Some(input.clone());
    }
    let w = input.width as f32;
    let h = input.height as f32;

    match effect_id {
        "ec.generate.gradientramp" => {
            let p0 = resolve_pt(pvec2(params, &["start_of_ramp", "Start of Ramp"], [0.5, 0.0]), w, h);
            let p1 = resolve_pt(pvec2(params, &["end_of_ramp", "End of Ramp"], [0.5, 1.0]), w, h);
            let c0 = pcolor(params, &["start_color", "Start Color"], [0.0, 0.0, 0.0, 1.0]);
            let c1 = pcolor(params, &["end_color", "End Color"], [1.0, 1.0, 1.0, 1.0]);
            let shape = pi32(params, &["ramp_shape", "Ramp Shape"], 0);
            let scatter = pf32(params, &["ramp_scatter", "Ramp Scatter"], 0.0) / 255.0;
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);

            if let Some(gpu_out) = crate::gpu::try_gradient_ramp(input, p0, p1, c0, c1, shape, scatter, blend) {
                return Some(gpu_out);
            }

            let vx = p1[0] - p0[0];
            let vy = p1[1] - p0[1];
            let len2 = (vx * vx + vy * vy).max(1e-4);
            let len = len2.sqrt();
            let mut out = ImageF32::new(input.width, input.height);
            let iw = input.width as usize;
            out.data.par_chunks_mut((iw * 4).max(4)).enumerate().for_each(|(y, orow)| {
                let y = y as u32;
                for (x, px) in orow.chunks_exact_mut(4).enumerate() {
                    let x = x as u32;
                    let dx = x as f32 + 0.5 - p0[0];
                    let dy = y as f32 + 0.5 - p0[1];
                    let mut t = if shape == 1 {
                        dx.hypot(dy) / len
                    } else {
                        (dx * vx + dy * vy) / len2
                    };
                    if scatter > 0.0 {
                        t += (hash2(x as i32, y as i32, 11) - 0.5) * scatter;
                    }
                    t = t.clamp(0.0, 1.0);
                    let g = [
                        c0[0] + (c1[0] - c0[0]) * t,
                        c0[1] + (c1[1] - c0[1]) * t,
                        c0[2] + (c1[2] - c0[2]) * t,
                        c0[3] + (c1[3] - c0[3]) * t,
                    ];
                    let orig = input.get_pixel(x as i32, y as i32);
                    px.copy_from_slice(&[
                        g[0] * (1.0 - blend) + orig[0] * blend,
                        g[1] * (1.0 - blend) + orig[1] * blend,
                        g[2] * (1.0 - blend) + orig[2] * blend,
                        orig[3],
                    ]);
                }
            });
            Some(out)
        }
        "ec.generate.fourcolor" => {
            // AE 2026 parity: inverse-square distance weights 1 / (d^2 + Blend^2)
            let pts = [
                resolve_pt(pvec2(params, &["point_1", "Point 1"], [0.1, 0.1]), w, h),
                resolve_pt(pvec2(params, &["point_2", "Point 2"], [0.9, 0.1]), w, h),
                resolve_pt(pvec2(params, &["point_3", "Point 3"], [0.1, 0.9]), w, h),
                resolve_pt(pvec2(params, &["point_4", "Point 4"], [0.9, 0.9]), w, h),
            ];
            let cols = [
                pcolor(params, &["color_1", "Color 1"], [0.95, 0.78, 0.25, 1.0]),
                pcolor(params, &["color_2", "Color 2"], [0.18, 0.75, 0.85, 1.0]),
                pcolor(params, &["color_3", "Color 3"], [0.55, 0.18, 0.82, 1.0]),
                pcolor(params, &["color_4", "Color 4"], [0.95, 0.25, 0.45, 1.0]),
            ];
            let blend_param = (pf32(params, &["blend", "Blend"], 50.0) / 100.0).max(0.01) * w.max(h) * 0.35;
            let b2 = blend_param * blend_param;
            let jitter = (pf32(params, &["jitter", "Jitter"], 0.0) / 100.0).clamp(0.0, 5.0);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let mode = pi32(params, &["blending_mode", "Blending Mode"], 0);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let mut acc = [0.0_f32; 4];
                    let mut wsum = 0.0_f32;
                    for i in 0..4 {
                        let dx = x as f32 + 0.5 - pts[i][0];
                        let dy = y as f32 + 0.5 - pts[i][1];
                        let wt = 1.0 / (dx * dx + dy * dy + b2);
                        wsum += wt;
                        for c in 0..4 {
                            acc[c] += cols[i][c] * wt;
                        }
                    }
                    let inv = 1.0 / wsum.max(1e-6);
                    let j = if jitter > 0.0 { (hash2(x as i32, y as i32, 23) - 0.5) * 0.08 * jitter } else { 0.0 };
                    let g = [acc[0] * inv + j, acc[1] * inv + j, acc[2] * inv + j, acc[3] * inv];
                    let bg = input.get_pixel(x as i32, y as i32);
                    let res = match mode {
                        1 => [bg[0] + g[0] * op, bg[1] + g[1] * op, bg[2] + g[2] * op, bg[3].max(op)],
                        2 => [
                            bg[0] + (1.0 - (1.0 - bg[0].min(1.0)) * (1.0 - g[0].min(1.0)) - bg[0]) * op,
                            bg[1] + (1.0 - (1.0 - bg[1].min(1.0)) * (1.0 - g[1].min(1.0)) - bg[1]) * op,
                            bg[2] + (1.0 - (1.0 - bg[2].min(1.0)) * (1.0 - g[2].min(1.0)) - bg[2]) * op,
                            bg[3].max(op),
                        ],
                        3 => [bg[0] * (1.0 - op + g[0] * op), bg[1] * (1.0 - op + g[1] * op), bg[2] * (1.0 - op + g[2] * op), bg[3]],
                        _ => [
                            bg[0] * (1.0 - op) + g[0] * op,
                            bg[1] * (1.0 - op) + g[1] * op,
                            bg[2] * (1.0 - op) + g[2] * op,
                            (bg[3] * (1.0 - op) + g[3] * op).clamp(0.0, 1.0),
                        ],
                    };
                    out.set_pixel(x, y, res);
                }
            }
            Some(out)
        }
        "ec.generate.checkerboard" => {
            let anchor = resolve_pt(pvec2(params, &["anchor", "Anchor"], [0.5, 0.5]), w, h);
            let cw = pf32(params, &["width", "Width"], 32.0).max(1.0);
            let ch = pf32(params, &["height", "Height"], 32.0).max(1.0);
            let col = pcolor(params, &["color", "Color"], [1.0, 1.0, 1.0, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let mode = pi32(params, &["blending_mode", "Blending Mode"], 0);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let iy = ((y as f32 - anchor[1]) / ch).floor() as i32;
                for x in 0..input.width {
                    let ix = ((x as f32 - anchor[0]) / cw).floor() as i32;
                    let on = (ix + iy).rem_euclid(2) == 0;
                    let bg = input.get_pixel(x as i32, y as i32);
                    if mode == 0 {
                        out.set_pixel(x, y, if on { [col[0], col[1], col[2], op] } else { [0.0; 4] });
                    } else if on {
                        let res = match mode {
                            2 => [bg[0] + col[0] * op, bg[1] + col[1] * op, bg[2] + col[2] * op, bg[3].max(op)],
                            3 => [bg[0] * col[0], bg[1] * col[1], bg[2] * col[2], bg[3]],
                            _ => blend_over(bg, [col[0], col[1], col[2], op * col[3]]),
                        };
                        out.set_pixel(x, y, res);
                    } else {
                        out.set_pixel(x, y, bg);
                    }
                }
            }
            Some(out)
        }
        "ec.generate.grid" => {
            let anchor = resolve_pt(pvec2(params, &["anchor", "Anchor"], [0.5, 0.5]), w, h);
            let gw = pf32(params, &["width", "Width"], 48.0).max(2.0);
            let gh = pf32(params, &["height", "Height"], 48.0).max(2.0);
            let border = pf32(params, &["border", "Border"], 2.0).max(0.5);
            let feather = pf32(params, &["feather", "Feather"], 0.0).max(0.0);
            let inv = pbool(params, &["invert_grid", "Invert Grid"], false);
            let col = pcolor(params, &["color", "Color"], [1.0, 1.0, 1.0, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let mode = pi32(params, &["blending_mode", "Blending Mode"], 1);
            let half_b = border * 0.5;
            let aa = (feather * 0.5).max(0.5);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let dy = (y as f32 + 0.5 - anchor[1]).rem_euclid(gh);
                let dist_y = dy.min(gh - dy);
                let my = ((half_b + aa - dist_y) / (2.0 * aa)).clamp(0.0, 1.0);
                for x in 0..input.width {
                    let dx = (x as f32 + 0.5 - anchor[0]).rem_euclid(gw);
                    let dist_x = dx.min(gw - dx);
                    let mx = ((half_b + aa - dist_x) / (2.0 * aa)).clamp(0.0, 1.0);
                    let mut m = mx.max(my);
                    if inv {
                        m = 1.0 - m;
                    }
                    let bg = input.get_pixel(x as i32, y as i32);
                    let res = if mode == 0 {
                        [col[0], col[1], col[2], m * op * col[3]]
                    } else if mode == 2 {
                        [bg[0] + col[0] * m * op, bg[1] + col[1] * m * op, bg[2] + col[2] * m * op, bg[3].max(m * op)]
                    } else {
                        blend_over(bg, [col[0], col[1], col[2], m * op * col[3]])
                    };
                    out.set_pixel(x, y, res);
                }
            }
            Some(out)
        }
        "ec.generate.circle" => {
            let center = resolve_pt(pvec2(params, &["center", "Center"], [0.5, 0.5]), w, h);
            let rad = pf32(params, &["radius", "Radius"], 120.0).max(0.0);
            let edge = pi32(params, &["edge", "Edge"], 0);
            let thick = pf32(params, &["thickness", "Thickness"], 12.0).max(0.5);
            let feather = pf32(params, &["feather", "Feather Outer Edge"], 1.5).max(0.5);
            let inv = pbool(params, &["invert_circle", "Invert Circle"], false);
            let col = pcolor(params, &["color", "Color"], [1.0, 1.0, 1.0, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let mode = pi32(params, &["blending_mode", "Blending Mode"], 1);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let d = (x as f32 + 0.5 - center[0]).hypot(y as f32 + 0.5 - center[1]);
                    let mut m = if edge == 2 {
                        (1.0 - ((d - rad).abs() - thick * 0.5) / feather).clamp(0.0, 1.0)
                    } else {
                        (1.0 - (d - rad) / feather).clamp(0.0, 1.0)
                    };
                    if inv {
                        m = 1.0 - m;
                    }
                    let bg = input.get_pixel(x as i32, y as i32);
                    let res = match mode {
                        0 => [col[0], col[1], col[2], m * op * col[3]],
                        2 => [bg[0] + col[0] * m * op, bg[1] + col[1] * m * op, bg[2] + col[2] * m * op, bg[3].max(m * op)],
                        _ => blend_over(bg, [col[0], col[1], col[2], m * op * col[3]]),
                    };
                    out.set_pixel(x, y, res);
                }
            }
            Some(out)
        }
        "ec.generate.ellipse" => {
            let center = resolve_pt(pvec2(params, &["center", "Center"], [0.5, 0.5]), w, h);
            let rx = (pf32(params, &["width", "Width"], 260.0) * 0.5).max(1.0);
            let ry = (pf32(params, &["height", "Height"], 160.0) * 0.5).max(1.0);
            let thick = pf32(params, &["thickness", "Thickness"], 6.0).max(0.5);
            let soft = (pf32(params, &["softness", "Softness"], 20.0) / 100.0).clamp(0.02, 1.0);
            let in_c = pcolor(params, &["inside_color", "Inside Color"], [1.0, 1.0, 1.0, 1.0]);
            let out_c = pcolor(params, &["outside_color", "Outside Color"], [0.2, 0.7, 1.4, 1.0]);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for y in 0..input.height {
                for x in 0..input.width {
                    let nx = (x as f32 + 0.5 - center[0]) / rx;
                    let ny = (y as f32 + 0.5 - center[1]) / ry;
                    let r = nx.hypot(ny);
                    let dist_px = (r - 1.0).abs() * rx.min(ry);
                    let glow = (-dist_px / (thick * (0.5 + soft * 2.0))).exp();
                    let core = (1.0 - (dist_px / (thick * 0.5).max(0.5))).clamp(0.0, 1.0);
                    if glow > 0.005 {
                        let d = out.get_pixel(x as i32, y as i32);
                        let src = [
                            out_c[0] * (1.0 - core) + in_c[0] * core,
                            out_c[1] * (1.0 - core) + in_c[1] * core,
                            out_c[2] * (1.0 - core) + in_c[2] * core,
                            glow.clamp(0.0, 1.0),
                        ];
                        out.set_pixel(x, y, blend_over(d, src));
                    }
                }
            }
            Some(out)
        }
        "ec.generate.fill" => {
            // AE 2026 parity: layer becomes fill color at its alpha * Opacity
            let col = pcolor(params, &["color", "Color"], [1.0, 0.0, 0.0, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                px[0] = col[0];
                px[1] = col[1];
                px[2] = col[2];
                px[3] = (px[3] * op * col[3]).clamp(0.0, 1.0);
            }
            Some(out)
        }
        "ec.generate.eyedropperfill" => {
            let pt = resolve_pt(pvec2(params, &["sample_point", "Sample Point"], [0.5, 0.5]), w, h);
            let rad = pf32(params, &["average_radius", "Average Radius"], 4.0).round().clamp(0.0, 32.0) as i32;
            let keep_a = pbool(params, &["maintain_original_alpha", "Maintain Original Alpha"], true);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let mut acc = [0.0_f32; 4];
            let mut cnt = 0.0_f32;
            let cx = pt[0].round() as i32;
            let cy = pt[1].round() as i32;
            for dy in -rad..=rad {
                for dx in -rad..=rad {
                    let p = input.get_pixel_clamped(cx + dx, cy + dy);
                    for c in 0..4 {
                        acc[c] += p[c];
                    }
                    cnt += 1.0;
                }
            }
            let sampled = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt, acc[3] / cnt];
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                for c in 0..3 {
                    px[c] = sampled[c] * (1.0 - blend) + px[c] * blend;
                }
                if !keep_a {
                    px[3] = sampled[3] * (1.0 - blend) + px[3] * blend;
                }
            }
            Some(out)
        }
        "ec.generate.beam" => {
            let p0 = resolve_pt(pvec2(params, &["starting_point", "Starting Point"], [0.15, 0.5]), w, h);
            let p1 = resolve_pt(pvec2(params, &["ending_point", "Ending Point"], [0.85, 0.5]), w, h);
            let len_f = (pf32(params, &["length", "Length"], 50.0) / 100.0).clamp(0.01, 1.0);
            let t_f = (pf32(params, &["time", "Time"], 50.0) / 100.0).clamp(0.0, 1.0);
            let th0 = pf32(params, &["starting_thickness", "Starting Thickness"], 8.0).max(0.5);
            let th1 = pf32(params, &["ending_thickness", "Ending Thickness"], 8.0).max(0.5);
            let soft = (pf32(params, &["softness", "Softness"], 50.0) / 100.0).clamp(0.02, 1.0);
            let in_c = pcolor(params, &["inside_color", "Inside Color"], [1.8, 1.9, 2.0, 1.0]);
            let out_c = pcolor(params, &["outside_color", "Outside Color"], [1.6, 0.15, 0.2, 1.0]);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let t_head = t_f;
            let t_tail = (t_f - len_f).max(0.0);
            let a = [p0[0] + (p1[0] - p0[0]) * t_tail, p0[1] + (p1[1] - p0[1]) * t_tail];
            let b = [p0[0] + (p1[0] - p0[0]) * t_head, p0[1] + (p1[1] - p0[1]) * t_head];
            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for y in 0..input.height {
                for x in 0..input.width {
                    let (d, u) = dist_seg(x as f32 + 0.5, y as f32 + 0.5, a[0], a[1], b[0], b[1]);
                    let rad = (th0 + (th1 - th0) * u) * 0.5;
                    let halo = (-d / (rad * (0.6 + soft * 2.5)).max(0.5)).exp();
                    let core = (-d / (rad * 0.35).max(0.5)).exp();
                    if halo > 0.004 {
                        let mut p = out.get_pixel(x as i32, y as i32);
                        p[0] += out_c[0] * halo + in_c[0] * core;
                        p[1] += out_c[1] * halo + in_c[1] * core;
                        p[2] += out_c[2] * halo + in_c[2] * core;
                        p[3] = (p[3] + halo).clamp(0.0, 1.0);
                        out.set_pixel(x, y, p);
                    }
                }
            }
            Some(out)
        }
        "ec.generate.lensflare" => {
            let center = resolve_pt(pvec2(params, &["flare_center", "Flare Center"], [0.35, 0.3]), w, h);
            let bright = (pf32(params, &["flare_brightness", "Flare Brightness"], 100.0) / 100.0).max(0.0);
            let ltype = pi32(params, &["lens_type", "Lens Type"], 0);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let diag = w.hypot(h).max(1.0);
            let mid = [w * 0.5, h * 0.5];
            let axis = [mid[0] - center[0], mid[1] - center[1]];

            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = x as f32 - center[0];
                    let dy = y as f32 - center[1];
                    let r = dx.hypot(dy) / diag;
                    let ang = dy.atan2(dx);

                    // Hot core + golden-white radial halo
                    let core = (-r * 22.0).exp() * 2.2;
                    let halo = (-r * 4.5).exp() * 0.75;
                    // Multi-ray starburst
                    let rays = (ang * 6.0).cos().abs().powf(12.0) * (-r * 5.0).exp() * 0.85
                        + (ang * 12.0 + 0.5).cos().abs().powf(20.0) * (-r * 7.0).exp() * 0.45;
                    // Anamorphic horizontal blue streak
                    let anam = if ltype == 3 || ltype == 0 {
                        (-(dy / (h * 0.015).max(1.5)).powi(2)).exp() * (-(dx / (w * 0.55).max(1.0)).powi(2)).exp() * if ltype == 3 { 1.4 } else { 0.45 }
                    } else {
                        0.0
                    };
                    // Chromatic iris ring around the source
                    let ring_r = (-(r - 0.14).powi(2) / 0.0005).exp() * 0.35;
                    let ring_g = (-(r - 0.148).powi(2) / 0.0005).exp() * 0.30;
                    let ring_b = (-(r - 0.156).powi(2) / 0.0005).exp() * 0.35;

                    // Ghost reflections along the optical axis through image center
                    let mut ghost = [0.0_f32; 3];
                    for &(t, gr, tint) in &[
                        (0.65_f32, 0.045_f32, [0.3, 0.8, 1.0]),
                        (1.25, 0.075, [1.0, 0.55, 0.25]),
                        (1.75, 0.035, [0.55, 0.35, 1.0]),
                        (2.15, 0.09, [0.25, 0.95, 0.55]),
                    ] {
                        let gx = center[0] + axis[0] * t;
                        let gy = center[1] + axis[1] * t;
                        let gd = (x as f32 - gx).hypot(y as f32 - gy) / diag;
                        if gd < gr {
                            let edge = (1.0 - (gd / gr).powi(2)).powf(0.6) * 0.28;
                            ghost[0] += tint[0] * edge;
                            ghost[1] += tint[1] * edge;
                            ghost[2] += tint[2] * edge;
                        }
                    }

                    let fr = (core + halo * 1.05 + rays * 1.0 + ring_r + ghost[0] + anam * 0.25) * bright;
                    let fg = (core + halo * 0.95 + rays * 0.92 + ring_g + ghost[1] + anam * 0.65) * bright;
                    let fb = (core + halo * 0.82 + rays * 0.85 + ring_b + ghost[2] + anam * 1.25) * bright;

                    let orig = input.get_pixel(x as i32, y as i32);
                    let w_f = 1.0 - blend;
                    out.set_pixel(x, y, [orig[0] + fr * w_f, orig[1] + fg * w_f, orig[2] + fb * w_f, orig[3]]);
                }
            }
            Some(out)
        }
        "ec.generate.cclightrays" | "ec.generate.cclightburst" => {
            let center = resolve_pt(pvec2(params, &["center", "Center"], [0.5, 0.5]), w, h);
            let intensity = pf32(params, &["intensity", "Intensity"], 100.0) / 100.0;
            let ray_len = if effect_id == "ec.generate.cclightburst" {
                (pf32(params, &["ray_length", "Ray Length"], 45.0) / 100.0).clamp(0.01, 2.0)
            } else {
                (pf32(params, &["radius", "Radius"], 35.0) / 100.0).clamp(0.01, 2.0)
            };
            let samples = if crate::model::kernels::active_quality() == crate::model::kernels::RenderQuality::Draft {
                10
            } else {
                24
            };
            // Per-sample ray parameters are identical for every pixel: hoist them out of the loop.
            let taps: Vec<(f32, f32)> = (0..samples)
                .map(|s| {
                    let t = (s as f32 / samples as f32) * ray_len.min(0.95);
                    (t, 1.0 - t / ray_len.max(0.05))
                })
                .collect();
            let mut wsum = 0.0_f32;
            for &(_, wt) in &taps {
                wsum += wt;
            }
            let inv = intensity / wsum.max(1e-4);
            // Skip-empty acceleration: a ray contributes only where it crosses non-transparent
            // pixels, so samples outside the alpha bounding box (grown by one bilinear texel)
            // are exactly zero and can be skipped without changing the result.
            let bounds = crate::model::kernels::nonzero_bounds(&input.data, input.width as usize, input.height as usize, 4)
                .map(|b| [b[0] as f32 - 1.0, b[1] as f32 - 1.0, b[2] as f32, b[3] as f32]);

            if let Some(gpu_out) = crate::gpu::try_light_burst(input, center, &taps, inv, bounds) {
                return Some(gpu_out);
            }

            let iw = input.width as usize;
            let ih = input.height as usize;
            let Some(bb) = bounds else {
                return Some(input.clone());
            };
            let par = rayon::current_thread_index().is_none() && iw * ih >= 65_536;
            let max_t_tap = taps.last().map(|&(t, _)| t).unwrap_or(0.0);

            // Fast L3-resident 2x radial ray accumulation: radial light rays are inherently
            // low-pass blurred along rays, while `orig` stays 100% sharp full resolution.
            if iw * ih >= 300_000 && ray_len >= 0.08 {
                let dw = iw.div_ceil(2);
                let dh = ih.div_ceil(2);
                let full_row = iw * 4;
                let mut ray_src = vec![0.0_f32; dw * dh * 3];
                let tw = dw.div_ceil(16).max(1);
                let th = dh.div_ceil(16).max(1);
                let mut tile_occ = vec![0u8; tw * th];
                for dy in 0..dh {
                    let y0 = dy * 2;
                    let y1 = (y0 + 1).min(ih - 1);
                    let r0 = &input.data[y0 * full_row..(y0 + 1) * full_row];
                    let r1 = &input.data[y1 * full_row..(y1 + 1) * full_row];
                    let drow = &mut ray_src[dy * dw * 3..(dy + 1) * dw * 3];
                    let ty = dy >> 4;
                    let ty_prev = dy.saturating_sub(1) >> 4;
                    for dx in 0..dw {
                        let x0 = dx * 2;
                        let x1 = (x0 + 1).min(iw - 1);
                        let p00 = x0 * 4;
                        let p01 = x1 * 4;
                        let a00 = r0[p00 + 3];
                        let a01 = r0[p01 + 3];
                        let a10 = r1[p00 + 3];
                        let a11 = r1[p01 + 3];
                        if a00 == 0.0 && a01 == 0.0 && a10 == 0.0 && a11 == 0.0 {
                            continue;
                        }
                        let r = 0.25 * (r0[p00] * a00 + r0[p01] * a01 + r1[p00] * a10 + r1[p01] * a11);
                        let g = 0.25 * (r0[p00 + 1] * a00 + r0[p01 + 1] * a01 + r1[p00 + 1] * a10 + r1[p01 + 1] * a11);
                        let b = 0.25 * (r0[p00 + 2] * a00 + r0[p01 + 2] * a01 + r1[p00 + 2] * a10 + r1[p01 + 2] * a11);
                        if r > 1e-6 || g > 1e-6 || b > 1e-6 {
                            let o = dx * 3;
                            drow[o] = r;
                            drow[o + 1] = g;
                            drow[o + 2] = b;
                            let tx = dx >> 4;
                            let tx_prev = dx.saturating_sub(1) >> 4;
                            tile_occ[ty * tw + tx] = 1;
                            tile_occ[ty * tw + tx_prev] = 1;
                            tile_occ[ty_prev * tw + tx] = 1;
                            tile_occ[ty_prev * tw + tx_prev] = 1;
                        }
                    }
                }
                let hcx = center[0] * 0.5;
                let hcy = center[1] * 0.5;
                let hbb = [
                    (bb[0] * 0.5 - 1.0).max(-1.0),
                    (bb[1] * 0.5 - 1.0).max(-1.0),
                    bb[2] * 0.5 + 1.0,
                    bb[3] * 0.5 + 1.0,
                ];
                let drow_len = dw * 3;
                let dw_max = (dw - 1) as isize;
                let dh_max = (dh - 1) as isize;
                let mut ray_acc = vec![0.0_f32; dw * dh * 3];
                let trace_row = |(dy, arow): (usize, &mut [f32])| {
                    let yf = dy as f32;
                    for dx in 0..dw {
                        let xf = dx as f32;
                        let rdx = hcx - xf;
                        let rdy = hcy - yf;
                        let mut t_enter = 0.0_f32;
                        let mut t_exit = max_t_tap;
                        let mut hit = true;
                        if rdx.abs() < 1e-8 {
                            if xf < hbb[0] || xf >= hbb[2] {
                                hit = false;
                            }
                        } else {
                            let inv_dx = 1.0 / rdx;
                            let t0 = (hbb[0] - xf) * inv_dx;
                            let t1 = (hbb[2] - xf) * inv_dx;
                            t_enter = t_enter.max(t0.min(t1));
                            t_exit = t_exit.min(t0.max(t1));
                        }
                        if hit {
                            if rdy.abs() < 1e-8 {
                                if yf < hbb[1] || yf >= hbb[3] {
                                    hit = false;
                                }
                            } else {
                                let inv_dy = 1.0 / rdy;
                                let t0 = (hbb[1] - yf) * inv_dy;
                                let t1 = (hbb[3] - yf) * inv_dy;
                                t_enter = t_enter.max(t0.min(t1));
                                t_exit = t_exit.min(t0.max(t1));
                            }
                        }
                        if !hit || t_enter > t_exit + 1e-5 {
                            continue;
                        }
                        let mut acc = [0.0_f32; 3];
                        for &(t, wt) in &taps {
                            if t < t_enter - 1e-5 || t > t_exit + 1e-5 {
                                continue;
                            }
                            let sx = xf + rdx * t;
                            let sy = yf + rdy * t;
                            let ix = sx.floor() as isize;
                            let iy = sy.floor() as isize;
                            if ix < 0 || iy < 0 || ix > dw_max || iy > dh_max {
                                continue;
                            }
                            if tile_occ[((iy as usize) >> 4) * tw + ((ix as usize) >> 4)] == 0 {
                                continue;
                            }
                            let fx = sx - ix as f32;
                            let fy = sy - iy as f32;
                            let ix0 = ix as usize;
                            let iy0 = iy as usize;
                            let ix1 = (ix0 + 1).min(dw - 1);
                            let iy1 = (iy0 + 1).min(dh - 1);
                            let r0 = &ray_src[iy0 * drow_len..(iy0 + 1) * drow_len];
                            let r1 = &ray_src[iy1 * drow_len..(iy1 + 1) * drow_len];
                            let i0 = ix0 * 3;
                            let i1 = ix1 * 3;
                            let w00 = (1.0 - fx) * (1.0 - fy) * wt;
                            let w10 = fx * (1.0 - fy) * wt;
                            let w01 = (1.0 - fx) * fy * wt;
                            let w11 = fx * fy * wt;
                            acc[0] += r0[i0] * w00 + r0[i1] * w10 + r1[i0] * w01 + r1[i1] * w11;
                            acc[1] += r0[i0 + 1] * w00 + r0[i1 + 1] * w10 + r1[i0 + 1] * w01 + r1[i1 + 1] * w11;
                            acc[2] += r0[i0 + 2] * w00 + r0[i1 + 2] * w10 + r1[i0 + 2] * w01 + r1[i1 + 2] * w11;
                        }
                        let o = dx * 3;
                        arow[o] = acc[0] * inv;
                        arow[o + 1] = acc[1] * inv;
                        arow[o + 2] = acc[2] * inv;
                    }
                };
                if par {
                    ray_acc.par_chunks_exact_mut(drow_len).enumerate().for_each(trace_row);
                } else {
                    ray_acc.chunks_exact_mut(drow_len).enumerate().for_each(trace_row);
                }

                let mut out = ImageF32::new(input.width, input.height);
                let sx_scale = dw as f32 / iw as f32;
                let sy_scale = dh as f32 / ih as f32;
                let x_lut: Vec<(usize, usize, f32, f32)> = (0..iw)
                    .map(|x| {
                        let fx_c = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (dw - 1) as f32);
                        let x0 = fx_c as usize;
                        let x1 = (x0 + 1).min(dw - 1);
                        let fx = fx_c - x0 as f32;
                        (x0 * 3, x1 * 3, 1.0 - fx, fx)
                    })
                    .collect();
                let merge_row = |(y, orow): (usize, &mut [f32])| {
                    let irow = &input.data[y * full_row..(y + 1) * full_row];
                    let fy_c = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (dh - 1) as f32);
                    let y0 = fy_c as usize;
                    let y1 = (y0 + 1).min(dh - 1);
                    let fy = fy_c - y0 as f32;
                    let wy0 = 1.0 - fy;
                    let a0 = &ray_acc[y0 * drow_len..(y0 + 1) * drow_len];
                    let a1 = &ray_acc[y1 * drow_len..(y1 + 1) * drow_len];
                    for (x, &(i0, i1, wx0, wx1)) in x_lut.iter().enumerate() {
                        let r = (a0[i0] * wx0 + a0[i1] * wx1) * wy0 + (a1[i0] * wx0 + a1[i1] * wx1) * fy;
                        let g = (a0[i0 + 1] * wx0 + a0[i1 + 1] * wx1) * wy0 + (a1[i0 + 1] * wx0 + a1[i1 + 1] * wx1) * fy;
                        let b = (a0[i0 + 2] * wx0 + a0[i1 + 2] * wx1) * wy0 + (a1[i0 + 2] * wx0 + a1[i1 + 2] * wx1) * fy;
                        let o = x * 4;
                        orow[o] = irow[o] + r;
                        orow[o + 1] = irow[o + 1] + g;
                        orow[o + 2] = irow[o + 2] + b;
                        orow[o + 3] = irow[o + 3].max((r + g + b) * 0.25).clamp(0.0, 1.0);
                    }
                };
                if par {
                    out.data.par_chunks_exact_mut(full_row).enumerate().for_each(merge_row);
                } else {
                    out.data.chunks_exact_mut(full_row).enumerate().for_each(merge_row);
                }
                return Some(out);
            }

            // Full-resolution fallback for small inputs or tiny rays.
            let tw = iw.div_ceil(16).max(1);
            let th = ih.div_ceil(16).max(1);
            let mut tile_occ = vec![0u8; tw * th];
            let row_len = iw * 4;
            for y in 0..ih {
                let row = &input.data[y * row_len..(y + 1) * row_len];
                let ty = y >> 4;
                let ty_prev = y.saturating_sub(1) >> 4;
                for x in 0..iw {
                    let a = row[x * 4 + 3];
                    if a > 1e-6 && (row[x * 4] > 1e-6 || row[x * 4 + 1] > 1e-6 || row[x * 4 + 2] > 1e-6) {
                        let tx = x >> 4;
                        let tx_prev = x.saturating_sub(1) >> 4;
                        tile_occ[ty * tw + tx] = 1;
                        tile_occ[ty * tw + tx_prev] = 1;
                        tile_occ[ty_prev * tw + tx] = 1;
                        tile_occ[ty_prev * tw + tx_prev] = 1;
                    }
                }
            }

            let mut out = ImageF32::new(input.width, input.height);
            out.data.par_chunks_mut(row_len).enumerate().for_each(|(y, orow)| {
                let yf = y as f32;
                let in_row = &input.data[y * row_len..(y + 1) * row_len];
                for (x, (px, orig)) in orow.chunks_exact_mut(4).zip(in_row.chunks_exact(4)).enumerate() {
                    let mut acc = [0.0_f32; 3];
                    let xf = x as f32;
                    let dx = center[0] - xf;
                    let dy = center[1] - yf;
                    let mut t_enter = 0.0_f32;
                    let mut t_exit = max_t_tap;
                    let mut hit_bb = true;
                    if dx.abs() < 1e-8 {
                        if xf < bb[0] || xf >= bb[2] {
                            hit_bb = false;
                        }
                    } else {
                        let inv_dx = 1.0 / dx;
                        let t0 = (bb[0] - xf) * inv_dx;
                        let t1 = (bb[2] - xf) * inv_dx;
                        t_enter = t_enter.max(t0.min(t1));
                        t_exit = t_exit.min(t0.max(t1));
                    }
                    if hit_bb {
                        if dy.abs() < 1e-8 {
                            if yf < bb[1] || yf >= bb[3] {
                                hit_bb = false;
                            }
                        } else {
                            let inv_dy = 1.0 / dy;
                            let t0 = (bb[1] - yf) * inv_dy;
                            let t1 = (bb[3] - yf) * inv_dy;
                            t_enter = t_enter.max(t0.min(t1));
                            t_exit = t_exit.min(t0.max(t1));
                        }
                    }
                    if hit_bb && t_enter <= t_exit + 1e-5 {
                        for &(t, wt) in &taps {
                            if t < t_enter - 1e-5 || t > t_exit + 1e-5 {
                                continue;
                            }
                            let sx = xf + dx * t;
                            let sy = yf + dy * t;
                            if sx < bb[0] || sy < bb[1] || sx >= bb[2] || sy >= bb[3] {
                                continue;
                            }
                            let bx = sx.floor() as isize;
                            let by = sy.floor() as isize;
                            if bx >= 0 && by >= 0 && (bx as usize) < iw && (by as usize) < ih {
                                if tile_occ[((by as usize) >> 4) * tw + ((bx as usize) >> 4)] == 0 {
                                    continue;
                                }
                            }
                            let sp = input.sample_bilinear(sx, sy);
                            if sp[3] != 0.0 {
                                acc[0] += sp[0] * sp[3] * wt;
                                acc[1] += sp[1] * sp[3] * wt;
                                acc[2] += sp[2] * sp[3] * wt;
                            }
                        }
                    }
                    px.copy_from_slice(&[orig[0] + acc[0] * inv, orig[1] + acc[1] * inv, orig[2] + acc[2] * inv, orig[3].max((acc[0] + acc[1] + acc[2]) * inv * 0.25).clamp(0.0, 1.0)]);
                }
            });
            Some(out)
        }
        "ec.generate.cclightsweep" => {
            let center = resolve_pt(pvec2(params, &["center", "Center"], [0.5, 0.5]), w, h);
            let dir = pf32(params, &["direction", "Direction"], -30.0).to_radians();
            let shape = pi32(params, &["shape", "Shape"], 1);
            let width = pf32(params, &["width", "Width"], 55.0).max(1.0);
            let sweep_i = pf32(params, &["sweep_intensity", "Sweep Intensity"], 75.0) / 100.0;
            let lcol = pcolor(params, &["light_color", "Light Color"], [1.4, 1.45, 1.6, 1.0]);
            let nx = dir.cos();
            let ny = dir.sin();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let orig = input.get_pixel(x as i32, y as i32);
                    let d = ((x as f32 - center[0]) * nx + (y as f32 - center[1]) * ny).abs() / width;
                    let falloff = match shape {
                        0 => (1.0 - d).max(0.0),
                        2 => (-d * 3.5).exp(),
                        _ => (1.0 - d.min(1.0)).powi(2),
                    };
                    let add = falloff * sweep_i * orig[3];
                    out.set_pixel(x, y, [orig[0] + lcol[0] * add, orig[1] + lcol[1] * add, orig[2] + lcol[2] * add, orig[3]]);
                }
            }
            Some(out)
        }
        "ec.generate.advancedlightning" => {
            let origin = resolve_pt(pvec2(params, &["origin", "Origin"], [0.15, 0.5]), w, h);
            let target = resolve_pt(pvec2(params, &["direction", "Direction"], [0.85, 0.5]), w, h);
            let cond = pf32(params, &["conductivity_state", "Conductivity State"], 0.0);
            let core_r = pf32(params, &["core_radius", "Core Radius"], 3.0).max(0.5);
            let core_c = pcolor(params, &["core_color", "Core Color"], [1.8, 1.9, 2.2, 1.0]);
            let glow_r = pf32(params, &["glow_radius", "Glow Radius"], 18.0).max(1.0);
            let glow_c = pcolor(params, &["glow_color", "Glow Color"], [0.25, 0.55, 1.9, 1.0]);
            let turb = pf32(params, &["turbulence", "Turbulence"], 1.2);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let seed = ((cond * 10.0 + ctx.time as f32 * 12.0).floor() as i32).wrapping_add(ctx.seed as i32 & 0xFFFF);
            let span = (target[0] - origin[0]).hypot(target[1] - origin[1]).max(10.0);
            let mut segs = Vec::new();
            subdivide_lightning(origin, target, 4, span * 0.16 * turb, seed, &mut segs, 1.0);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for y in 0..input.height {
                for x in 0..input.width {
                    let mut best_g = 0.0_f32;
                    let mut best_c = 0.0_f32;
                    for &(a, b, wt) in &segs {
                        let (d, _) = dist_seg(x as f32 + 0.5, y as f32 + 0.5, a[0], a[1], b[0], b[1]);
                        let g = (-d / (glow_r * wt).max(0.5)).exp() * wt;
                        let c = (-d / (core_r * wt).max(0.4)).exp() * wt;
                        if g > best_g {
                            best_g = g;
                        }
                        if c > best_c {
                            best_c = c;
                        }
                    }
                    if best_g > 0.004 {
                        let mut p = out.get_pixel(x as i32, y as i32);
                        p[0] += glow_c[0] * best_g + core_c[0] * best_c;
                        p[1] += glow_c[1] * best_g + core_c[1] * best_c;
                        p[2] += glow_c[2] * best_g + core_c[2] * best_c;
                        p[3] = (p[3] + best_g).clamp(0.0, 1.0);
                        out.set_pixel(x, y, p);
                    }
                }
            }
            Some(out)
        }
        "ec.generate.radiowaves" => {
            let prod = resolve_pt(pvec2(params, &["producer_point", "Producer Point"], [0.5, 0.5]), w, h);
            let sides = pf32(params, &["sides", "Sides"], 64.0).clamp(3.0, 64.0);
            let freq = pf32(params, &["frequency", "Frequency"], 1.2).max(0.05);
            let exp_rate = pf32(params, &["expansion", "Expansion"], 0.35).max(0.01) * w.min(h);
            let life = pf32(params, &["lifespan", "Lifespan (sec)"], 4.0).max(0.1);
            let col = pcolor(params, &["color", "Color"], [0.3, 0.9, 1.6, 1.0]);
            let sw = pf32(params, &["start_width", "Start Width"], 4.0).max(0.5);
            let ew = pf32(params, &["end_width", "End Width"], 1.5).max(0.5);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let t_now = ctx.time as f32 + 1.5;
            let period = 1.0 / freq;
            let num_waves = ((life * freq).ceil() as i32).clamp(1, 24);
            let sector = TAU / sides;
            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };

            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = x as f32 + 0.5 - prod[0];
                    let dy = y as f32 + 0.5 - prod[1];
                    let r = dx.hypot(dy);
                    let poly_scale = if sides < 60.0 {
                        let a = dy.atan2(dx).rem_euclid(sector) - sector * 0.5;
                        a.cos() / (sector * 0.5).cos()
                    } else {
                        1.0
                    };
                    let eff_r = r * poly_scale;
                    let mut intensity = 0.0_f32;
                    for k in 0..num_waves {
                        let age = t_now.rem_euclid(period) + k as f32 * period;
                        if age > life {
                            continue;
                        }
                        let frac = age / life;
                        let wave_r = age * exp_rate;
                        let width = sw + (ew - sw) * frac;
                        let d = (eff_r - wave_r).abs();
                        if d < width * 2.5 {
                            let fade = (1.0 - frac).clamp(0.0, 1.0);
                            intensity += (-d * d / (width * width * 0.5).max(0.25)).exp() * fade;
                        }
                    }
                    if intensity > 0.004 {
                        let mut p = out.get_pixel(x as i32, y as i32);
                        p[0] += col[0] * intensity;
                        p[1] += col[1] * intensity;
                        p[2] += col[2] * intensity;
                        p[3] = (p[3] + intensity).clamp(0.0, 1.0);
                        out.set_pixel(x, y, p);
                    }
                }
            }
            Some(out)
        }
        "ec.generate.cellpattern" => {
            // Real Worley / Voronoi F1 & F2 cellular noise
            let mode = pi32(params, &["cell_pattern", "Cell Pattern"], 0);
            let inv = pbool(params, &["invert", "Invert"], false);
            let contrast = pf32(params, &["contrast", "Contrast"], 100.0) / 100.0;
            let disp = pf32(params, &["disperse", "Disperse"], 1.0).clamp(0.0, 1.0);
            let size = pf32(params, &["size", "Size"], 60.0).max(2.0);
            let evol = pf32(params, &["evolution", "Evolution"], 0.0).to_radians() + ctx.time as f32;

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let gy = y as f32 / size;
                let iy = gy.floor() as i32;
                for x in 0..input.width {
                    let gx = x as f32 / size;
                    let ix = gx.floor() as i32;
                    let mut f1 = 10.0_f32;
                    let mut f2 = 10.0_f32;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let cx = ix + dx;
                            let cy = iy + dy;
                            let a = hash2(cx, cy, 13) * TAU + evol;
                            let r = hash2(cx, cy, 41) * 0.45 * disp;
                            let px = cx as f32 + 0.5 + a.cos() * r;
                            let py = cy as f32 + 0.5 + a.sin() * r;
                            let d = (gx - px).hypot(gy - py);
                            if d < f1 {
                                f2 = f1;
                                f1 = d;
                            } else if d < f2 {
                                f2 = d;
                            }
                        }
                    }
                    let mut v = match mode {
                        1 => f2 - f1,             // Crystals (Voronoi edges)
                        2 => 1.0 - f1 * f1,       // Pillow
                        3 => (f2 * f1).sqrt(),    // Mixed
                        4 => (1.0 - (f2 - f1) * 2.0).abs(),
                        _ => f1,                  // Bubbles
                    };
                    if inv {
                        v = 1.0 - v;
                    }
                    v = ((v - 0.5) * contrast + 0.5).max(0.0);
                    out.set_pixel(x, y, [v, v, v, 1.0]);
                }
            }
            Some(out)
        }
        "ec.generate.fractal" => {
            // Double-precision f64 Mandelbrot / Julia / Burning Ship with smooth escape-time coloring
            let choice = pi32(params, &["set_choice", "Set Choice"], 0);
            let raw_c = pvec2(params, &["center", "Center"], [-0.5, 0.0]);
            let mag = pf64(params, &["magnification", "Magnification"], 1.0).max(0.05);
            let max_iter = pi32(params, &["escape_limit", "Escape Limit"], 64).clamp(8, 512) as u32;
            let jr = pf64(params, &["julia_real", "Julia Real"], -0.7269);
            let ji = pf64(params, &["julia_imag", "Julia Imag"], 0.1889);
            let pal = pi32(params, &["palette", "Palette"], 0);
            let offset = pf32(params, &["cycle_offset", "Cycle Offset"], 0.0) * 0.1 + ctx.time as f32 * 0.2;

            let aspect = w as f64 / h.max(1.0) as f64;
            let scale = 2.6 / mag;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let py = ((y as f64 + 0.5) / h as f64 - 0.5) * scale + raw_c[1] as f64;
                for x in 0..input.width {
                    let px = ((x as f64 + 0.5) / w as f64 - 0.5) * scale * aspect + raw_c[0] as f64;
                    let (mut zr, mut zi, cr, ci) = if choice == 1 { (px, py, jr, ji) } else { (0.0, 0.0, px, py) };
                    let mut iter = 0_u32;
                    while zr * zr + zi * zi <= 16.0 && iter < max_iter {
                        let (nr, ni) = if choice == 2 {
                            let ar = zr.abs();
                            let ai = zi.abs();
                            (ar * ar - ai * ai + cr, 2.0 * ar * ai + ci)
                        } else {
                            (zr * zr - zi * zi + cr, 2.0 * zr * zi + ci)
                        };
                        zr = nr;
                        zi = ni;
                        iter += 1;
                    }
                    let col = if iter == max_iter {
                        [0.01, 0.01, 0.03, 1.0]
                    } else {
                        let zn = (zr * zr + zi * zi).sqrt().max(1.0001);
                        let smooth = iter as f32 + 1.0 - zn.ln().ln() as f32 / std::f32::consts::LN_2;
                        let t = smooth * 0.08 + offset;
                        match pal {
                            1 => [0.1 + 0.25 * (t * 2.0).sin().abs(), 0.35 + 0.45 * (t * 3.0).cos().abs(), 0.7 + 0.4 * (t * 1.5).sin().abs(), 1.0],
                            2 => [(t * 2.0).sin().abs() * 1.4, (t * 2.0 - 0.9).sin().abs() * 0.85, (t * 2.0 - 1.8).sin().abs() * 0.25, 1.0],
                            3 => {
                                let g = 0.5 + 0.5 * (t * 4.0).sin();
                                [g, g, g, 1.0]
                            }
                            _ => [
                                0.5 + 0.5 * (TAU * (t + 0.00)).cos(),
                                0.5 + 0.5 * (TAU * (t + 0.33)).cos(),
                                0.5 + 0.5 * (TAU * (t + 0.67)).cos(),
                                1.0,
                            ],
                        }
                    };
                    out.set_pixel(x, y, col);
                }
            }
            Some(out)
        }
        "ec.generate.audiospectrum" => {
            let p0 = resolve_pt(pvec2(params, &["start_point", "Start Point"], [0.08, 0.5]), w, h);
            let p1 = resolve_pt(pvec2(params, &["end_point", "End Point"], [0.92, 0.5]), w, h);
            let bands = pi32(params, &["frequency_bands", "Frequency Bands"], 48).clamp(4, 256) as usize;
            let max_h = pf32(params, &["maximum_height", "Maximum Height"], 220.0).max(2.0);
            let thick = pf32(params, &["thickness", "Thickness"], 4.0).max(1.0);
            let in_c = pcolor(params, &["inside_color", "Inside Color"], [0.25, 0.92, 1.4, 1.0]);
            let out_c = pcolor(params, &["outside_color", "Outside Color"], [0.95, 0.22, 0.85, 1.0]);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let t = ctx.time as f32;
            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for b in 0..bands {
                let u = (b as f32 + 0.5) / bands as f32;
                let cx = p0[0] + (p1[0] - p0[0]) * u;
                let cy = p0[1] + (p1[1] - p0[1]) * u;
                // Deterministic animated musical spectrum envelope
                let energy = ((u * 9.0 + t * 5.2).sin().abs() * 0.5
                    + (u * 23.0 - t * 8.7).cos().abs() * 0.35
                    + (u * 4.0 + t * 2.1).sin().abs() * 0.25)
                    * (1.0 - (u - 0.45).abs() * 0.8).clamp(0.2, 1.0);
                let bh = energy * max_h * 0.5;
                let x0 = ((cx - thick * 0.5).floor() as i32).max(0) as u32;
                let x1 = ((cx + thick * 0.5).ceil() as i32).min(input.width as i32 - 1).max(0) as u32;
                let y0 = ((cy - bh).floor() as i32).max(0) as u32;
                let y1 = ((cy + bh).ceil() as i32).min(input.height as i32 - 1).max(0) as u32;
                for py in y0..=y1 {
                    let frac = ((py as f32 - cy).abs() / bh.max(1.0)).clamp(0.0, 1.0);
                    let c = [
                        in_c[0] + (out_c[0] - in_c[0]) * frac,
                        in_c[1] + (out_c[1] - in_c[1]) * frac,
                        in_c[2] + (out_c[2] - in_c[2]) * frac,
                        1.0,
                    ];
                    for px in x0..=x1 {
                        out.set_pixel(px, py, blend_over(out.get_pixel(px as i32, py as i32), c));
                    }
                }
            }
            Some(out)
        }
        "ec.generate.audiowaveform" => {
            let p0 = resolve_pt(pvec2(params, &["start_point", "Start Point"], [0.05, 0.5]), w, h);
            let p1 = resolve_pt(pvec2(params, &["end_point", "End Point"], [0.95, 0.5]), w, h);
            let max_h = pf32(params, &["maximum_height", "Maximum Height"], 180.0) * 0.5;
            let thick = pf32(params, &["thickness", "Thickness"], 3.0).max(1.0);
            let in_c = pcolor(params, &["inside_color", "Inside Color"], [1.3, 1.4, 1.5, 1.0]);
            let out_c = pcolor(params, &["outside_color", "Outside Color"], [0.2, 0.85, 1.4, 1.0]);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let t = ctx.time as f32;
            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            let x_min = p0[0].min(p1[0]).max(0.0) as u32;
            let x_max = p0[0].max(p1[0]).min(w - 1.0) as u32;
            let span = (x_max as f32 - x_min as f32).max(1.0);
            for x in x_min..=x_max {
                let u = (x as f32 - x_min as f32) / span;
                let base_y = p0[1] + (p1[1] - p0[1]) * u;
                let wave = ((u * 28.0 + t * 9.0).sin() * 0.55
                    + (u * 61.0 - t * 14.0).sin() * 0.30
                    + (u * 11.0 + t * 3.5).cos() * 0.25)
                    * (u * PI).sin();
                let wy = base_y + wave * max_h;
                let y0 = ((wy - thick * 2.5).floor() as i32).max(0) as u32;
                let y1 = ((wy + thick * 2.5).ceil() as i32).min(input.height as i32 - 1).max(0) as u32;
                for y in y0..=y1 {
                    let d = (y as f32 - wy).abs();
                    let glow = (-d / (thick * 1.2)).exp();
                    let core = (-d / (thick * 0.4)).exp();
                    let mut p = out.get_pixel(x as i32, y as i32);
                    p[0] += out_c[0] * glow + in_c[0] * core;
                    p[1] += out_c[1] * glow + in_c[1] * core;
                    p[2] += out_c[2] * glow + in_c[2] * core;
                    p[3] = (p[3] + glow).clamp(0.0, 1.0);
                    out.set_pixel(x, y, p);
                }
            }
            Some(out)
        }
        "ec.generate.stroke" | "ec.generate.writeon" | "ec.generate.ccgluegun" => {
            let col = pcolor(params, &["color", "Color"], [1.0, 0.95, 0.85, 1.0]);
            let bsize = pf32(params, &["brush_size", "Brush Size", "brush_width", "Brush Width"], 8.0).max(1.0);
            let start = (pf32(params, &["start", "Start"], 0.0) / 100.0).clamp(0.0, 1.0);
            let end = (pf32(params, &["end", "End"], 100.0) / 100.0).clamp(0.0, 1.0);
            let style = pi32(params, &["paint_style", "Paint Style"], 0);
            let is_beads = effect_id == "ec.generate.ccgluegun";
            let mut out = if style == 1 { ImageF32::new(input.width, input.height) } else { input.clone() };
            let steps = if is_beads {
                pi32(params, &["bead_density", "Bead Density"], 18).clamp(4, 120) as usize
            } else {
                96
            };
            let rad = bsize * 0.5;
            for i in 0..=steps {
                let u = i as f32 / steps.max(1) as f32;
                if u < start || u > end {
                    continue;
                }
                let px = w * (0.12 + 0.76 * u);
                let py = h * 0.5 + (u * TAU + ctx.time as f32).sin() * h * 0.22;
                let x0 = ((px - rad - 1.0).floor() as i32).max(0) as u32;
                let x1 = ((px + rad + 1.0).ceil() as i32).min(input.width as i32 - 1).max(0) as u32;
                let y0 = ((py - rad - 1.0).floor() as i32).max(0) as u32;
                let y1 = ((py + rad + 1.0).ceil() as i32).min(input.height as i32 - 1).max(0) as u32;
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let dx = (x as f32 + 0.5 - px) / rad;
                        let dy = (y as f32 + 0.5 - py) / rad;
                        let r2 = dx * dx + dy * dy;
                        if r2 > 1.0 {
                            continue;
                        }
                        let mut c = col;
                        if is_beads {
                            let nz = (1.0 - r2).sqrt();
                            let spec = ((dx * -0.4 + dy * -0.4 + nz * 0.82).max(0.0)).powf(20.0) * 0.85;
                            let diff = 0.35 + 0.65 * nz;
                            c = [col[0] * diff + spec, col[1] * diff + spec, col[2] * diff + spec, (1.0 - r2).sqrt().min(1.0)];
                        } else {
                            c[3] *= ((1.0 - r2.sqrt()) * rad).clamp(0.0, 1.0);
                        }
                        out.set_pixel(x, y, blend_over(out.get_pixel(x as i32, y as i32), c));
                    }
                }
            }
            Some(out)
        }
        "ec.generate.vegas" => {
            let segs = pf32(params, &["segments", "Segments"], 8.0).max(1.0);
            let len_f = pf32(params, &["length", "Length"], 0.65).clamp(0.05, 1.0);
            let rot = pf32(params, &["rotation", "Rotation"], 0.0) / 360.0 + ctx.time as f32 * 0.3;
            let col = pcolor(params, &["color", "Color"], [1.8, 0.75, 0.15, 1.0]);
            let thresh = pf32(params, &["threshold", "Edge Threshold"], 0.2);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for y in 1..input.height.saturating_sub(1) {
                for x in 1..input.width.saturating_sub(1) {
                    let gx = luma601(input.get_pixel(x as i32 + 1, y as i32)) - luma601(input.get_pixel(x as i32 - 1, y as i32));
                    let gy = luma601(input.get_pixel(x as i32, y as i32 + 1)) - luma601(input.get_pixel(x as i32, y as i32 - 1));
                    let edge = gx.hypot(gy);
                    if edge > thresh {
                        let ang = (y as f32 - h * 0.5).atan2(x as f32 - w * 0.5) / TAU + 0.5;
                        let phase = ((ang + rot) * segs).rem_euclid(1.0);
                        if phase < len_f {
                            let head = (phase / len_f).powf(0.5);
                            let mut p = out.get_pixel(x as i32, y as i32);
                            p[0] += col[0] * head;
                            p[1] += col[1] * head;
                            p[2] += col[2] * head;
                            p[3] = (p[3] + head).clamp(0.0, 1.0);
                            out.set_pixel(x, y, p);
                        }
                    }
                }
            }
            Some(out)
        }
        "ec.generate.scribble" => {
            let col = pcolor(params, &["color", "Color"], [1.0, 0.92, 0.3, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let angle = pf32(params, &["angle", "Angle"], 35.0).to_radians();
            let sw = pf32(params, &["stroke_width", "Stroke Width"], 2.5).max(0.5);
            let spacing = pf32(params, &["spacing", "Spacing"], 9.0).max(2.0);
            let wiggle = pf32(params, &["wiggle", "Wiggle"], 12.0) * 0.25;
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);
            let (sa, ca) = angle.sin_cos();

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for y in 0..input.height {
                for x in 0..input.width {
                    let orig = input.get_pixel(x as i32, y as i32);
                    if orig[3] < 0.1 {
                        continue;
                    }
                    let u = x as f32 * ca + y as f32 * sa;
                    let v = -(x as f32) * sa + y as f32 * ca + (u * 0.08 + ctx.time as f32 * 4.0).sin() * wiggle;
                    let d = (v.rem_euclid(spacing) - spacing * 0.5).abs();
                    if d <= sw * 0.6 {
                        let a = (1.0 - d / (sw * 0.6)).clamp(0.0, 1.0) * op * orig[3];
                        out.set_pixel(x, y, blend_over(out.get_pixel(x as i32, y as i32), [col[0], col[1], col[2], a]));
                    }
                }
            }
            Some(out)
        }
        "ec.generate.paintbucket" => {
            let pt = resolve_pt(pvec2(params, &["fill_point", "Fill Point"], [0.5, 0.5]), w, h);
            let tol = (pf32(params, &["tolerance", "Tolerance"], 32.0) / 255.0).clamp(0.0, 1.0);
            let col = pcolor(params, &["color", "Color"], [1.0, 0.2, 0.1, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let inv = pbool(params, &["invert_fill", "Invert Fill"], false);
            let seed_px = input.get_pixel_clamped(pt[0].round() as i32, pt[1].round() as i32);
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let p = input.get_pixel(x as i32, y as i32);
                    let diff = ((p[0] - seed_px[0]).abs())
                        .max((p[1] - seed_px[1]).abs())
                        .max((p[2] - seed_px[2]).abs());
                    let hit = if inv { diff > tol } else { diff <= tol };
                    if hit {
                        out.set_pixel(x, y, blend_over(p, [col[0], col[1], col[2], op * col[3]]));
                    }
                }
            }
            Some(out)
        }
        "ec.generate.ccthreads" => {
            let tw = pf32(params, &["thread_width", "Thread Width"], 8.0).max(1.0);
            let sp = pf32(params, &["spacing", "Spacing"], 2.0).max(0.0);
            let angle = pf32(params, &["angle", "Angle"], 0.0).to_radians();
            let depth = (pf32(params, &["depth", "Weave Depth"], 65.0) / 100.0).clamp(0.0, 1.0);
            let warp = pcolor(params, &["warp_tint", "Warp Tint"], [1.0, 1.0, 1.0, 1.0]);
            let weft = pcolor(params, &["weft_tint", "Weft Tint"], [0.85, 0.9, 1.0, 1.0]);
            let pitch = tw + sp;
            let (sa, ca) = angle.sin_cos();

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let orig = input.get_pixel(x as i32, y as i32);
                    let rx = x as f32 * ca - y as f32 * sa;
                    let ry = x as f32 * sa + y as f32 * ca;
                    let ix = (rx / pitch).floor() as i32;
                    let iy = (ry / pitch).floor() as i32;
                    let fx = rx.rem_euclid(pitch);
                    let fy = ry.rem_euclid(pitch);
                    let in_x = fx < tw;
                    let in_y = fy < tw;
                    if !in_x && !in_y {
                        out.set_pixel(x, y, [orig[0] * 0.12, orig[1] * 0.12, orig[2] * 0.12, orig[3]]);
                        continue;
                    }
                    let warp_on_top = (ix + iy).rem_euclid(2) == 0;
                    let (tint, shade) = if in_x && (!in_y || warp_on_top) {
                        let cross = ((fx / tw) * PI).sin();
                        let along = 0.65 + 0.35 * ((fy / pitch) * PI).sin();
                        (warp, (1.0 - depth * 0.5) + depth * 0.5 * cross * along)
                    } else {
                        let cross = ((fy / tw) * PI).sin();
                        let along = 0.65 + 0.35 * ((fx / pitch) * PI).sin();
                        (weft, (1.0 - depth * 0.5) + depth * 0.5 * cross * along)
                    };
                    out.set_pixel(
                        x,
                        y,
                        [orig[0] * tint[0] * shade, orig[1] * tint[1] * shade, orig[2] * tint[2] * shade, orig[3]],
                    );
                }
            }
            Some(out)
        }
        _ => None,
    }
}
