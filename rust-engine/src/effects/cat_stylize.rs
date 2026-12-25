//! Stylize category (25 built-in effects: `ec.stylize.*`).
//! Real 32-bit float HDR Glow (threshold + multi-radius separable Gaussian + additive/screen),
//! Glass Relief, Plastic Shading, Cartoon, Find Edges, Emboss, Color Emboss, Kaleidoscope,
//! Mosaic, Hexagonal Tiles, Motion Tile, Edge Tile Repeat, Posterize, Threshold, Channel Threshold,
//! RGB Threshold, Roughen Edges, Scatter, Strobe Light, Vignette, Film Burn, Brush Strokes,
//! Block Reveal, Palette Map, Texturize.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use crate::model::{ImageF32, PropValue};
use rayon::prelude::*;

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
fn luma601(p: [f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

#[inline]
fn hash2(x: i32, y: i32, seed: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393))
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_274_126_177)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn vnoise2(x: f32, y: f32, seed: i32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2(ix, iy, seed);
    let b = hash2(ix + 1, iy, seed);
    let c = hash2(ix, iy + 1, seed);
    let d = hash2(ix + 1, iy + 1, seed);
    (a + (b - a) * u) + ((c + (d - c) * u) - (a + (b - a) * u)) * v
}

fn gaussian_blur(src: &ImageF32, sigma: f32) -> ImageF32 {
    if sigma <= 0.1 || src.is_empty() {
        return src.clone();
    }
    let r = (sigma * 2.6).ceil().clamp(1.0, 48.0) as i32;
    let k = crate::model::kernels::gaussian_weights(sigma, r);
    let data = crate::model::kernels::convolve_separable(
        &src.data,
        src.width as usize,
        src.height as usize,
        4,
        Some(&k),
        Some(&k),
        crate::model::kernels::Edge::Clamp,
    );
    ImageF32 { width: src.width, height: src.height, data }
}

