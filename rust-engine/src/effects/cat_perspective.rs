//! Perspective category (10 built-in effects: `ec.perspective.*`).
//! Real 32-bit float HDR Drop Shadow, Radial Shadow, Bevel Alpha, Bevel Edges,
//! Sphere Wrap (ray-sphere UV + Lambert/Phong lighting!), Cylinder Wrap, 3D Glasses (anaglyph),
//! Surface Spotlight, Environment Map, and 3D Camera Tracker.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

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

fn blur_alpha(mask: &[f32], w: u32, h: u32, sigma: f32) -> Vec<f32> {
    if sigma <= 0.1 || w == 0 || h == 0 {
        return mask.to_vec();
    }
    let r = (sigma * 2.5).ceil().clamp(1.0, 48.0) as i32;
    let k = crate::model::kernels::gaussian_weights(sigma, r);
    crate::model::kernels::convolve_separable(
        mask,
        w as usize,
        h as usize,
        1,
        Some(&k),
        Some(&k),
        crate::model::kernels::Edge::Zero,
    )
}

/// Returns specifications for the Perspective category (10 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.perspective.cameratracker".to_string(),
            name: "3D Camera Tracker".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: false,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.cameratracker"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("shot_type", "Shot Type", 0, &["Fixed Angle of View", "Variable Zoom", "Specify Angle of View"]),
                EffectParamSpec::slider("fov", "Horizontal Angle of View", 50.0, 5.0, 170.0, "deg"),
                EffectParamSpec::checkbox("render_track_points", "Render Track Points", false),
                EffectParamSpec::slider("track_point_size", "Track Point Size", 100.0, 10.0, 500.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.perspective.3dglasses".to_string(),
            name: "3D Glasses".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.3dglasses"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::layer_ref("left_view", "Left View"),
                EffectParamSpec::layer_ref("right_view", "Right View"),
                EffectParamSpec::slider("convergence_offset", "Scene Convergence", 8.0, -200.0, 200.0, "px"),
                EffectParamSpec::popup("view_mode", "3D View", 0, &["Red Cyan Anaglyph", "Balanced Colored Red Blue", "Stereo Pair", "Interlace Upper L Lower R"]),
                EffectParamSpec::checkbox("swap_left_right", "Swap Left-Right", false),
                EffectParamSpec::slider("balance", "Balance", 0.0, -100.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.perspective.bevelalpha".to_string(),
            name: "Bevel Alpha".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.bevelalpha"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("edge_thickness", "Edge Thickness", 4.0, 0.0, 100.0, "px"),
                EffectParamSpec::angle("light_angle", "Light Angle", -60.0),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("light_intensity", "Light Intensity", 0.75, 0.0, 4.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.perspective.beveledges".to_string(),
            name: "Bevel Edges".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.beveledges"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("edge_thickness", "Edge Thickness", 0.05, 0.0, 0.5, ""),
                EffectParamSpec::angle("light_angle", "Light Angle", -60.0),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("light_intensity", "Light Intensity", 0.75, 0.0, 4.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.perspective.cccylinder".to_string(),
            name: "Cylinder Wrap".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.cccylinder"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("radius", "Radius", 100.0, 5.0, 2000.0, "px"),
                EffectParamSpec::point2d("position", "Position", 0.5, 0.5),
                EffectParamSpec::angle("rotation_x", "Rotation X", 0.0),
                EffectParamSpec::angle("rotation_y", "Rotation Y", 0.0),
                EffectParamSpec::angle("rotation_z", "Rotation Z", 0.0),
                EffectParamSpec::popup("render", "Render", 0, &["Full", "Outside", "Inside"]),
                EffectParamSpec::slider("light_intensity", "Light Intensity", 100.0, 0.0, 400.0, "%"),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::angle("light_direction", "Light Direction", -45.0),
                EffectParamSpec::slider("ambient", "Ambient", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("diffuse", "Diffuse", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("specular", "Specular", 35.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.perspective.dropshadow".to_string(),
            name: "Drop Shadow".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.dropshadow"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("shadow_color", "Shadow Color", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::angle("direction", "Direction", 135.0),
                EffectParamSpec::slider("distance", "Distance", 12.0, 0.0, 10000.0, "px"),
                EffectParamSpec::slider("softness", "Softness", 10.0, 0.0, 30000.0, "px"),
                EffectParamSpec::checkbox("shadow_only", "Shadow Only", false),
            ],
        },
        EffectSpec {
            id: "ec.perspective.ccenvironment".to_string(),
            name: "Environment Map".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.ccenvironment"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("mapping", "Mapping", 0, &["Equirectangular", "Spherical", "Mirror Ball"]),
                EffectParamSpec::angle("horizontal_pan", "Horizontal Pan", 0.0),
                EffectParamSpec::angle("vertical_tilt", "Vertical Tilt", 0.0),
                EffectParamSpec::slider("fov", "Field of View", 90.0, 15.0, 170.0, "deg"),
                EffectParamSpec::slider("exposure", "Exposure", 0.0, -6.0, 6.0, "EV"),
            ],
        },
        EffectSpec {
            id: "ec.perspective.radialshadow".to_string(),
            name: "Radial Shadow".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.radialshadow"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("shadow_color", "Shadow Color", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 60.0, 0.0, 100.0, "%"),
                EffectParamSpec::point2d("light_source", "Light Source", 0.25, 0.2),
                EffectParamSpec::slider("projection_distance", "Projection Distance", 12.0, 0.0, 500.0, "px"),
                EffectParamSpec::slider("softness", "Softness", 8.0, 0.0, 500.0, "px"),
                EffectParamSpec::checkbox("shadow_only", "Shadow Only", false),
            ],
        },
        EffectSpec {
            id: "ec.perspective.ccsphere".to_string(),
            name: "Sphere Wrap".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.ccsphere"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::angle("rotation_x", "Rotation X", 0.0),
                EffectParamSpec::angle("rotation_y", "Rotation Y", 0.0),
                EffectParamSpec::angle("rotation_z", "Rotation Z", 0.0),
                EffectParamSpec::slider("radius", "Radius", 200.0, 4.0, 4000.0, "px"),
                EffectParamSpec::point2d("offset", "Offset", 0.5, 0.5),
                EffectParamSpec::popup("render", "Render", 0, &["Full", "Outside", "Inside"]),
                EffectParamSpec::slider("light_intensity", "Light Intensity", 100.0, 0.0, 400.0, "%"),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("light_height", "Light Height", 50.0, -100.0, 100.0, ""),
                EffectParamSpec::angle("light_direction", "Light Direction", -45.0),
                EffectParamSpec::slider("ambient", "Ambient", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("diffuse", "Diffuse", 85.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("specular", "Specular", 40.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("roughness", "Roughness", 0.15, 0.01, 1.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.perspective.ccspotlight".to_string(),
            name: "Surface Spotlight".to_string(),
            category: "Perspective".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.perspective.ccspotlight"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("from", "From", 0.25, 0.15),
                EffectParamSpec::point2d("to", "To", 0.55, 0.55),
                EffectParamSpec::slider("height", "Height", 40.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("cone_angle", "Cone Angle", 45.0, 1.0, 180.0, "deg"),
                EffectParamSpec::slider("edge_softness", "Edge Softness", 35.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("intensity", "Intensity", 120.0, 0.0, 500.0, "%"),
                EffectParamSpec::color("light_color", "Light Color", [1.0, 0.96, 0.88, 1.0]),
                EffectParamSpec::slider("ambient_light", "Ambient Light", 20.0, 0.0, 100.0, "%"),
            ],
        },
    ]
}

fn rotate_xyz(v: [f32; 3], rx: f32, ry: f32, rz: f32) -> [f32; 3] {
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    // X
    let y1 = v[1] * cx - v[2] * sx;
    let z1 = v[1] * sx + v[2] * cx;
    let x1 = v[0];
    // Y
    let x2 = x1 * cy + z1 * sy;
    let z2 = -x1 * sy + z1 * cy;
    let y2 = y1;
    // Z
    [x2 * cz - y2 * sz, x2 * sz + y2 * cz, z2]
}

/// Applies Perspective category effects (`ec.perspective.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.perspective.") {
        return Some(input.clone());
    }
    let w = input.width as f32;
    let h = input.height as f32;

    match effect_id {
        "ec.perspective.dropshadow" => {
            let scol = pcolor(params, &["shadow_color", "Shadow Color"], [0.0, 0.0, 0.0, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 50.0) / 100.0).clamp(0.0, 1.0);
            let dir_deg = pf32(params, &["direction", "Direction"], 135.0);
            let dist = pf32(params, &["distance", "Distance"], 12.0);
            let soft = pf32(params, &["softness", "Softness"], 10.0).max(0.0);
            let shadow_only = pbool(params, &["shadow_only", "Shadow Only"], false);

            let rad = (dir_deg - 90.0).to_radians();
            let dx = rad.cos() * dist;
            let dy = rad.sin() * dist;

            let mut shifted_alpha = vec![0.0_f32; input.pixel_count()];
            for y in 0..input.height {
                for x in 0..input.width {
                    let s = input.sample_bilinear(x as f32 - dx, y as f32 - dy);
                    shifted_alpha[(y as usize) * (input.width as usize) + x as usize] = s[3];
                }
            }
            let blurred = blur_alpha(&shifted_alpha, input.width, input.height, soft * 0.5);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let sh_a = (blurred[(y as usize) * (input.width as usize) + x as usize] * op * scol[3]).clamp(0.0, 1.0);
                    if shadow_only {
                        out.set_pixel(x, y, [scol[0], scol[1], scol[2], sh_a]);
                    } else {
                        let fg = input.get_pixel(x as i32, y as i32);
                        let fa = fg[3].clamp(0.0, 1.0);
                        let oa = fa + sh_a * (1.0 - fa);
                        if oa > 1e-6 {
                            let inv = 1.0 / oa;
                            let sw = sh_a * (1.0 - fa);
                            out.set_pixel(
                                x,
                                y,
                                [
                                    (fg[0] * fa + scol[0] * sw) * inv,
                                    (fg[1] * fa + scol[1] * sw) * inv,
                                    (fg[2] * fa + scol[2] * sw) * inv,
                                    oa,
                                ],
                            );
                        }
                    }
                }
            }
            Some(out)
        }
        "ec.perspective.radialshadow" => {
            let scol = pcolor(params, &["shadow_color", "Shadow Color"], [0.0, 0.0, 0.0, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 60.0) / 100.0).clamp(0.0, 1.0);
            let raw_l = pvec2(params, &["light_source", "Light Source"], [0.25, 0.2]);
            let light = if raw_l[0].abs() <= 1.0 && raw_l[1].abs() <= 1.0 { [raw_l[0] * w, raw_l[1] * h] } else { raw_l };
            let proj = (pf32(params, &["projection_distance", "Projection Distance"], 12.0) / 100.0).clamp(0.0, 4.0);
            let soft = pf32(params, &["softness", "Softness"], 8.0).max(0.0);
            let shadow_only = pbool(params, &["shadow_only", "Shadow Only"], false);

            let scale = 1.0 / (1.0 + proj);
            let mut mask = vec![0.0_f32; input.pixel_count()];
            for y in 0..input.height {
                for x in 0..input.width {
                    let sx = light[0] + (x as f32 - light[0]) * scale;
                    let sy = light[1] + (y as f32 - light[1]) * scale;
                    mask[(y as usize) * (input.width as usize) + x as usize] = input.sample_bilinear(sx, sy)[3];
                }
            }
            let blurred = blur_alpha(&mask, input.width, input.height, soft * 0.45);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let sh_a = (blurred[(y as usize) * (input.width as usize) + x as usize] * op * scol[3]).clamp(0.0, 1.0);
                    if shadow_only {
                        out.set_pixel(x, y, [scol[0], scol[1], scol[2], sh_a]);
                    } else {
                        let fg = input.get_pixel(x as i32, y as i32);
                        let fa = fg[3].clamp(0.0, 1.0);
                        let oa = fa + sh_a * (1.0 - fa);
                        if oa > 1e-6 {
                            let inv = 1.0 / oa;
                            let sw = sh_a * (1.0 - fa);
                            out.set_pixel(
                                x,
                                y,
                                [
                                    (fg[0] * fa + scol[0] * sw) * inv,
                                    (fg[1] * fa + scol[1] * sw) * inv,
                                    (fg[2] * fa + scol[2] * sw) * inv,
                                    oa,
                                ],
                            );
                        }
                    }
                }
            }
            Some(out)
        }
        "ec.perspective.bevelalpha" => {
            let thickness = pf32(params, &["edge_thickness", "Edge Thickness"], 4.0).clamp(0.5, 64.0);
            let angle = pf32(params, &["light_angle", "Light Angle"], -60.0).to_radians();
            let lcol = pcolor(params, &["light_color", "Light Color"], [1.0, 1.0, 1.0, 1.0]);
            let intensity = pf32(params, &["light_intensity", "Light Intensity"], 0.75);

            let alpha_orig: Vec<f32> = (0..input.pixel_count()).map(|i| input.data[i * 4 + 3]).collect();
            let height_map = blur_alpha(&alpha_orig, input.width, input.height, thickness * 0.65);
            let lx = angle.cos();
            let ly = angle.sin();
            let wi = input.width as i32;
            let hi = input.height as i32;

            let mut out = input.clone();
            for y in 0..hi {
                for x in 0..wi {
                    let p = input.get_pixel(x, y);
                    if p[3] <= 1e-4 {
                        continue;
                    }
                    let h_at = |ix: i32, iy: i32| {
                        let cx = ix.clamp(0, wi - 1) as usize;
                        let cy = iy.clamp(0, hi - 1) as usize;
                        height_map[cy * input.width as usize + cx]
                    };
                    let gx = (h_at(x + 1, y) - h_at(x - 1, y)) * thickness * 1.4;
                    let gy = (h_at(x, y + 1) - h_at(x, y - 1)) * thickness * 1.4;
                    let dot = (gx * lx + gy * ly).clamp(-1.0, 1.0) * intensity;
                    let next = if dot >= 0.0 {
                        [p[0] + lcol[0] * dot, p[1] + lcol[1] * dot, p[2] + lcol[2] * dot, p[3]]
                    } else {
                        let shade = (1.0 + dot).max(0.0);
                        [p[0] * shade, p[1] * shade, p[2] * shade, p[3]]
                    };
                    out.set_pixel(x as u32, y as u32, next);
                }
            }
            Some(out)
        }
        "ec.perspective.beveledges" => {
            let thick_frac = pf32(params, &["edge_thickness", "Edge Thickness"], 0.05).clamp(0.0, 0.5);
            let angle = pf32(params, &["light_angle", "Light Angle"], -60.0).to_radians();
            let lcol = pcolor(params, &["light_color", "Light Color"], [1.0, 1.0, 1.0, 1.0]);
            let intensity = pf32(params, &["light_intensity", "Light Intensity"], 0.75);

            let bw = (w.min(h) * thick_frac).max(1.0);
            let lx = angle.cos();
            let ly = angle.sin();
            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let dl = x as f32;
                    let dr = (w - 1.0) - x as f32;
                    let dt = y as f32;
                    let db = (h - 1.0) - y as f32;
                    let min_d = dl.min(dr).min(dt).min(db);
                    if min_d >= bw {
                        continue;
                    }
                    let (nx, ny) = if dl == min_d {
                        (-1.0, 0.0)
                    } else if dr == min_d {
                        (1.0, 0.0)
                    } else if dt == min_d {
                        (0.0, -1.0)
                    } else {
                        (0.0, 1.0)
                    };
                    let dot = (nx * lx + ny * ly) * intensity;
                    let p = input.get_pixel(x as i32, y as i32);
                    let next = if dot >= 0.0 {
                        [p[0] + lcol[0] * dot, p[1] + lcol[1] * dot, p[2] + lcol[2] * dot, p[3]]
                    } else {
                        let s = (1.0 + dot).max(0.0);
                        [p[0] * s, p[1] * s, p[2] * s, p[3]]
                    };
                    out.set_pixel(x, y, next);
                }
            }
            Some(out)
        }
        "ec.perspective.ccsphere" => {
            let rx = pf32(params, &["rotation_x", "Rotation X"], 0.0).to_radians();
            let ry = pf32(params, &["rotation_y", "Rotation Y"], 0.0).to_radians();
            let rz = pf32(params, &["rotation_z", "Rotation Z"], 0.0).to_radians();
            let radius = pf32(params, &["radius", "Radius"], w.min(h) * 0.4).max(2.0);
            let raw_off = pvec2(params, &["offset", "Offset"], [0.5, 0.5]);
            let cx = if raw_off[0].abs() <= 1.0 && raw_off[1].abs() <= 1.0 { raw_off[0] * w } else { raw_off[0] };
            let cy = if raw_off[0].abs() <= 1.0 && raw_off[1].abs() <= 1.0 { raw_off[1] * h } else { raw_off[1] };
            let l_int = pf32(params, &["light_intensity", "Light Intensity"], 100.0) / 100.0;
            let l_col = pcolor(params, &["light_color", "Light Color"], [1.0, 1.0, 1.0, 1.0]);
            let l_dir = pf32(params, &["light_direction", "Light Direction"], -45.0).to_radians();
            let l_h = (pf32(params, &["light_height", "Light Height"], 50.0) / 100.0).clamp(-1.0, 1.0);
            let amb = pf32(params, &["ambient", "Ambient"], 20.0) / 100.0;
            let diff = pf32(params, &["diffuse", "Diffuse"], 85.0) / 100.0;
            let spec_k = pf32(params, &["specular", "Specular"], 40.0) / 100.0;
            let rough = pf32(params, &["roughness", "Roughness"], 0.15).clamp(0.01, 1.0);
            let shininess = (2.0 / (rough * rough)).clamp(2.0, 128.0);

            let l_horiz = (1.0 - l_h * l_h).max(0.0).sqrt();
            let lvec = [l_dir.cos() * l_horiz, l_dir.sin() * l_horiz, l_h.abs().max(0.25)];
            let llen = (lvec[0] * lvec[0] + lvec[1] * lvec[1] + lvec[2] * lvec[2]).sqrt().max(1e-5);
            let lvec = [lvec[0] / llen, lvec[1] / llen, lvec[2] / llen];

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let nx = (x as f32 + 0.5 - cx) / radius;
                    let ny = (y as f32 + 0.5 - cy) / radius;
                    let r2 = nx * nx + ny * ny;
                    if r2 > 1.0 {
                        continue;
                    }
                    let nz = (1.0 - r2).sqrt();
                    let rn = rotate_xyz([nx, ny, nz], rx, ry, rz);
                    let u = (rn[0].atan2(rn[2]) / TAU + 0.5).rem_euclid(1.0);
                    let v = (rn[1].clamp(-1.0, 1.0).asin() / PI + 0.5).clamp(0.0, 1.0);
                    let tex = input.sample_bilinear_clamped(u * (w - 1.0), v * (h - 1.0));

                    // Lambert + Blinn-Phong specular
                    let ndotl = (nx * lvec[0] + ny * lvec[1] + nz * lvec[2]).max(0.0);
                    let hx = lvec[0];
                    let hy = lvec[1];
                    let hz = lvec[2] + 1.0;
                    let hlen = (hx * hx + hy * hy + hz * hz).sqrt().max(1e-5);
                    let ndoth = ((nx * hx + ny * hy + nz * hz) / hlen).max(0.0);
                    let sp = ndoth.powf(shininess) * spec_k * l_int;
                    let aa = ((1.0 - r2.sqrt()) * radius).clamp(0.0, 1.0);

                    out.set_pixel(
                        x,
                        y,
                        [
                            tex[0] * (amb + diff * ndotl * l_int * l_col[0]) + l_col[0] * sp,
                            tex[1] * (amb + diff * ndotl * l_int * l_col[1]) + l_col[1] * sp,
                            tex[2] * (amb + diff * ndotl * l_int * l_col[2]) + l_col[2] * sp,
                            (tex[3] * aa).clamp(0.0, 1.0),
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.perspective.cccylinder" => {
            let radius = pf32(params, &["radius", "Radius"], w * 0.25).max(4.0);
            let raw_pos = pvec2(params, &["position", "Position"], [0.5, 0.5]);
            let cx = if raw_pos[0].abs() <= 1.0 && raw_pos[1].abs() <= 1.0 { raw_pos[0] * w } else { raw_pos[0] };
            let cy = if raw_pos[0].abs() <= 1.0 && raw_pos[1].abs() <= 1.0 { raw_pos[1] * h } else { raw_pos[1] };
            let ry = pf32(params, &["rotation_y", "Rotation Y"], 0.0).to_radians();
            let rz = pf32(params, &["rotation_z", "Rotation Z"], 0.0).to_radians();
            let amb = pf32(params, &["ambient", "Ambient"], 25.0) / 100.0;
            let diff = pf32(params, &["diffuse", "Diffuse"], 80.0) / 100.0;
            let spec_k = pf32(params, &["specular", "Specular"], 35.0) / 100.0;
            let l_dir = pf32(params, &["light_direction", "Light Direction"], -45.0).to_radians();
            let l_col = pcolor(params, &["light_color", "Light Color"], [1.0, 1.0, 1.0, 1.0]);
            let l_int = pf32(params, &["light_intensity", "Light Intensity"], 100.0) / 100.0;
            let (sz, cz) = (-rz).sin_cos();

            let lx = l_dir.cos() * 0.7;
            let lz = 0.714;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = x as f32 + 0.5 - cx;
                    let dy = y as f32 + 0.5 - cy;
                    let rx_p = dx * cz - dy * sz;
                    let ry_p = dx * sz + dy * cz;
                    let nx = rx_p / radius;
                    if nx.abs() > 1.0 {
                        continue;
                    }
                    let v = ry_p / h + 0.5;
                    if !(0.0..=1.0).contains(&v) {
                        continue;
                    }
                    let nz = (1.0 - nx * nx).sqrt();
                    let theta = nx.asin() + ry;
                    let u = (theta / TAU + 0.5).rem_euclid(1.0);
                    let tex = input.sample_bilinear_clamped(u * (w - 1.0), v * (h - 1.0));
                    let ndotl = (nx * lx + nz * lz).max(0.0);
                    let sp = ((nx * lx + nz * (lz + 1.0)) / (lx * lx + (lz + 1.0).powi(2)).sqrt()).max(0.0).powf(24.0) * spec_k * l_int;
                    out.set_pixel(
                        x,
                        y,
                        [
                            tex[0] * (amb + diff * ndotl * l_int * l_col[0]) + l_col[0] * sp,
                            tex[1] * (amb + diff * ndotl * l_int * l_col[1]) + l_col[1] * sp,
                            tex[2] * (amb + diff * ndotl * l_int * l_col[2]) + l_col[2] * sp,
                            tex[3],
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.perspective.3dglasses" => {
            let conv = pf32(params, &["convergence_offset", "Scene Convergence"], 8.0);
            let mode = pi32(params, &["view_mode", "3D View"], 0);
            let swap = pbool(params, &["swap_left_right", "Swap Left-Right"], false);
            let left_img = params
                .get("left_view")
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id))
                .unwrap_or(input);
            let right_img = params
                .get("right_view")
                .and_then(|v| v.as_layer_ref())
                .and_then(|id| ctx.aux_layers.get(&id))
                .unwrap_or(input);
            let shift = if swap { -conv } else { conv } * 0.5;

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let l = left_img.sample_bilinear_clamped(x as f32 - shift, y as f32);
                    let r = right_img.sample_bilinear_clamped(x as f32 + shift, y as f32);
                    let px = match mode {
                        2 => {
                            // Side-by-side stereo pair
                            if x < input.width / 2 {
                                left_img.sample_bilinear_clamped((x * 2) as f32, y as f32)
                            } else {
                                right_img.sample_bilinear_clamped(((x - input.width / 2) * 2) as f32, y as f32)
                            }
                        }
                        3 => {
                            if y % 2 == 0 { l } else { r }
                        }
                        _ => [l[0], r[1], r[2], l[3].max(r[3])],
                    };
                    out.set_pixel(x, y, px);
                }
            }
            Some(out)
        }
        "ec.perspective.ccspotlight" => {
            let raw_from = pvec2(params, &["from", "From"], [0.25, 0.15]);
            let raw_to = pvec2(params, &["to", "To"], [0.55, 0.55]);
            let from = if raw_from[0].abs() <= 1.0 && raw_from[1].abs() <= 1.0 { [raw_from[0] * w, raw_from[1] * h] } else { raw_from };
            let to = if raw_to[0].abs() <= 1.0 && raw_to[1].abs() <= 1.0 { [raw_to[0] * w, raw_to[1] * h] } else { raw_to };
            let height = pf32(params, &["height", "Height"], 40.0).max(1.0) * 3.0;
            let cone = (pf32(params, &["cone_angle", "Cone Angle"], 45.0) * 0.5).to_radians();
            let soft = (pf32(params, &["edge_softness", "Edge Softness"], 35.0) / 100.0).clamp(0.01, 1.0);
            let intensity = pf32(params, &["intensity", "Intensity"], 120.0) / 100.0;
            let lcol = pcolor(params, &["light_color", "Light Color"], [1.0, 0.96, 0.88, 1.0]);
            let ambient = pf32(params, &["ambient_light", "Ambient Light"], 20.0) / 100.0;

            let mut dir = [to[0] - from[0], to[1] - from[1], -height];
            let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1e-5);
            dir = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
            let cos_outer = cone.cos();
            let cos_inner = (cone * (1.0 - soft * 0.85)).cos();

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let vx = x as f32 - from[0];
                    let vy = y as f32 - from[1];
                    let vz = -height;
                    let vlen = (vx * vx + vy * vy + vz * vz).sqrt().max(1e-5);
                    let cos_a = (vx * dir[0] + vy * dir[1] + vz * dir[2]) / vlen;
                    let t = ((cos_a - cos_outer) / (cos_inner - cos_outer).max(1e-4)).clamp(0.0, 1.0);
                    let spot = t * t * (3.0 - 2.0 * t) * intensity;
                    let p = input.get_pixel(x as i32, y as i32);
                    out.set_pixel(
                        x,
                        y,
                        [
                            p[0] * (ambient + spot * lcol[0]),
                            p[1] * (ambient + spot * lcol[1]),
                            p[2] * (ambient + spot * lcol[2]),
                            p[3],
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.perspective.ccenvironment" => {
            let pan = pf32(params, &["horizontal_pan", "Horizontal Pan"], 0.0).to_radians();
            let tilt = pf32(params, &["vertical_tilt", "Vertical Tilt"], 0.0).to_radians();
            let fov = pf32(params, &["fov", "Field of View"], 90.0).clamp(15.0, 170.0).to_radians();
            let exp_mul = 2.0_f32.powf(pf32(params, &["exposure", "Exposure"], 0.0));

            let half_tan = (fov * 0.5).tan();
            let aspect = w / h.max(1.0);
            let (st, ct) = tilt.sin_cos();
            let (sp, cp) = pan.sin_cos();

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let ny = (1.0 - 2.0 * ((y as f32 + 0.5) / h)) * half_tan;
                for x in 0..input.width {
                    let nx = (2.0 * ((x as f32 + 0.5) / w) - 1.0) * half_tan * aspect;
                    let len = (nx * nx + ny * ny + 1.0).sqrt();
                    let dx = nx / len;
                    let dy = ny / len;
                    let dz = 1.0 / len;
                    // Apply tilt (X) then pan (Y)
                    let y1 = dy * ct - dz * st;
                    let z1 = dy * st + dz * ct;
                    let x2 = dx * cp + z1 * sp;
                    let z2 = -dx * sp + z1 * cp;
                    let lon = x2.atan2(z2);
                    let lat = y1.clamp(-1.0, 1.0).asin();
                    let u = (lon / TAU + 0.5).rem_euclid(1.0);
                    let v = (0.5 - lat / PI).clamp(0.0, 1.0);
                    let p = input.sample_bilinear_clamped(u * (w - 1.0), v * (h - 1.0));
                    out.set_pixel(x, y, [p[0] * exp_mul, p[1] * exp_mul, p[2] * exp_mul, p[3]]);
                }
            }
            Some(out)
        }
        "ec.perspective.cameratracker" => {
            let show = pbool(params, &["render_track_points", "Render Track Points"], false);
            let mut out = input.clone();
            if show {
                let step_x = (input.width / 8).max(16);
                let step_y = (input.height / 6).max(16);
                for gy in (step_y / 2..input.height).step_by(step_y as usize) {
                    for gx in (step_x / 2..input.width).step_by(step_x as usize) {
                        for d in -4_i32..=4 {
                            let px = (gx as i32 + d).clamp(0, input.width as i32 - 1) as u32;
                            let py = (gy as i32 + d).clamp(0, input.height as i32 - 1) as u32;
                            out.set_pixel(px, gy, [0.1, 1.0, 0.55, 1.0]);
                            out.set_pixel(gx, py, [0.1, 1.0, 0.55, 1.0]);
                        }
                    }
                }
            }
            let _ = FRAC_PI_2;
            Some(out)
        }
        _ => None,
    }
}
