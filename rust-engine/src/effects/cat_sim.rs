//! Simulation category (18 flagship VFX built-in effects: `ec.sim.*`).
//! Real deterministic time-driven 32-bit float HDR physics & particle VFX:
//! Particle Emitter 3D (`ec.sim.ccparticleworld`), Particle Emitter 2D, Particle Playground,
//! Rainfall, Snowfall, Starfield, Ball Grid (with legacy alias `"Instability State"`), Bubbles,
//! Shatter, Pixel Shatter, Pixel Scatter, Card Dance, Caustics, Foam, Liquid Particles,
//! Surface Fibers, Water Ripples, and Wave World.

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
fn hash_u32(mut x: u32) -> f32 {
    x = x.wrapping_mul(0x27d4_eb2d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn hash2(x: i32, y: i32, seed: i32) -> f32 {
    let n = (x.wrapping_mul(374_761_393))
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_274_126_177)) as u32;
    hash_u32(n)
}


fn draw_glow_disc(img: &mut ImageF32, cx: f32, cy: f32, radius: f32, color: [f32; 4], additive: bool) {
    if radius < 0.3 || color[3] <= 1e-4 {
        return;
    }
    let r = radius.min(64.0);
    let x0 = ((cx - r).floor() as i32).max(0) as u32;
    let x1 = ((cx + r).ceil() as i32).min(img.width as i32 - 1).max(0) as u32;
    let y0 = ((cy - r).floor() as i32).max(0) as u32;
    let y1 = ((cy + r).ceil() as i32).min(img.height as i32 - 1).max(0) as u32;
    if x0 > x1 || y0 > y1 {
        return;
    }
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy)) / r;
            if d >= 1.0 {
                continue;
            }
            let falloff = (1.0 - d * d).powf(1.8) * color[3];
            let mut p = img.get_pixel(x as i32, y as i32);
            if additive {
                p[0] += color[0] * falloff;
                p[1] += color[1] * falloff;
                p[2] += color[2] * falloff;
                p[3] = (p[3] + falloff).clamp(0.0, 1.0);
            } else {
                let sa = falloff.clamp(0.0, 1.0);
                let oa = sa + p[3] * (1.0 - sa);
                if oa > 1e-6 {
                    let inv = 1.0 / oa;
                    p[0] = (color[0] * sa + p[0] * p[3] * (1.0 - sa)) * inv;
                    p[1] = (color[1] * sa + p[1] * p[3] * (1.0 - sa)) * inv;
                    p[2] = (color[2] * sa + p[2] * p[3] * (1.0 - sa)) * inv;
                    p[3] = oa;
                }
            }
            img.set_pixel(x, y, p);
        }
    }
}

fn draw_streak(img: &mut ImageF32, ax: f32, ay: f32, bx: f32, by: f32, width: f32, color: [f32; 4], additive: bool) {
    let min_x = ((ax.min(bx) - width - 1.0).floor() as i32).max(0) as u32;
    let max_x = ((ax.max(bx) + width + 1.0).ceil() as i32).min(img.width as i32 - 1).max(0) as u32;
    let min_y = ((ay.min(by) - width - 1.0).floor() as i32).max(0) as u32;
    let max_y = ((ay.max(by) + width + 1.0).ceil() as i32).min(img.height as i32 - 1).max(0) as u32;
    if min_x > max_x || min_y > max_y {
        return;
    }
    let vx = bx - ax;
    let vy = by - ay;
    let l2 = (vx * vx + vy * vy).max(1e-4);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let t = (((px - ax) * vx + (py - ay) * vy) / l2).clamp(0.0, 1.0);
            let d = (px - (ax + vx * t)).hypot(py - (ay + vy * t));
            if d >= width {
                continue;
            }
            let a = (1.0 - d / width) * (0.25 + 0.75 * t) * color[3];
            let mut p = img.get_pixel(x as i32, y as i32);
            if additive {
                p[0] += color[0] * a;
                p[1] += color[1] * a;
                p[2] += color[2] * a;
                p[3] = (p[3] + a).clamp(0.0, 1.0);
            } else {
                let sa = a.clamp(0.0, 1.0);
                p[0] = p[0] * (1.0 - sa) + color[0] * sa;
                p[1] = p[1] * (1.0 - sa) + color[1] * sa;
                p[2] = p[2] * (1.0 - sa) + color[2] * sa;
                p[3] = (p[3] + sa * (1.0 - p[3])).clamp(0.0, 1.0);
            }
            img.set_pixel(x, y, p);
        }
    }
}

