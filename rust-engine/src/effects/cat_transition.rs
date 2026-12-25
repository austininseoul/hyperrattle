//! Transition category (17 built-in effects: `ec.transition.*`).
//! Real 32-bit float HDR animated transitions driven by `completion` (`0..=100%`):
//! Block Dissolve, Card Wipe, Glass Wipe, Gradient Wipe, Grid Wipe, Iris Wipe, Light Wipe,
//! Line Sweep, Linear Wipe, Luminance Image Wipe, Radial Scale Wipe, Radial Wipe, Scale Wipe,
//! Serrated Wipe, Twist Wipe, Venetian Blinds, Warp Dissolve.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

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

fn pvec2(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 2]) -> [f32; 2] {
    for &k in keys {
        if let Some(v) = params.get(k).and_then(|v| v.as_vec2()) {
            return [v[0] as f32, v[1] as f32];
        }
    }
    default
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
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if span.abs() < 1e-6 {
        return if x >= edge0 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn completion(params: &HashMap<String, PropValue>) -> f32 {
    (pf32(params, &["completion", "Transition Completion", "Completion"], 0.0) / 100.0).clamp(0.0, 1.0)
}

#[inline]
fn luma601(p: [f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

/// Returns specifications for the Transition category (17 effects).
pub fn specs() -> Vec<EffectSpec> {
    let comp = || EffectParamSpec::slider("completion", "Transition Completion", 0.0, 0.0, 100.0, "%");
    vec![
        EffectSpec {
            id: "ec.transition.blockdissolve".to_string(),
            name: "Block Dissolve".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.blockdissolve"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::slider("block_width", "Block Width", 16.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("block_height", "Block Height", 16.0, 1.0, 2000.0, "px"),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 500.0, "px"),
                EffectParamSpec::checkbox("soft_edges", "Soft Edges", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.cardwipe".to_string(),
            name: "Card Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.cardwipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::slider("transition_width", "Transition Width", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("rows", "Rows", 6.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("columns", "Columns", 10.0, 1.0, 200.0, ""),
                EffectParamSpec::popup("flip_axis", "Flip Axis", 0, &["Y (Horizontal)", "X (Vertical)"]),
                EffectParamSpec::popup("flip_order", "Flip Order", 0, &["Left to Right", "Top to Bottom", "Random", "Center Out"]),
                EffectParamSpec::layer_ref("back_layer", "Back Layer"),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccglasswipe".to_string(),
            name: "Glass Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccglasswipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::angle("angle", "Angle", 45.0),
                EffectParamSpec::slider("softness", "Softness", 18.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("refraction", "Refraction", 30.0, 0.0, 200.0, "px"),
                EffectParamSpec::checkbox("reverse", "Reverse Transition", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.gradientwipe".to_string(),
            name: "Gradient Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.gradientwipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::slider("softness", "Transition Softness", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::layer_ref("gradient_layer", "Gradient Layer"),
                EffectParamSpec::popup("gradient_placement", "Gradient Placement", 0, &["Stretch Gradient to Fit", "Tile Gradient", "Center Gradient"]),
                EffectParamSpec::checkbox("invert_gradient", "Invert Gradient", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccgridwipe".to_string(),
            name: "Grid Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccgridwipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("tiles", "Tiles", 12.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("border", "Feather", 6.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("reverse", "Reverse", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.iriswipe".to_string(),
            name: "Iris Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.iriswipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("iris_center", "Iris Center", 0.5, 0.5),
                EffectParamSpec::slider("iris_points", "Iris Points", 6.0, 3.0, 32.0, ""),
                EffectParamSpec::slider("outer_radius", "Outer Radius", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::slider("inner_radius", "Inner Radius", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::angle("rotation", "Rotation", 0.0),
                EffectParamSpec::slider("feather", "Feather", 4.0, 0.0, 500.0, "px"),
                comp(),
            ],
        },
        EffectSpec {
            id: "ec.transition.cclightwipe".to_string(),
            name: "Light Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.cclightwipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::popup("shape", "Shape", 0, &["Square", "Circle", "Horizontal Doors", "Vertical Doors"]),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("edge_intensity", "Edge Intensity", 1.8, 0.0, 8.0, ""),
                EffectParamSpec::slider("edge_thickness", "Edge Thickness", 12.0, 1.0, 200.0, "px"),
                EffectParamSpec::checkbox("reverse", "Reverse", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.cclinesweep".to_string(),
            name: "Line Sweep".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.cclinesweep"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::angle("angle", "Angle", 0.0),
                EffectParamSpec::slider("lines", "Lines", 24.0, 1.0, 400.0, ""),
                EffectParamSpec::slider("feather", "Feather", 4.0, 0.0, 100.0, "px"),
                EffectParamSpec::checkbox("reverse", "Reverse", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.linearwipe".to_string(),
            name: "Linear Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.linearwipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::angle("wipe_angle", "Wipe Angle", 90.0),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 5000.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccimagewipe".to_string(),
            name: "Luminance Image Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccimagewipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::slider("softness", "Softness", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::layer_ref("gradient_layer", "Gradient Layer"),
                EffectParamSpec::checkbox("reverse", "Reverse", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccradialscalewipe".to_string(),
            name: "Radial Scale Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccradialscalewipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::checkbox("reverse", "Reverse", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.radialwipe".to_string(),
            name: "Radial Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.radialwipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::angle("start_angle", "Start Angle", 0.0),
                EffectParamSpec::point2d("wipe_center", "Wipe Center", 0.5, 0.5),
                EffectParamSpec::popup("wipe", "Wipe", 0, &["Clockwise", "Counterclockwise", "Both"]),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 32000.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccscalewipe".to_string(),
            name: "Scale Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccscalewipe"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::angle("direction", "Direction", 0.0),
                EffectParamSpec::slider("stretch", "Stretch", 4.0, 0.5, 25.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccjaws".to_string(),
            name: "Serrated Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccjaws"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::popup("shape", "Shape", 0, &["Sawtooth", "Sine", "Square"]),
                EffectParamSpec::slider("height", "Height", 40.0, 0.0, 400.0, "px"),
                EffectParamSpec::slider("width", "Width", 48.0, 2.0, 400.0, "px"),
                EffectParamSpec::angle("direction", "Direction", 0.0),
                EffectParamSpec::slider("feather", "Feather", 2.0, 0.0, 100.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.transition.cctwister".to_string(),
            name: "Twist Wipe".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.cctwister"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::slider("twist", "Twist", 45.0, -360.0, 360.0, "deg"),
                EffectParamSpec::layer_ref("back_layer", "Back Layer"),
                EffectParamSpec::checkbox("flip_horizontal", "Horizontal Twist", false),
            ],
        },
        EffectSpec {
            id: "ec.transition.venetian".to_string(),
            name: "Venetian Blinds".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.venetian"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::angle("direction", "Direction", 0.0),
                EffectParamSpec::slider("width", "Width", 20.0, 1.0, 32000.0, "px"),
                EffectParamSpec::slider("feather", "Feather", 0.0, 0.0, 32000.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.transition.ccwarpomatic".to_string(),
            name: "Warp Dissolve".to_string(),
            category: "Transition".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.transition.ccwarpomatic"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                comp(),
                EffectParamSpec::slider("warp_amount", "Warp Amount", 65.0, 0.0, 400.0, "px"),
                EffectParamSpec::slider("frequency", "Wave Frequency", 5.0, 0.5, 40.0, ""),
                EffectParamSpec::angle("direction", "Direction", 30.0),
                EffectParamSpec::checkbox("reverse", "Reverse", false),
            ],
        },
    ]
}

/// Applies Transition category effects (`ec.transition.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.transition.") {
        return Some(input.clone());
    }
    let w = input.width as f32;
    let h = input.height as f32;
    let c = completion(params);

    match effect_id {
        "ec.transition.linearwipe" => {
            if c <= 0.0 {
                return Some(input.clone());
            }
            if c >= 1.0 {
                return Some(ImageF32::new(input.width, input.height));
            }
            let angle = (pf32(params, &["wipe_angle", "Wipe Angle"], 90.0) - 90.0).to_radians();
            let feather = pf32(params, &["feather", "Feather"], 0.0).max(0.0);
            let dx = angle.cos();
            let dy = angle.sin();
            // Project corners to find [min_proj, max_proj]
            let corners = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)];
            let mut min_p = f32::INFINITY;
            let mut max_p = f32::NEG_INFINITY;
            for (cx, cy) in corners {
                let p = cx * dx + cy * dy;
                min_p = min_p.min(p);
                max_p = max_p.max(p);
            }
            let cut = min_p + (max_p - min_p) * c;
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let proj = (x as f32 + 0.5) * dx + (y as f32 + 0.5) * dy;
                    let keep = if feather <= 0.01 {
                        if proj >= cut { 1.0 } else { 0.0 }
                    } else {
                        smoothstep(cut - feather * 0.5, cut + feather * 0.5, proj)
                    };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.radialwipe" => {
            if c <= 0.0 {
                return Some(input.clone());
            }
            if c >= 1.0 {
                return Some(ImageF32::new(input.width, input.height));
            }
            let start_deg = pf32(params, &["start_angle", "Start Angle"], 0.0);
            let raw_c = pvec2(params, &["wipe_center", "Wipe Center"], [0.5, 0.5]);
            let cx = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[0] * w } else { raw_c[0] };
            let cy = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[1] * h } else { raw_c[1] };
            let mode = pi32(params, &["wipe", "Wipe"], 0);
            let feather = pf32(params, &["feather", "Feather"], 0.0).max(0.0);
            let start_rad = (start_deg - 90.0).to_radians();
            let sweep = c * TAU;

            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let rx = x as f32 + 0.5 - cx;
                    let ry = y as f32 + 0.5 - cy;
                    let r = rx.hypot(ry).max(0.5);
                    let ang = ry.atan2(rx);
                    let rel = match mode {
                        1 => (start_rad - ang).rem_euclid(TAU),
                        2 => {
                            let d = (ang - start_rad).rem_euclid(TAU);
                            d.min(TAU - d) * 2.0
                        }
                        _ => (ang - start_rad).rem_euclid(TAU),
                    };
                    // Pixel distance to the two wedge edges (matching effects-parity.md)
                    let d_edge1 = (rel - sweep) * r;
                    let d_edge0 = (TAU - rel) * r;
                    let signed_px = d_edge1.min(d_edge0);
                    let keep = if feather <= 0.01 {
                        if rel >= sweep { 1.0 } else { 0.0 }
                    } else {
                        let edge_a = smoothstep(-feather * 0.5, feather * 0.5, d_edge1);
                        let edge_b = smoothstep(-feather * 0.5, feather * 0.5, d_edge0);
                        (edge_a * edge_b).clamp(0.0, 1.0)
                    };
                    let _ = signed_px;
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.venetian" => {
            if c <= 0.0 {
                return Some(input.clone());
            }
            if c >= 1.0 {
                return Some(ImageF32::new(input.width, input.height));
            }
            let dir = pf32(params, &["direction", "Direction"], 0.0).to_radians();
            let band_w = pf32(params, &["width", "Width"], 20.0).clamp(1.0, 32000.0);
            let feather = pf32(params, &["feather", "Feather"], 0.0).max(0.0);
            let (s, cs) = dir.sin_cos();
            let half_gap = c * band_w * 0.5;
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    // Stripes measured from layer center (matching effects-parity.md)
                    let dx = x as f32 + 0.5 - w * 0.5;
                    let dy = y as f32 + 0.5 - h * 0.5;
                    let coord = dx * cs + dy * s;
                    let local = (coord.rem_euclid(band_w) - band_w * 0.5).abs();
                    let keep = if feather <= 0.01 {
                        if local >= half_gap { 1.0 } else { 0.0 }
                    } else {
                        smoothstep(half_gap - feather * 0.5, half_gap + feather * 0.5, local)
                    };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.blockdissolve" => {
            if c <= 0.0 {
                return Some(input.clone());
            }
            if c >= 1.0 {
                return Some(ImageF32::new(input.width, input.height));
            }
            let bw = pf32(params, &["block_width", "Block Width"], 16.0).max(1.0);
            let bh = pf32(params, &["block_height", "Block Height"], 16.0).max(1.0);
            let feather = pf32(params, &["feather", "Feather"], 0.0).max(0.0);
            let seed = (ctx.seed & 0xFFFF) as i32;
            let mut out = input.clone();
            for y in 0..input.height {
                let by = (y as f32 / bh).floor() as i32;
                for x in 0..input.width {
                    let bx = (x as f32 / bw).floor() as i32;
                    let r = hash2(bx, by, seed);
                    let keep = if feather <= 0.01 {
                        if r >= c { 1.0 } else { 0.0 }
                    } else {
                        let soft = (feather / bw.min(bh)).clamp(0.02, 0.5);
                        smoothstep(c - soft * 0.5, c + soft * 0.5, r)
                    };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.iriswipe" => {
            let raw_c = pvec2(params, &["iris_center", "Iris Center"], [0.5, 0.5]);
            let cx = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[0] * w } else { raw_c[0] };
            let cy = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[1] * h } else { raw_c[1] };
            let pts = pf32(params, &["iris_points", "Iris Points"], 6.0).clamp(3.0, 32.0);
            let rot = pf32(params, &["rotation", "Rotation"], 0.0).to_radians();
            let feather = pf32(params, &["feather", "Feather"], 4.0).max(0.0);
            let max_r = w.hypot(h) * 0.65;
            let outer_param = pf32(params, &["outer_radius", "Outer Radius"], 0.0);
            let hole_r = if outer_param > 0.0 { outer_param } else { c * max_r };
            let mut out = input.clone();
            let sector = TAU / pts;
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = x as f32 + 0.5 - cx;
                    let dy = y as f32 + 0.5 - cy;
                    let r = dx.hypot(dy);
                    let a = (dy.atan2(dx) - rot).rem_euclid(sector) - sector * 0.5;
                    let poly_r = hole_r * (sector * 0.5).cos() / a.cos().max(0.2);
                    let keep = if feather <= 0.01 {
                        if r >= poly_r { 1.0 } else { 0.0 }
                    } else {
                        smoothstep(poly_r - feather * 0.5, poly_r + feather * 0.5, r)
                    };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.cardwipe" => {
            let rows = pf32(params, &["rows", "Rows"], 6.0).clamp(1.0, 200.0) as u32;
            let cols = pf32(params, &["columns", "Columns"], 10.0).clamp(1.0, 200.0) as u32;
            let tw = (pf32(params, &["transition_width", "Transition Width"], 25.0) / 100.0).clamp(0.02, 1.0);
            let axis = pi32(params, &["flip_axis", "Flip Axis"], 0);
            let order = pi32(params, &["flip_order", "Flip Order"], 0);
            let back = params
                .get("back_layer")
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id));
            let cell_w = w / cols as f32;
            let cell_h = h / rows as f32;
            let mut out = ImageF32::new(input.width, input.height);

            for y in 0..input.height {
                let r_idx = ((y as f32 / cell_h).floor() as u32).min(rows - 1);
                let ly = (y as f32 - r_idx as f32 * cell_h) / cell_h - 0.5;
                for x in 0..input.width {
                    let c_idx = ((x as f32 / cell_w).floor() as u32).min(cols - 1);
                    let lx = (x as f32 - c_idx as f32 * cell_w) / cell_w - 0.5;
                    let delay = match order {
                        1 => r_idx as f32 / rows.max(1) as f32,
                        2 => hash2(c_idx as i32, r_idx as i32, 91),
                        3 => {
                            let dx = (c_idx as f32 + 0.5) / cols as f32 - 0.5;
                            let dy = (r_idx as f32 + 0.5) / rows as f32 - 0.5;
                            (dx.hypot(dy) * 1.414).clamp(0.0, 1.0)
                        }
                        _ => c_idx as f32 / cols.max(1) as f32,
                    };
                    let local_t = ((c * (1.0 + tw) - delay) / tw).clamp(0.0, 1.0);
                    let angle = local_t * PI;
                    let cos_a = angle.cos();
                    if cos_a.abs() < 0.02 {
                        continue;
                    }
                    let (sx, sy) = if axis == 0 {
                        let ux = lx / cos_a;
                        if ux.abs() > 0.5 {
                            continue;
                        }
                        ((c_idx as f32 + ux + 0.5) * cell_w, y as f32)
                    } else {
                        let uy = ly / cos_a;
                        if uy.abs() > 0.5 {
                            continue;
                        }
                        (x as f32, (r_idx as f32 + uy + 0.5) * cell_h)
                    };
                    let px = if cos_a >= 0.0 {
                        input.sample_bilinear_clamped(sx, sy)
                    } else if let Some(b) = back {
                        b.sample_bilinear_clamped(sx, sy)
                    } else {
                        [0.0; 4]
                    };
                    let shade = 0.55 + 0.45 * cos_a.abs();
                    out.set_pixel(x, y, [px[0] * shade, px[1] * shade, px[2] * shade, px[3]]);
                }
            }
            Some(out)
        }
        "ec.transition.gradientwipe" | "ec.transition.ccimagewipe" => {
            let soft = (pf32(params, &["softness", "Transition Softness", "Softness"], 12.0) / 100.0).clamp(0.0, 1.0);
            let invert = pbool(params, &["invert_gradient", "Invert Gradient", "reverse", "Reverse"], false);
            let grad_layer = params
                .get("gradient_layer")
                .or_else(|| params.get("Gradient Layer"))
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id));
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let g_val = if let Some(gl) = grad_layer {
                        let u = x as f32 / w.max(1.0);
                        let v = y as f32 / h.max(1.0);
                        luma601(gl.sample_bilinear_clamped(u * (gl.width - 1) as f32, v * (gl.height - 1) as f32))
                    } else {
                        luma601(input.get_pixel(x as i32, y as i32))
                    };
                    let m = if invert { 1.0 - g_val } else { g_val };
                    let thresh = c * (1.0 + soft) - soft * 0.5;
                    let keep = if soft <= 1e-4 {
                        if m >= c { 1.0 } else { 0.0 }
                    } else {
                        smoothstep(thresh - soft * 0.5, thresh + soft * 0.5, m)
                    };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.ccglasswipe" => {
            let angle = (pf32(params, &["angle", "Angle"], 45.0) - 90.0).to_radians();
            let soft = pf32(params, &["softness", "Softness"], 18.0).max(1.0);
            let refract = pf32(params, &["refraction", "Refraction"], 30.0);
            let rev = pbool(params, &["reverse", "Reverse Transition"], false);
            let prog = if rev { 1.0 - c } else { c };
            let dx = angle.cos();
            let dy = angle.sin();
            let diag = w.hypot(h);
            let cut = (prog - 0.5) * diag;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let proj = (x as f32 - w * 0.5) * dx + (y as f32 - h * 0.5) * dy;
                    let dist = proj - cut;
                    let keep = smoothstep(-soft, soft, dist);
                    let band = (-(dist / soft).powi(2)).exp();
                    let disp = band * refract * (dist / soft).sin();
                    let mut px = input.sample_bilinear_clamped(x as f32 + dx * disp, y as f32 + dy * disp);
                    px[0] += band * 0.35;
                    px[1] += band * 0.40;
                    px[2] += band * 0.48;
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.ccgridwipe" => {
            let tiles = pf32(params, &["tiles", "Tiles"], 12.0).max(1.0);
            let feather = (pf32(params, &["border", "Feather"], 6.0) / 100.0).clamp(0.0, 0.5);
            let rev = pbool(params, &["reverse", "Reverse"], false);
            let cell = w.min(h) / tiles;
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let fx = ((x as f32 % cell) / cell - 0.5).abs() * 2.0;
                    let fy = ((y as f32 % cell) / cell - 0.5).abs() * 2.0;
                    let m = fx.max(fy);
                    let t = if rev { 1.0 - c } else { c };
                    let keep = smoothstep(t - feather, t + feather, m);
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.cclightwipe" => {
            let shape = pi32(params, &["shape", "Shape"], 0);
            let raw_c = pvec2(params, &["center", "Center"], [0.5, 0.5]);
            let cx = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[0] * w } else { raw_c[0] };
            let cy = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[1] * h } else { raw_c[1] };
            let edge_int = pf32(params, &["edge_intensity", "Edge Intensity"], 1.8);
            let thick = pf32(params, &["edge_thickness", "Edge Thickness"], 12.0).max(1.0);
            let mut out = ImageF32::new(input.width, input.height);
            let max_d = w.hypot(h) * 0.55;
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = (x as f32 - cx).abs();
                    let dy = (y as f32 - cy).abs();
                    let dist = match shape {
                        1 => dx.hypot(dy) - c * max_d,
                        2 => dy - c * h * 0.55,
                        3 => dx - c * w * 0.55,
                        _ => (dx / (w * 0.5).max(1.0)).max(dy / (h * 0.5).max(1.0)) * max_d - c * max_d,
                    };
                    let keep = smoothstep(-thick * 0.5, thick * 0.5, dist);
                    let glow = (-(dist / thick).powi(2)).exp() * edge_int * if c > 0.001 && c < 0.999 { 1.0 } else { 0.0 };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[0] = px[0] * keep + glow * 1.1;
                    px[1] = px[1] * keep + glow * 0.95;
                    px[2] = px[2] * keep + glow * 0.8;
                    px[3] = (px[3] * keep + glow * 0.5).clamp(0.0, 1.0);
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.cclinesweep" => {
            let angle = pf32(params, &["angle", "Angle"], 0.0).to_radians();
            let lines = pf32(params, &["lines", "Lines"], 24.0).max(1.0);
            let feather = pf32(params, &["feather", "Feather"], 4.0).max(0.5);
            let (s, cs) = angle.sin_cos();
            let mut out = input.clone();
            let span = w.hypot(h);
            for y in 0..input.height {
                for x in 0..input.width {
                    let rx = x as f32 - w * 0.5;
                    let ry = y as f32 - h * 0.5;
                    let along = (rx * cs + ry * s) / span + 0.5;
                    let across = (rx * -s + ry * cs + span) / (span / lines);
                    let line_idx = across.floor() as i32;
                    let stagger = (line_idx.rem_euclid(2) as f32) * 0.12 + hash2(line_idx, 7, 13) * 0.15;
                    let cut = c * 1.3 - stagger;
                    let keep = smoothstep(cut - feather / span, cut + feather / span, along);
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.ccradialscalewipe" => {
            let raw_c = pvec2(params, &["center", "Center"], [0.5, 0.5]);
            let cx = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[0] * w } else { raw_c[0] };
            let cy = if raw_c[0].abs() <= 1.0 && raw_c[1].abs() <= 1.0 { raw_c[1] * h } else { raw_c[1] };
            let max_r = w.hypot(h) * 0.55;
            let hole = c * max_r;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    let r = dx.hypot(dy);
                    if r < hole {
                        continue;
                    }
                    let denom = (max_r - hole).max(1.0);
                    let mapped_r = ((r - hole) / denom) * max_r;
                    let ratio = if r > 1e-4 { mapped_r / r } else { 0.0 };
                    out.set_pixel(x, y, input.sample_bilinear(cx + dx * ratio, cy + dy * ratio));
                }
            }
            Some(out)
        }
        "ec.transition.ccscalewipe" => {
            let dir = pf32(params, &["direction", "Direction"], 0.0).to_radians();
            let stretch = pf32(params, &["stretch", "Stretch"], 4.0).max(0.5);
            let dx = dir.cos();
            let dy = dir.sin();
            let cut = (c - 0.5) * w.hypot(h);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let rx = x as f32 - w * 0.5;
                    let ry = y as f32 - h * 0.5;
                    let proj = rx * dx + ry * dy;
                    if proj < cut {
                        let d = cut - proj;
                        let sx = x as f32 + dx * d * (1.0 - 1.0 / stretch);
                        let sy = y as f32 + dy * d * (1.0 - 1.0 / stretch);
                        let mut px = input.sample_bilinear(sx, sy);
                        px[3] *= (1.0 - d / (w.max(h) * 0.35)).clamp(0.0, 1.0);
                        out.set_pixel(x, y, px);
                    } else {
                        out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                    }
                }
            }
            Some(out)
        }
        "ec.transition.ccjaws" => {
            let shape = pi32(params, &["shape", "Shape"], 0);
            let tooth_h = pf32(params, &["height", "Height"], 40.0);
            let tooth_w = pf32(params, &["width", "Width"], 48.0).max(2.0);
            let dir = pf32(params, &["direction", "Direction"], 0.0).to_radians();
            let feather = pf32(params, &["feather", "Feather"], 2.0).max(0.0);
            let (s, cs) = dir.sin_cos();
            let half_span = (w.abs() * s.abs() + h.abs() * cs.abs()) * 0.5 + tooth_h;
            let open = c * half_span;
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let rx = x as f32 - w * 0.5;
                    let ry = y as f32 - h * 0.5;
                    let across = rx * cs + ry * s;
                    let perp = (-rx * s + ry * cs).abs();
                    let phase = (across / tooth_w).rem_euclid(1.0);
                    let wave = match shape {
                        1 => (phase * TAU).sin() * 0.5 + 0.5,
                        2 => if phase < 0.5 { 1.0 } else { 0.0 },
                        _ => 1.0 - (phase * 2.0 - 1.0).abs(),
                    };
                    let cut = open - wave * tooth_h;
                    let keep = if feather <= 0.01 {
                        if perp >= cut { 1.0 } else { 0.0 }
                    } else {
                        smoothstep(cut - feather * 0.5, cut + feather * 0.5, perp)
                    };
                    let mut px = input.get_pixel(x as i32, y as i32);
                    px[3] *= keep;
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.transition.cctwister" => {
            let twist_deg = pf32(params, &["twist", "Twist"], 45.0);
            let horiz = pbool(params, &["flip_horizontal", "Horizontal Twist"], false);
            let back = params
                .get("back_layer")
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id));
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let u = x as f32 / w.max(1.0);
                    let v = y as f32 / h.max(1.0);
                    let t_axis = if horiz { u } else { v };
                    let angle = (c * 1.5 - t_axis * (twist_deg / 180.0)).clamp(0.0, 1.0) * PI;
                    let cos_a = angle.cos();
                    if cos_a.abs() < 0.02 {
                        continue;
                    }
                    let (su, sv) = if horiz {
                        let nv = (v - 0.5) / cos_a + 0.5;
                        (u, nv)
                    } else {
                        let nu = (u - 0.5) / cos_a + 0.5;
                        (nu, v)
                    };
                    if !(0.0..=1.0).contains(&su) || !(0.0..=1.0).contains(&sv) {
                        continue;
                    }
                    let px = if cos_a >= 0.0 {
                        input.sample_bilinear(su * (w - 1.0), sv * (h - 1.0))
                    } else if let Some(b) = back {
                        b.sample_bilinear(su * (b.width - 1) as f32, sv * (b.height - 1) as f32)
                    } else {
                        [0.0; 4]
                    };
                    let shade = 0.6 + 0.4 * cos_a.abs();
                    out.set_pixel(x, y, [px[0] * shade, px[1] * shade, px[2] * shade, px[3]]);
                }
            }
            Some(out)
        }
        "ec.transition.ccwarpomatic" => {
            let amp = pf32(params, &["warp_amount", "Warp Amount"], 65.0) * c;
            let freq = pf32(params, &["frequency", "Wave Frequency"], 5.0);
            let dir = pf32(params, &["direction", "Direction"], 30.0).to_radians();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let ny = y as f32 / h.max(1.0);
                for x in 0..input.width {
                    let nx = x as f32 / w.max(1.0);
                    let w1 = ((nx * freq + ny * freq * 0.5) * TAU + c * 6.0).sin();
                    let w2 = ((ny * freq - nx * freq * 0.5) * TAU - c * 4.0).cos();
                    let sx = x as f32 + (w1 * dir.cos() - w2 * dir.sin()) * amp;
                    let sy = y as f32 + (w1 * dir.sin() + w2 * dir.cos()) * amp;
                    let mut px = input.sample_bilinear(sx, sy);
                    px[3] *= (1.0 - c).clamp(0.0, 1.0);
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        _ => None,
    }
}
