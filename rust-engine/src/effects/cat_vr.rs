//! Immersive Video (VR) category (12 built-in effects: `ec.vr.*`).
//! Real equirectangular 360-degree HDR spherical math with seamless horizontal wrap-around
//! and cosine-latitude compensation at the poles!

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

fn pcolor(params: &HashMap<String, PropValue>, keys: &[&str], default: [f32; 4]) -> [f32; 4] {
    for &k in keys {
        if let Some(c) = params.get(k).and_then(|v| v.as_color()) {
            return [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
        }
    }
    default
}

#[inline]
fn sample_equirect(img: &ImageF32, u: f32, v: f32) -> [f32; 4] {
    let w = img.width as f32;
    let h = img.height as f32;
    let uw = u.rem_euclid(1.0) * w;
    let vc = v.clamp(0.0, 1.0) * (h - 1.0).max(0.0);
    let x0 = uw.floor() as i32;
    let y0 = vc.floor() as i32;
    let fx = uw - x0 as f32;
    let fy = vc - y0 as f32;
    let wi = img.width as i32;
    let hi = img.height as i32;
    let wx0 = x0.rem_euclid(wi);
    let wx1 = (x0 + 1).rem_euclid(wi);
    let cy0 = y0.clamp(0, hi - 1);
    let cy1 = (y0 + 1).clamp(0, hi - 1);
    let p00 = img.get_pixel(wx0, cy0);
    let p10 = img.get_pixel(wx1, cy0);
    let p01 = img.get_pixel(wx0, cy1);
    let p11 = img.get_pixel(wx1, cy1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    [
        p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
        p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
        p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
        p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11,
    ]
}

#[inline]
fn uv_to_dir(u: f32, v: f32) -> [f32; 3] {
    let lon = (u - 0.5) * TAU;
    let lat = (0.5 - v) * PI;
    let clat = lat.cos();
    [lon.sin() * clat, lat.sin(), lon.cos() * clat]
}

#[inline]
fn dir_to_uv(d: [f32; 3]) -> (f32, f32) {
    let lon = d[0].atan2(d[2]);
    let lat = d[1].clamp(-1.0, 1.0).asin();
    ((lon / TAU + 0.5).rem_euclid(1.0), (0.5 - lat / PI).clamp(0.0, 1.0))
}

fn rotate_euler(v: [f32; 3], yaw: f32, pitch: f32, roll: f32) -> [f32; 3] {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let (sr, cr) = roll.sin_cos();
    // Roll (Z)
    let x1 = v[0] * cr - v[1] * sr;
    let y1 = v[0] * sr + v[1] * cr;
    let z1 = v[2];
    // Pitch (X)
    let y2 = y1 * cp - z1 * sp;
    let z2 = y1 * sp + z1 * cp;
    let x2 = x1;
    // Yaw (Y)
    [x2 * cy + z2 * sy, y2, -x2 * sy + z2 * cy]
}

fn hash3(ix: i32, iy: i32, iz: i32) -> f32 {
    let mut n = (ix.wrapping_mul(374_761_393))
        .wrapping_add(iy.wrapping_mul(668_265_263))
        .wrapping_add(iz.wrapping_mul(2_147_483_647)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn value_noise_3d(x: f32, y: f32, z: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let fz = z - iz as f32;
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fy * fy * (3.0 - 2.0 * fy);
    let w = fz * fz * (3.0 - 2.0 * fz);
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

fn vr_blur_impl(input: &ImageF32, radius: f32) -> ImageF32 {
    if radius <= 0.1 || input.is_empty() {
        return input.clone();
    }
    let w = input.width as f32;
    let h = input.height as f32;
    let r = radius.clamp(1.0, 24.0).round() as i32;
    let sigma = (radius * 0.45).max(0.5);
    let inv2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut k = Vec::with_capacity((2 * r + 1) as usize);
    let mut ksum = 0.0_f32;
    for i in -r..=r {
        let wt = (-(i * i) as f32 * inv2s2).exp();
        k.push(wt);
        ksum += wt;
    }
    for wt in &mut k {
        *wt /= ksum;
    }

    // Horizontal pass with latitude-compensated angular step & 360 seam wrap
    let mut tmp = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        let v = (y as f32 + 0.5) / h;
        let lat = (0.5 - v) * PI;
        let cos_lat = lat.cos().abs().max(0.15);
        let step_u = 1.0 / (w * cos_lat);
        for x in 0..input.width {
            let u = (x as f32 + 0.5) / w;
            let mut acc = [0.0_f32; 4];
            for (i, &wt) in k.iter().enumerate() {
                let p = sample_equirect(input, u + (i as i32 - r) as f32 * step_u, v);
                for c in 0..4 {
                    acc[c] += p[c] * wt;
                }
            }
            tmp.set_pixel(x, y, acc);
        }
    }

    // Vertical pass
    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height {
        for x in 0..input.width {
            let mut acc = [0.0_f32; 4];
            for (i, &wt) in k.iter().enumerate() {
                let sy = (y as i32 + i as i32 - r).clamp(0, input.height as i32 - 1);
                let p = tmp.get_pixel(x as i32, sy);
                for c in 0..4 {
                    acc[c] += p[c] * wt;
                }
            }
            out.set_pixel(x, y, acc);
        }
    }
    out
}

/// Returns specifications for the Immersive Video (VR) category (12 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.vr.blur".to_string(),
            name: "VR Blur".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.blur"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("blurriness", "Blurriness", 10.0, 0.0, 250.0, "px"),
                EffectParamSpec::slider("horizontal_blur", "Horizontal Blur", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("vertical_blur", "Vertical Blur", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("frame_layout", "Frame Layout", 0, &["Monoscopic", "Stereoscopic Over/Under", "Stereoscopic Side-by-Side"]),
            ],
        },
        EffectSpec {
            id: "ec.vr.chromaticaberrations".to_string(),
            name: "VR Chromatic Aberrations".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.chromaticaberrations"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("aberration_red", "Aberration (Red)", 6.0, -100.0, 100.0, "px"),
                EffectParamSpec::slider("aberration_green", "Aberration (Green)", 0.0, -100.0, 100.0, "px"),
                EffectParamSpec::slider("aberration_blue", "Aberration (Blue)", -6.0, -100.0, 100.0, "px"),
                EffectParamSpec::slider("falloff_distance", "Falloff Distance", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("falloff_invert", "Falloff Invert", 0.0, 0.0, 1.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.vr.colorgradients".to_string(),
            name: "VR Color Gradients".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.colorgradients"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::color("color_north", "North Pole Color", [0.15, 0.35, 0.85, 1.0]),
                EffectParamSpec::color("color_horizon", "Horizon Color", [0.95, 0.55, 0.3, 1.0]),
                EffectParamSpec::color("color_south", "South Pole Color", [0.08, 0.1, 0.18, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("blend_mode", "Blend Mode", 0, &["Normal", "Add", "Screen", "Multiply"]),
            ],
        },
        EffectSpec {
            id: "ec.vr.converter".to_string(),
            name: "VR Converter".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.converter"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("input_projection", "Input", 0, &["Equirectangular 2:1", "Cube-Map 4:3", "Fisheye Full-Dome"]),
                EffectParamSpec::popup("output_projection", "Output", 0, &["Equirectangular 2:1", "Cube-Map 4:3", "Fisheye Full-Dome"]),
                EffectParamSpec::angle("pan", "Pan", 0.0),
                EffectParamSpec::angle("tilt", "Tilt", 0.0),
                EffectParamSpec::angle("roll", "Roll", 0.0),
            ],
        },
        EffectSpec {
            id: "ec.vr.denoise".to_string(),
            name: "VR De-Noise".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.denoise"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("noise_level", "Noise Level", 0.15, 0.0, 1.0, ""),
                EffectParamSpec::slider("radius", "Radius", 2.0, 1.0, 8.0, "px"),
                EffectParamSpec::popup("frame_layout", "Frame Layout", 0, &["Monoscopic", "Stereoscopic Over/Under"]),
            ],
        },
        EffectSpec {
            id: "ec.vr.digitalglitch".to_string(),
            name: "VR Digital Glitch".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.digitalglitch"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("master_amplitude", "Master Amplitude", 35.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("color_distortion", "Color Distortion", 40.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("distortion_complexity", "Distortion Complexity", 4.0, 1.0, 16.0, ""),
                EffectParamSpec::slider("distortion_rate", "Distortion Rate", 12.0, 0.0, 100.0, ""),
                EffectParamSpec::slider("random_seed", "Random Seed", 0.0, 0.0, 10000.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.vr.fractalnoise".to_string(),
            name: "VR Fractal Noise".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.fractalnoise"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("contrast", "Contrast", 100.0, 0.0, 500.0, "%"),
                EffectParamSpec::slider("brightness", "Brightness", 0.0, -200.0, 200.0, ""),
                EffectParamSpec::slider("scale", "Scale", 4.0, 0.25, 64.0, ""),
                EffectParamSpec::slider("complexity", "Complexity", 5.0, 1.0, 10.0, ""),
                EffectParamSpec::angle("evolution", "Evolution", 0.0),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.vr.glow".to_string(),
            name: "VR Glow".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.glow"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("luma_threshold", "Luma Threshold", 0.65, 0.0, 4.0, ""),
                EffectParamSpec::slider("glow_radius", "Glow Radius", 14.0, 0.0, 128.0, "px"),
                EffectParamSpec::slider("glow_brightness", "Glow Brightness", 1.2, 0.0, 8.0, ""),
                EffectParamSpec::slider("glow_saturation", "Glow Saturation", 1.0, 0.0, 3.0, ""),
                EffectParamSpec::color("tint_color", "Tint Color", [1.0, 1.0, 1.0, 1.0]),
            ],
        },
        EffectSpec {
            id: "ec.vr.planetosphere".to_string(),
            name: "VR Plane to Sphere".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.planetosphere"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("fov", "Field of View", 90.0, 10.0, 170.0, "deg"),
                EffectParamSpec::angle("rotate_x", "Rotate X (Tilt)", 0.0),
                EffectParamSpec::angle("rotate_y", "Rotate Y (Pan)", 0.0),
                EffectParamSpec::angle("rotate_z", "Rotate Z (Roll)", 0.0),
                EffectParamSpec::slider("scale", "Scale", 100.0, 10.0, 400.0, "%"),
            ],
        },
        EffectSpec {
            id: "ec.vr.rotatesphere".to_string(),
            name: "VR Rotate Sphere".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.rotatesphere"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::angle("tilt_x", "Tilt (X Axis)", 0.0),
                EffectParamSpec::angle("pan_y", "Pan (Y Axis)", 0.0),
                EffectParamSpec::angle("roll_z", "Roll (Z Axis)", 0.0),
                EffectParamSpec::popup("frame_layout", "Frame Layout", 0, &["Monoscopic", "Stereoscopic Over/Under"]),
            ],
        },
        EffectSpec {
            id: "ec.vr.sharpen".to_string(),
            name: "VR Sharpen".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.sharpen"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("sharpen", "Sharpen", 50.0, 0.0, 500.0, ""),
                EffectParamSpec::slider("radius", "Radius", 1.5, 0.5, 8.0, "px"),
            ],
        },
        EffectSpec {
            id: "ec.vr.spheretoplane".to_string(),
            name: "VR Sphere to Plane".to_string(),
            category: "Immersive Video".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.vr.spheretoplane"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("fov", "Field of View", 90.0, 15.0, 170.0, "deg"),
                EffectParamSpec::angle("rotate_x", "Tilt (X)", 0.0),
                EffectParamSpec::angle("rotate_y", "Pan (Y)", 0.0),
                EffectParamSpec::angle("rotate_z", "Roll (Z)", 0.0),
            ],
        },
    ]
}

