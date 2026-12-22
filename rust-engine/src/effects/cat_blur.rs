//! Blur & Sharpen effects (16 built-in 32-bit float HDR filters: `ec.blur.*`, excluding obsolete reduceflicker).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use crate::effects::types::{
    EffectContext, EffectParamSpec, EffectSpec, param_bool, param_f32, param_i32, param_vec2,
};
use crate::model::{ImageF32, PropValue};

const CAT: &str = "Blur & Sharpen";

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

/// Returns all 16 Blur & Sharpen effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    vec![
        make_spec(
            "ec.blur.bilateral",
            "Bilateral Blur",
            true,
            vec![
                EffectParamSpec::slider("radius", "Radius", 5.0, 0.0, 50.0, "px"),
                EffectParamSpec::slider("threshold", "Threshold", 15.0, 0.1, 100.0, "%"),
                EffectParamSpec::checkbox("colorize", "Colorize", true),
            ],
        ),
        make_spec(
            "ec.blur.cameralens",
            "Camera Lens Blur",
            true,
            vec![
                EffectParamSpec::slider("blur_radius", "Blur Radius", 5.0, 0.0, 100.0, "px"),
                EffectParamSpec::popup("iris_shape", "Shape", 3, &["Triangle", "Square", "Pentagon", "Hexagon", "Octagon", "Circle"]),
                EffectParamSpec::angle("iris_rotation", "Rotation", 0.0),
                EffectParamSpec::slider("iris_roundness", "Roundness", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("iris_aspect_ratio", "Aspect Ratio", 1.0, 0.25, 4.0, ""),
                EffectParamSpec::slider("diffraction_fringe", "Diffraction Fringe", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("highlight_gain", "Gain", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("highlight_threshold", "Threshold", 0.9, 0.0, 10.0, ""),
                EffectParamSpec::slider("highlight_saturation", "Saturation", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::layer_ref("blur_map_layer", "Blur Map Layer"),
                EffectParamSpec::slider("blur_focal_distance", "Blur Focal Distance", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::checkbox("invert_blur_map", "Invert Blur Map", false),
                EffectParamSpec::checkbox("repeat_edge_pixels", "Repeat Edge Pixels", true),
            ],
        ),
        make_spec(
            "ec.blur.camerashakedeblur",
            "Camera-Shake Deblur",
            false,
            vec![
                EffectParamSpec::angle("motion_angle", "Motion Angle", 0.0),
                EffectParamSpec::slider("blur_length", "Blur Length", 4.0, 0.0, 40.0, "px"),
                EffectParamSpec::slider("iterations", "Iterations", 6.0, 1.0, 30.0, ""),
                EffectParamSpec::slider("strength", "Strength", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("artifact_suppression", "Artifact Suppression", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("high_precision", "High Precision", true),
            ],
        ),
        make_spec(
            "ec.blur.channel",
            "Channel Blur",
            true,
            vec![
                EffectParamSpec::slider("red_blurriness", "Red Blurriness", 0.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("green_blurriness", "Green Blurriness", 0.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("blue_blurriness", "Blue Blurriness", 0.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("alpha_blurriness", "Alpha Blurriness", 0.0, 0.0, 200.0, "px"),
                EffectParamSpec::checkbox("repeat_edge_pixels", "Edge Behavior: Repeat", true),
                EffectParamSpec::popup("blur_dimensions", "Blur Dimensions", 0, &["Horizontal & Vertical", "Horizontal", "Vertical"]),
            ],
        ),
        make_spec(
            "ec.blur.compound",
            "Compound Blur",
            true,
            vec![
                EffectParamSpec::layer_ref("blur_layer", "Blur Layer"),
                EffectParamSpec::slider("maximum_blur", "Maximum Blur", 10.0, 0.0, 100.0, "px"),
                EffectParamSpec::checkbox("stretch_map_to_fit", "Stretch Map to Fit", true),
                EffectParamSpec::checkbox("invert_blur", "Invert Blur", false),
            ],
        ),
        make_spec(
            "ec.blur.cccross",
            "Cross Blur",
            true,
            vec![
                EffectParamSpec::slider("radius_x", "Radius X", 8.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("radius_y", "Radius Y", 8.0, 0.0, 200.0, "px"),
                EffectParamSpec::popup("transfer_mode", "Transfer Mode", 0, &["Average", "Max", "Min", "Screen"]),
                EffectParamSpec::checkbox("repeat_edge_pixels", "Repeat Edge Pixels", true),
            ],
        ),
        make_spec(
            "ec.blur.directional",
            "Directional Blur",
            true,
            vec![
                EffectParamSpec::angle("direction", "Direction", 0.0),
                EffectParamSpec::slider("blur_length", "Blur Length", 10.0, 0.0, 500.0, "px"),
            ],
        ),
        make_spec(
            "ec.blur.fastbox",
            "Fast Box Blur",
            true,
            vec![
                EffectParamSpec::slider("blur_radius", "Blur Radius", 5.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("iterations", "Iterations", 3.0, 1.0, 10.0, ""),
                EffectParamSpec::popup("blur_dimensions", "Blur Dimensions", 0, &["Horizontal & Vertical", "Horizontal", "Vertical"]),
                EffectParamSpec::checkbox("repeat_edge_pixels", "Repeat Edge Pixels", true),
            ],
        ),
        make_spec(
            "ec.blur.ccradialfast",
            "Fast Radial Blur",
            true,
            vec![
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("amount", "Amount", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("zoom", "Zoom", 0, &["Standard", "Brightest", "Darkest"]),
            ],
        ),
        make_spec(
            "ec.blur.gaussian",
            "Gaussian Blur",
            true,
            vec![
                EffectParamSpec::slider("blurriness", "Blurriness", 10.0, 0.0, 500.0, "px"),
                EffectParamSpec::popup("blur_dimensions", "Blur Dimensions", 0, &["Horizontal & Vertical", "Horizontal", "Vertical"]),
                EffectParamSpec::checkbox("repeat_edge_pixels", "Repeat Edge Pixels", true),
            ],
        ),
        make_spec(
            "ec.blur.radial",
            "Radial Blur",
            true,
            vec![
                EffectParamSpec::slider("amount", "Amount", 10.0, 0.0, 100.0, ""),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::popup("type", "Type", 0, &["Spin", "Zoom"]),
                EffectParamSpec::popup("antialiasing", "Antialiasing", 1, &["Low", "High"]),
                EffectParamSpec::checkbox("fade_zoom", "Fade Zoom", false),
            ],
        ),
        make_spec(
            "ec.blur.sharpen",
            "Sharpen",
            true,
            vec![EffectParamSpec::slider("sharpen_amount", "Sharpen Amount", 25.0, 0.0, 500.0, "")],
        ),
        make_spec(
            "ec.blur.smart",
            "Smart Blur",
            true,
            vec![
                EffectParamSpec::slider("radius", "Radius", 3.0, 0.1, 50.0, "px"),
                EffectParamSpec::slider("threshold", "Threshold", 25.0, 0.1, 100.0, "%"),
                EffectParamSpec::popup("mode", "Mode", 0, &["Normal", "Edge Only", "Overlay Edge"]),
            ],
        ),
        make_spec(
            "ec.blur.unsharp",
            "Unsharp Mask",
            true,
            vec![
                EffectParamSpec::slider("amount", "Amount", 50.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("radius", "Radius", 2.0, 0.1, 100.0, "px"),
                EffectParamSpec::slider("threshold", "Threshold", 0.0, 0.0, 255.0, ""),
            ],
        ),
        make_spec(
            "ec.blur.ccradial",
            "Variable Radial Blur",
            true,
            vec![
                EffectParamSpec::popup("type", "Type", 0, &["Straight Zoom", "Fading Zoom", "Centered Zoom", "Scratch", "Rotate"]),
                EffectParamSpec::slider("amount", "Amount", 25.0, 0.0, 200.0, ""),
                EffectParamSpec::point2d("center", "Center", 0.5, 0.5),
                EffectParamSpec::slider("quality", "Quality", 24.0, 4.0, 64.0, ""),
            ],
        ),
        make_spec(
            "ec.blur.ccvector",
            "Vector Blur",
            true,
            vec![
                EffectParamSpec::popup("type", "Type", 0, &["Natural", "Constant Length", "Perpendicular", "Direction Center", "Direction Fading"]),
                EffectParamSpec::slider("amount", "Amount", 15.0, -200.0, 200.0, ""),
                EffectParamSpec::angle("angle_offset", "Angle Offset", 0.0),
                EffectParamSpec::slider("ridge_smoothness", "Ridge Smoothness", 2.0, 0.0, 20.0, "px"),
                EffectParamSpec::layer_ref("vector_map", "Vector Map"),
                EffectParamSpec::slider("map_softness", "Map Softness", 1.0, 0.0, 20.0, "px"),
                EffectParamSpec::popup("property", "Property", 0, &["Luminance", "Alpha", "Red", "Green", "Blue"]),
            ],
        ),
    ]
}

/// Applies one of the 16 Blur & Sharpen effects in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() {
        return match effect_id {
            "ec.blur.bilateral"
            | "ec.blur.cameralens"
            | "ec.blur.camerashakedeblur"
            | "ec.blur.channel"
            | "ec.blur.compound"
            | "ec.blur.cccross"
            | "ec.blur.directional"
            | "ec.blur.fastbox"
            | "ec.blur.ccradialfast"
            | "ec.blur.gaussian"
            | "ec.blur.radial"
            | "ec.blur.sharpen"
            | "ec.blur.smart"
            | "ec.blur.unsharp"
            | "ec.blur.ccradial"
            | "ec.blur.ccvector" => Some(input.clone()),
            _ => None,
        };
    }

    match effect_id {
        "ec.blur.bilateral" => Some(apply_bilateral(params, input)),
        "ec.blur.cameralens" => Some(apply_camera_lens(params, input, ctx)),
        "ec.blur.camerashakedeblur" => Some(apply_shake_deblur(params, input)),
        "ec.blur.channel" => Some(apply_channel_blur(params, input)),
        "ec.blur.compound" => Some(apply_compound_blur(params, input, ctx)),
        "ec.blur.cccross" => Some(apply_cross_blur(params, input)),
        "ec.blur.directional" => Some(apply_directional_blur(params, input)),
        "ec.blur.fastbox" => Some(apply_fast_box(params, input)),
        "ec.blur.ccradialfast" => Some(apply_fast_radial(params, input)),
        "ec.blur.gaussian" => Some(apply_gaussian(params, input)),
        "ec.blur.radial" => Some(apply_radial_blur(params, input)),
        "ec.blur.sharpen" => Some(apply_sharpen(params, input)),
        "ec.blur.smart" => Some(apply_smart_blur(params, input)),
        "ec.blur.unsharp" => Some(apply_unsharp_mask(params, input)),
        "ec.blur.ccradial" => Some(apply_variable_radial(params, input)),
        "ec.blur.ccvector" => Some(apply_vector_blur(params, input, ctx)),
        _ => None,
    }
}

#[inline]
fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

fn resolve_center(pt: [f32; 2], w: u32, h: u32) -> [f32; 2] {
    if pt[0].abs() <= 1.5 && pt[1].abs() <= 1.5 {
        [pt[0] * w as f32, pt[1] * h as f32]
    } else {
        pt
    }
}

fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil().clamp(1.0, 96.0) as i32;
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut k = Vec::with_capacity((2 * r + 1) as usize);
    let mut sum = 0.0_f32;
    for i in -r..=r {
        let w = (-(i * i) as f32 * inv_2s2).exp();
        k.push(w);
        sum += w;
    }
    let inv = 1.0 / sum.max(1e-8);
    for w in &mut k {
        *w *= inv;
    }
    k
}

fn gaussian_blur_image(input: &ImageF32, radius_x: f32, radius_y: f32, repeat_edge: bool) -> ImageF32 {
    let w = input.width as usize;
    let h = input.height as usize;
    let mut mid = input.clone();

    if radius_x > 0.1 {
        let sigma = (radius_x * 0.5).max(0.35);
        let kernel = gaussian_kernel(sigma);
        let r = (kernel.len() / 2) as i32;
        mid = ImageF32::new(input.width, input.height);
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0.0_f32; 4];
                for (ki, &wt) in kernel.iter().enumerate() {
                    let sx = x as i32 + ki as i32 - r;
                    let p = if repeat_edge {
                        input.get_pixel_clamped(sx, y as i32)
                    } else {
                        input.get_pixel(sx, y as i32)
                    };
                    acc[0] += p[0] * wt;
                    acc[1] += p[1] * wt;
                    acc[2] += p[2] * wt;
                    acc[3] += p[3] * wt;
                }
                mid.set_pixel(x as u32, y as u32, acc);
            }
        }
    }

    if radius_y <= 0.1 {
        return mid;
    }
    let sigma = (radius_y * 0.5).max(0.35);
    let kernel = gaussian_kernel(sigma);
    let r = (kernel.len() / 2) as i32;
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 4];
            for (ki, &wt) in kernel.iter().enumerate() {
                let sy = y as i32 + ki as i32 - r;
                let p = if repeat_edge {
                    mid.get_pixel_clamped(x as i32, sy)
                } else {
                    mid.get_pixel(x as i32, sy)
                };
                acc[0] += p[0] * wt;
                acc[1] += p[1] * wt;
                acc[2] += p[2] * wt;
                acc[3] += p[3] * wt;
            }
            out.set_pixel(x as u32, y as u32, acc);
        }
    }
    out
}

fn box_blur_1d_h(src: &ImageF32, radius: i32, repeat_edge: bool) -> ImageF32 {
    if radius <= 0 {
        return src.clone();
    }
    let w = src.width as usize;
    let h = src.height as usize;
    let mut out = ImageF32::new(src.width, src.height);
    let inv = 1.0 / (2 * radius + 1) as f32;

    for y in 0..h {
        let mut acc = [0.0_f32; 4];
        for k in -radius..=radius {
            let p = if repeat_edge {
                src.get_pixel_clamped(k, y as i32)
            } else {
                src.get_pixel(k, y as i32)
            };
            for c in 0..4 {
                acc[c] += p[c];
            }
        }
        out.set_pixel(0, y as u32, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        for x in 1..w {
            let old_x = x as i32 - radius - 1;
            let new_x = x as i32 + radius;
            let p_old = if repeat_edge { src.get_pixel_clamped(old_x, y as i32) } else { src.get_pixel(old_x, y as i32) };
            let p_new = if repeat_edge { src.get_pixel_clamped(new_x, y as i32) } else { src.get_pixel(new_x, y as i32) };
            for c in 0..4 {
                acc[c] += p_new[c] - p_old[c];
            }
            out.set_pixel(x as u32, y as u32, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn box_blur_1d_v(src: &ImageF32, radius: i32, repeat_edge: bool) -> ImageF32 {
    if radius <= 0 {
        return src.clone();
    }
    let w = src.width as usize;
    let h = src.height as usize;
    let mut out = ImageF32::new(src.width, src.height);
    let inv = 1.0 / (2 * radius + 1) as f32;

    for x in 0..w {
        let mut acc = [0.0_f32; 4];
        for k in -radius..=radius {
            let p = if repeat_edge {
                src.get_pixel_clamped(x as i32, k)
            } else {
                src.get_pixel(x as i32, k)
            };
            for c in 0..4 {
                acc[c] += p[c];
            }
        }
        out.set_pixel(x as u32, 0, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        for y in 1..h {
            let old_y = y as i32 - radius - 1;
            let new_y = y as i32 + radius;
            let p_old = if repeat_edge { src.get_pixel_clamped(x as i32, old_y) } else { src.get_pixel(x as i32, old_y) };
            let p_new = if repeat_edge { src.get_pixel_clamped(x as i32, new_y) } else { src.get_pixel(x as i32, new_y) };
            for c in 0..4 {
                acc[c] += p_new[c] - p_old[c];
            }
            out.set_pixel(x as u32, y as u32, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn apply_gaussian(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let blur = param_f32(params, "blurriness", 10.0).max(0.0);
    let dims = param_i32(params, "blur_dimensions", 0);
    let repeat = param_bool(params, "repeat_edge_pixels", true);
    let rx = if dims == 2 { 0.0 } else { blur };
    let ry = if dims == 1 { 0.0 } else { blur };
    gaussian_blur_image(input, rx, ry, repeat)
}

fn apply_fast_box(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let radius = param_f32(params, "blur_radius", 5.0).round().clamp(0.0, 128.0) as i32;
    let iterations = param_f32(params, "iterations", 3.0).round().clamp(1.0, 10.0) as usize;
    let dims = param_i32(params, "blur_dimensions", 0);
    let repeat = param_bool(params, "repeat_edge_pixels", true);
    if radius == 0 {
        return input.clone();
    }
    let mut cur = input.clone();
    for _ in 0..iterations {
        if dims == 0 || dims == 1 {
            cur = box_blur_1d_h(&cur, radius, repeat);
        }
        if dims == 0 || dims == 2 {
            cur = box_blur_1d_v(&cur, radius, repeat);
        }
    }
    cur
}

fn apply_bilateral(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let radius = param_f32(params, "radius", 5.0).round().clamp(0.0, 16.0) as i32;
    let threshold = (param_f32(params, "threshold", 15.0) / 100.0).max(0.005);
    let colorize = param_bool(params, "colorize", true);
    if radius <= 0 {
        return input.clone();
    }

    let sigma_s = (radius as f32 * 0.5).max(0.5);
    let inv_2s2 = 1.0 / (2.0 * sigma_s * sigma_s);
    let inv_2r2 = 1.0 / (2.0 * threshold * threshold);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let center = input.get_pixel(x as i32, y as i32);
            let center_l = luma(center);
            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let p = input.get_pixel_clamped(x as i32 + dx, y as i32 + dy);
                    let spatial = (-((dx * dx + dy * dy) as f32) * inv_2s2).exp();
                    let range_d2 = if colorize {
                        let dr = p[0] - center[0];
                        let dg = p[1] - center[1];
                        let db = p[2] - center[2];
                        (dr * dr + dg * dg + db * db) / 3.0
                    } else {
                        let dl = luma(p) - center_l;
                        dl * dl
                    };
                    let wt = spatial * (-range_d2 * inv_2r2).exp();
                    acc[0] += p[0] * wt;
                    acc[1] += p[1] * wt;
                    acc[2] += p[2] * wt;
                    acc[3] += p[3] * wt;
                    wsum += wt;
                }
            }
            let inv = 1.0 / wsum.max(1e-8);
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn apply_camera_lens(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let radius = param_f32(params, "blur_radius", 5.0).clamp(0.0, 40.0);
    let shape = param_i32(params, "iris_shape", 3);
    let rotation = param_f32(params, "iris_rotation", 0.0).to_radians();
    let roundness = (param_f32(params, "iris_roundness", 0.0) / 100.0).clamp(0.0, 1.0);
    let aspect = param_f32(params, "iris_aspect_ratio", 1.0).clamp(0.25, 4.0);
    let fringe = (param_f32(params, "diffraction_fringe", 0.0) / 100.0).clamp(0.0, 1.0);
    let hi_gain = param_f32(params, "highlight_gain", 0.0) / 100.0;
    let hi_thresh = param_f32(params, "highlight_threshold", 0.9);
    let focal_dist = param_f32(params, "blur_focal_distance", 0.0);
    let invert_map = param_bool(params, "invert_blur_map", false);
    let repeat = param_bool(params, "repeat_edge_pixels", true);

    if radius <= 0.1 {
        return input.clone();
    }

    let sides = match shape {
        0 => 3.0_f32,
        1 => 4.0,
        2 => 5.0,
        3 => 6.0,
        4 => 8.0,
        _ => 64.0,
    };
    let blur_map = params
        .get("blur_map_layer")
        .and_then(|v| v.as_layer_ref())
        .and_then(|uid| ctx.aux_layers.get(&uid));

    // Precompute polygonal iris tap offsets in unit disk
    let mut taps: Vec<(f32, f32, f32)> = Vec::new();
    let rings = 4_i32;
    let cos_rot = rotation.cos();
    let sin_rot = rotation.sin();
    taps.push((0.0, 0.0, 1.0));
    for ring in 1..=rings {
        let frac = ring as f32 / rings as f32;
        let count = ring * 6;
        for j in 0..count {
            let theta = (j as f32 / count as f32) * TAU;
            let poly_r = if sides >= 32.0 {
                1.0
            } else {
                let sector = TAU / sides;
                let a = (theta.rem_euclid(sector)) - sector * 0.5;
                (PI / sides).cos() / a.cos().max(0.2)
            };
            let r = frac * (poly_r * (1.0 - roundness) + roundness);
            let ux = r * theta.cos() * aspect;
            let uy = r * theta.sin();
            let rx = ux * cos_rot - uy * sin_rot;
            let ry = ux * sin_rot + uy * cos_rot;
            let wt = if ring == rings { 1.0 + fringe * 1.5 } else { 1.0 };
            taps.push((rx, ry, wt));
        }
    }

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let local_r = if let Some(bm) = blur_map
                && !bm.is_empty()
            {
                let sx = (x as f32 / input.width.max(1) as f32) * bm.width as f32;
                let sy = (y as f32 / input.height.max(1) as f32) * bm.height as f32;
                let mut m = luma(bm.sample_bilinear_clamped(sx, sy)).clamp(0.0, 1.0);
                if invert_map {
                    m = 1.0 - m;
                }
                radius * (m - focal_dist).abs().clamp(0.0, 1.0)
            } else {
                radius
            };

            if local_r <= 0.15 {
                out.set_pixel(x, y, input.get_pixel(x as i32, y as i32));
                continue;
            }
            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            for &(ox, oy, wt) in &taps {
                let sx = x as f32 + ox * local_r;
                let sy = y as f32 + oy * local_r;
                let mut p = if repeat {
                    input.sample_bilinear_clamped(sx, sy)
                } else {
                    input.sample_bilinear(sx, sy)
                };
                if hi_gain > 0.0 {
                    let l = luma(p);
                    if l > hi_thresh {
                        let boost = 1.0 + (l - hi_thresh) * hi_gain * 4.0;
                        p[0] *= boost;
                        p[1] *= boost;
                        p[2] *= boost;
                    }
                }
                acc[0] += p[0] * wt;
                acc[1] += p[1] * wt;
                acc[2] += p[2] * wt;
                acc[3] += p[3] * wt;
                wsum += wt;
            }
            let inv = 1.0 / wsum.max(1e-8);
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn convolve_directional_psf(img: &ImageF32, dx: f32, dy: f32, half_len: f32, steps: usize) -> ImageF32 {
    let mut out = ImageF32::new(img.width, img.height);
    let inv = 1.0 / steps as f32;
    for y in 0..img.height {
        for x in 0..img.width {
            let mut acc = [0.0_f32; 4];
            for i in 0..steps {
                let t = if steps > 1 { (i as f32 / (steps - 1) as f32) * 2.0 - 1.0 } else { 0.0 };
                let p = img.sample_bilinear_clamped(x as f32 + dx * t * half_len, y as f32 + dy * t * half_len);
                acc[0] += p[0];
                acc[1] += p[1];
                acc[2] += p[2];
                acc[3] += p[3];
            }
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn apply_shake_deblur(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let angle = param_f32(params, "motion_angle", 0.0).to_radians();
    let blur_len = param_f32(params, "blur_length", 4.0).clamp(0.0, 32.0);
    let iters = param_f32(params, "iterations", 6.0).round().clamp(1.0, 20.0) as usize;
    let strength = (param_f32(params, "strength", 100.0) / 100.0).clamp(0.0, 2.0);
    let suppress = (param_f32(params, "artifact_suppression", 25.0) / 100.0).clamp(0.0, 1.0);

    if blur_len <= 0.2 || strength <= 0.01 {
        return input.clone();
    }

    // Richardson-Lucy iterative deconvolution along the motion PSF
    let dx = angle.cos();
    let dy = angle.sin();
    let half_len = blur_len * 0.5;
    let steps = (blur_len.ceil() as usize).clamp(3, 19);
    let eps = 1e-4_f32 + suppress * 0.02;

    let mut est = input.clone();
    for _ in 0..iters {
        let blurred_est = convolve_directional_psf(&est, dx, dy, half_len, steps);
        let mut ratio = ImageF32::new(input.width, input.height);
        for i in 0..input.pixel_count() {
            let p = i * 4;
            for c in 0..3 {
                let obs = input.data[p + c].max(0.0);
                let pred = blurred_est.data[p + c].max(0.0);
                ratio.data[p + c] = ((obs + eps) / (pred + eps)).clamp(0.25, 4.0);
            }
            ratio.data[p + 3] = 1.0;
        }
        let corr = convolve_directional_psf(&ratio, -dx, -dy, half_len, steps);
        for i in 0..input.pixel_count() {
            let p = i * 4;
            for c in 0..3 {
                let updated = est.data[p + c] * corr.data[p + c];
                // Dampening for stability
                est.data[p + c] = est.data[p + c] * (suppress * 0.35) + updated * (1.0 - suppress * 0.35);
            }
        }
    }

    let mut out = input.clone();
    for i in 0..input.pixel_count() {
        let p = i * 4;
        for c in 0..3 {
            out.data[p + c] = input.data[p + c] * (1.0 - strength) + est.data[p + c] * strength;
        }
    }
    out
}

fn apply_channel_blur(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let rb = param_f32(params, "red_blurriness", 0.0).max(0.0);
    let gb = param_f32(params, "green_blurriness", 0.0).max(0.0);
    let bb = param_f32(params, "blue_blurriness", 0.0).max(0.0);
    let ab = param_f32(params, "alpha_blurriness", 0.0).max(0.0);
    let repeat = param_bool(params, "repeat_edge_pixels", true);
    let dims = param_i32(params, "blur_dimensions", 0);

    let blur_one = |val: f32| -> ImageF32 {
        let rx = if dims == 2 { 0.0 } else { val };
        let ry = if dims == 1 { 0.0 } else { val };
        gaussian_blur_image(input, rx, ry, repeat)
    };

    let mut out = input.clone();
    let radii = [rb, gb, bb, ab];
    for (c, &rad) in radii.iter().enumerate() {
        if rad > 0.1 {
            let b = blur_one(rad);
            for i in 0..input.pixel_count() {
                out.data[i * 4 + c] = b.data[i * 4 + c];
            }
        }
    }
    out
}

fn apply_compound_blur(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let max_blur = param_f32(params, "maximum_blur", 10.0).clamp(0.0, 48.0);
    let stretch = param_bool(params, "stretch_map_to_fit", true);
    let invert = param_bool(params, "invert_blur", false);
    if max_blur <= 0.1 {
        return input.clone();
    }

    let map = params
        .get("blur_layer")
        .and_then(|v| v.as_layer_ref())
        .and_then(|uid| ctx.aux_layers.get(&uid))
        .unwrap_or(input);

    // Precompute 4 mip-style Gaussian levels for smooth continuous per-pixel radius interpolation.
    let lv1 = gaussian_blur_image(input, max_blur * 0.25, max_blur * 0.25, true);
    let lv2 = gaussian_blur_image(input, max_blur * 0.5, max_blur * 0.5, true);
    let lv3 = gaussian_blur_image(input, max_blur, max_blur, true);
    let levels = [input, &lv1, &lv2, &lv3];

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let mpx = if stretch {
                let sx = (x as f32 + 0.5) * (map.width as f32 / input.width.max(1) as f32) - 0.5;
                let sy = (y as f32 + 0.5) * (map.height as f32 / input.height.max(1) as f32) - 0.5;
                map.sample_bilinear_clamped(sx, sy)
            } else {
                map.get_pixel_clamped(x as i32, y as i32)
            };
            let mut m = luma(mpx).clamp(0.0, 1.0);
            if invert {
                m = 1.0 - m;
            }
            let pos = m * 3.0;
            let lo = (pos.floor() as usize).min(2);
            let hi = lo + 1;
            let frac = pos - lo as f32;
            let p0 = levels[lo].get_pixel(x as i32, y as i32);
            let p1 = levels[hi].get_pixel(x as i32, y as i32);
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
        }
    }
    out
}

fn apply_cross_blur(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let rx = param_f32(params, "radius_x", 8.0).max(0.0);
    let ry = param_f32(params, "radius_y", 8.0).max(0.0);
    let mode = param_i32(params, "transfer_mode", 0);
    let repeat = param_bool(params, "repeat_edge_pixels", true);

    let bx = gaussian_blur_image(input, rx, 0.0, repeat);
    let by = gaussian_blur_image(input, 0.0, ry, repeat);
    let mut out = ImageF32::new(input.width, input.height);
    for i in 0..input.pixel_count() {
        let p = i * 4;
        for c in 0..4 {
            let a = bx.data[p + c];
            let b = by.data[p + c];
            out.data[p + c] = match mode {
                1 => a.max(b),
                2 => a.min(b),
                3 => 1.0 - (1.0 - a) * (1.0 - b),
                _ => 0.5 * (a + b),
            };
        }
    }
    out
}

fn apply_directional_blur(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let angle = param_f32(params, "direction", 0.0).to_radians();
    let len = param_f32(params, "blur_length", 10.0).clamp(0.0, 256.0);
    if len <= 0.1 {
        return input.clone();
    }
    let dx = angle.sin();
    let dy = -angle.cos();
    let steps = (len.ceil() as usize).clamp(3, 65);
    convolve_directional_psf(input, dx, dy, len * 0.5, steps)
}

fn apply_fast_radial(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let center = resolve_center(param_vec2(params, "center", [0.5, 0.5]), input.width, input.height);
    let amount = (param_f32(params, "amount", 50.0) / 100.0).clamp(0.0, 1.0);
    let zoom_mode = param_i32(params, "zoom", 0);
    if amount <= 1e-4 {
        return input.clone();
    }

    let steps = 16_usize;
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let dy = y as f32 - center[1];
            let mut acc = input.get_pixel(x as i32, y as i32);
            if zoom_mode == 0 {
                acc = [0.0; 4];
            }
            for s in 0..steps {
                let frac = (s as f32 / (steps - 1) as f32) * amount * 0.6;
                let sx = center[0] + dx * (1.0 - frac);
                let sy = center[1] + dy * (1.0 - frac);
                let p = input.sample_bilinear_clamped(sx, sy);
                match zoom_mode {
                    1 => {
                        for c in 0..4 {
                            acc[c] = acc[c].max(p[c]);
                        }
                    }
                    2 => {
                        for c in 0..4 {
                            acc[c] = acc[c].min(p[c]);
                        }
                    }
                    _ => {
                        for c in 0..4 {
                            acc[c] += p[c];
                        }
                    }
                }
            }
            if zoom_mode == 0 {
                let inv = 1.0 / steps as f32;
                acc = [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv];
            }
            out.set_pixel(x, y, acc);
        }
    }
    out
}

fn apply_radial_blur(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let amount = param_f32(params, "amount", 10.0).clamp(0.0, 100.0);
    let center = resolve_center(param_vec2(params, "center", [0.5, 0.5]), input.width, input.height);
    let kind = param_i32(params, "type", 0);
    let high_q = param_i32(params, "antialiasing", 1) > 0;
    let fade_zoom = param_bool(params, "fade_zoom", false);
    if amount <= 0.05 {
        return input.clone();
    }

    let samples = if high_q { 21_usize } else { 11_usize };
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let dy = y as f32 - center[1];
            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            for i in 0..samples {
                let u = (i as f32 / (samples - 1) as f32) * 2.0 - 1.0; // [-1, 1]
                let (sx, sy, wt) = if kind == 0 {
                    // Spin
                    let ang = u * (amount * 0.5).to_radians();
                    let ca = ang.cos();
                    let sa = ang.sin();
                    (center[0] + dx * ca - dy * sa, center[1] + dx * sa + dy * ca, 1.0)
                } else {
                    // Zoom
                    let z = if fade_zoom { (i as f32 / (samples - 1) as f32) * (amount / 100.0) } else { u * (amount / 200.0) };
                    let wt = if fade_zoom { 1.0 - (i as f32 / samples as f32) * 0.7 } else { 1.0 };
                    (center[0] + dx * (1.0 - z), center[1] + dy * (1.0 - z), wt)
                };
                let p = input.sample_bilinear_clamped(sx, sy);
                acc[0] += p[0] * wt;
                acc[1] += p[1] * wt;
                acc[2] += p[2] * wt;
                acc[3] += p[3] * wt;
                wsum += wt;
            }
            let inv = 1.0 / wsum.max(1e-8);
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn apply_sharpen(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let amount = (param_f32(params, "sharpen_amount", 25.0) / 50.0).max(0.0);
    if amount <= 1e-4 {
        return input.clone();
    }
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let c = input.get_pixel(x as i32, y as i32);
            let n = input.get_pixel_clamped(x as i32, y as i32 - 1);
            let s = input.get_pixel_clamped(x as i32, y as i32 + 1);
            let w = input.get_pixel_clamped(x as i32 - 1, y as i32);
            let e = input.get_pixel_clamped(x as i32 + 1, y as i32);
            let mut px = c;
            for ch in 0..3 {
                let lap = 4.0 * c[ch] - n[ch] - s[ch] - w[ch] - e[ch];
                px[ch] = c[ch] + lap * amount * 0.25;
            }
            out.set_pixel(x, y, px);
        }
    }
    out
}

fn apply_smart_blur(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let radius = param_f32(params, "radius", 3.0).round().clamp(1.0, 12.0) as i32;
    let thresh = (param_f32(params, "threshold", 25.0) / 100.0).max(0.005);
    let mode = param_i32(params, "mode", 0);

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let center = input.get_pixel(x as i32, y as i32);
            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            let mut max_diff = 0.0_f32;
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let p = input.get_pixel_clamped(x as i32 + dx, y as i32 + dy);
                    let diff = (p[0] - center[0])
                        .abs()
                        .max((p[1] - center[1]).abs())
                        .max((p[2] - center[2]).abs());
                    max_diff = max_diff.max(diff);
                    if diff <= thresh {
                        acc[0] += p[0];
                        acc[1] += p[1];
                        acc[2] += p[2];
                        acc[3] += p[3];
                        wsum += 1.0;
                    }
                }
            }
            let inv = 1.0 / wsum.max(1.0);
            let smooth = [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv];
            let edge = ((max_diff - thresh) / thresh.max(0.01)).clamp(0.0, 1.0);
            match mode {
                1 => out.set_pixel(x, y, [edge, edge, edge, center[3]]),
                2 => out.set_pixel(
                    x,
                    y,
                    [
                        smooth[0] * (1.0 - edge) + edge,
                        smooth[1] * (1.0 - edge) + edge,
                        smooth[2] * (1.0 - edge) + edge,
                        smooth[3],
                    ],
                ),
                _ => out.set_pixel(x, y, smooth),
            }
        }
    }
    out
}

fn apply_unsharp_mask(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let amount = param_f32(params, "amount", 50.0) / 100.0;
    let radius = param_f32(params, "radius", 2.0).max(0.1);
    let thresh = param_f32(params, "threshold", 0.0) / 255.0;

    let blurred = gaussian_blur_image(input, radius, radius, true);
    let mut out = input.clone();
    for i in 0..input.pixel_count() {
        let p = i * 4;
        for c in 0..3 {
            let diff = input.data[p + c] - blurred.data[p + c];
            if diff.abs() >= thresh {
                out.data[p + c] = input.data[p + c] + diff * amount;
            }
        }
    }
    out
}

fn apply_variable_radial(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let kind = param_i32(params, "type", 0);
    let amount = param_f32(params, "amount", 25.0).clamp(0.0, 200.0);
    let center = resolve_center(param_vec2(params, "center", [0.5, 0.5]), input.width, input.height);
    let samples = param_f32(params, "quality", 24.0).round().clamp(4.0, 64.0) as usize;
    if amount <= 0.05 {
        return input.clone();
    }

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let dx = x as f32 - center[0];
            let dy = y as f32 - center[1];
            let r = (dx * dx + dy * dy).sqrt().max(1e-4);
            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            for i in 0..samples {
                let t = i as f32 / (samples - 1) as f32;
                let u = t * 2.0 - 1.0;
                let (sx, sy, wt) = match kind {
                    0 => {
                        let scale = 1.0 - t * (amount / 200.0);
                        (center[0] + dx * scale, center[1] + dy * scale, 1.0)
                    }
                    1 => {
                        let scale = 1.0 - t * (amount / 200.0);
                        (center[0] + dx * scale, center[1] + dy * scale, 1.0 - t * 0.85)
                    }
                    2 => {
                        let scale = 1.0 + u * (amount / 250.0);
                        (center[0] + dx * scale, center[1] + dy * scale, 1.0)
                    }
                    3 => {
                        // Tangential circular scratch
                        let ang = u * (amount / r.max(8.0)).min(PI * 0.5);
                        let ca = ang.cos();
                        let sa = ang.sin();
                        (center[0] + dx * ca - dy * sa, center[1] + dx * sa + dy * ca, 1.0)
                    }
                    _ => {
                        // Rotate
                        let ang = u * (amount * 0.4).to_radians();
                        let ca = ang.cos();
                        let sa = ang.sin();
                        (center[0] + dx * ca - dy * sa, center[1] + dx * sa + dy * ca, 1.0)
                    }
                };
                let p = input.sample_bilinear_clamped(sx, sy);
                acc[0] += p[0] * wt;
                acc[1] += p[1] * wt;
                acc[2] += p[2] * wt;
                acc[3] += p[3] * wt;
                wsum += wt;
            }
            let inv = 1.0 / wsum.max(1e-8);
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}

fn apply_vector_blur(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let kind = param_i32(params, "type", 0);
    let amount = param_f32(params, "amount", 15.0).clamp(-100.0, 100.0);
    let angle_off = param_f32(params, "angle_offset", 0.0).to_radians();
    let smoothness = param_f32(params, "ridge_smoothness", 2.0).max(0.0);
    let prop = param_i32(params, "property", 0);
    if amount.abs() <= 0.1 {
        return input.clone();
    }

    let raw_map = params
        .get("vector_map")
        .and_then(|v| v.as_layer_ref())
        .and_then(|uid| ctx.aux_layers.get(&uid))
        .unwrap_or(input);
    let map = if smoothness > 0.2 {
        gaussian_blur_image(raw_map, smoothness, smoothness, true)
    } else {
        raw_map.clone()
    };

    let sample_scalar = |x: i32, y: i32| -> f32 {
        let p = map.get_pixel_clamped(x, y);
        match prop {
            1 => p[3],
            2 => p[0],
            3 => p[1],
            4 => p[2],
            _ => luma(p),
        }
    };

    let cos_o = angle_off.cos();
    let sin_o = angle_off.sin();
    let steps = 11_usize;
    let mut out = ImageF32::new(input.width, input.height);

    for y in 0..input.height {
        for x in 0..input.width {
            let ix = x as i32;
            let iy = y as i32;
            // Sobel gradient of vector map
            let gx = (sample_scalar(ix + 1, iy - 1) + 2.0 * sample_scalar(ix + 1, iy) + sample_scalar(ix + 1, iy + 1))
                - (sample_scalar(ix - 1, iy - 1) + 2.0 * sample_scalar(ix - 1, iy) + sample_scalar(ix - 1, iy + 1));
            let gy = (sample_scalar(ix - 1, iy + 1) + 2.0 * sample_scalar(ix, iy + 1) + sample_scalar(ix + 1, iy + 1))
                - (sample_scalar(ix - 1, iy - 1) + 2.0 * sample_scalar(ix, iy - 1) + sample_scalar(ix + 1, iy - 1));
            let mag = (gx * gx + gy * gy).sqrt();
            if mag <= 1e-5 {
                out.set_pixel(x, y, input.get_pixel(ix, iy));
                continue;
            }
            let (mut vx, mut vy) = match kind {
                2 => (-gy / mag, gx / mag), // Perpendicular to gradient (along ridges)
                _ => (gx / mag, gy / mag),
            };
            let rx = vx * cos_o - vy * sin_o;
            let ry = vx * sin_o + vy * cos_o;
            vx = rx;
            vy = ry;

            let len = match kind {
                1 => amount,
                _ => amount * mag.clamp(0.0, 2.0),
            };

            let mut acc = [0.0_f32; 4];
            let mut wsum = 0.0_f32;
            for i in 0..steps {
                let t = i as f32 / (steps - 1) as f32;
                let offset = match kind {
                    3 | 4 => t * len,
                    _ => (t - 0.5) * len,
                };
                let wt = if kind == 4 { 1.0 - t * 0.85 } else { 1.0 };
                let p = input.sample_bilinear_clamped(x as f32 + vx * offset, y as f32 + vy * offset);
                acc[0] += p[0] * wt;
                acc[1] += p[1] * wt;
                acc[2] += p[2] * wt;
                acc[3] += p[3] * wt;
                wsum += wt;
            }
            let inv = 1.0 / wsum.max(1e-8);
            out.set_pixel(x, y, [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv]);
        }
    }
    out
}