/// Returns specifications for the Simulation category (18 effects).
pub fn specs() -> Vec<EffectSpec> {
    vec![
        EffectSpec {
            id: "ec.sim.ccballaction".to_string(),
            name: "Ball Grid".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccballaction"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("scatter", "Scatter", 0.0, 0.0, 2000.0, "px"),
                EffectParamSpec::slider("rotation", "Rotation", 0.0, -3600.0, 3600.0, "deg"),
                EffectParamSpec::popup("rotation_axis", "Rotation Axis", 1, &["X Axis", "Y Axis", "Z Axis"]),
                EffectParamSpec::slider("twist_angle", "Twist Angle", 0.0, -720.0, 720.0, "deg"),
                EffectParamSpec::slider("grid_spacing", "Grid Spacing", 10.0, 2.0, 200.0, "px"),
                EffectParamSpec::slider("ball_size", "Ball Size", 75.0, 5.0, 200.0, "%"),
                EffectParamSpec::slider("instability", "Instability", 0.0, 0.0, 100.0, "%")
                    .with_legacy(&["Instability State"]),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccbubbles".to_string(),
            name: "Bubbles".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccbubbles"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("bubble_amount", "Bubble Amount", 45.0, 0.0, 400.0, ""),
                EffectParamSpec::slider("bubble_speed", "Bubble Speed", 1.2, 0.0, 10.0, ""),
                EffectParamSpec::slider("amplitude", "Amplitude", 20.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("frequency", "Frequency", 1.5, 0.0, 10.0, "Hz"),
                EffectParamSpec::slider("bubble_size", "Bubble Size", 24.0, 2.0, 200.0, "px"),
                EffectParamSpec::slider("reflection_type", "Iridescence", 0.85, 0.0, 2.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.carddance".to_string(),
            name: "Card Dance".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.carddance"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("rows", "Rows", 10.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("columns", "Columns", 16.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("x_rotation", "X Rotation Multiplier", 45.0, -720.0, 720.0, "deg"),
                EffectParamSpec::slider("y_rotation", "Y Rotation Multiplier", 60.0, -720.0, 720.0, "deg"),
                EffectParamSpec::slider("z_position", "Z Position Multiplier", 0.4, -5.0, 5.0, ""),
                EffectParamSpec::slider("wave_speed", "Wave Speed", 1.5, 0.0, 10.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.sim.caustics".to_string(),
            name: "Caustics".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.caustics"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("wave_height", "Wave Height", 0.35, 0.0, 2.0, ""),
                EffectParamSpec::slider("smoothing", "Smoothing", 1.0, 0.1, 8.0, ""),
                EffectParamSpec::slider("water_depth", "Water Depth", 0.45, 0.05, 4.0, ""),
                EffectParamSpec::slider("refractive_index", "Refractive Index", 1.33, 1.0, 2.5, ""),
                EffectParamSpec::color("surface_color", "Surface Color", [0.12, 0.58, 0.88, 1.0]),
                EffectParamSpec::slider("surface_opacity", "Surface Opacity", 55.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("caustics_strength", "Caustics Strength", 1.6, 0.0, 5.0, ""),
                EffectParamSpec::slider("chromatic_aberration", "Chromatic Aberration", 0.25, 0.0, 2.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.sim.foam".to_string(),
            name: "Foam".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.foam"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("producer_point", "Producer Point", 0.5, 0.5),
                EffectParamSpec::slider("production_rate", "Production Rate", 40.0, 1.0, 300.0, ""),
                EffectParamSpec::slider("bubble_size", "Bubble Size", 22.0, 2.0, 150.0, "px"),
                EffectParamSpec::slider("bubble_lifespan", "Bubble Lifespan", 5.0, 0.2, 30.0, "s"),
                EffectParamSpec::slider("wind_speed", "Wind Speed", 0.3, -4.0, 4.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccmrmercury".to_string(),
            name: "Liquid Particles".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccmrmercury"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("producer", "Producer", 0.5, 0.35),
                EffectParamSpec::slider("radius_x", "Radius X", 0.12, 0.0, 1.0, ""),
                EffectParamSpec::slider("radius_y", "Radius Y", 0.08, 0.0, 1.0, ""),
                EffectParamSpec::slider("birth_rate", "Birth Rate", 28.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("velocity", "Velocity", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("gravity", "Gravity", 1.0, -5.0, 5.0, ""),
                EffectParamSpec::slider("blob_birth_size", "Blob Birth Size", 26.0, 2.0, 150.0, "px"),
                EffectParamSpec::color("tint_color", "Liquid Tint", [0.85, 0.92, 1.05, 1.0]),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccparticlesystems2".to_string(),
            name: "Particle Emitter 2D".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccparticlesystems2"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("birth_rate", "Birth Rate", 45.0, 0.0, 500.0, ""),
                EffectParamSpec::slider("longevity", "Longevity (sec)", 2.5, 0.05, 30.0, "s"),
                EffectParamSpec::point2d("position", "Position", 0.5, 0.5),
                EffectParamSpec::slider("radius_x", "Radius X", 0.04, 0.0, 1.0, ""),
                EffectParamSpec::slider("radius_y", "Radius Y", 0.04, 0.0, 1.0, ""),
                EffectParamSpec::popup("animation", "Animation", 0, &["Explosive", "Twirl", "Jet Sideways", "Fire", "Direction Normalized"]),
                EffectParamSpec::slider("velocity", "Velocity", 1.2, 0.0, 10.0, ""),
                EffectParamSpec::slider("gravity", "Gravity", 0.5, -10.0, 10.0, ""),
                EffectParamSpec::slider("birth_size", "Birth Size", 8.0, 0.5, 120.0, "px"),
                EffectParamSpec::slider("death_size", "Death Size", 2.0, 0.0, 120.0, "px"),
                EffectParamSpec::color("birth_color", "Birth Color", [2.0, 1.4, 0.35, 1.0]),
                EffectParamSpec::color("death_color", "Death Color", [1.4, 0.15, 0.08, 0.0]),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccparticleworld".to_string(),
            name: "Particle Emitter 3D".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccparticleworld"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("birth_rate", "Birth Rate", 60.0, 0.0, 1000.0, ""),
                EffectParamSpec::slider("longevity", "Longevity (sec)", 2.2, 0.05, 30.0, "s"),
                EffectParamSpec::slider("position_x", "Position X", 0.0, -2.0, 2.0, ""),
                EffectParamSpec::slider("position_y", "Position Y", 0.0, -2.0, 2.0, ""),
                EffectParamSpec::slider("position_z", "Position Z", 0.0, -4.0, 4.0, ""),
                EffectParamSpec::slider("radius_x", "Radius X", 0.06, 0.0, 2.0, ""),
                EffectParamSpec::slider("radius_y", "Radius Y", 0.06, 0.0, 2.0, ""),
                EffectParamSpec::slider("radius_z", "Radius Z", 0.06, 0.0, 2.0, ""),
                EffectParamSpec::popup("animation", "Animation", 0, &["Explosive", "Vortex", "Jet", "Twirl", "Cone Axis"]),
                EffectParamSpec::slider("velocity", "Velocity", 1.1, 0.0, 10.0, ""),
                EffectParamSpec::slider("gravity", "Gravity", 0.45, -10.0, 10.0, ""),
                EffectParamSpec::slider("resistance", "Resistance", 0.15, 0.0, 5.0, ""),
                EffectParamSpec::slider("floor_y", "Floor Position", 0.65, -2.0, 2.0, ""),
                EffectParamSpec::popup("floor_action", "Floor Action", 1, &["None", "Bounce", "Ice", "Glue"]),
                EffectParamSpec::popup("particle_type", "Particle Type", 0, &["Faded Sphere", "Star", "Line Streak", "Lens Convex", "Shaded Sphere"]),
                EffectParamSpec::slider("birth_size", "Birth Size", 12.0, 0.5, 160.0, "px"),
                EffectParamSpec::slider("death_size", "Death Size", 3.0, 0.0, 160.0, "px"),
                EffectParamSpec::color("birth_color", "Birth Color", [2.2, 1.55, 0.4, 1.0]),
                EffectParamSpec::color("death_color", "Death Color", [1.5, 0.18, 0.65, 0.0]),
                EffectParamSpec::angle("camera_rot_y", "Camera Rotation Y", 0.0),
                EffectParamSpec::slider("camera_dist", "Camera Distance", 1.6, 0.25, 10.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.particleplayground".to_string(),
            name: "Particle Playground".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.particleplayground"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::point2d("cannon_position", "Cannon Position", 0.5, 0.75),
                EffectParamSpec::slider("particles_per_second", "Particles Per Second", 55.0, 0.0, 500.0, ""),
                EffectParamSpec::angle("direction", "Direction", -90.0),
                EffectParamSpec::slider("direction_spread", "Direction Random Spread", 40.0, 0.0, 360.0, "deg"),
                EffectParamSpec::slider("velocity", "Velocity", 280.0, 0.0, 2000.0, "px/s"),
                EffectParamSpec::slider("gravity", "Gravity Force", 220.0, -2000.0, 2000.0, "px/s^2"),
                EffectParamSpec::slider("particle_radius", "Particle Radius", 5.0, 1.0, 64.0, "px"),
                EffectParamSpec::color("color", "Color", [1.5, 0.85, 0.25, 1.0]),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccscatterize".to_string(),
            name: "Pixel Scatter".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccscatterize"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("scatter", "Scatter", 25.0, 0.0, 1000.0, "px"),
                EffectParamSpec::slider("right_twist", "Right Twist", 0.0, -360.0, 360.0, "deg"),
                EffectParamSpec::slider("left_twist", "Left Twist", 0.0, -360.0, 360.0, "deg"),
                EffectParamSpec::checkbox("animate", "Animate Scatter", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccpixelpolly".to_string(),
            name: "Pixel Shatter".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccpixelpolly"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("force", "Force", 140.0, 0.0, 1000.0, ""),
                EffectParamSpec::slider("gravity", "Gravity", 1.2, -5.0, 5.0, ""),
                EffectParamSpec::slider("force_center_x", "Force Center X", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("force_center_y", "Force Center Y", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("spinning", "Spinning", 1.5, 0.0, 10.0, ""),
                EffectParamSpec::slider("grid_spacing", "Grid Spacing", 16.0, 3.0, 128.0, "px"),
                EffectParamSpec::slider("start_time", "Start Time", 0.0, 0.0, 30.0, "s"),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccrainfall".to_string(),
            name: "Rainfall".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccrainfall"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("drops", "Drops", 450.0, 0.0, 5000.0, ""),
                EffectParamSpec::slider("size", "Size", 4.0, 0.5, 30.0, "px"),
                EffectParamSpec::slider("scene_depth", "Scene Depth", 1500.0, 100.0, 10000.0, ""),
                EffectParamSpec::slider("speed", "Speed", 900.0, 10.0, 5000.0, "px/s"),
                EffectParamSpec::slider("wind", "Wind", -140.0, -2000.0, 2000.0, "px/s"),
                EffectParamSpec::color("color", "Color", [0.85, 0.92, 1.05, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 55.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("composite_with_original", "Composite With Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.shatter".to_string(),
            name: "Shatter".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.shatter"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("view", "View", 0, &["Rendered", "Wireframe", "Wireframe + Forces"]),
                EffectParamSpec::popup("pattern", "Pattern", 0, &["Bricks", "Glass", "Hexagons", "Puzzle"]),
                EffectParamSpec::slider("repetitions", "Repetitions", 12.0, 2.0, 80.0, ""),
                EffectParamSpec::point2d("force_position", "Force 1 Position", 0.5, 0.5),
                EffectParamSpec::slider("force_radius", "Force 1 Radius", 0.35, 0.0, 2.0, ""),
                EffectParamSpec::slider("force_strength", "Force 1 Strength", 4.0, 0.0, 50.0, ""),
                EffectParamSpec::slider("gravity", "Gravity", 3.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("viscosity", "Viscosity", 0.1, 0.0, 1.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccsnowfall".to_string(),
            name: "Snowfall".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccsnowfall"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("flakes", "Flakes", 350.0, 0.0, 4000.0, ""),
                EffectParamSpec::slider("size", "Size", 5.0, 0.5, 40.0, "px"),
                EffectParamSpec::slider("speed", "Speed", 140.0, 1.0, 2000.0, "px/s"),
                EffectParamSpec::slider("wind", "Wind", 35.0, -1000.0, 1000.0, "px/s"),
                EffectParamSpec::slider("wiggle", "Wiggle", 28.0, 0.0, 200.0, "px"),
                EffectParamSpec::color("color", "Color", [1.0, 1.02, 1.08, 1.0]),
                EffectParamSpec::slider("opacity", "Opacity", 85.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("composite_with_original", "Composite With Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccstarburst".to_string(),
            name: "Starfield".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccstarburst"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("scatter", "Scatter", 100.0, 1.0, 1000.0, ""),
                EffectParamSpec::slider("speed", "Speed", 1.2, -20.0, 20.0, ""),
                EffectParamSpec::slider("phase", "Phase", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("grid_spacing", "Grid Spacing", 14.0, 2.0, 100.0, "px"),
                EffectParamSpec::slider("size", "Size", 100.0, 5.0, 600.0, "%"),
                EffectParamSpec::slider("star_count", "Star Count", 280.0, 10.0, 2000.0, ""),
                EffectParamSpec::checkbox("composite_on_original", "Composite On Original", true),
            ],
        },
        EffectSpec {
            id: "ec.sim.cchair".to_string(),
            name: "Surface Fibers".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.cchair"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("density", "Density", 60.0, 1.0, 200.0, ""),
                EffectParamSpec::slider("length", "Length", 18.0, 1.0, 120.0, "px"),
                EffectParamSpec::angle("direction", "Direction", 75.0),
                EffectParamSpec::slider("curl", "Curl", 0.35, 0.0, 2.0, ""),
                EffectParamSpec::slider("thickness", "Thickness", 1.6, 0.5, 8.0, "px"),
                EffectParamSpec::slider("wind_sway", "Wind Sway", 0.3, 0.0, 2.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.sim.ccdrizzle".to_string(),
            name: "Water Ripples".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.ccdrizzle"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::slider("drip_rate", "Drip Rate", 6.0, 0.5, 60.0, ""),
                EffectParamSpec::slider("longevity", "Longevity", 2.5, 0.2, 15.0, "s"),
                EffectParamSpec::slider("ripple_height", "Ripple Height", 18.0, 0.0, 100.0, "px"),
                EffectParamSpec::slider("spreading", "Spreading", 140.0, 10.0, 800.0, "px/s"),
                EffectParamSpec::slider("wavelength", "Wavelength", 24.0, 4.0, 200.0, "px"),
                EffectParamSpec::slider("specular", "Specular Highlight", 0.65, 0.0, 2.0, ""),
            ],
        },
        EffectSpec {
            id: "ec.sim.waveworld".to_string(),
            name: "Wave World".to_string(),
            category: "Simulation".to_string(),
            ae_supports_gpu: true,
            gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated("ec.sim.waveworld"),
            supports_32bpc: true,
            is_audio: false,
            params: vec![
                EffectParamSpec::popup("view", "View", 0, &["Height Map", "Refracted Surface", "Wireframe"]),
                EffectParamSpec::point2d("producer_1", "Producer 1 Position", 0.35, 0.5),
                EffectParamSpec::point2d("producer_2", "Producer 2 Position", 0.65, 0.5),
                EffectParamSpec::slider("frequency", "Frequency", 2.5, 0.1, 20.0, "Hz"),
                EffectParamSpec::slider("amplitude", "Amplitude", 0.6, 0.0, 3.0, ""),
                EffectParamSpec::slider("wave_speed", "Wave Speed", 160.0, 10.0, 800.0, "px/s"),
                EffectParamSpec::slider("damping", "Damping", 0.15, 0.0, 2.0, ""),
            ],
        },
    ]
}

fn apply_particle_world_3d(params: &HashMap<String, PropValue>, input: &ImageF32, ctx: &EffectContext<'_>) -> ImageF32 {
    let birth_rate = pf32(params, &["birth_rate", "Birth Rate"], 60.0).clamp(0.0, 1000.0);
    let longevity = pf32(params, &["longevity", "Longevity (sec)"], 2.2).max(0.05);
    let pos_x = pf32(params, &["position_x", "Position X"], 0.0);
    let pos_y = pf32(params, &["position_y", "Position Y"], 0.0);
    let pos_z = pf32(params, &["position_z", "Position Z"], 0.0);
    let rad_x = pf32(params, &["radius_x", "Radius X"], 0.06);
    let rad_y = pf32(params, &["radius_y", "Radius Y"], 0.06);
    let rad_z = pf32(params, &["radius_z", "Radius Z"], 0.06);
    let anim = pi32(params, &["animation", "Animation"], 0);
    let velocity = pf32(params, &["velocity", "Velocity"], 1.1);
    let gravity = pf32(params, &["gravity", "Gravity"], 0.45);
    let resist = pf32(params, &["resistance", "Resistance"], 0.15).max(0.0);
    let floor_y = pf32(params, &["floor_y", "Floor Position"], 0.65);
    let floor_act = pi32(params, &["floor_action", "Floor Action"], 1);
    let ptype = pi32(params, &["particle_type", "Particle Type"], 0);
    let birth_sz = pf32(params, &["birth_size", "Birth Size"], 12.0).max(0.5);
    let death_sz = pf32(params, &["death_size", "Death Size"], 3.0).max(0.0);
    let birth_col = pcolor(params, &["birth_color", "Birth Color"], [2.2, 1.55, 0.4, 1.0]);
    let death_col = pcolor(params, &["death_color", "Death Color"], [1.5, 0.18, 0.65, 0.0]);
    let cam_ry = pf32(params, &["camera_rot_y", "Camera Rotation Y"], 0.0).to_radians();
    let cam_dist = pf32(params, &["camera_dist", "Camera Distance"], 1.6).max(0.25);
    let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

    let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
    let w = input.width as f32;
    let h = input.height as f32;
    let scale = w.min(h) * 0.72;
    let t_now = (ctx.time as f32).max(0.0) + 0.65; // ensure vibrant burst even at t=0
    let max_particles = ((birth_rate * longevity).round() as u32).clamp(1, 900);
    let dt_birth = longevity / max_particles as f32;
    let (sry, cry) = cam_ry.sin_cos();

    // Collect projected particles and sort back-to-front by camera depth
    let mut projected: Vec<(f32, f32, f32, f32, f32, f32, [f32; 4])> = Vec::with_capacity(max_particles as usize);

    for i in 0..max_particles {
        let birth_t = ((t_now - i as f32 * dt_birth) / dt_birth).floor() * dt_birth;
        let age = t_now - birth_t;
        if age < 0.0 || age > longevity {
            continue;
        }
        let life_u = (age / longevity).clamp(0.0, 1.0);
        let pid = ((birth_t * 1000.0) as u32).wrapping_mul(1664525).wrapping_add(i.wrapping_mul(1013904223)).wrapping_add(ctx.seed as u32);

        let rx = (hash_u32(pid ^ 0x11) - 0.5) * 2.0 * rad_x;
        let ry = (hash_u32(pid ^ 0x22) - 0.5) * 2.0 * rad_y;
        let rz = (hash_u32(pid ^ 0x33) - 0.5) * 2.0 * rad_z;

        let theta = hash_u32(pid ^ 0x44) * TAU;
        let phi = (hash_u32(pid ^ 0x55) * 2.0 - 1.0).acos();
        let spd = velocity * (0.4 + 0.8 * hash_u32(pid ^ 0x66));

        let (vx, vy, vz) = match anim {
            1 => {
                // Vortex spiral
                let ang = theta + age * 3.5;
                (ang.cos() * spd * 0.7, -spd * 0.4, ang.sin() * spd * 0.7)
            }
            2 => (spd * 0.9, (hash_u32(pid ^ 0x77) - 0.5) * spd * 0.4, (hash_u32(pid ^ 0x88) - 0.5) * spd * 0.4),
            3 => ((theta + age * 2.0).cos() * spd, (theta + age * 2.0).sin() * spd, (hash_u32(pid ^ 0x99) - 0.5) * spd * 0.5),
            _ => (phi.sin() * theta.cos() * spd, phi.cos() * spd - 0.25 * velocity, phi.sin() * theta.sin() * spd),
        };

        let drag = (-resist * age).exp();
        let eff_t = if resist > 0.01 { (1.0 - drag) / resist } else { age };
        let px3 = pos_x + rx + vx * eff_t;
        let mut py3 = pos_y + ry + vy * eff_t + 0.5 * gravity * age * age;
        let pz3 = pos_z + rz + vz * eff_t;

        if floor_act == 1 && py3 > floor_y {
            let over = py3 - floor_y;
            py3 = floor_y - (over * 0.55).min(0.8);
        } else if floor_act == 3 && py3 > floor_y {
            py3 = floor_y;
        }

        // Camera Y rotation + perspective projection
        let cx3 = px3 * cry + pz3 * sry;
        let cz3 = -px3 * sry + pz3 * cry + cam_dist;
        if cz3 <= 0.12 {
            continue;
        }
        let inv_z = 1.0 / cz3;
        let sx = w * 0.5 + cx3 * inv_z * scale;
        let sy = h * 0.5 + py3 * inv_z * scale;

        // Previous position for streak trails
        let age_prev = (age - 0.03).max(0.0);
        let px_prev = pos_x + rx + vx * age_prev * drag;
        let py_prev = pos_y + ry + vy * age_prev * drag + 0.5 * gravity * age_prev * age_prev;
        let sx_p = w * 0.5 + (px_prev * cry + pz3 * sry) * inv_z * scale;
        let sy_p = h * 0.5 + py_prev * inv_z * scale;

        let size = (birth_sz + (death_sz - birth_sz) * life_u) * inv_z * 1.4;
        let env = (life_u * 6.0).min(1.0) * (1.0 - life_u).powf(0.65);
        let col = [
            birth_col[0] + (death_col[0] - birth_col[0]) * life_u,
            birth_col[1] + (death_col[1] - birth_col[1]) * life_u,
            birth_col[2] + (death_col[2] - birth_col[2]) * life_u,
            (birth_col[3] * (1.0 - life_u) + death_col[3] * life_u).max(env * 0.9),
        ];
        projected.push((cz3, sx, sy, sx_p, sy_p, size, col));
    }

    projected.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, sx, sy, sx_p, sy_p, sz, col) in projected {
        if ptype == 2 {
            draw_streak(&mut out, sx_p, sy_p, sx, sy, (sz * 0.35).max(1.0), col, true);
        } else {
            draw_glow_disc(&mut out, sx, sy, sz.max(1.0), col, true);
        }
    }
    out
}

/// Applies Simulation category effects (`ec.sim.*`).
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if input.is_empty() && effect_id.starts_with("ec.sim.") {
        return Some(input.clone());
    }
    let w = input.width as f32;
    let h = input.height as f32;
    let t = ctx.time as f32;

    match effect_id {
        "ec.sim.ccparticleworld" => Some(apply_particle_world_3d(params, input, ctx)),
        "ec.sim.ccparticlesystems2" => {
            let rate = pf32(params, &["birth_rate", "Birth Rate"], 45.0).clamp(0.0, 500.0);
            let life = pf32(params, &["longevity", "Longevity (sec)"], 2.5).max(0.05);
            let origin = resolve_pt(pvec2(params, &["position", "Position"], [0.5, 0.5]), w, h);
            let vel = pf32(params, &["velocity", "Velocity"], 1.2) * w.min(h) * 0.35;
            let grav = pf32(params, &["gravity", "Gravity"], 0.5) * h * 0.45;
            let bsz = pf32(params, &["birth_size", "Birth Size"], 8.0);
            let dsz = pf32(params, &["death_size", "Death Size"], 2.0);
            let bcol = pcolor(params, &["birth_color", "Birth Color"], [2.0, 1.4, 0.35, 1.0]);
            let dcol = pcolor(params, &["death_color", "Death Color"], [1.4, 0.15, 0.08, 0.0]);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            let count = ((rate * life).round() as u32).clamp(1, 700);
            let dt = life / count as f32;
            let t_now = t.max(0.0) + 0.5;
            for i in 0..count {
                let bt = ((t_now - i as f32 * dt) / dt).floor() * dt;
                let age = t_now - bt;
                if age < 0.0 || age > life {
                    continue;
                }
                let u = age / life;
                let pid = ((bt * 1000.0) as u32).wrapping_add(i.wrapping_mul(747796405));
                let ang = hash_u32(pid ^ 19) * TAU;
                let spd = vel * (0.35 + 0.85 * hash_u32(pid ^ 73));
                let px = origin[0] + ang.cos() * spd * age;
                let py = origin[1] + ang.sin() * spd * age + 0.5 * grav * age * age;
                let sz = (bsz + (dsz - bsz) * u).max(1.0);
                let fade = (1.0 - u).powf(0.7);
                let col = [
                    bcol[0] + (dcol[0] - bcol[0]) * u,
                    bcol[1] + (dcol[1] - bcol[1]) * u,
                    bcol[2] + (dcol[2] - bcol[2]) * u,
                    fade,
                ];
                draw_glow_disc(&mut out, px, py, sz, col, true);
            }
            Some(out)
        }
        "ec.sim.particleplayground" => {
            let pos = resolve_pt(pvec2(params, &["cannon_position", "Cannon Position"], [0.5, 0.75]), w, h);
            let pps = pf32(params, &["particles_per_second", "Particles Per Second"], 55.0).clamp(0.0, 500.0);
            let dir = pf32(params, &["direction", "Direction"], -90.0).to_radians();
            let spread = pf32(params, &["direction_spread", "Direction Random Spread"], 40.0).to_radians();
            let vel = pf32(params, &["velocity", "Velocity"], 280.0);
            let grav = pf32(params, &["gravity", "Gravity Force"], 220.0);
            let rad = pf32(params, &["particle_radius", "Particle Radius"], 5.0).max(1.0);
            let col = pcolor(params, &["color", "Color"], [1.5, 0.85, 0.25, 1.0]);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            let life = 2.6_f32;
            let count = ((pps * life).round() as u32).clamp(1, 600);
            let dt = life / count as f32;
            let t_now = t.max(0.0) + 0.8;
            for i in 0..count {
                let bt = ((t_now - i as f32 * dt) / dt).floor() * dt;
                let age = t_now - bt;
                if age < 0.0 || age > life {
                    continue;
                }
                let pid = ((bt * 500.0) as u32).wrapping_add(i.wrapping_mul(2654435761));
                let ang = dir + (hash_u32(pid ^ 11) - 0.5) * spread;
                let spd = vel * (0.65 + 0.7 * hash_u32(pid ^ 29));
                let px = pos[0] + ang.cos() * spd * age;
                let py = pos[1] + ang.sin() * spd * age + 0.5 * grav * age * age;
                let a = (1.0 - age / life).clamp(0.0, 1.0);
                draw_glow_disc(&mut out, px, py, rad, [col[0], col[1], col[2], a], true);
            }
            Some(out)
        }
        "ec.sim.ccrainfall" => {
            let drops = pf32(params, &["drops", "Drops"], 450.0).clamp(0.0, 2000.0) as u32;
            let size = pf32(params, &["size", "Size"], 4.0).clamp(0.5, 30.0);
            let speed = pf32(params, &["speed", "Speed"], 900.0);
            let wind = pf32(params, &["wind", "Wind"], -140.0);
            let col = pcolor(params, &["color", "Color"], [0.85, 0.92, 1.05, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 55.0) / 100.0).clamp(0.0, 1.0);
            let comp = pbool(params, &["composite_with_original", "Composite With Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for i in 0..drops {
                let depth = 0.25 + 0.75 * hash_u32(i.wrapping_mul(313) ^ 17);
                let x0 = hash_u32(i.wrapping_mul(733) ^ 41) * w;
                let y0 = hash_u32(i.wrapping_mul(997) ^ 89) * h;
                let vy = speed * depth;
                let vx = wind * depth;
                let px = (x0 + vx * t).rem_euclid(w + 60.0) - 30.0;
                let py = (y0 + vy * t).rem_euclid(h + 80.0) - 40.0;
                let streak_dt = 0.025 + size * 0.004;
                let ax = px - vx * streak_dt;
                let ay = py - vy * streak_dt;
                draw_streak(&mut out, ax, ay, px, py, 0.6 + size * 0.22 * depth, [col[0], col[1], col[2], op * depth], true);
            }
            Some(out)
        }
        "ec.sim.ccsnowfall" => {
            let flakes = pf32(params, &["flakes", "Flakes"], 350.0).clamp(0.0, 1500.0) as u32;
            let size = pf32(params, &["size", "Size"], 5.0).clamp(0.5, 40.0);
            let speed = pf32(params, &["speed", "Speed"], 140.0);
            let wind = pf32(params, &["wind", "Wind"], 35.0);
            let wiggle = pf32(params, &["wiggle", "Wiggle"], 28.0);
            let col = pcolor(params, &["color", "Color"], [1.0, 1.02, 1.08, 1.0]);
            let op = (pf32(params, &["opacity", "Opacity"], 85.0) / 100.0).clamp(0.0, 1.0);
            let comp = pbool(params, &["composite_with_original", "Composite With Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for i in 0..flakes {
                let depth = 0.25 + 0.75 * hash_u32(i.wrapping_mul(191) ^ 3);
                let x0 = hash_u32(i.wrapping_mul(521) ^ 7) * w;
                let y0 = hash_u32(i.wrapping_mul(811) ^ 13) * h;
                let phase = hash_u32(i.wrapping_mul(1033) ^ 29) * TAU;
                let px = (x0 + wind * depth * t + (t * 2.1 * depth + phase).sin() * wiggle * depth).rem_euclid(w + 20.0) - 10.0;
                let py = (y0 + speed * depth * t).rem_euclid(h + 20.0) - 10.0;
                draw_glow_disc(&mut out, px, py, (size * depth).max(1.0), [col[0], col[1], col[2], op * (0.4 + 0.6 * depth)], false);
            }
            Some(out)
        }
        "ec.sim.ccstarburst" => {
            let speed = pf32(params, &["speed", "Speed"], 1.2);
            let phase = pf32(params, &["phase", "Phase"], 0.0);
            let size = (pf32(params, &["size", "Size"], 100.0) / 100.0).clamp(0.1, 6.0);
            let count = pf32(params, &["star_count", "Star Count"], 280.0).clamp(10.0, 1500.0) as u32;
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            let cx = w * 0.5;
            let cy = h * 0.5;
            for i in 0..count {
                let sx0 = (hash_u32(i.wrapping_mul(373) ^ 11) - 0.5) * 2.0;
                let sy0 = (hash_u32(i.wrapping_mul(619) ^ 23) - 0.5) * 2.0;
                let z0 = hash_u32(i.wrapping_mul(947) ^ 53);
                let z = (z0 - (t * speed * 0.35 + phase * 0.05)).rem_euclid(1.0).max(0.03);
                let px = cx + (sx0 / z) * w * 0.45;
                let py = cy + (sy0 / z) * h * 0.45;
                let r = ((1.0 - z) * 4.5 * size).max(0.8);
                let bright = (1.0 - z).powf(0.8) * 1.6;
                let tint_r = 0.85 + 0.3 * hash_u32(i ^ 91);
                let tint_b = 0.85 + 0.3 * hash_u32(i ^ 117);
                draw_glow_disc(&mut out, px, py, r, [bright * tint_r, bright, bright * tint_b, 1.0], true);
            }
            Some(out)
        }
        "ec.sim.ccballaction" => {
            let scatter = pf32(params, &["scatter", "Scatter"], 0.0);
            let rot = pf32(params, &["rotation", "Rotation"], 0.0).to_radians();
            let spacing = pf32(params, &["grid_spacing", "Grid Spacing"], 10.0).clamp(2.0, 200.0);
            let ball_frac = (pf32(params, &["ball_size", "Ball Size"], 75.0) / 100.0).clamp(0.05, 2.0);
            // Honor legacy alias "Instability State"
            let instab = pf32(params, &["instability", "Instability", "Instability State"], 0.0) / 100.0;

            let mut out = ImageF32::new(input.width, input.height);
            let radius = (spacing * 0.5 * ball_frac).max(1.0);
            let (sr, cr) = rot.sin_cos();
            let cols = (w / spacing).ceil() as i32;
            let rows = (h / spacing).ceil() as i32;

            for gy in 0..rows {
                for gx in 0..cols {
                    let bx = (gx as f32 + 0.5) * spacing;
                    let by = (gy as f32 + 0.5) * spacing;
                    let sample = input.sample_bilinear_clamped(bx, by);
                    if sample[3] <= 0.01 {
                        continue;
                    }
                    let rx = bx - w * 0.5;
                    let ry = by - h * 0.5;
                    let mut dx = rx * cr - ry * sr + w * 0.5;
                    let mut dy = rx * sr + ry * cr + h * 0.5;
                    let disp = scatter + instab * 120.0;
                    if disp > 0.01 {
                        dx += (hash2(gx, gy, 19) - 0.5) * 2.0 * disp;
                        dy += (hash2(gx, gy, 47) - 0.5) * 2.0 * disp;
                    }
                    let x0 = ((dx - radius).floor() as i32).max(0) as u32;
                    let x1 = ((dx + radius).ceil() as i32).min(input.width as i32 - 1).max(0) as u32;
                    let y0 = ((dy - radius).floor() as i32).max(0) as u32;
                    let y1 = ((dy + radius).ceil() as i32).min(input.height as i32 - 1).max(0) as u32;
                    for py in y0..=y1 {
                        for px in x0..=x1 {
                            let nx = (px as f32 + 0.5 - dx) / radius;
                            let ny = (py as f32 + 0.5 - dy) / radius;
                            let r2 = nx * nx + ny * ny;
                            if r2 > 1.0 {
                                continue;
                            }
                            let nz = (1.0 - r2).sqrt();
                            let diff = 0.35 + 0.65 * (nx * -0.4 + ny * -0.4 + nz * 0.82).max(0.0);
                            let spec = (nx * -0.35 + ny * -0.35 + nz * 0.87).max(0.0).powf(24.0) * 0.65;
                            out.set_pixel(px, py, [sample[0] * diff + spec, sample[1] * diff + spec, sample[2] * diff + spec, sample[3]]);
                        }
                    }
                }
            }
            Some(out)
        }
        "ec.sim.ccbubbles" | "ec.sim.foam" => {
            let amount = pf32(params, &["bubble_amount", "Bubble Amount", "production_rate", "Production Rate"], 45.0).clamp(1.0, 260.0) as u32;
            let speed = pf32(params, &["bubble_speed", "Bubble Speed"], 1.2) * 85.0;
            let amp = pf32(params, &["amplitude", "Amplitude"], 20.0);
            let freq = pf32(params, &["frequency", "Frequency"], 1.5);
            let bsize = pf32(params, &["bubble_size", "Bubble Size"], 24.0).clamp(3.0, 160.0);
            let comp = pbool(params, &["composite_on_original", "Composite On Original"], true);

            let mut out = if comp { input.clone() } else { ImageF32::new(input.width, input.height) };
            for i in 0..amount {
                let rad = bsize * (0.45 + 0.85 * hash_u32(i.wrapping_mul(311) ^ 5));
                let x0 = hash_u32(i.wrapping_mul(547) ^ 11) * w;
                let y0 = hash_u32(i.wrapping_mul(787) ^ 19) * h;
                let phase = hash_u32(i.wrapping_mul(919) ^ 31) * TAU;
                let cx = (x0 + (t * freq + phase).sin() * amp).rem_euclid(w);
                let cy = (y0 - t * speed * (0.5 + 0.7 * hash_u32(i ^ 53))).rem_euclid(h + rad * 2.0) - rad;
                let x_min = ((cx - rad).floor() as i32).max(0) as u32;
                let x_max = ((cx + rad).ceil() as i32).min(input.width as i32 - 1).max(0) as u32;
                let y_min = ((cy - rad).floor() as i32).max(0) as u32;
                let y_max = ((cy + rad).ceil() as i32).min(input.height as i32 - 1).max(0) as u32;
                for py in y_min..=y_max {
                    for px in x_min..=x_max {
                        let nx = (px as f32 + 0.5 - cx) / rad;
                        let ny = (py as f32 + 0.5 - cy) / rad;
                        let r2 = nx * nx + ny * ny;
                        if r2 >= 1.0 {
                            continue;
                        }
                        let r = r2.sqrt();
                        let nz = (1.0 - r2).sqrt();
                        let fresnel = (1.0 - nz).powf(2.2);
                        let spec = (nx * -0.45 + ny * -0.45 + nz * 0.77).max(0.0).powf(28.0) * 1.4;
                        let irid = r * 6.0 + phase;
                        let bg = out.get_pixel(px as i32, py as i32);
                        let ir_r = (0.5 + 0.5 * irid.sin()) * fresnel * 0.55;
                        let ir_g = (0.5 + 0.5 * (irid + 2.1).sin()) * fresnel * 0.55;
                        let ir_b = (0.5 + 0.5 * (irid + 4.2).sin()) * fresnel * 0.65;
                        out.set_pixel(px, py, [bg[0] + ir_r + spec, bg[1] + ir_g + spec, bg[2] + ir_b + spec, (bg[3] + fresnel * 0.6 + spec * 0.4).clamp(0.0, 1.0)]);
                    }
                }
            }
            Some(out)
        }
        "ec.sim.shatter" | "ec.sim.ccpixelpolly" => {
            let is_polly = effect_id == "ec.sim.ccpixelpolly";
            let grid = if is_polly {
                pf32(params, &["grid_spacing", "Grid Spacing"], 16.0).clamp(4.0, 128.0)
            } else {
                let reps = pf32(params, &["repetitions", "Repetitions"], 12.0).clamp(2.0, 80.0);
                (w.min(h) / reps).max(4.0)
            };
            let force_pos = resolve_pt(pvec2(params, &["force_position", "Force 1 Position"], [0.5, 0.5]), w, h);
            let force_str = pf32(params, &["force_strength", "Force 1 Strength", "force", "Force"], if is_polly { 140.0 } else { 4.0 });
            let strength = if is_polly { force_str } else { force_str * 55.0 };
            let grav = pf32(params, &["gravity", "Gravity"], 1.5) * 140.0;
            let spin = pf32(params, &["spinning", "Spinning"], 1.5);
            let t_sim = (t.max(0.0) + 0.35).max(0.0);

            let cols = (w / grid).ceil() as i32;
            let rows = (h / grid).ceil() as i32;
            let mut out = ImageF32::new(input.width, input.height);

            for gy in 0..rows {
                for gx in 0..cols {
                    let ox = (gx as f32 + 0.5) * grid;
                    let oy = (gy as f32 + 0.5) * grid;
                    let dx = ox - force_pos[0];
                    let dy = oy - force_pos[1];
                    let dist = dx.hypot(dy).max(1.0);
                    let falloff = (1.0 / (1.0 + dist / (w.min(h) * 0.35))).max(0.15);
                    let jitter = 0.6 + 0.8 * hash2(gx, gy, 31);
                    let vx = (dx / dist) * strength * falloff * jitter;
                    let vy = (dy / dist) * strength * falloff * jitter;
                    let nx = ox + vx * t_sim;
                    let ny = oy + vy * t_sim + 0.5 * grav * t_sim * t_sim;
                    let ang = (hash2(gx, gy, 79) - 0.5) * 6.0 * spin * t_sim * falloff;
                    let scale = (1.0 / (1.0 + t_sim * falloff * 0.45)).clamp(0.25, 1.3);
                    let (sa, ca) = ang.sin_cos();
                    let half = grid * 0.5 * scale;
                    let bound = (half * 1.5).ceil() as i32;

                    let x0 = (nx as i32 - bound).max(0);
                    let x1 = (nx as i32 + bound).min(input.width as i32 - 1);
                    let y0 = (ny as i32 - bound).max(0);
                    let y1 = (ny as i32 + bound).min(input.height as i32 - 1);
                    for py in y0..=y1 {
                        for px in x0..=x1 {
                            let rx = (px as f32 - nx) / scale;
                            let ry = (py as f32 - ny) / scale;
                            let lx = rx * ca + ry * sa;
                            let ly = -rx * sa + ry * ca;
                            if lx.abs() <= grid * 0.5 && ly.abs() <= grid * 0.5 {
                                let p = input.sample_bilinear(ox + lx, oy + ly);
                                if p[3] > 0.01 {
                                    let shade = 0.72 + 0.28 * ca.abs();
                                    out.set_pixel(px as u32, py as u32, [p[0] * shade, p[1] * shade, p[2] * shade, p[3]]);
                                }
                            }
                        }
                    }
                }
            }
            Some(out)
        }
        "ec.sim.ccscatterize" => {
            let scatter = pf32(params, &["scatter", "Scatter"], 25.0);
            let animate = pbool(params, &["animate", "Animate Scatter"], true);
            let seed = if animate { (t * 24.0) as i32 } else { 13 };
            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let dx = (hash2(x as i32, y as i32, seed) - 0.5) * 2.0 * scatter;
                    let dy = (hash2(x as i32, y as i32, seed + 59) - 0.5) * 2.0 * scatter;
                    out.set_pixel(x, y, input.sample_bilinear(x as f32 + dx, y as f32 + dy));
                }
            }
            Some(out)
        }
        "ec.sim.carddance" => {
            let rows = pf32(params, &["rows", "Rows"], 10.0).clamp(1.0, 200.0) as u32;
            let cols = pf32(params, &["columns", "Columns"], 16.0).clamp(1.0, 200.0) as u32;
            let rx_mul = pf32(params, &["x_rotation", "X Rotation Multiplier"], 45.0).to_radians();
            let ry_mul = pf32(params, &["y_rotation", "Y Rotation Multiplier"], 60.0).to_radians();
            let speed = pf32(params, &["wave_speed", "Wave Speed"], 1.5);
            let cw = w / cols as f32;
            let ch = h / rows as f32;

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let r_i = ((y as f32 / ch).floor() as u32).min(rows - 1);
                let ly = (y as f32 - r_i as f32 * ch) / ch - 0.5;
                for x in 0..input.width {
                    let c_i = ((x as f32 / cw).floor() as u32).min(cols - 1);
                    let lx = (x as f32 - c_i as f32 * cw) / cw - 0.5;
                    let wave = ((c_i as f32 * 0.45 + r_i as f32 * 0.35 - t * speed * 2.0).sin()) * 0.5 + 0.5;
                    let cos_y = (wave * ry_mul).cos();
                    let cos_x = (wave * rx_mul).cos();
                    if cos_y.abs() < 0.05 || cos_x.abs() < 0.05 {
                        continue;
                    }
                    let ux = lx / cos_y;
                    let uy = ly / cos_x;
                    if ux.abs() > 0.5 || uy.abs() > 0.5 {
                        continue;
                    }
                    let p = input.sample_bilinear_clamped((c_i as f32 + ux + 0.5) * cw, (r_i as f32 + uy + 0.5) * ch);
                    let shade = 0.5 + 0.5 * (cos_x * cos_y).abs();
                    out.set_pixel(x, y, [p[0] * shade, p[1] * shade, p[2] * shade, p[3]]);
                }
            }
            Some(out)
        }
        "ec.sim.caustics" => {
            let wave_h = pf32(params, &["wave_height", "Wave Height"], 0.35);
            let depth = pf32(params, &["water_depth", "Water Depth"], 0.45);
            let surf_col = pcolor(params, &["surface_color", "Surface Color"], [0.12, 0.58, 0.88, 1.0]);
            let surf_op = (pf32(params, &["surface_opacity", "Surface Opacity"], 55.0) / 100.0).clamp(0.0, 1.0);
            let strength = pf32(params, &["caustics_strength", "Caustics Strength"], 1.6);
            let chroma = pf32(params, &["chromatic_aberration", "Chromatic Aberration"], 0.25);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                let ny = y as f32 / w.min(h).max(1.0) * 10.0;
                for x in 0..input.width {
                    let nx = x as f32 / w.min(h).max(1.0) * 10.0;
                    // Multi-wave optical caustic interference
                    let eval_c = |ox: f32, oy: f32| -> f32 {
                        let a = (ox * 1.4 + t * 1.7 + (oy * 1.1 - t * 1.3).sin()).sin();
                        let b = (oy * 1.6 - t * 1.5 + (ox * 1.3 + t * 1.1).cos()).cos();
                        let c = ((ox + oy) * 1.1 + t * 2.1).sin();
                        let v = (1.0 - ((a + b + c) / 3.0).abs()).powf(4.0);
                        v
                    };
                    let cr = eval_c(nx + chroma * 0.12, ny);
                    let cg = eval_c(nx, ny);
                    let cb = eval_c(nx - chroma * 0.12, ny);
                    let disp = wave_h * depth * 35.0;
                    let gx = (nx * 1.4 + t * 1.7).cos() * disp;
                    let gy = (ny * 1.6 - t * 1.5).sin() * disp;
                    let bg = input.sample_bilinear_clamped(x as f32 + gx, y as f32 + gy);
                    out.set_pixel(
                        x,
                        y,
                        [
                            bg[0] * (1.0 - surf_op * 0.5) + surf_col[0] * surf_op * 0.5 + cr * strength * 0.85,
                            bg[1] * (1.0 - surf_op * 0.5) + surf_col[1] * surf_op * 0.5 + cg * strength * 0.95,
                            bg[2] * (1.0 - surf_op * 0.5) + surf_col[2] * surf_op * 0.5 + cb * strength * 1.15,
                            bg[3].max(surf_op),
                        ],
                    );
                }
            }
            Some(out)
        }
        "ec.sim.ccmrmercury" => {
            // Metaball liquid mercury droplets with chrome specular reflection
            let prod = resolve_pt(pvec2(params, &["producer", "Producer"], [0.5, 0.35]), w, h);
            let rate = pf32(params, &["birth_rate", "Birth Rate"], 28.0).clamp(4.0, 64.0) as u32;
            let vel = pf32(params, &["velocity", "Velocity"], 1.0) * 140.0;
            let grav = pf32(params, &["gravity", "Gravity"], 1.0) * 180.0;
            let bsize = pf32(params, &["blob_birth_size", "Blob Birth Size"], 26.0).clamp(4.0, 120.0);
            let tint = pcolor(params, &["tint_color", "Liquid Tint"], [0.85, 0.92, 1.05, 1.0]);

            let mut blobs = Vec::with_capacity(rate as usize);
            let life = 2.0_f32;
            let t_now = t.max(0.0) + 0.6;
            for i in 0..rate {
                let age = (t_now + i as f32 * (life / rate as f32)).rem_euclid(life);
                let ang = hash_u32(i.wrapping_mul(419) ^ 7) * TAU;
                let spd = vel * (0.3 + 0.7 * hash_u32(i ^ 23));
                let bx = prod[0] + ang.cos() * spd * age;
                let by = prod[1] + ang.sin() * spd * age * 0.5 + 0.5 * grav * age * age;
                let r = bsize * (1.0 - (age / life) * 0.55);
                blobs.push((bx, by, r * r));
            }

            let mut out = input.clone();
            for y in 0..input.height {
                for x in 0..input.width {
                    let fx = x as f32 + 0.5;
                    let fy = y as f32 + 0.5;
                    let mut field = 0.0_f32;
                    let mut gx = 0.0_f32;
                    let mut gy = 0.0_f32;
                    for &(bx, by, r2) in &blobs {
                        let dx = fx - bx;
                        let dy = fy - by;
                        let d2 = dx * dx + dy * dy + 1.0;
                        let contrib = r2 / d2;
                        field += contrib;
                        let gmul = -2.0 * contrib / d2;
                        gx += dx * gmul;
                        gy += dy * gmul;
                    }
                    if field > 0.9 {
                        let nz = (field - 0.9).min(1.0);
                        let nlen = (gx * gx + gy * gy + nz * nz * 0.01 + 1e-6).sqrt();
                        let nx = -gx / nlen;
                        let ny = -gy / nlen;
                        let spec = (nx * -0.45 + ny * -0.45 + 0.77).max(0.0).powf(18.0) * 1.5;
                        let refr = input.sample_bilinear_clamped(fx + nx * 24.0, fy + ny * 24.0);
                        out.set_pixel(
                            x,
                            y,
                            [
                                refr[0] * tint[0] * 0.8 + spec,
                                refr[1] * tint[1] * 0.8 + spec,
                                refr[2] * tint[2] * 0.8 + spec,
                                1.0,
                            ],
                        );
                    }
                }
            }
            Some(out)
        }
        "ec.sim.cchair" => {
            let density = pf32(params, &["density", "Density"], 60.0).clamp(4.0, 200.0);
            let len = pf32(params, &["length", "Length"], 18.0).clamp(2.0, 100.0);
            let dir = pf32(params, &["direction", "Direction"], 75.0).to_radians();
            let curl = pf32(params, &["curl", "Curl"], 0.35);
            let thick = pf32(params, &["thickness", "Thickness"], 1.6).clamp(0.5, 6.0);
            let sway = pf32(params, &["wind_sway", "Wind Sway"], 0.3);

            let mut out = input.clone();
            let step = (w.min(h) / density).max(4.0) as usize;
            let (sd, cd) = dir.sin_cos();
            for y in (0..input.height as usize).step_by(step) {
                for x in (0..input.width as usize).step_by(step) {
                    let base = input.get_pixel(x as i32, y as i32);
                    if base[3] < 0.1 {
                        continue;
                    }
                    let j = (hash2(x as i32, y as i32, 11) - 0.5) * curl * 1.2 + (t * 2.5 + x as f32 * 0.03).sin() * sway * 0.5;
                    let ang = dir + j;
                    let ax = x as f32;
                    let ay = y as f32;
                    let bx = ax + ang.cos() * len;
                    let by = ay + ang.sin() * len;
                    let highlight = 0.8 + 0.35 * (cd * ang.cos() + sd * ang.sin()).abs();
                    draw_streak(&mut out, ax, ay, bx, by, thick, [base[0] * highlight, base[1] * highlight, base[2] * highlight, base[3]], false);
                }
            }
            Some(out)
        }
        "ec.sim.ccdrizzle" => {
            let rate = pf32(params, &["drip_rate", "Drip Rate"], 6.0).clamp(1.0, 32.0) as u32;
            let life = pf32(params, &["longevity", "Longevity"], 2.5).max(0.2);
            let rheight = pf32(params, &["ripple_height", "Ripple Height"], 18.0);
            let spread = pf32(params, &["spreading", "Spreading"], 140.0);
            let wlen = pf32(params, &["wavelength", "Wavelength"], 24.0).max(4.0);
            let spec_k = pf32(params, &["specular", "Specular Highlight"], 0.65);

            let count = (rate * 2).min(24);
            let mut drops = Vec::with_capacity(count as usize);
            let t_now = t.max(0.0) + 0.8;
            for i in 0..count {
                let age = (t_now + i as f32 * (life / count as f32)).rem_euclid(life);
                let cx = hash_u32(i.wrapping_mul(389) ^ 17) * w;
                let cy = hash_u32(i.wrapping_mul(709) ^ 43) * h;
                drops.push((cx, cy, age, 1.0 - age / life));
            }

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let fx = x as f32;
                    let fy = y as f32;
                    let mut dx_acc = 0.0_f32;
                    let mut dy_acc = 0.0_f32;
                    for &(cx, cy, age, fade) in &drops {
                        let rx = fx - cx;
                        let ry = fy - cy;
                        let d = rx.hypot(ry).max(0.5);
                        let front = age * spread;
                        let dist_front = (d - front).abs();
                        if dist_front < wlen * 2.5 {
                            let env = (-(dist_front / wlen).powi(2)).exp() * fade;
                            let slope = ((d - front) / wlen * TAU).cos() * env;
                            dx_acc += (rx / d) * slope;
                            dy_acc += (ry / d) * slope;
                        }
                    }
                    let p = input.sample_bilinear_clamped(fx + dx_acc * rheight, fy + dy_acc * rheight);
                    let sp = (dx_acc * -0.5 + dy_acc * -0.5).max(0.0) * spec_k;
                    out.set_pixel(x, y, [p[0] + sp, p[1] + sp, p[2] + sp * 1.1, p[3]]);
                }
            }
            Some(out)
        }
        "ec.sim.waveworld" => {
            let view = pi32(params, &["view", "View"], 0);
            let p1 = resolve_pt(pvec2(params, &["producer_1", "Producer 1 Position"], [0.35, 0.5]), w, h);
            let p2 = resolve_pt(pvec2(params, &["producer_2", "Producer 2 Position"], [0.65, 0.5]), w, h);
            let freq = pf32(params, &["frequency", "Frequency"], 2.5);
            let amp = pf32(params, &["amplitude", "Amplitude"], 0.6);
            let speed = pf32(params, &["wave_speed", "Wave Speed"], 160.0);
            let damp = pf32(params, &["damping", "Damping"], 0.15);
            let k = TAU * freq / speed.max(10.0);

            let mut out = ImageF32::new(input.width, input.height);
            for y in 0..input.height {
                for x in 0..input.width {
                    let fx = x as f32;
                    let fy = y as f32;
                    let d1 = (fx - p1[0]).hypot(fy - p1[1]);
                    let d2 = (fx - p2[0]).hypot(fy - p2[1]);
                    let w1 = (d1 * k - t * freq * TAU).sin() * (-d1 * damp * 0.005).exp();
                    let w2 = (d2 * k - t * freq * TAU).sin() * (-d2 * damp * 0.005).exp();
                    let h_val = (w1 + w2) * 0.5 * amp;
                    if view == 1 {
                        let s = input.sample_bilinear_clamped(fx + h_val * 24.0, fy + h_val * 24.0);
                        let sp = h_val.max(0.0).powi(2) * 0.6;
                        out.set_pixel(x, y, [s[0] + sp, s[1] + sp, s[2] + sp, s[3]]);
                    } else {
                        let g = (0.5 + h_val * 0.5).clamp(0.0, 1.5);
                        out.set_pixel(x, y, [g, g, g, 1.0]);
                    }
                }
            }
            let _ = PI;
            Some(out)
        }
        _ => None,
    }
}
