//! 3D light collection (Parallel, Spot, Point, Ambient with parenting), material resolution,
//! distance falloff models, spot cone feathering, and Blinn-Phong + Metal surface shading.

use crate::model::{Comp, LayerKind, LightFalloff, LightKind, MaterialOptions};

use super::camera::{
    Mat4, Vec3, build_layer_world_matrix, eval_layer_rotation_matrix, vec3_add, vec3_dot, vec3_len, vec3_len_sq, vec3_normalize, vec3_scale,
    vec3_sub,
};

/// Fully evaluated 3D light source in world space at a specific composition time.
#[derive(Clone, Debug)]
pub struct ResolvedLight {
    pub uid: u64,
    pub kind: LightKind,
    pub position: Vec3,
    pub direction: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
    pub cone_angle_rad: f32,
    pub cone_feather: f32,
    pub falloff: LightFalloff,
    pub radius: f32,
    pub falloff_distance: f32,
    pub casts_shadows: bool,
    pub shadow_darkness: f32,
    pub shadow_diffusion: f32,
}

/// Fully evaluated 3D layer material parameters at a specific composition time.
#[derive(Clone, Copy, Debug)]
pub struct ResolvedMaterial {
    /// `0` = Off, `1` = On, `2` = Only (casts shadows without rendering visibly).
    pub casts_shadows: i32,
    /// `0.0..=1.0` colored light transmission through the layer when casting shadows.
    pub light_transmission: f32,
    pub accepts_shadows: bool,
    pub accepts_lights: bool,
    /// Ambient reflectance (`0.0..` nominal `1.0`).
    pub ambient: f32,
    /// Diffuse reflectance (`0.0..` nominal `0.5`).
    pub diffuse: f32,
    /// Specular intensity (`0.0..` nominal `0.5`).
    pub specular_intensity: f32,
    /// Specular shininess (`0.0..=1.0` normalized from AE 0..100%, or direct Phong exponent `> 1.0`).
    pub specular_shininess: f32,
    /// Metallic specular tint (`0.0` = dielectric/light color, `1.0` = tinted by surface albedo).
    pub metal: f32,
}

impl Default for ResolvedMaterial {
    fn default() -> Self {
        Self {
            casts_shadows: 0,
            light_transmission: 0.0,
            accepts_shadows: true,
            accepts_lights: true,
            ambient: 1.0,
            diffuse: 0.5,
            specular_intensity: 0.5,
            specular_shininess: 0.05,
            metal: 1.0,
        }
    }
}