/// Applies Immersive Video (VR) category effects (`ec.vr.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.vr.") {
        return Some(input.clone());
    }
    let w = input.width as f32;
    let h = input.height as f32;

    match effect_id {
        "ec.vr.blur" => {
            let b = pf32(params, &["blurriness", "Blurriness"], 10.0);
            Some(vr_blur_impl(input, b))
        }
        "ec.vr.chromaticaberrations" => {
            let ar = pf32(params, &["aberration_red", "Aberration (Red)"], 6.0) / w.max(1.0);
            let ag = pf32(params, &["aberration_green", "Aberration (Green)"], 0.0) / w.max(1.0);
            let ab = pf32(params, &["aberration_blue", "Aberration (Blue)"], -6.0) / w.max(1.0);
            let falloff = (pf32(params, &["falloff_distance", "Falloff Distance"], 50.0) / 100.0).clamp(0.01, 1.0);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let v = (y as f32 + 0.5) / h;
                for x in 0..input.width {
                    let u = (x as f32 + 0.5) / w;
                    let du = u - 0.5;
                    let dv = v - 0.5;
                    let dist = (du * du + dv * dv).sqrt() / falloff;
                    let pr = sample_equirect(input, u + du * ar * dist * 4.0, v + dv * ar * dist * 4.0);
                    let pg = sample_equirect(input, u + du * ag * dist * 4.0, v + dv * ag * dist * 4.0);
                    let pb = sample_equirect(input, u + du * ab * dist * 4.0, v + dv * ab * dist * 4.0);
                    out.set_pixel(x, y, [pr[0], pg[1], pb[2], pg[3]]);
                }
            }
            Some(out)
        }
        "ec.vr.colorgradients" => {
            let north = pcolor(params, &["color_north", "North Pole Color"], [0.15, 0.35, 0.85, 1.0]);
            let horiz = pcolor(params, &["color_horizon", "Horizon Color"], [0.95, 0.55, 0.3, 1.0]);
            let south = pcolor(params, &["color_south", "South Pole Color"], [0.08, 0.1, 0.18, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);
            let blend = pi32(params, &["blend_mode", "Blend Mode"], 0);
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let v = (y as f32 + 0.5) / h;
                let dir_y = ((0.5 - v) * PI).sin();
                let gc = if dir_y >= 0.0 {
                    [
                        horiz[0] + (north[0] - horiz[0]) * dir_y,
                        horiz[1] + (north[1] - horiz[1]) * dir_y,
                        horiz[2] + (north[2] - horiz[2]) * dir_y,
                        1.0,
                    ]
                } else {
                    let t = -dir_y;
                    [
                        horiz[0] + (south[0] - horiz[0]) * t,
                        horiz[1] + (south[1] - horiz[1]) * t,
                        horiz[2] + (south[2] - horiz[2]) * t,
                        1.0,
                    ]
                };
                for x in 0..input.width {
                    let bg = input.get_pixel(x as i32, y as i32);
                    let res = match blend {
                        1 => [bg[0] + gc[0] * op, bg[1] + gc[1] * op, bg[2] + gc[2] * op, bg[3].max(op)],
                        2 => [
                            bg[0] + (1.0 - (1.0 - bg[0].min(1.0)) * (1.0 - gc[0].min(1.0)) - bg[0]) * op,
                            bg[1] + (1.0 - (1.0 - bg[1].min(1.0)) * (1.0 - gc[1].min(1.0)) - bg[1]) * op,
                            bg[2] + (1.0 - (1.0 - bg[2].min(1.0)) * (1.0 - gc[2].min(1.0)) - bg[2]) * op,
                            bg[3].max(op),
                        ],
                        3 => [
                            bg[0] * (1.0 - op + gc[0] * op),
                            bg[1] * (1.0 - op + gc[1] * op),
                            bg[2] * (1.0 - op + gc[2] * op),
                            bg[3],
                        ],
                        _ => [
                            bg[0] * (1.0 - op) + gc[0] * op,
                            bg[1] * (1.0 - op) + gc[1] * op,
                            bg[2] * (1.0 - op) + gc[2] * op,
                            (bg[3] * (1.0 - op) + op).clamp(0.0, 1.0),
                        ],
                    };
                    out.set_pixel(x, y, res);
                }
            }
            Some(out)
        }
        "ec.vr.converter" => {
            let out_proj = pi32(params, &["output_projection", "Output"], 0);
            let pan = pf32(params, &["pan", "Pan"], 0.0).to_radians();
            let tilt = pf32(params, &["tilt", "Tilt"], 0.0).to_radians();
            let roll = pf32(params, &["roll", "Roll"], 0.0).to_radians();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let v = (y as f32 + 0.5) / h;
                for x in 0..input.width {
                    let u = (x as f32 + 0.5) / w;
                    let dir = match out_proj {
                        2 => {
                            // Full-dome fisheye
                            let dx = (u - 0.5) * 2.0;
                            let dy = (v - 0.5) * 2.0;
                            let r = dx.hypot(dy);
                            if r > 1.0 {
                                continue;
                            }
                            let theta = r * PI * 0.5;
                            let phi = dy.atan2(dx);
                            [theta.sin() * phi.cos(), -theta.sin() * phi.sin(), theta.cos()]
                        }
                        _ => uv_to_dir(u, v),
                    };
                    let rd = rotate_euler(dir, pan, tilt, roll);
                    let (su, sv) = dir_to_uv(rd);
                    out.set_pixel(x, y, sample_equirect(input, su, sv));
                }
            }
            Some(out)
        }
        "ec.vr.denoise" => {
            let level = pf32(params, &["noise_level", "Noise Level"], 0.15).clamp(0.01, 1.0);
            let r = pi32(params, &["radius", "Radius"], 2).clamp(1, 5);
            let sigma_r = (level * 0.6).max(0.02);
            let inv2sr = 1.0 / (2.0 * sigma_r * sigma_r);
            let wi = input.width as i32;
            let hi = input.height as i32;
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..hi {
                for x in 0..wi {
                    let center = input.get_pixel(x, y);
                    let mut acc = [0.0_f32; 4];
                    let mut wsum = 0.0_f32;
                    for dy in -r..=r {
                        let sy = (y + dy).clamp(0, hi - 1);
                        for dx in -r..=r {
                            let sx = (x + dx).rem_euclid(wi);
                            let s = input.get_pixel(sx, sy);
                            let dc = (s[0] - center[0]).powi(2) + (s[1] - center[1]).powi(2) + (s[2] - center[2]).powi(2);
                            let wt = (-dc * inv2sr).exp();
                            for c in 0..4 {
                                acc[c] += s[c] * wt;
                            }
                            wsum += wt;
                        }
                    }
                    let inv = 1.0 / wsum.max(1e-6);
                    out.set_pixel(x as u32, y as u32, [acc[0] * inv, acc[1] * inv, acc[2] * inv, center[3]]);
                }
            }
            Some(out)
        }
        "ec.vr.digitalglitch" => {
            let amp = (pf32(params, &["master_amplitude", "Master Amplitude"], 35.0) / 100.0).clamp(0.0, 1.0);
            let cdist = (pf32(params, &["color_distortion", "Color Distortion"], 40.0) / 100.0).clamp(0.0, 1.0);
            let comp = pf32(params, &["distortion_complexity", "Distortion Complexity"], 4.0).max(1.0);
            let rate = pf32(params, &["distortion_rate", "Distortion Rate"], 12.0);
            let seed = pf32(params, &["random_seed", "Random Seed"], 0.0) as i32;
            let t_step = (ctx.time as f32 * rate * 0.25).floor() as i32 + seed;

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let band = (y as f32 / (h / (comp * 6.0)).max(2.0)).floor() as i32;
                let r_band = hash3(band, t_step, 17);
                let shift_u = if r_band > 0.65 { (hash3(band, t_step, 31) - 0.5) * 0.14 * amp } else { 0.0 };
                let v = (y as f32 + 0.5) / h;
                for x in 0..input.width {
                    let u = (x as f32 + 0.5) / w;
                    let block = (x as f32 / (w / (comp * 8.0)).max(4.0)).floor() as i32;
                    let split = hash3(block, band, t_step) * 0.025 * cdist * amp;
                    let pr = sample_equirect(input, u + shift_u + split, v);
                    let pg = sample_equirect(input, u + shift_u, v);
                    let pb = sample_equirect(input, u + shift_u - split, v);
                    out.set_pixel(x, y, [pr[0], pg[1], pb[2], pg[3]]);
                }
            }
            Some(out)
        }
        "ec.vr.fractalnoise" => {
            // Seamless 3D spherical FBM evaluated directly on the unit sphere (zero polar/seam artifacts!)
            let contrast = pf32(params, &["contrast", "Contrast"], 100.0) / 100.0;
            let brightness = pf32(params, &["brightness", "Brightness"], 0.0) / 100.0;
            let scale = pf32(params, &["scale", "Scale"], 4.0).max(0.1);
            let octaves = pi32(params, &["complexity", "Complexity"], 5).clamp(1, 8);
            let evol = pf32(params, &["evolution", "Evolution"], 0.0).to_radians() + ctx.time as f32 * 0.5;
            let op = (pf32(params, &["opacity", "Opacity"], 100.0) / 100.0).clamp(0.0, 1.0);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let v = (y as f32 + 0.5) / h;
                for x in 0..input.width {
                    let u = (x as f32 + 0.5) / w;
                    let d = uv_to_dir(u, v);
                    let mut freq = scale;
                    let mut amp = 0.5;
                    let mut sum = 0.0;
                    let mut norm = 0.0;
                    for _ in 0..octaves {
                        sum += value_noise_3d(d[0] * freq + evol, d[1] * freq, d[2] * freq - evol * 0.7) * amp;
                        norm += amp;
                        freq *= 2.02;
                        amp *= 0.5;
                    }
                    let val = ((sum / norm.max(1e-5) - 0.5) * contrast + 0.5 + brightness).max(0.0);
                    let bg = input.get_pixel(x as i32, y as i32);
                    out.set_pixel(
                        x,
                        y,
                        [
                            bg[0] * (1.0 - op) + val * op,
                            bg[1] * (1.0 - op) + val * op,
                            bg[2] * (1.0 - op) + val * op,
                            bg[3].max(op),
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.vr.glow" => {
            let thresh = pf32(params, &["luma_threshold", "Luma Threshold"], 0.65);
            let radius = pf32(params, &["glow_radius", "Glow Radius"], 14.0);
            let bright = pf32(params, &["glow_brightness", "Glow Brightness"], 1.2);
            let tint = pcolor(params, &["tint_color", "Tint Color"], [1.0, 1.0, 1.0, 1.0]);

            let mut hi = ImageF32::new(input.width, input.height);
            for i in 0..input.pixel_count() {
                let b = i * 4;
                let r = input.data[b];
                let g = input.data[b + 1];
                let bl = input.data[b + 2];
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * bl;
                if luma > thresh {
                    let s = (luma - thresh) / luma.max(1e-5);
                    hi.data[b] = r * s * tint[0];
                    hi.data[b + 1] = g * s * tint[1];
                    hi.data[b + 2] = bl * s * tint[2];
                    hi.data[b + 3] = input.data[b + 3];
                }
            }
            let blurred = vr_blur_impl(&hi, radius);
            let mut out = input.clone();
            for i in 0..out.pixel_count() {
                let b = i * 4;
                out.data[b] += blurred.data[b] * bright;
                out.data[b + 1] += blurred.data[b + 1] * bright;
                out.data[b + 2] += blurred.data[b + 2] * bright;
            }
            Some(out)
        }
        "ec.vr.planetosphere" => {
            let fov = pf32(params, &["fov", "Field of View"], 90.0).clamp(10.0, 170.0).to_radians();
            let rx = pf32(params, &["rotate_x", "Rotate X (Tilt)"], 0.0).to_radians();
            let ry = pf32(params, &["rotate_y", "Rotate Y (Pan)"], 0.0).to_radians();
            let rz = pf32(params, &["rotate_z", "Rotate Z (Roll)"], 0.0).to_radians();
            let scale = (pf32(params, &["scale", "Scale"], 100.0) / 100.0).max(0.05);
            let half_tan = (fov * 0.5).tan() * scale;
            let aspect = w / h.max(1.0);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let v = (y as f32 + 0.5) / h;
                for x in 0..input.width {
                    let u = (x as f32 + 0.5) / w;
                    let d = rotate_euler(uv_to_dir(u, v), -ry, -rx, -rz);
                    if d[2] <= 1e-4 {
                        continue;
                    }
                    let px = (d[0] / (d[2] * half_tan * aspect)) * 0.5 + 0.5;
                    let py = 0.5 - (d[1] / (d[2] * half_tan)) * 0.5;
                    if (0.0..=1.0).contains(&px) && (0.0..=1.0).contains(&py) {
                        out.set_pixel(x, y, input.sample_bilinear(px * (w - 1.0), py * (h - 1.0)));
                    }
                }
            }
            Some(out)
        }
        "ec.vr.rotatesphere" => {
            let tilt = pf32(params, &["tilt_x", "Tilt (X Axis)"], 0.0).to_radians();
            let pan = pf32(params, &["pan_y", "Pan (Y Axis)"], 0.0).to_radians();
            let roll = pf32(params, &["roll_z", "Roll (Z Axis)"], 0.0).to_radians();
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let v = (y as f32 + 0.5) / h;
                for x in 0..input.width {
                    let u = (x as f32 + 0.5) / w;
                    let d = rotate_euler(uv_to_dir(u, v), pan, tilt, roll);
                    let (su, sv) = dir_to_uv(d);
                    out.set_pixel(x, y, sample_equirect(input, su, sv));
                }
            }
            Some(out)
        }
        "ec.vr.sharpen" => {
            let amount = pf32(params, &["sharpen", "Sharpen"], 50.0) / 50.0;
            let radius = pf32(params, &["radius", "Radius"], 1.5).clamp(0.5, 8.0);
            let blurred = vr_blur_impl(input, radius);
            let mut out = input.clone();
            for i in 0..out.pixel_count() {
                let b = i * 4;
                for c in 0..3 {
                    out.data[b + c] = input.data[b + c] + (input.data[b + c] - blurred.data[b + c]) * amount;
                }
            }
            Some(out)
        }
        "ec.vr.spheretoplane" => {
            let fov = pf32(params, &["fov", "Field of View"], 90.0).clamp(15.0, 170.0).to_radians();
            let tilt = pf32(params, &["rotate_x", "Tilt (X)"], 0.0).to_radians();
            let pan = pf32(params, &["rotate_y", "Pan (Y)"], 0.0).to_radians();
            let roll = pf32(params, &["rotate_z", "Roll (Z)"], 0.0).to_radians();
            let half_tan = (fov * 0.5).tan();
            let aspect = w / h.max(1.0);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let ny = (1.0 - 2.0 * ((y as f32 + 0.5) / h)) * half_tan;
                for x in 0..input.width {
                    let nx = (2.0 * ((x as f32 + 0.5) / w) - 1.0) * half_tan * aspect;
                    let len = (nx * nx + ny * ny + 1.0).sqrt();
                    let d = rotate_euler([nx / len, ny / len, 1.0 / len], pan, tilt, roll);
                    let (su, sv) = dir_to_uv(d);
                    out.set_pixel(x, y, sample_equirect(input, su, sv));
                }
            }
            Some(out)
        }
        _ => None,
    }
}