/// Returns specifications for the Stylize category (25 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.stylize.ccblockload".to_string(),
            name: "Block Reveal".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccblockload"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("completion", "Completion", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("scans", "Scans", 4.0, 1.0, 10.0, ""),
                EffectParamSpec::slider("start_block_size", "Start Block Size", 64.0, 2.0, 512.0, "px"),
                EffectParamSpec::checkbox("block_aspect", "Keep Square Blocks", true),
            ],
        },
        EffectSpec {
            id: "ec.stylize.brushstrokes".to_string(),
            name: "Brush Strokes".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.brushstrokes"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::angle("stroke_angle", "Stroke Angle", 45.0),
                EffectParamSpec::slider("brush_size", "Brush Size", 4.0, 1.0, 32.0, "px"),
                EffectParamSpec::slider("stroke_length", "Stroke Length", 10.0, 1.0, 64.0, "px"),
                EffectParamSpec::slider("stroke_density", "Stroke Density", 1.5, 0.1, 10.0, ""),
                EffectParamSpec::slider("stroke_randomness", "Stroke Randomness", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.cartoon".to_string(),
            name: "Cartoon".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.cartoon"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("render", "Render", 0, &["Fill & Edges", "Fill", "Edges"]),
                EffectParamSpec::slider("detail_radius", "Detail Radius", 2.0, 0.5, 16.0, "px"),
                EffectParamSpec::slider("shading_steps", "Shading Steps", 5.0, 2.0, 32.0, ""),
                EffectParamSpec::slider("edge_threshold", "Edge Threshold", 12.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("edge_width", "Edge Width", 1.5, 0.5, 8.0, "px"),
                EffectParamSpec::color("edge_color", "Edge Color", [0.05, 0.05, 0.08, 1.0]),
                EffectParamSpec::slider("edge_opacity", "Edge Opacity", 100.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.ccthreshold".to_string(),
            name: "Channel Threshold".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccthreshold"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("threshold", "Threshold", 128.0, 0.0, 255.0, ""),
                EffectParamSpec::popup("channel", "Channel", 0, &["Luminance", "Red", "Green", "Blue", "Alpha"]),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.coloremboss".to_string(),
            name: "Color Emboss".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.coloremboss"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::angle("direction", "Direction", -45.0),
                EffectParamSpec::slider("relief", "Relief", 2.0, 0.0, 20.0, "px"),
                EffectParamSpec::slider("contrast", "Contrast", 150.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.ccrepetile".to_string(),
            name: "Edge Tile Repeat".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccrepetile"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("expand_right", "Expand Right", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::slider("expand_left", "Expand Left", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::slider("expand_down", "Expand Down", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::slider("expand_up", "Expand Up", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::popup("tiling", "Tiling", 0, &["Repeat", "Unfold", "Flip H", "Flip V", "Brick"]),
                EffectParamSpec::slider("blend_borders", "Blend Borders", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.emboss".to_string(),
            name: "Emboss".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.emboss"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::angle("direction", "Direction", -45.0),
                EffectParamSpec::slider("relief", "Relief", 2.0, 0.0, 20.0, "px"),
                EffectParamSpec::slider("contrast", "Contrast", 150.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.ccburnfilm".to_string(),
            name: "Film Burn".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccburnfilm"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("burn", "Burn", 45.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("random_seed", "Random Seed", 1.0, 0.0, 10000.0, ""),
                EffectParamSpec::color("scorch_color", "Scorch Color", [1.8, 0.55, 0.08, 1.0]),
            ],
        },
        EffectSpec {
            id: "ec.stylize.findedges".to_string(),
            name: "Find Edges".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.findedges"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.ccglass".to_string(),
            name: "Glass Relief".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccglass"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("softness", "Softness", 10.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("height", "Height", 25.0, -200.0, 200.0, ""),
                EffectParamSpec::slider("displacement", "Displacement", 60.0, -500.0, 500.0, ""),
                EffectParamSpec::slider("light_intensity", "Light Intensity", 100.0, 0.0, 400.0, "%"),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::angle("light_direction", "Light Direction", -45.0),
                EffectParamSpec::slider("specular", "Specular", 65.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("roughness", "Roughness", 0.12, 0.01, 1.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.stylize.glow".to_string(),
            name: "Glow".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.glow"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("glow_based_on", "Glow Based On", 0, &["Color Channels", "Alpha Channel"]),
                EffectParamSpec::slider("glow_threshold", "Glow Threshold", 60.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("glow_radius", "Glow Radius", 15.0, 0.0, 1000.0, "px"),
                EffectParamSpec::slider("glow_intensity", "Glow Intensity", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::popup("composite_original", "Composite Original", 0, &["On Top", "Behind", "None"]),
                EffectParamSpec::popup("glow_operation", "Glow Operation", 0, &["Add", "Screen", "Maximum"]),
                EffectParamSpec::popup("glow_colors", "Glow Colors", 0, &["Original Colors", "A & B Colors"]),
                EffectParamSpec::color("color_a", "Color A", [1.0, 0.85, 0.4, 1.0]),
                EffectParamSpec::color("color_b", "Color B", [0.4, 0.65, 1.0, 1.0]),
            ],
        },
        EffectSpec {
            id: "ec.stylize.cchextile".to_string(),
            name: "Hexagonal Tiles".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.cchextile"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("radius", "Radius", 28.0, 2.0, 500.0, "px"),
                EffectParamSpec::angle("rotate", "Rotate", 0.0),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::popup("fold_seam", "Fold Seam", 0, &["Repeat", "Mirror", "Average"]),
                EffectParamSpec::slider("smear", "Smear", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.cckaleida".to_string(),
            name: "Kaleidoscope".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.cckaleida"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("size", "Size", 60.0, 4.0, 1000.0, "px"),
                EffectParamSpec::popup("mirroring", "Mirroring", 0, &["Flower", "Starlish", "FlipFlop", "Wheel"]),
                EffectParamSpec::angle("rotation", "Rotation", 0.0),
                EffectParamSpec::slider("segments", "Mirror Segments", 8.0, 2.0, 32.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.stylize.mosaic".to_string(),
            name: "Mosaic".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.mosaic"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("horizontal_blocks", "Horizontal Blocks", 24.0, 1.0, 2000.0, ""),
                EffectParamSpec::slider("vertical_blocks", "Vertical Blocks", 16.0, 1.0, 2000.0, ""),
                EffectParamSpec::checkbox("sharp_colors", "Sharp Colors", false),
            ],
        },
        EffectSpec {
            id: "ec.stylize.motiontile".to_string(),
            name: "Motion Tile".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.motiontile"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("tile_center", "Tile Center", 0.5, 0.5),
                EffectParamSpec::slider("tile_width", "Tile Width", 100.0, 1.0, 500.0, "%"),
                EffectParamSpec::slider("tile_height", "Tile Height", 100.0, 1.0, 500.0, "%"),
                EffectParamSpec::slider("output_width", "Output Width", 100.0, 1.0, 500.0, "%"),
                EffectParamSpec::slider("output_height", "Output Height", 100.0, 1.0, 500.0, "%"),
                EffectParamSpec::checkbox("mirror_edges", "Mirror Edges", false),
                EffectParamSpec::angle("phase", "Phase", 0.0),
                EffectParamSpec::checkbox("horizontal_phase_shift", "Horizontal Phase Shift", false),
            ],
        },
        EffectSpec {
            id: "ec.stylize.ccmrsmoothie".to_string(),
            name: "Palette Map".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccmrsmoothie"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("color_low", "Shadow Color", [0.08, 0.04, 0.22, 1.0]),
                EffectParamSpec::color("color_mid", "Midtone Color", [0.85, 0.25, 0.45, 1.0]),
                EffectParamSpec::color("color_high", "Highlight Color", [1.0, 0.92, 0.55, 1.0]),
                EffectParamSpec::slider("phase", "Palette Phase", 0.0, -360.0, 360.0, "deg"),
                EffectParamSpec::slider("cycles", "Cycles", 1.0, 0.25, 10.0, ""),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.ccplastic".to_string(),
            name: "Plastic Shading".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccplastic"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("softness", "Softness", 8.0, 0.0, 64.0, "px"),
                EffectParamSpec::slider("height", "Height", 20.0, -200.0, 200.0, ""),
                EffectParamSpec::slider("cut_min", "Cut Min", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("light_intensity", "Light Intensity", 120.0, 0.0, 400.0, "%"),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::angle("light_direction", "Light Direction", -45.0),
                EffectParamSpec::slider("specular", "Specular", 85.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("roughness", "Roughness", 0.08, 0.01, 1.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.stylize.posterize".to_string(),
            name: "Posterize".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.posterize"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![EffectParamSpec::slider("level", "Level", 6.0, 2.0, 255.0, "")],
        },
        EffectSpec {
            id: "ec.stylize.ccthresholdrgb".to_string(),
            name: "RGB Threshold".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccthresholdrgb"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("red", "Red", 128.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("green", "Green", 128.0, 0.0, 255.0, ""),
                EffectParamSpec::slider("blue", "Blue", 128.0, 0.0, 255.0, ""),
                EffectParamSpec::checkbox("invert", "Invert", false),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.stylize.roughenedges".to_string(),
            name: "Roughen Edges".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.roughenedges"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("edge_type", "Edge Type", 0, &["Roughen", "Cut", "Spiky", "Photocopy"]),
                EffectParamSpec::slider("border", "Border", 8.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("edge_sharpness", "Edge Sharpness", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("fractal_influence", "Fractal Influence", 1.0, 0.0, 4.0, ""),
                EffectParamSpec::slider("scale", "Scale", 100.0, 5.0, 1000.0, "%"),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
            ],
        },
        EffectSpec {
            id: "ec.stylize.scatter".to_string(),
            name: "Scatter".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.scatter"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("scatter_amount", "Scatter Amount", 15.0, 0.0, 1000.0, "px"),
                EffectParamSpec::popup("grain", "Grain", 0, &["Horizontal and Vertical", "Horizontal", "Vertical"]),
                EffectParamSpec::checkbox("randomize_every_frame", "Randomize Every Frame", false),
            ],
        },
        EffectSpec {
            id: "ec.stylize.strobe".to_string(),
            name: "Strobe Light".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.strobe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("strobe_color", "Strobe Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("strobe_duration", "Strobe Duration (secs)", 0.1, 0.0, 10.0, "s"),
                EffectParamSpec::slider("strobe_period", "Strobe Period (secs)", 0.5, 0.01, 60.0, "s"),
                EffectParamSpec::slider("random_strobe_probability", "Random Strobe Probability", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("strobe", "Strobe", 0, &["Operates On Color Only", "Makes Layer Transparent"]),
                EffectParamSpec::popup("strobe_operator", "Strobe Operator", 0, &["Copy", "Add", "Screen", "Difference"]),
            ],
        },
        EffectSpec {
            id: "ec.stylize.texturize".to_string(),
            name: "Texturize".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.texturize"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::layer_ref("texture_layer", "Texture Layer"),
                EffectParamSpec::angle("light_direction", "Light Direction", -45.0),
                EffectParamSpec::slider("texture_contrast", "Texture Contrast", 1.0, -10.0, 10.0, ""),
                EffectParamSpec::popup("texture_placement", "Texture Placement", 0, &["Tile Texture", "Center Texture", "Stretch Texture to Fit"]),
            ],
        },
        EffectSpec {
            id: "ec.stylize.threshold".to_string(),
            name: "Threshold".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.threshold"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![EffectParamSpec::slider("level", "Level", 128.0, 0.0, 255.0, "")],
        },
        EffectSpec {
            id: "ec.stylize.ccvignette".to_string(),
            name: "Vignette".to_string(),
            category: "Stylize".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.stylize.ccvignette"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("amount", "Amount", 65.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("angle_of_view", "Angle of View", 55.0, 5.0, 175.0, "deg"),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::color("color", "Vignette Color", [0.0, 0.0, 0.0, 1.0]),
            ],
        },
    ]
}

fn relief_shade(
    input: &ImageF32,
    params: &HashMap<String, PropValue>,
    refract: bool,
) -> ImageF32 {
    let soft = pf32(params, &["softness", "Softness"], 8.0).max(0.5);
    let height = pf32(params, &["height", "Height"], 20.0);
    let disp = if refract { pf32(params, &["displacement", "Displacement"], 60.0) } else { 0.0 };
    let l_int = pf32(params, &["light_intensity", "Light Intensity"], 100.0) / 100.0;
    let l_col = pcolor(params, &["light_color", "Light Color"], [1.0, 1.0, 1.0, 1.0]);
    let l_dir = pf32(params, &["light_direction", "Light Direction"], -45.0).to_radians();
    let spec_k = pf32(params, &["specular", "Specular"], 65.0) / 100.0;
    let rough = pf32(params, &["roughness", "Roughness"], 0.12).clamp(0.01, 1.0);
    let shininess = (2.0 / (rough * rough)).clamp(4.0, 128.0);

    let blurred = gaussian_blur(input, soft * 0.35);
    let lx = l_dir.cos() * 0.65;
    let ly = l_dir.sin() * 0.65;
    let lz = 0.76;

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height as i32 {
        for x in 0..input.width as i32 {
            let hx1 = luma601(blurred.get_pixel_clamped(x + 1, y));
            let hx0 = luma601(blurred.get_pixel_clamped(x - 1, y));
            let hy1 = luma601(blurred.get_pixel_clamped(x, y + 1));
            let hy0 = luma601(blurred.get_pixel_clamped(x, y - 1));
            let gx = (hx1 - hx0) * height * 0.25;
            let gy = (hy1 - hy0) * height * 0.25;
            let nlen = (gx * gx + gy * gy + 1.0).sqrt();
            let nx = -gx / nlen;
            let ny = -gy / nlen;
            let nz = 1.0 / nlen;

            let base = if refract && disp.abs() > 0.01 {
                input.sample_bilinear_clamped(x as f32 + nx * disp * 0.4, y as f32 + ny * disp * 0.4)
            } else {
                input.get_pixel(x, y)
            };

            let ndotl = (nx * lx + ny * ly + nz * lz).max(0.0);
            let hx = lx;
            let hy = ly;
            let hz = lz + 1.0;
            let hlen = (hx * hx + hy * hy + hz * hz).sqrt();
            let ndoth = ((nx * hx + ny * hy + nz * hz) / hlen).max(0.0);
            let sp = ndoth.powf(shininess) * spec_k * l_int;
            let shade = 0.35 + 0.65 * ndotl * l_int;
            out.set_pixel(
                x as u32,
                y as u32,
                [
                    base[0] * shade + l_col[0] * sp,
                    base[1] * shade + l_col[1] * sp,
                    base[2] * shade + l_col[2] * sp,
                    base[3],
                ],
            );
        }
    }
    out
}

/// Applies Stylize category effects (`ec.stylize.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.stylize.") {
        return Some(input.clone());
    }
    let w = input.width as f32;
    let h = input.height as f32;

    match effect_id {
        "ec.stylize.glow" => {
            let based_on = pi32(params, &["glow_based_on", "Glow Based On"], 0);
            let thresh = (pf32(params, &["glow_threshold", "Glow Threshold"], 60.0) / 100.0).clamp(0.0, 4.0);
            let radius = pf32(params, &["glow_radius", "Glow Radius"], 15.0).max(0.0);
            let intensity = pf32(params, &["glow_intensity", "Glow Intensity"], 1.0).max(0.0);
            let comp_orig = pi32(params, &["composite_original", "Composite Original"], 0);
            let op = pi32(params, &["glow_operation", "Glow Operation"], 0);
            let color_mode = pi32(params, &["glow_colors", "Glow Colors"], 0);
            let col_a = pcolor(params, &["color_a", "Color A"], [1.0, 0.85, 0.4, 1.0]);
            let col_b = pcolor(params, &["color_b", "Color B"], [0.4, 0.65, 1.0, 1.0]);

            let sigma1 = (radius * 0.384).max(0.5);
            let sigma2 = (sigma1 * 2.2).min(48.0);
            if input.is_empty() {
                return Some(input.clone());
            }
            let iw = input.width as usize;
            let ih = input.height as usize;
            let b = crate::model::kernels::nonzero_bounds(&input.data, iw, ih, 4);
            let Some([bx0, by0, bx1, by1]) = b else {
                return Some(if comp_orig == 2 {
                    ImageF32::new(input.width, input.height)
                } else {
                    input.clone()
                });
            };

            // Fused 6-dispatch GPU Glow (1 upload + 1 readback) only when a GPU adapter is active.
            if crate::model::kernels::active_quality() == crate::model::kernels::RenderQuality::Full
                && (crate::gpu::should_dispatch_gpu(iw * ih)
                    || crate::gpu::active_backend() == crate::gpu::RenderBackend::Gpu)
            {
                let r1 = (sigma1 * 2.6).ceil().clamp(1.0, 48.0) as i32;
                let r2 = (sigma2 * 2.6).ceil().clamp(1.0, 48.0) as i32;
                let k1 = crate::model::kernels::gaussian_weights(sigma1, r1);
                let k2 = crate::model::kernels::gaussian_weights(sigma2, r2);
                let make_roi = |rad: usize| -> [usize; 4] {
                    [
                        bx0.saturating_sub(rad + 1),
                        by0.saturating_sub(rad + 1),
                        (bx1 + rad + 1).min(iw),
                        (by1 + rad + 1).min(ih),
                    ]
                };
                let gpu_params = crate::gpu::GpuGlowParams {
                    based_on,
                    color_mode,
                    comp_orig,
                    op,
                    thresh,
                    intensity,
                    col_a,
                    col_b,
                };
                if let Some(gpu_out) = crate::gpu::try_glow(
                    input,
                    gpu_params,
                    &k1,
                    &k2,
                    make_roi(r1 as usize),
                    make_roi(r2 as usize),
                ) {
                    return Some(gpu_out);
                }
            }

            // Compute bright-pass + dual-radius halos strictly inside the padded non-zero ROI.
            let pad = (sigma2 * 3.5).ceil() as usize + 2;
            let rx0 = bx0.saturating_sub(pad);
            let ry0 = by0.saturating_sub(pad);
            let rx1 = (bx1 + pad).min(iw);
            let ry1 = (by1 + pad).min(ih);
            let rw = rx1 - rx0;
            let rh = ry1 - ry0;
            let full_row = iw * 4;
            let roi_row = rw * 4;

            let mut bright = vec![0.0_f32; rw * rh * 4];
            let par = rayon::current_thread_index().is_none() && rw * rh >= 65_536;
            let extract_row = |(ry, brow): (usize, &mut [f32])| {
                let y = ry0 + ry;
                if y < by0 || y >= by1 {
                    return;
                }
                let irow = &input.data[y * full_row..(y + 1) * full_row];
                let sx0 = bx0 - rx0;
                let sx1 = bx1 - rx0;
                for rx in sx0..sx1 {
                    let x = rx0 + rx;
                    let io = x * 4;
                    let bo = rx * 4;
                    let p = [irow[io], irow[io + 1], irow[io + 2], irow[io + 3]];
                    if based_on == 1 {
                        let a = (p[3] - thresh).max(0.0);
                        brow[bo] = col_a[0] * a;
                        brow[bo + 1] = col_a[1] * a;
                        brow[bo + 2] = col_a[2] * a;
                        brow[bo + 3] = a;
                    } else if color_mode == 1 {
                        let l = luma601(p);
                        if l > thresh {
                            let t = ((l - thresh) / (1.0 - thresh).max(0.05)).clamp(0.0, 1.0);
                            let excess = (l - thresh) * 1.6;
                            brow[bo] = (col_b[0] + (col_a[0] - col_b[0]) * t) * excess;
                            brow[bo + 1] = (col_b[1] + (col_a[1] - col_b[1]) * t) * excess;
                            brow[bo + 2] = (col_b[2] + (col_a[2] - col_b[2]) * t) * excess;
                            brow[bo + 3] = p[3];
                        }
                    } else {
                        for c in 0..3 {
                            if p[c] > thresh {
                                brow[bo + c] = (p[c] - thresh) / (1.0 - thresh * 0.5).max(0.25);
                            }
                        }
                        brow[bo + 3] = p[3];
                    }
                }
            };
            if par {
                bright.par_chunks_exact_mut(roi_row).enumerate().for_each(extract_row);
            } else {
                bright.chunks_exact_mut(roi_row).enumerate().for_each(extract_row);
            }

            let (halo1, halo2) = if rw * rh <= 200_000 {
                let r1 = (sigma1 * 2.6).ceil().clamp(1.0, 48.0) as i32;
                let r2 = (sigma2 * 2.6).ceil().clamp(1.0, 48.0) as i32;
                let k1 = crate::model::kernels::gaussian_weights(sigma1, r1);
                let k2 = crate::model::kernels::gaussian_weights(sigma2, r2);
                (
                    crate::model::kernels::convolve_separable(
                        &bright,
                        rw,
                        rh,
                        4,
                        Some(&k1),
                        Some(&k1),
                        crate::model::kernels::Edge::Clamp,
                    ),
                    crate::model::kernels::convolve_separable(
                        &bright,
                        rw,
                        rh,
                        4,
                        Some(&k2),
                        Some(&k2),
                        crate::model::kernels::Edge::Clamp,
                    ),
                )
            } else {
                (
                    crate::model::kernels::gaussian_blur_4ch(
                        &bright,
                        rw,
                        rh,
                        sigma1,
                        sigma1,
                        crate::model::kernels::Edge::Clamp,
                    ),
                    crate::model::kernels::gaussian_blur_4ch(
                        &bright,
                        rw,
                        rh,
                        sigma2,
                        sigma2,
                        crate::model::kernels::Edge::Clamp,
                    ),
                )
            };

            let mut out = if comp_orig == 2 {
                ImageF32::new(input.width, input.height)
            } else {
                input.clone()
            };
            let comp_row = |(ry, orow): (usize, &mut [f32])| {
                let y = ry0 + ry;
                let irow = &input.data[y * full_row..(y + 1) * full_row];
                let h1row = &halo1[ry * roi_row..(ry + 1) * roi_row];
                let h2row = &halo2[ry * roi_row..(ry + 1) * roi_row];
                let oseg = &mut orow[rx0 * 4..rx1 * 4];
                let iseg = &irow[rx0 * 4..rx1 * 4];
                for (((op_px, o), h1), h2) in oseg
                    .chunks_exact_mut(4)
                    .zip(iseg.chunks_exact(4))
                    .zip(h1row.chunks_exact(4))
                    .zip(h2row.chunks_exact(4))
                {
                    let g = [
                        (h1[0] * 0.65 + h2[0] * 0.35) * intensity,
                        (h1[1] * 0.65 + h2[1] * 0.35) * intensity,
                        (h1[2] * 0.65 + h2[2] * 0.35) * intensity,
                        (h1[3] * 0.65 + h2[3] * 0.35).clamp(0.0, 1.0),
                    ];
                    if comp_orig == 2 {
                        op_px.copy_from_slice(&g);
                    } else {
                        for c in 0..3 {
                            op_px[c] = match op {
                                1 => 1.0 - (1.0 - o[c].min(1.0)) * (1.0 - g[c].min(1.0)) + (o[c] - 1.0).max(0.0) + (g[c] - 1.0).max(0.0),
                                2 => o[c].max(g[c]),
                                _ => o[c] + g[c],
                            };
                        }
                        op_px[3] = o[3].max(g[3]).clamp(0.0, 1.0);
                    }
                }
            };
            if par {
                out.data[ry0 * full_row..ry1 * full_row]
                    .par_chunks_exact_mut(full_row)
                    .enumerate()
                    .for_each(comp_row);
            } else {
                out.data[ry0 * full_row..ry1 * full_row]
                    .chunks_exact_mut(full_row)
                    .enumerate()
                    .for_each(comp_row);
            }
            Some(out)
        }
        "ec.stylize.ccglass" => Some(relief_shade(input, params, true)),
        "ec.stylize.ccplastic" => Some(relief_shade(input, params, false)),
        "ec.stylize.cartoon" => {
            let render = pi32(params, &["render", "Render"], 0);
            let detail = pf32(params, &["detail_radius", "Detail Radius"], 2.0).max(0.5);
            let steps = pf32(params, &["shading_steps", "Shading Steps"], 5.0).clamp(2.0, 32.0);
            let ethresh = (pf32(params, &["edge_threshold", "Edge Threshold"], 12.0) / 100.0).clamp(0.01, 1.0);
            let ecol = pcolor(params, &["edge_color", "Edge Color"], [0.05, 0.05, 0.08, 1.0]);
            let eop = (pf32(params, &["edge_opacity", "Edge Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);

            let smooth = gaussian_blur(input, detail * 0.7);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height as i32 {
                for x in 0..input.width as i32 {
                    let s = smooth.get_pixel(x, y);
                    // Quantized cel shading
                    let q = [
                        (s[0] * steps).round() / steps,
                        (s[1] * steps).round() / steps,
                        (s[2] * steps).round() / steps,
                        s[3],
                    ];
                    // Sobel ink edge magnitude
                    let tl = luma601(smooth.get_pixel_clamped(x - 1, y - 1));
                    let tc = luma601(smooth.get_pixel_clamped(x, y - 1));
                    let tr = luma601(smooth.get_pixel_clamped(x + 1, y - 1));
                    let ml = luma601(smooth.get_pixel_clamped(x - 1, y));
                    let mr = luma601(smooth.get_pixel_clamped(x + 1, y));
                    let bl = luma601(smooth.get_pixel_clamped(x - 1, y + 1));
                    let bc = luma601(smooth.get_pixel_clamped(x, y + 1));
                    let br = luma601(smooth.get_pixel_clamped(x + 1, y + 1));
                    let gx = -tl + tr - 2.0 * ml + 2.0 * mr - bl + br;
                    let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
                    let mag = gx.hypot(gy);
                    let edge = ((mag - ethresh) / (ethresh * 0.5).max(0.02)).clamp(0.0, 1.0) * eop;

                    let res = match render {
                        1 => q,
                        2 => [ecol[0], ecol[1], ecol[2], (edge * s[3]).clamp(0.0, 1.0)],
                        _ => [
                            q[0] * (1.0 - edge) + ecol[0] * edge,
                            q[1] * (1.0 - edge) + ecol[1] * edge,
                            q[2] * (1.0 - edge) + ecol[2] * edge,
                            s[3],
                        ],
                    };
                    out.set_pixel(x as u32, y as u32, res);
                }
            }
            Some(out)
        }
        "ec.stylize.findedges" => {
            let invert = pbool(params, &["invert", "Invert"], false);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height as i32 {
                for x in 0..input.width as i32 {
                    let orig = input.get_pixel(x, y);
                    let mut edge_rgb = [0.0_f32; 3];
                    for c in 0..3 {
                        let gx = -input.get_pixel_clamped(x - 1, y - 1)[c]
                            + input.get_pixel_clamped(x + 1, y - 1)[c]
                            - 2.0 * input.get_pixel_clamped(x - 1, y)[c]
                            + 2.0 * input.get_pixel_clamped(x + 1, y)[c]
                            - input.get_pixel_clamped(x - 1, y + 1)[c]
                            + input.get_pixel_clamped(x + 1, y + 1)[c];
                        let gy = -input.get_pixel_clamped(x - 1, y - 1)[c]
                            - 2.0 * input.get_pixel_clamped(x, y - 1)[c]
                            - input.get_pixel_clamped(x + 1, y - 1)[c]
                            + input.get_pixel_clamped(x - 1, y + 1)[c]
                            + 2.0 * input.get_pixel_clamped(x, y + 1)[c]
                            + input.get_pixel_clamped(x + 1, y + 1)[c];
                        let m = gx.hypot(gy);
                        edge_rgb[c] = if invert { m } else { (1.0 - m).max(0.0) };
                    }
                    out.set_pixel(
                        x as u32,
                        y as u32,
                        [
                            edge_rgb[0] * (1.0 - blend) + orig[0] * blend,
                            edge_rgb[1] * (1.0 - blend) + orig[1] * blend,
                            edge_rgb[2] * (1.0 - blend) + orig[2] * blend,
                            orig[3],
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.stylize.emboss" | "ec.stylize.coloremboss" => {
            let color_mode = effect_id == "ec.stylize.coloremboss";
            let dir = pf32(params, &["direction", "Direction"], -45.0).to_radians();
            let relief = pf32(params, &["relief", "Relief"], 2.0).max(0.1);
            let contrast = pf32(params, &["contrast", "Contrast"], 150.0) / 100.0;
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let dx = dir.cos() * relief;
            let dy = dir.sin() * relief;

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let orig = input.get_pixel(x as i32, y as i32);
                    let p1 = input.sample_bilinear_clamped(x as f32 + dx, y as f32 + dy);
                    let p0 = input.sample_bilinear_clamped(x as f32 - dx, y as f32 - dy);
                    let mut res = [0.0_f32; 4];
                    for c in 0..3 {
                        let d = (p1[c] - p0[c]) * contrast;
                        let val = if color_mode { orig[c] + d } else { 0.5 + d };
                        res[c] = val * (1.0 - blend) + orig[c] * blend;
                    }
                    res[3] = orig[3];
                    out.set_pixel(x, y, res);
                }
            }
            Some(out)
        }
        "ec.stylize.cckaleida" => {
            let raw_c = pvec2(params, &["center", "Center"], [0.5, 0.5]);
            let cx = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[0] * w } else { raw_c[0] };
            let cy = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[1] * h } else { raw_c[1] };
            let rot = pf32(params, &["rotation", "Rotation"], 0.0).to_radians();
            let segs = pf32(params, &["segments", "Mirror Segments"], 8.0).clamp(2.0, 32.0);
            let sector = TAU / segs;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = x as f32 + 0.5 - cx;
                    let dy = y as f32 + 0.5 - cy;
                    let r = dx.hypot(dy);
                    let mut a = (dy.atan2(dx) - rot).rem_euclid(sector);
                    if a > sector * 0.5 {
                        a = sector - a;
                    }
                    let sx = (cx + (a + rot).cos() * r).rem_euclid(w);
                    let sy = (cy + (a + rot).sin() * r).rem_euclid(h);
                    out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
                }
            }
            Some(out)
        }
        "ec.stylize.mosaic" => {
            let hb = pf32(params, &["horizontal_blocks", "Horizontal Blocks"], 24.0).clamp(1.0, w.max(1.0));
            let vb = pf32(params, &["vertical_blocks", "Vertical Blocks"], 16.0).clamp(1.0, h.max(1.0));
            let sharp = pbool(params, &["sharp_colors", "Sharp Colors"], false);
            let bw = w / hb;
            let bh = h / vb;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let by = (y as f32 / bh).floor();
                let cy = ((by + 0.5) * bh).clamp(0.0, h - 1.0);
                for x in 0..input.width {
                    let bx = (x as f32 / bw).floor();
                    let cx = ((bx + 0.5) * bw).clamp(0.0, w - 1.0);
                    let p = if sharp {
                        input.get_pixel_clamped(cx as i32, cy as i32)
                    } else {
                        // 2x2 sub-sample average inside the mosaic cell
                        let p00 = input.sample_bilinear_clamped(cx - bw * 0.25, cy - bh * 0.25);
                        let p10 = input.sample_bilinear_clamped(cx + bw * 0.25, cy - bh * 0.25);
                        let p01 = input.sample_bilinear_clamped(cx - bw * 0.25, cy + bh * 0.25);
                        let p11 = input.sample_bilinear_clamped(cx + bw * 0.25, cy + bh * 0.25);
                        [
                            (p00[0] + p10[0] + p01[0] + p11[0]) * 0.25,
                            (p00[1] + p10[1] + p01[1] + p11[1]) * 0.25,
                            (p00[2] + p10[2] + p01[2] + p11[2]) * 0.25,
                            (p00[3] + p10[3] + p01[3] + p11[3]) * 0.25,
                        ]
                    };
                    out.set_pixel(x, y, p);
                }
            }
            Some(out)
        }
        "ec.stylize.cchextile" => {
            let rad = pf32(params, &["radius", "Radius"], 28.0).clamp(2.0, 500.0);
            let rot = pf32(params, &["rotate", "Rotate"], 0.0).to_radians();
            let (sr, cr) = rot.sin_cos();
            let sqrt3 = 3.0_f32.sqrt();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let rx = (x as f32 - w * 0.5) * cr - (y as f32 - h * 0.5) * sr;
                    let ry = (x as f32 - w * 0.5) * sr + (y as f32 - h * 0.5) * cr;
                    // Axial hexagonal coordinates
                    let q = (sqrt3 / 3.0 * rx - 1.0 / 3.0 * ry) / rad;
                    let r = (2.0 / 3.0 * ry) / rad;
                    let s = -q - r;
                    let mut rq = q.round();
                    let mut rr = r.round();
                    let rs = s.round();
                    let dq = (rq - q).abs();
                    let dr = (rr - r).abs();
                    let ds = (rs - s).abs();
                    if dq > dr && dq > ds {
                        rq = -rr - rs;
                    } else if dr > ds {
                        rr = -rq - rs;
                    }
                    let hx = rad * sqrt3 * (rq + rr * 0.5);
                    let hy = rad * 1.5 * rr;
                    let cx = (hx * cr + hy * sr + w * 0.5).clamp(0.0, w - 1.0);
                    let cy = (-hx * sr + hy * cr + h * 0.5).clamp(0.0, h - 1.0);
                    out.set_pixel(x, y, input.sample_bilinear_clamped(cx, cy));
                }
            }
            Some(out)
        }
        "ec.stylize.motiontile" => {
            let tw = (pf32(params, &["tile_width", "Tile Width"], 100.0) / 100.0).clamp(0.02, 5.0);
            let th = (pf32(params, &["tile_height", "Tile Height"], 100.0) / 100.0).clamp(0.02, 5.0);
            let mirror = pbool(params, &["mirror_edges", "Mirror Edges"], false);
            let phase = pf32(params, &["phase", "Phase"], 0.0) / 360.0;
            let hshift = pbool(params, &["horizontal_phase_shift", "Horizontal Phase Shift"], false);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let mut u = (x as f32 / w) / tw;
                    let mut v = (y as f32 / h) / th;
                    if hshift {
                        u += v.floor() * phase;
                    } else {
                        v += u.floor() * phase;
                    }
                    let fold = |t: f32| -> f32 {
                        if mirror {
                            let m = t.rem_euclid(2.0);
                            if m > 1.0 { 2.0 - m } else { m }
                        } else {
                            t.rem_euclid(1.0)
                        }
                    };
                    let sx = fold(u) * (w - 1.0);
                    let sy = fold(v) * (h - 1.0);
                    out.set_pixel(x, y, input.sample_bilinear_clamped(sx, sy));
                }
            }
            Some(out)
        }
        "ec.stylize.ccrepetile" => {
            let er = pf32(params, &["expand_right", "Expand Right"], 0.0).round().max(0.0) as u32;
            let el = pf32(params, &["expand_left", "Expand Left"], 0.0).round().max(0.0) as u32;
            let ed = pf32(params, &["expand_down", "Expand Down"], 0.0).round().max(0.0) as u32;
            let eu = pf32(params, &["expand_up", "Expand Up"], 0.0).round().max(0.0) as u32;
            let mode = pi32(params, &["tiling", "Tiling"], 0);
            let nw = (input.width + er + el).min(4096);
            let nh = (input.height + ed + eu).min(4096);
            let mut out = ImageF32::new(nw, nh);
            for y in 0..nh {
                let sy_raw = y as i32 - eu as i32;
                let ty = sy_raw.div_euclid(input.height as i32);
                let mut ly = sy_raw.rem_euclid(input.height as i32);
                if (mode == 1 || mode == 3) && ty.rem_euclid(2) != 0 {
                    ly = input.height as i32 - 1 - ly;
                }
                for x in 0..nw {
                    let sx_raw = x as i32 - el as i32;
                    let tx = sx_raw.div_euclid(input.width as i32);
                    let mut lx = sx_raw.rem_euclid(input.width as i32);
                    if (mode == 1 || mode == 2) && tx.rem_euclid(2) != 0 {
                        lx = input.width as i32 - 1 - lx;
                    }
                    out.set_pixel(x, y, input.get_pixel(lx, ly));
                }
            }
            Some(out)
        }
        "ec.stylize.posterize" => {
            let level = pf32(params, &["level", "Level"], 6.0).clamp(2.0, 255.0);
            let step = level - 1.0;
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                px[0] = (px[0] * step).round() / step;
                px[1] = (px[1] * step).round() / step;
                px[2] = (px[2] * step).round() / step;
            }
            Some(out)
        }
        "ec.stylize.threshold" => {
            let level = (pf32(params, &["level", "Level"], 128.0) / 255.0).clamp(0.0, 1.0);
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                let v = if luma601([px[0], px[1], px[2], px[3]]) >= level { 1.0 } else { 0.0 };
                px[0] = v;
                px[1] = v;
                px[2] = v;
            }
            Some(out)
        }
        "ec.stylize.ccthreshold" => {
            let thresh = (pf32(params, &["threshold", "Threshold"], 128.0) / 255.0).clamp(0.0, 1.0);
            let ch = pi32(params, &["channel", "Channel"], 0);
            let inv = pbool(params, &["invert", "Invert"], false);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                let src = match ch {
                    1 => px[0],
                    2 => px[1],
                    3 => px[2],
                    4 => px[3],
                    _ => luma601([px[0], px[1], px[2], px[3]]),
                };
                let mut v = if src >= thresh { 1.0 } else { 0.0 };
                if inv {
                    v = 1.0 - v;
                }
                for c in 0..3 {
                    px[c] = v * (1.0 - blend) + px[c] * blend;
                }
            }
            Some(out)
        }
        "ec.stylize.ccthresholdrgb" => {
            let tr = (pf32(params, &["red", "Red"], 128.0) / 255.0).clamp(0.0, 1.0);
            let tg = (pf32(params, &["green", "Green"], 128.0) / 255.0).clamp(0.0, 1.0);
            let tb = (pf32(params, &["blue", "Blue"], 128.0) / 255.0).clamp(0.0, 1.0);
            let inv = pbool(params, &["invert", "Invert"], false);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                let t = [tr, tg, tb];
                for c in 0..3 {
                    let mut v = if px[c] >= t[c] { 1.0 } else { 0.0 };
                    if inv {
                        v = 1.0 - v;
                    }
                    px[c] = v * (1.0 - blend) + px[c] * blend;
                }
            }
            Some(out)
        }
        "ec.stylize.roughenedges" => {
            let border = pf32(params, &["border", "Border"], 8.0).max(0.5);
            let sharp = pf32(params, &["edge_sharpness", "Edge Sharpness"], 1.0).max(0.1);
            let inf = pf32(params, &["fractal_influence", "Fractal Influence"], 1.0);
            let scale = (pf32(params, &["scale", "Scale"], 100.0) / 100.0).max(0.05) * 18.0;
            let evol = (pf32(params, &["evolution", "Evolution"], 0.0) as i32).wrapping_add(17);

            let blurred = gaussian_blur(input, (border * 0.4).min(24.0));
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let a_soft = blurred.get_pixel(x as i32, y as i32)[3];
                    let n = vnoise2(x as f32 / scale, y as f32 / scale, evol)
                        + 0.5 * vnoise2(x as f32 / (scale * 0.5), y as f32 / (scale * 0.5), evol + 31);
                    let n_norm = n / 1.5;
                    let a_new = ((a_soft - 0.5 + (n_norm - 0.5) * inf) * (2.0 + sharp * 4.0) + 0.5).clamp(0.0, 1.0);
                    let mut p = input.get_pixel(x as i32, y as i32);
                    p[3] = a_new;
                    out.set_pixel(x, y, p);
                }
            }
            Some(out)
        }
        "ec.stylize.scatter" => {
            let amt = pf32(params, &["scatter_amount", "Scatter Amount"], 15.0).clamp(0.0, 1000.0);
            let grain = pi32(params, &["grain", "Grain"], 0);
            let rand_frame = pbool(params, &["randomize_every_frame", "Randomize Every Frame"], false);
            let seed = if rand_frame { (ctx.time * ctx.fps.max(1.0)) as i32 } else { 42 };
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = if grain == 2 { 0.0 } else { (hash2(x as i32, y as i32, seed) - 0.5) * 2.0 * amt };
                    let dy = if grain == 1 { 0.0 } else { (hash2(x as i32, y as i32, seed + 99) - 0.5) * 2.0 * amt };
                    out.set_pixel(x, y, input.sample_bilinear_clamped(x as f32 + dx, y as f32 + dy));
                }
            }
            Some(out)
        }
        "ec.stylize.strobe" => {
            let col = pcolor(params, &["strobe_color", "Strobe Color"], [1.0, 1.0, 1.0, 1.0]);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let dur = pf32(params, &["strobe_duration", "Strobe Duration (secs)"], 0.1).max(0.0);
            let period = pf32(params, &["strobe_period", "Strobe Period (secs)"], 0.5).max(0.005);
            let mode = pi32(params, &["strobe", "Strobe"], 0);
            let op = pi32(params, &["strobe_operator", "Strobe Operator"], 0);
            let active = (ctx.time as f32).rem_euclid(period) < dur;
            if !active {
                return Some(input.clone());
            }
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                if mode == 1 {
                    px[3] *= blend;
                } else {
                    for c in 0..3 {
                        let s = match op {
                            1 => px[c] + col[c],
                            2 => 1.0 - (1.0 - px[c].min(1.0)) * (1.0 - col[c].min(1.0)),
                            3 => (px[c] - col[c]).abs(),
                            _ => col[c],
                        };
                        px[c] = s * (1.0 - blend) + px[c] * blend;
                    }
                }
            }
            Some(out)
        }
        "ec.stylize.ccvignette" => {
            let amt = (pf32(params, &["amount", "Amount"], 65.0) / 100.0).clamp(0.0, 2.0);
            let fov = pf32(params, &["angle_of_view", "Angle of View"], 55.0).clamp(5.0, 175.0).to_radians();
            let raw_c = pvec2(params, &["center", "Center"], [0.5, 0.5]);
            let cx = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[0] * w } else { raw_c[0] };
            let cy = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[1] * h } else { raw_c[1] };
            let vcol = pcolor(params, &["color", "Vignette Color"], [0.0, 0.0, 0.0, 1.0]);
            let max_r = (w * 0.5).hypot(h * 0.5).max(1.0);
            let tan_half = (fov * 0.5).tan();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let r = (x as f32 - cx).hypot(y as f32 - cy) / max_r;
                    // Natural cos^4 optical lens vignetting
                    let theta = (r * tan_half).atan();
                    let cos4 = theta.cos().powi(4);
                    let factor = (1.0 - amt * (1.0 - cos4)).clamp(0.0, 1.0);
                    let p = input.get_pixel(x as i32, y as i32);
                    out.set_pixel(
                        x,
                        y,
                        [
                            p[0] * factor + vcol[0] * (1.0 - factor),
                            p[1] * factor + vcol[1] * (1.0 - factor),
                            p[2] * factor + vcol[2] * (1.0 - factor),
                            p[3],
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.stylize.ccburnfilm" => {
            let burn = (pf32(params, &["burn", "Burn"], 45.0) / 100.0).clamp(0.0, 1.0);
            let seed = pf32(params, &["random_seed", "Random Seed"], 1.0) as i32;
            let scorch = pcolor(params, &["scorch_color", "Scorch Color"], [1.8, 0.55, 0.08, 1.0]);
            let scale = w.min(h) * 0.14;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let n = vnoise2(x as f32 / scale, y as f32 / scale, seed) * 0.65
                        + vnoise2(x as f32 / (scale * 0.4), y as f32 / (scale * 0.4), seed + 19) * 0.35;
                    let p = input.get_pixel(x as i32, y as i32);
                    let edge = n - burn;
                    if edge < 0.0 {
                        out.set_pixel(x, y, [0.0; 4]);
                    } else if edge < 0.12 {
                        let t = 1.0 - edge / 0.12;
                        let glow = t * t;
                        out.set_pixel(
                            x,
                            y,
                            [
                                p[0] * (1.0 - t) + scorch[0] * glow,
                                p[1] * (1.0 - t) + scorch[1] * glow,
                                p[2] * (1.0 - t) + scorch[2] * glow,
                                p[3],
                            ],
                        );
                    } else {
                        out.set_pixel(x, y, p);
                    }
                }
            }
            Some(out)
        }
        "ec.stylize.brushstrokes" => {
            let angle = pf32(params, &["stroke_angle", "Stroke Angle"], 45.0).to_radians();
            let bsize = pf32(params, &["brush_size", "Brush Size"], 4.0).clamp(1.0, 24.0);
            let len = pf32(params, &["stroke_length", "Stroke Length"], 10.0).clamp(1.0, 48.0);
            let rand_amt = pf32(params, &["stroke_randomness", "Stroke Randomness"], 1.0);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let (sa, ca) = angle.sin_cos();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let gx = (x as f32 / bsize).floor() as i32;
                    let gy = (y as f32 / bsize).floor() as i32;
                    let jitter = (hash2(gx, gy, 73) - 0.5) * len * (0.4 + rand_amt * 0.3);
                    let sx = x as f32 + ca * jitter;
                    let sy = y as f32 + sa * jitter;
                    let stroke_px = input.sample_bilinear_clamped(sx, sy);
                    let orig = input.get_pixel(x as i32, y as i32);
                    out.set_pixel(
                        x,
                        y,
                        [
                            stroke_px[0] * (1.0 - blend) + orig[0] * blend,
                            stroke_px[1] * (1.0 - blend) + orig[1] * blend,
                            stroke_px[2] * (1.0 - blend) + orig[2] * blend,
                            orig[3],
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.stylize.ccblockload" => {
            let comp = (pf32(params, &["completion", "Completion"], 50.0) / 100.0).clamp(0.0, 1.0);
            let start_sz = pf32(params, &["start_block_size", "Start Block Size"], 64.0).max(1.0);
            let cur_sz = (start_sz * (1.0 - comp).powf(1.5)).max(1.0);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let cy = (((y as f32 / cur_sz).floor() + 0.5) * cur_sz).clamp(0.0, h - 1.0);
                for x in 0..input.width {
                    let cx = (((x as f32 / cur_sz).floor() + 0.5) * cur_sz).clamp(0.0, w - 1.0);
                    out.set_pixel(x, y, input.sample_bilinear_clamped(cx, cy));
                }
            }
            Some(out)
        }
        "ec.stylize.ccmrsmoothie" => {
            let lo = pcolor(params, &["color_low", "Shadow Color"], [0.08, 0.04, 0.22, 1.0]);
            let mid = pcolor(params, &["color_mid", "Midtone Color"], [0.85, 0.25, 0.45, 1.0]);
            let hi = pcolor(params, &["color_high", "Highlight Color"], [1.0, 0.92, 0.55, 1.0]);
            let phase = pf32(params, &["phase", "Palette Phase"], 0.0) / 360.0;
            let cycles = pf32(params, &["cycles", "Cycles"], 1.0).max(0.1);
            let blend = (pf32(params, &["blend_with_original", "Blend With Original"], 0.0) / 100.0).clamp(0.0, 1.0);
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                let t = (luma601([px[0], px[1], px[2], px[3]]) * cycles + phase).rem_euclid(1.0);
                let mapped = if t < 0.5 {
                    let u = t * 2.0;
                    [lo[0] + (mid[0] - lo[0]) * u, lo[1] + (mid[1] - lo[1]) * u, lo[2] + (mid[2] - lo[2]) * u]
                } else {
                    let u = (t - 0.5) * 2.0;
                    [mid[0] + (hi[0] - mid[0]) * u, mid[1] + (hi[1] - mid[1]) * u, mid[2] + (hi[2] - mid[2]) * u]
                };
                for c in 0..3 {
                    px[c] = mapped[c] * (1.0 - blend) + px[c] * blend;
                }
            }
            Some(out)
        }
        "ec.stylize.texturize" => {
            let dir = pf32(params, &["light_direction", "Light Direction"], -45.0).to_radians();
            let contrast = pf32(params, &["texture_contrast", "Texture Contrast"], 1.0);
            let tex = params
                .get("texture_layer")
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id))
                .unwrap_or(input);
            let lx = dir.cos();
            let ly = dir.sin();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height as i32 {
                for x in 0..input.width as i32 {
                    let tx = x.rem_euclid(tex.width as i32);
                    let ty = y.rem_euclid(tex.height as i32);
                    let gx = luma601(tex.get_pixel_clamped(tx + 1, ty)) - luma601(tex.get_pixel_clamped(tx - 1, ty));
                    let gy = luma601(tex.get_pixel_clamped(tx, ty + 1)) - luma601(tex.get_pixel_clamped(tx, ty - 1));
                    let bump = (gx * lx + gy * ly) * contrast * 0.85;
                    let p = input.get_pixel(x, y);
                    out.set_pixel(x as u32, y as u32, [p[0] + bump, p[1] + bump, p[2] + bump, p[3]]);
                }
            }
            let _ = PI;
            Some(out)
        }
        _ => None,
    }
}