/// Collects all active 3D lights in `comp` at `time`, respecting `enabled`, `solo`, and
/// `is_active_at(time)`, and transforming both light position and point-of-interest through
/// each light's parenting chain.
pub fn collect_scene_lights(comp: &Comp, time: f64) -> Vec<ResolvedLight> {
    let any_solo = comp.has_solo_layers();
    let cx = comp.width as f64 * 0.5;
    let cy = comp.height as f64 * 0.5;
    let mut lights = Vec::new();

    for layer in &comp.layers {
        if layer.kind != LayerKind::Light || !layer.enabled || !layer.is_active_at(time) {
            continue;
        }
        if any_solo && !layer.solo {
            continue;
        }
        let Some(ref opts) = layer.light else {
            continue;
        };

        let parent_world = layer.parent_id.map(|pid| build_layer_world_matrix(comp, pid, time)).unwrap_or_else(Mat4::identity);

        let local_pos = layer.transform.eval_position(time);
        let world_pos = parent_world.transform_point([local_pos[0] as f32, local_pos[1] as f32, local_pos[2] as f32]);

        let local_poi = opts.point_of_interest.eval_at(time).as_vec3().unwrap_or([cx, cy, 0.0]);
        let world_poi = parent_world.transform_point([local_poi[0] as f32, local_poi[1] as f32, local_poi[2] as f32]);

        let rot_local = eval_layer_rotation_matrix(layer, time);
        let to_poi = vec3_sub(world_poi, world_pos);
        let direction = if vec3_len_sq(to_poi) > 1e-8 {
            let base_dir = vec3_normalize(to_poi);
            let is_rot_identity =
                (rot_local.0[0][0] - 1.0).abs() < 1e-5 && (rot_local.0[1][1] - 1.0).abs() < 1e-5 && (rot_local.0[2][2] - 1.0).abs() < 1e-5;
            if is_rot_identity { base_dir } else { vec3_normalize(parent_world.transform_dir(rot_local.transform_dir(base_dir))) }
        } else {
            vec3_normalize(parent_world.transform_dir(rot_local.transform_dir([0.0, 0.0, 1.0])))
        };

        let c = opts.color.eval_at(time).as_color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
        let color = [c[0] as f32, c[1] as f32, c[2] as f32];
        let intensity = (opts.intensity.eval_at(time).as_f64().unwrap_or(100.0) / 100.0) as f32;
        let cone_angle_rad = (opts.cone_angle.eval_at(time).as_f64().unwrap_or(90.0).clamp(0.1, 180.0) as f32).to_radians();
        let cone_feather = (opts.cone_feather.eval_at(time).as_f64().unwrap_or(50.0) / 100.0).clamp(0.0, 1.0) as f32;
        let radius = opts.radius.eval_at(time).as_f64().unwrap_or(500.0).max(0.0) as f32;
        let falloff_distance = opts.falloff_distance.eval_at(time).as_f64().unwrap_or(500.0).max(1e-3) as f32;
        let casts_shadows = opts.casts_shadows.eval_at(time).as_bool().unwrap_or(false);
        let shadow_darkness = (opts.shadow_darkness.eval_at(time).as_f64().unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32;
        let shadow_diffusion = opts.shadow_diffusion.eval_at(time).as_f64().unwrap_or(0.0).max(0.0) as f32;

        lights.push(ResolvedLight {
            uid: layer.uid,
            kind: opts.kind,
            position: world_pos,
            direction,
            color,
            intensity,
            cone_angle_rad,
            cone_feather,
            falloff: opts.falloff,
            radius,
            falloff_distance,
            casts_shadows,
            shadow_darkness,
            shadow_diffusion,
        });
    }

    lights
}

/// Evaluates [`MaterialOptions`] into normalized [`ResolvedMaterial`] parameters at `time`.
pub fn resolve_material(mat: &MaterialOptions, time: f64) -> ResolvedMaterial {
    ResolvedMaterial {
        casts_shadows: mat.casts_shadows.eval_at(time).as_i32().unwrap_or(0).clamp(0, 2),
        light_transmission: (mat.light_transmission.eval_at(time).as_f64().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0) as f32,
        accepts_shadows: mat.accepts_shadows.eval_at(time).as_bool().unwrap_or(true),
        accepts_lights: mat.accepts_lights.eval_at(time).as_bool().unwrap_or(true),
        ambient: (mat.ambient.eval_at(time).as_f64().unwrap_or(100.0) / 100.0).max(0.0) as f32,
        diffuse: (mat.diffuse.eval_at(time).as_f64().unwrap_or(50.0) / 100.0).max(0.0) as f32,
        specular_intensity: (mat.specular_intensity.eval_at(time).as_f64().unwrap_or(50.0) / 100.0).max(0.0) as f32,
        specular_shininess: (mat.specular_shininess.eval_at(time).as_f64().unwrap_or(5.0) / 100.0).clamp(0.0, 1.0) as f32,
        metal: (mat.metal.eval_at(time).as_f64().unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32,
    }
}

/// Evaluates distance attenuation for `Point` and `Spot` lights.
#[inline]
pub fn eval_light_falloff(falloff: LightFalloff, dist: f32, radius: f32, falloff_distance: f32) -> f32 {
    match falloff {
        LightFalloff::None => 1.0,
        LightFalloff::Smooth => {
            if dist <= radius {
                1.0
            } else {
                let span = falloff_distance.max(1e-4);
                let t = ((dist - radius) / span).clamp(0.0, 1.0);
                1.0 - t * t * (3.0 - 2.0 * t)
            }
        }
        LightFalloff::InverseSquareClamped => {
            if dist <= radius {
                1.0
            } else {
                let d = (dist - radius) / falloff_distance.max(1e-4);
                1.0 / (1.0 + d * d)
            }
        }
    }
}

/// Evaluates smoothspot cone angular attenuation for a [`LightKind::Spot`] light.
#[inline]
fn eval_spot_cone(light_to_surf: Vec3, spot_dir: Vec3, cone_angle_rad: f32, cone_feather: f32) -> f32 {
    let cos_angle = vec3_dot(light_to_surf, spot_dir).clamp(-1.0, 1.0);
    let angle = cos_angle.acos();
    let half_cone = (cone_angle_rad * 0.5).clamp(1e-4, std::f32::consts::PI);
    if angle >= half_cone {
        return 0.0;
    }
    let feather = cone_feather.clamp(0.0, 1.0);
    let inner_half = half_cone * (1.0 - feather);
    if angle <= inner_half || feather <= 1e-5 {
        return 1.0;
    }
    let t = ((angle - inner_half) / (half_cone - inner_half).max(1e-5)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Shades a 3D surface point using Blinn-Phong + Ambient/Diffuse/Specular/Shininess/Metal,
/// spot cone feathering, Smooth/InverseSquareClamped distance falloff, and per-light
/// `shadow_factors` (`1.0` = unshadowed, `0.0` = full shadow).
pub fn shade_surface_point(
    albedo: [f32; 3],
    world_pos: Vec3,
    world_normal: Vec3,
    view_pos: Vec3,
    mat: &ResolvedMaterial,
    lights: &[ResolvedLight],
    shadow_factors: &[f32],
) -> [f32; 3] {
    if lights.is_empty() {
        return albedo;
    }

    if !mat.accepts_lights {
        if mat.accepts_shadows && !shadow_factors.is_empty() {
            let mut min_vis = 1.0_f32;
            for (i, light) in lights.iter().enumerate() {
                if light.casts_shadows {
                    let s = shadow_factors.get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0);
                    min_vis = min_vis.min(s);
                }
            }
            return [albedo[0] * min_vis, albedo[1] * min_vis, albedo[2] * min_vis];
        }
        return albedo;
    }

    let mut n = vec3_normalize(world_normal);
    let view_vec = vec3_sub(view_pos, world_pos);
    let v = if vec3_len_sq(view_vec) > 1e-10 { vec3_normalize(view_vec) } else { [0.0, 0.0, -1.0] };
    // Two-sided surface lighting for thin 3D cards & open shells.
    if vec3_dot(n, v) < 0.0 {
        n = vec3_scale(n, -1.0);
    }

    // Support both normalized 0..1 shininess (from resolve_material) and direct Phong exponents > 1.
    let shininess_exp = if mat.specular_shininess > 1.0 {
        mat.specular_shininess.clamp(1.0, 512.0)
    } else {
        2.0_f32.powf(1.0 + mat.specular_shininess.clamp(0.0, 1.0) * 7.0)
    };
    let metal = mat.metal.clamp(0.0, 1.0);
    let spec_tint = [
        (1.0 - metal) + metal * albedo[0],
        (1.0 - metal) + metal * albedo[1],
        (1.0 - metal) + metal * albedo[2],
    ];

    let mut accum = [0.0_f32; 3];

    for (i, light) in lights.iter().enumerate() {
        let shadow_vis = if mat.accepts_shadows { shadow_factors.get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0) } else { 1.0 };

        match light.kind {
            LightKind::Ambient => {
                let s = light.intensity * mat.ambient;
                accum[0] += albedo[0] * light.color[0] * s;
                accum[1] += albedo[1] * light.color[1] * s;
                accum[2] += albedo[2] * light.color[2] * s;
            }
            LightKind::Parallel => {
                let l_dir = vec3_normalize(vec3_scale(light.direction, -1.0));
                let ndotl = vec3_dot(n, l_dir).max(0.0);
                if ndotl <= 0.0 {
                    continue;
                }
                let diff = ndotl * mat.diffuse;
                let h_vec = vec3_add(l_dir, v);
                let spec = if vec3_len_sq(h_vec) > 1e-10 && mat.specular_intensity > 0.0 {
                    let h = vec3_normalize(h_vec);
                    vec3_dot(n, h).max(0.0).powf(shininess_exp) * mat.specular_intensity
                } else {
                    0.0
                };
                let scale = light.intensity * shadow_vis;
                for c in 0..3 {
                    accum[c] += (albedo[c] * diff + spec_tint[c] * spec) * light.color[c] * scale;
                }
            }
            LightKind::Point => {
                let to_light = vec3_sub(light.position, world_pos);
                let dist = vec3_len(to_light);
                let l_dir = if dist > 1e-6 { vec3_scale(to_light, 1.0 / dist) } else { n };
                let ndotl = vec3_dot(n, l_dir).max(0.0);
                if ndotl <= 0.0 {
                    continue;
                }
                let atten = eval_light_falloff(light.falloff, dist, light.radius, light.falloff_distance);
                if atten <= 0.0 {
                    continue;
                }
                let diff = ndotl * mat.diffuse;
                let h_vec = vec3_add(l_dir, v);
                let spec = if vec3_len_sq(h_vec) > 1e-10 && mat.specular_intensity > 0.0 {
                    let h = vec3_normalize(h_vec);
                    vec3_dot(n, h).max(0.0).powf(shininess_exp) * mat.specular_intensity
                } else {
                    0.0
                };
                let scale = light.intensity * atten * shadow_vis;
                for c in 0..3 {
                    accum[c] += (albedo[c] * diff + spec_tint[c] * spec) * light.color[c] * scale;
                }
            }
            LightKind::Spot => {
                let to_light = vec3_sub(light.position, world_pos);
                let dist = vec3_len(to_light);
                let l_dir = if dist > 1e-6 { vec3_scale(to_light, 1.0 / dist) } else { n };
                let ndotl = vec3_dot(n, l_dir).max(0.0);
                if ndotl <= 0.0 {
                    continue;
                }
                let light_to_surf = vec3_scale(l_dir, -1.0);
                let spot_dir = vec3_normalize(light.direction);
                let cone = eval_spot_cone(light_to_surf, spot_dir, light.cone_angle_rad, light.cone_feather);
                if cone <= 0.0 {
                    continue;
                }
                let dist_atten = eval_light_falloff(light.falloff, dist, light.radius, light.falloff_distance);
                let atten = cone * dist_atten;
                if atten <= 0.0 {
                    continue;
                }
                let diff = ndotl * mat.diffuse;
                let h_vec = vec3_add(l_dir, v);
                let spec = if vec3_len_sq(h_vec) > 1e-10 && mat.specular_intensity > 0.0 {
                    let h = vec3_normalize(h_vec);
                    vec3_dot(n, h).max(0.0).powf(shininess_exp) * mat.specular_intensity
                } else {
                    0.0
                };
                let scale = light.intensity * atten * shadow_vis;
                for c in 0..3 {
                    accum[c] += (albedo[c] * diff + spec_tint[c] * spec) * light.color[c] * scale;
                }
            }
        }
    }

    accum
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FrameRate, Layer, PropValue};

    #[test]
    fn collect_lights_respects_enabled_solo_active_and_parenting() {
        let mut comp = Comp::new(1, "LightComp", 800, 600, FrameRate::FPS_30, 5.0);

        let mut null_parent = Layer::new_null(1, "Rig", 800, 600, 5.0);
        null_parent.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);
        null_parent.transform.position.value = PropValue::Vec3([100.0, 50.0, 0.0]);

        let mut light1 = Layer::new_light(2, "Key", LightKind::Spot, 800, 600, 5.0);
        light1.parent_id = Some(1);
        light1.transform.position.value = PropValue::Vec3([0.0, 0.0, -300.0]);
        if let Some(ref mut l) = light1.light {
            l.point_of_interest.value = PropValue::Vec3([0.0, 0.0, 0.0]);
            l.intensity.value = PropValue::Scalar(150.0);
        }

        let mut light2 = Layer::new_light(3, "Disabled", LightKind::Point, 800, 600, 5.0);
        light2.enabled = false;

        let mut light3 = Layer::new_light(4, "OutOfRange", LightKind::Ambient, 800, 600, 5.0);
        light3.in_point = 2.0;
        light3.out_point = 4.0;

        comp.layers.push(null_parent);
        comp.layers.push(light1);
        comp.layers.push(light2);
        comp.layers.push(light3);

        let collected = collect_scene_lights(&comp, 0.5);
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].uid, 2);
        assert!((collected[0].position[0] - 100.0).abs() < 1e-4);
        assert!((collected[0].position[1] - 50.0).abs() < 1e-4);
        assert!((collected[0].position[2] - (-300.0)).abs() < 1e-4);
        assert!((collected[0].intensity - 1.5).abs() < 1e-4);
        assert!((collected[0].direction[2] - 1.0).abs() < 1e-4);

        // At t=3.0, light3 is active too.
        let collected_t3 = collect_scene_lights(&comp, 3.0);
        assert_eq!(collected_t3.len(), 2);

        // Solo light3: only light3 is collected.
        comp.layers[3].solo = true;
        let solo_lights = collect_scene_lights(&comp, 3.0);
        assert_eq!(solo_lights.len(), 1);
        assert_eq!(solo_lights[0].uid, 4);
    }

    #[test]
    fn blinn_phong_spot_cone_and_falloff_shading() {
        let spot = ResolvedLight {
            uid: 1,
            kind: LightKind::Spot,
            position: [0.0, 0.0, -200.0],
            direction: [0.0, 0.0, 1.0],
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            cone_angle_rad: 60.0_f32.to_radians(),
            cone_feather: 0.5,
            falloff: LightFalloff::Smooth,
            radius: 150.0,
            falloff_distance: 200.0,
            casts_shadows: true,
            shadow_darkness: 1.0,
            shadow_diffusion: 0.0,
        };
        let mat = ResolvedMaterial {
            diffuse: 1.0,
            specular_intensity: 0.5,
            specular_shininess: 0.5,
            metal: 0.0,
            ..ResolvedMaterial::default()
        };

        // On-axis point inside cone & within falloff
        let lit = shade_surface_point([0.8, 0.4, 0.2], [0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, -400.0], &mat, std::slice::from_ref(&spot), &[1.0]);
        assert!(lit[0] > 0.7);
        // Specular with metal=0 adds white highlight to blue channel too
        assert!(lit[2] > 0.25);

        // Outside cone (> 30 deg off axis: x=300 at z=0, dist_z=200 => angle=56 deg)
        let outside = shade_surface_point([0.8, 0.4, 0.2], [300.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, -400.0], &mat, std::slice::from_ref(&spot), &[1.0]);
        assert!(outside[0] < 1e-5);

        // In full shadow (shadow_factors = [0.0])
        let shadowed = shade_surface_point([0.8, 0.4, 0.2], [0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, -400.0], &mat, &[spot], &[0.0]);
        assert!(shadowed[0] < 1e-5);

        // InverseSquareClamped falloff check
        let f_near = eval_light_falloff(LightFalloff::InverseSquareClamped, 50.0, 100.0, 100.0);
        let f_mid = eval_light_falloff(LightFalloff::InverseSquareClamped, 200.0, 100.0, 100.0);
        let f_far = eval_light_falloff(LightFalloff::InverseSquareClamped, 500.0, 100.0, 100.0);
        assert!((f_near - 1.0).abs() < 1e-6);
        assert!((f_mid - 0.5).abs() < 1e-5);
        assert!(f_far < f_mid && f_far > 0.0);
    }

    #[test]
    fn resolve_material_normalizes_ae_percentages() {
        let mut mat = MaterialOptions::default();
        mat.casts_shadows.value = PropValue::Enum(1);
        mat.light_transmission.value = PropValue::Scalar(40.0);
        mat.ambient.value = PropValue::Scalar(80.0);
        mat.diffuse.value = PropValue::Scalar(75.0);
        mat.specular_intensity.value = PropValue::Scalar(60.0);
        mat.specular_shininess.value = PropValue::Scalar(50.0);
        mat.metal.value = PropValue::Scalar(25.0);

        let r = resolve_material(&mat, 0.0);
        assert_eq!(r.casts_shadows, 1);
        assert!((r.light_transmission - 0.4).abs() < 1e-5);
        assert!((r.ambient - 0.8).abs() < 1e-5);
        assert!((r.diffuse - 0.75).abs() < 1e-5);
        assert!((r.specular_intensity - 0.6).abs() < 1e-5);
        assert!((r.specular_shininess - 0.5).abs() < 1e-5);
        assert!((r.metal - 0.25).abs() < 1e-5);
        assert!(r.accepts_shadows);
        assert!(r.accepts_lights);
    }
}
