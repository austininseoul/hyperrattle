//! Per-pixel Z-buffered 3D layer card rasterizer with true intersecting 3D cards,
//! multi-sample soft ray-traced penumbra shadows (with exact ray-plane UV + alpha & light
//! transmission sampling), 3D mesh integration, optional viewport wireframes, and Depth of Field.

use std::f32::consts::TAU;

use rayon::prelude::*;

use crate::model::{BlendMode, ImageF32, LightKind, RenderFrame};

use super::camera::{
    CameraState, CameraView, Mat4, Vec3, apply_depth_of_field, vec3_add, vec3_cross, vec3_dot, vec3_len, vec3_len_sq, vec3_lerp,
    vec3_normalize, vec3_scale, vec3_sub,
};
use super::lights::{ResolvedLight, ResolvedMaterial, shade_surface_point};
use super::mesh::{ClipVertex, Mesh3D, clip_triangle_near, rasterize_mesh_into_frame};

/// A single 3D layer card (or 3D mesh layer) prepared for unified 3D scene rendering.
#[derive(Clone, Debug)]
pub struct LayerCard3D {
    pub layer_uid: u64,
    pub image: ImageF32,
    pub world_matrix: Mat4,
    pub width: f32,
    pub height: f32,
    pub anchor: [f32; 3],
    pub opacity: f32,
    pub blend_mode: BlendMode,
    pub material: ResolvedMaterial,
    pub mesh3d: Option<Mesh3D>,
}

/// Configuration options for [`render_3d_scene`].
#[derive(Clone, Copy, Debug)]
pub struct Scene3DOptions {
    pub width: u32,
    pub height: u32,
    pub camera_view: CameraView,
    pub draft_3d: bool,
    pub show_wireframes: bool,
    pub shadow_samples: u32,
    pub compute_object_ids: bool,
    pub compute_normals: bool,
}

impl Default for Scene3DOptions {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            camera_view: CameraView::ActiveCamera,
            draft_3d: false,
            show_wireframes: false,
            shadow_samples: 8,
            compute_object_ids: true,
            compute_normals: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Internal Geometry & Shadow Occluder Structures
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct CardScreenTri {
    card_idx: usize,
    sx: [f32; 3],
    sy: [f32; 3],
    inv_w: [f32; 3],
    cam_z: [f32; 3],
    world_pos: [Vec3; 3],
    world_normal: Vec3,
    uv: [[f32; 2]; 3],
    inv_area: f32,
    min_x: usize,
    max_x: usize,
    min_y: usize,
    max_y: usize,
}

#[derive(Clone, Copy)]
struct FragmentHit {
    z_cam: f32,
    card_idx: usize,
    world_pos: Vec3,
    world_normal: Vec3,
    raw_rgba: [f32; 4],
}

enum OccluderGeom {
    CardPlane { width: f32, height: f32, nz_min_x: f32, nz_min_y: f32, nz_max_x: f32, nz_max_y: f32 },
    Mesh { aabb_min: Vec3, aabb_max: Vec3 },
}

struct ShadowOccluder<'a> {
    card_idx: usize,
    inv_world: Mat4,
    opacity: f32,
    light_transmission: f32,
    image: &'a ImageF32,
    mesh: Option<&'a Mesh3D>,
    geom: OccluderGeom,
    /// Conservative norms of rows 0, 1, 2 of `inv_world` (map world-space disk radius to local X/Y/Z margins).
    local_x_scale: f32,
    local_y_scale: f32,
    local_z_scale: f32,
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// Deterministic spatial hash in `[0, 1)` for jittered soft-shadow penumbra rotation.
#[inline]
fn hash_pixel(x: usize, y: usize, seed: usize) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B) ^ (seed as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_216.0
}

/// Builds an orthonormal tangent basis `(t, b)` perpendicular to unit vector `n`.
#[inline]
fn build_tangent_basis(n: Vec3) -> (Vec3, Vec3) {
    let helper = if n[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let t = vec3_normalize(vec3_cross(helper, n));
    let b = vec3_normalize(vec3_cross(n, t));
    (t, b)
}

/// Ray-AABB slab test in local space.
#[inline]
fn ray_intersects_aabb(orig: Vec3, dir: Vec3, mn: Vec3, mx: Vec3, max_t: f32) -> bool {
    let mut tmin = 1e-4_f32;
    let mut tmax = max_t;
    for c in 0..3 {
        if dir[c].abs() < 1e-8 {
            if orig[c] < mn[c] || orig[c] > mx[c] {
                return false;
            }
        } else {
            let inv_d = 1.0 / dir[c];
            let mut t0 = (mn[c] - orig[c]) * inv_d;
            let mut t1 = (mx[c] - orig[c]) * inv_d;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            tmin = tmin.max(t0);
            tmax = tmax.min(t1);
            if tmax < tmin {
                return false;
            }
        }
    }
    true
}

/// Möller–Trumbore ray-triangle intersection returning hit distance `t` if `1e-4 < t < max_t`.
#[inline]
fn ray_intersects_triangle(orig: Vec3, dir: Vec3, v0: Vec3, v1: Vec3, v2: Vec3, max_t: f32) -> Option<f32> {
    let e1 = vec3_sub(v1, v0);
    let e2 = vec3_sub(v2, v0);
    let pvec = vec3_cross(dir, e2);
    let det = vec3_dot(e1, pvec);
    if det.abs() < 1e-7 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = vec3_sub(orig, v0);
    let u = vec3_dot(tvec, pvec) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qvec = vec3_cross(tvec, e1);
    let v = vec3_dot(dir, qvec) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = vec3_dot(e2, qvec) * inv_det;
    if t > 1e-4 && t < max_t - 1e-4 { Some(t) } else { None }
}

/// Traces one shadow ray against pre-filtered occluders with hoisted local ray origins.
#[inline]
fn trace_shadow_ray_hoisted(
    ray_dir: Vec3,
    max_t: f32,
    active_occs: &[(&ShadowOccluder<'_>, Vec3)],
) -> f32 {
    let mut visibility = 1.0_f32;

    for &(occ, local_orig) in active_occs {
        let local_dir = occ.inv_world.transform_dir(ray_dir);

        match occ.geom {
            OccluderGeom::CardPlane { width, height, nz_min_x, nz_min_y, nz_max_x, nz_max_y } => {
                if local_dir[2].abs() < 1e-7 {
                    continue;
                }
                let t = -local_orig[2] / local_dir[2];
                if t <= 1e-3 || t >= max_t - 1e-3 {
                    continue;
                }
                let lx = local_orig[0] + t * local_dir[0];
                let ly = local_orig[1] + t * local_dir[1];
                if lx < nz_min_x || lx > nz_max_x || ly < nz_min_y || ly > nz_max_y {
                    continue;
                }
                let occ_sample = if occ.image.width == 1 && occ.image.height == 1 && occ.image.data.len() >= 4 {
                    [occ.image.data[0], occ.image.data[1], occ.image.data[2], occ.image.data[3]]
                } else if !occ.image.is_empty() {
                    let u = (lx / width).clamp(0.0, 1.0);
                    let v = (ly / height).clamp(0.0, 1.0);
                    occ.image.sample_bilinear_clamped(u * (occ.image.width.saturating_sub(1)) as f32, v * (occ.image.height.saturating_sub(1)) as f32)
                } else {
                    [1.0, 1.0, 1.0, 1.0]
                };

                let occ_a = (occ_sample[3] * occ.opacity).clamp(0.0, 1.0);
                if occ_a <= 1e-4 {
                    continue;
                }

                // Light transmission allows stained-glass / translucent cards to let filtered light pass.
                let color_luma = ((occ_sample[0] + occ_sample[1] + occ_sample[2]) / 3.0).clamp(0.0, 1.0);
                let pass = (1.0 - occ_a) + occ_a * occ.light_transmission * color_luma;
                visibility *= pass.clamp(0.0, 1.0);
                if visibility <= 1e-3 {
                    return 0.0;
                }
            }
            OccluderGeom::Mesh { aabb_min, aabb_max } => {
                if !ray_intersects_aabb(local_orig, local_dir, aabb_min, aabb_max, max_t) {
                    continue;
                }
                if let Some(mesh) = occ.mesh {
                    for tri in &mesh.triangles {
                        if ray_intersects_triangle(local_orig, local_dir, tri.positions[0], tri.positions[1], tri.positions[2], max_t).is_some() {
                            let mat_op = mesh.materials.get(tri.material_idx).map(|m| m.opacity).unwrap_or(1.0);
                            let occ_a = (mat_op * occ.opacity).clamp(0.0, 1.0);
                            let pass = (1.0 - occ_a) + occ_a * occ.light_transmission;
                            visibility *= pass.clamp(0.0, 1.0);
                            if visibility <= 1e-3 {
                                return 0.0;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    visibility
}

fn shadow_rot_lut() -> &'static [(f32, f32); 256] {
    use std::sync::OnceLock;
    static LUT: OnceLock<[(f32, f32); 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut arr = [(1.0_f32, 0.0_f32); 256];
        for (i, slot) in arr.iter_mut().enumerate() {
            let ang = (i as f32 / 256.0) * TAU;
            *slot = (ang.cos(), ang.sin());
        }
        arr
    })
}

fn build_disk_offsets(samples: u32) -> Vec<(f32, f32)> {
    const GOLDEN_ANGLE: f32 = 2.399_963_2;
    let n = samples.clamp(1, 64);
    (0..n)
        .map(|s| {
            let r = ((s as f32 + 0.5) / (n as f32)).sqrt();
            let ang = (s as f32) * GOLDEN_ANGLE;
            (r * ang.cos(), r * ang.sin())
        })
        .collect()
}

/// Evaluates multi-sample jittered disk soft shadow visibility for one light at `(world_pos, world_normal)`
/// with reusable scratch storage, precomputed local light positions, exact 2D cone-projection culling,
/// and LUT-rotated Golden-Angle disk sampling (zero heap allocations and zero trig per pixel).
#[allow(clippy::too_many_arguments)]
fn compute_soft_shadow_factor<'a>(
    world_pos: Vec3,
    world_normal: Vec3,
    receiver_card_idx: usize,
    light: &ResolvedLight,
    light_idx: usize,
    px: usize,
    py: usize,
    disk_offsets: &[(f32, f32)],
    rot_lut: &[(f32, f32); 256],
    occluders: &'a [ShadowOccluder<'a>],
    local_lights_for_light: &[Vec3],
    active_occs: &mut Vec<(&'a ShadowOccluder<'a>, Vec3)>,
) -> f32 {
    if !light.casts_shadows || light.kind == LightKind::Ambient || occluders.is_empty() || light.shadow_darkness <= 1e-4 {
        return 1.0;
    }

    let to_light_center = match light.kind {
        LightKind::Parallel => vec3_normalize(vec3_scale(light.direction, -1.0)),
        _ => vec3_sub(light.position, world_pos),
    };
    let center_dist = match light.kind {
        LightKind::Parallel => f32::INFINITY,
        _ => vec3_len(to_light_center),
    };
    let center_dir = match light.kind {
        LightKind::Parallel => to_light_center,
        _ => {
            if center_dist > 1e-5 {
                vec3_scale(to_light_center, 1.0 / center_dist)
            } else {
                return 1.0;
            }
        }
    };

    let face_n = if vec3_dot(world_normal, center_dir) >= 0.0 { world_normal } else { vec3_scale(world_normal, -1.0) };
    let origin = vec3_add(world_pos, vec3_scale(face_n, 0.25));

    let samples = if light.shadow_diffusion > 1e-4 { disk_offsets.len().max(1) } else { 1 };
    let disk_r = if samples > 1 { light.shadow_diffusion } else { 0.0 };
    active_occs.clear();
    for (occ_i, occ) in occluders.iter().enumerate() {
        if occ.card_idx == receiver_card_idx {
            continue;
        }
        let local_orig = occ.inv_world.transform_point(origin);
        if let OccluderGeom::CardPlane { nz_min_x, nz_min_y, nz_max_x, nz_max_y, .. } = occ.geom
            && light.kind != LightKind::Parallel
        {
            let local_light = local_lights_for_light[occ_i];
            let z_margin = disk_r * occ.local_z_scale + 1e-2;
            let lz_min = local_light[2] - z_margin;
            let lz_max = local_light[2] + z_margin;
            if (local_orig[2] > 1e-3 && lz_min > 1e-3) || (local_orig[2] < -1e-3 && lz_max < -1e-3) {
                continue;
            }
            // Exact conservative 2D cone-projection cull onto the card's z = 0 plane.
            let oz = local_orig[2];
            let dlz = local_light[2] - oz;
            if (oz > 1e-3 && lz_max < -1e-3) || (oz < -1e-3 && lz_min > 1e-3) {
                let abs_oz = oz.abs();
                let abs_dlz = dlz.abs();
                if abs_dlz > z_margin + 1e-4 {
                    let t_lo = abs_oz / (abs_dlz + z_margin);
                    let t_hi = (abs_oz / (abs_dlz - z_margin)).min(1.0);
                    let dlx = local_light[0] - local_orig[0];
                    let dly = local_light[1] - local_orig[1];
                    let rx = disk_r * occ.local_x_scale + 1e-2;
                    let ry = disk_r * occ.local_y_scale + 1e-2;
                    let dx_lo = dlx - rx;
                    let dx_hi = dlx + rx;
                    let lx_lo = local_orig[0] + (dx_lo * t_lo).min(dx_lo * t_hi);
                    let lx_hi = local_orig[0] + (dx_hi * t_lo).max(dx_hi * t_hi);
                    if lx_hi < nz_min_x || lx_lo > nz_max_x {
                        continue;
                    }
                    let dy_lo = dly - ry;
                    let dy_hi = dly + ry;
                    let ly_lo = local_orig[1] + (dy_lo * t_lo).min(dy_lo * t_hi);
                    let ly_hi = local_orig[1] + (dy_hi * t_lo).max(dy_hi * t_hi);
                    if ly_hi < nz_min_y || ly_lo > nz_max_y {
                        continue;
                    }
                }
            }
        }
        active_occs.push((occ, local_orig));
    }
    if active_occs.is_empty() {
        return 1.0;
    }

    if samples == 1 {
        let vis = trace_shadow_ray_hoisted(center_dir, center_dist, active_occs);
        return (1.0 - light.shadow_darkness * (1.0 - vis)).clamp(0.0, 1.0);
    }

    let (tangent, bitangent) = build_tangent_basis(center_dir);
    let rot_idx = ((hash_pixel(px, py, light_idx) * 256.0) as usize) & 255;
    let (cr, sr) = rot_lut[rot_idx];

    let mut vis_sum = 0.0_f32;
    for &(ox, oy) in disk_offsets {
        let dx = ox * cr - oy * sr;
        let dy = ox * sr + oy * cr;

        let (ray_dir, max_t) = match light.kind {
            LightKind::Parallel => {
                let angular_spread = (light.shadow_diffusion / 500.0).min(0.45);
                let jitter = vec3_add(vec3_scale(tangent, dx * angular_spread), vec3_scale(bitangent, dy * angular_spread));
                (vec3_normalize(vec3_add(center_dir, jitter)), f32::INFINITY)
            }
            _ => {
                let offset = vec3_add(vec3_scale(tangent, dx * disk_r), vec3_scale(bitangent, dy * disk_r));
                let sample_pos = vec3_add(light.position, offset);
                let delta = vec3_sub(sample_pos, origin);
                let dist = vec3_len(delta);
                if dist <= 1e-5 {
                    vis_sum += 1.0;
                    continue;
                }
                (vec3_scale(delta, 1.0 / dist), dist)
            }
        };

        vis_sum += trace_shadow_ray_hoisted(ray_dir, max_t, active_occs);
    }

    let avg_vis = vis_sum / (samples as f32);
    (1.0 - light.shadow_darkness * (1.0 - avg_vis)).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// Straight-Alpha BlendMode Compositing (Self-Contained, No crate::compositor)
// ---------------------------------------------------------------------------

#[inline]
fn blend_channel(d: f32, s: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal | BlendMode::Dissolve | BlendMode::DancingDissolve => s,
        BlendMode::Darken | BlendMode::DarkerColor => d.min(s),
        BlendMode::Multiply => d * s,
        BlendMode::ColorBurn | BlendMode::ClassicColorBurn => {
            if s <= 1e-6 {
                0.0
            } else {
                (1.0 - ((1.0 - d) / s)).max(0.0)
            }
        }
        BlendMode::LinearBurn => (d + s - 1.0).max(0.0),
        BlendMode::Add | BlendMode::LinearDodge => d + s,
        BlendMode::Lighten | BlendMode::LighterColor => d.max(s),
        BlendMode::Screen => 1.0 - (1.0 - d) * (1.0 - s),
        BlendMode::ColorDodge | BlendMode::ClassicColorDodge => {
            if s >= 1.0 - 1e-6 {
                1.0
            } else {
                (d / (1.0 - s)).min(1.0)
            }
        }
        BlendMode::Overlay => {
            if d < 0.5 {
                2.0 * d * s
            } else {
                1.0 - 2.0 * (1.0 - d) * (1.0 - s)
            }
        }
        BlendMode::SoftLight => {
            if s <= 0.5 {
                d - (1.0 - 2.0 * s) * d * (1.0 - d)
            } else {
                d + (2.0 * s - 1.0) * (d.max(0.0).sqrt() - d)
            }
        }
        BlendMode::HardLight => {
            if s < 0.5 {
                2.0 * d * s
            } else {
                1.0 - 2.0 * (1.0 - d) * (1.0 - s)
            }
        }
        BlendMode::LinearLight => d + 2.0 * s - 1.0,
        BlendMode::VividLight => {
            if s <= 0.5 {
                let s2 = 2.0 * s;
                if s2 <= 1e-6 { 0.0 } else { (1.0 - (1.0 - d) / s2).max(0.0) }
            } else {
                let s2 = 2.0 * (s - 0.5);
                if s2 >= 1.0 - 1e-6 { 1.0 } else { (d / (1.0 - s2)).min(1.0) }
            }
        }
        BlendMode::PinLight => {
            if s < 0.5 {
                d.min(2.0 * s)
            } else {
                d.max(2.0 * (s - 0.5))
            }
        }
        BlendMode::HardMix => {
            if d + s >= 1.0 { 1.0 } else { 0.0 }
        }
        BlendMode::Difference | BlendMode::ClassicDifference => (d - s).abs(),
        BlendMode::Exclusion => d + s - 2.0 * d * s,
        BlendMode::Subtract => (d - s).max(0.0),
        BlendMode::Divide => {
            if s.abs() <= 1e-6 { d } else { d / s }
        }
        _ => s,
    }
}

/// Composites straight-alpha `src` over `dst` using `mode`.
#[inline]
fn composite_pixel(dst: [f32; 4], src: [f32; 4], mode: BlendMode) -> [f32; 4] {
    let sa = src[3].clamp(0.0, 1.0);
    if sa <= 1e-6 {
        return dst;
    }
    let da = dst[3].clamp(0.0, 1.0);

    match mode {
        BlendMode::StencilAlpha => return [dst[0], dst[1], dst[2], da * sa],
        BlendMode::SilhouetteAlpha => return [dst[0], dst[1], dst[2], da * (1.0 - sa)],
        BlendMode::StencilLuma => {
            let luma = (0.2126 * src[0] + 0.7152 * src[1] + 0.0722 * src[2]).clamp(0.0, 1.0) * sa;
            return [dst[0], dst[1], dst[2], da * luma];
        }
        BlendMode::SilhouetteLuma => {
            let luma = (0.2126 * src[0] + 0.7152 * src[1] + 0.0722 * src[2]).clamp(0.0, 1.0) * sa;
            return [dst[0], dst[1], dst[2], da * (1.0 - luma)];
        }
        BlendMode::AlphaAdd => {
            let out_a = (sa + da).clamp(0.0, 1.0);
            if out_a <= 1e-6 {
                return [0.0; 4];
            }
            let inv = 1.0 / out_a;
            return [
                (src[0] * sa + dst[0] * da * (1.0 - sa)) * inv,
                (src[1] * sa + dst[1] * da * (1.0 - sa)) * inv,
                (src[2] * sa + dst[2] * da * (1.0 - sa)) * inv,
                out_a,
            ];
        }
        BlendMode::LuminescentPremul => {
            let out_a = sa + da * (1.0 - sa);
            if out_a <= 1e-6 {
                return [0.0; 4];
            }
            let inv = 1.0 / out_a;
            return [
                (src[0] + dst[0] * da * (1.0 - sa)) * inv,
                (src[1] + dst[1] * da * (1.0 - sa)) * inv,
                (src[2] + dst[2] * da * (1.0 - sa)) * inv,
                out_a,
            ];
        }
        _ => {}
    }

    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return [0.0; 4];
    }
    let inv_a = 1.0 / out_a;
    let w_dst = da * (1.0 - sa);
    let w_src = sa * (1.0 - da);
    let w_both = sa * da;

    let mut out = [0.0_f32; 4];
    for c in 0..3 {
        let blended = blend_channel(dst[c], src[c], mode);
        out[c] = (src[c] * w_src + dst[c] * w_dst + blended * w_both) * inv_a;
    }
    out[3] = out_a;
    out
}

// ---------------------------------------------------------------------------
// 3D Wireframe Overlay Drawing (Grid Floor, Card Outlines, Camera Frustum, Lights)
// ---------------------------------------------------------------------------

fn draw_line_2d(img: &mut ImageF32, x0: f32, y0: f32, x1: f32, y1: f32, rgba: [f32; 4]) {
    let w = img.width as i32;
    let h = img.height as i32;
    if w == 0 || h == 0 {
        return;
    }
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().min(4096.0) as i32;
    if steps <= 0 {
        return;
    }
    let inv_s = 1.0 / (steps as f32);
    let sa = rgba[3].clamp(0.0, 1.0);

    for i in 0..=steps {
        let t = i as f32 * inv_s;
        let px = (x0 + dx * t).round() as i32;
        let py = (y0 + dy * t).round() as i32;
        if px < 0 || py < 0 || px >= w || py >= h {
            continue;
        }
        let dst = img.get_pixel(px, py);
        let da = dst[3].clamp(0.0, 1.0);
        let out_a = sa + da * (1.0 - sa);
        if out_a > 1e-6 {
            let inv = 1.0 / out_a;
            let dw = da * (1.0 - sa);
            img.set_pixel(
                px as u32,
                py as u32,
                [
                    (rgba[0] * sa + dst[0] * dw) * inv,
                    (rgba[1] * sa + dst[1] * dw) * inv,
                    (rgba[2] * sa + dst[2] * dw) * inv,
                    out_a,
                ],
            );
        }
    }
}

fn draw_line_3d(img: &mut ImageF32, camera: &CameraState, a: Vec3, b: Vec3, rgba: [f32; 4]) {
    let near = camera.near.max(1.0);
    let ca = camera.view_matrix.transform_point(a);
    let cb = camera.view_matrix.transform_point(b);
    if ca[2] < near && cb[2] < near {
        return;
    }

    let mut wa = a;
    let mut wb = b;
    if ca[2] < near {
        let t = ((near - ca[2]) / (cb[2] - ca[2]).max(1e-6)).clamp(0.0, 1.0);
        wa = vec3_lerp(a, b, t);
    } else if cb[2] < near {
        let t = ((near - cb[2]) / (ca[2] - cb[2]).max(1e-6)).clamp(0.0, 1.0);
        wb = vec3_lerp(b, a, t);
    }

    let clip_a = camera.view_proj.mul_vec4([wa[0], wa[1], wa[2], 1.0]);
    let clip_b = camera.view_proj.mul_vec4([wb[0], wb[1], wb[2], 1.0]);
    if clip_a[3].abs() < 1e-6 || clip_b[3].abs() < 1e-6 {
        return;
    }

    let w_f = img.width as f32;
    let h_f = img.height as f32;
    let sx0 = (clip_a[0] / clip_a[3] + 1.0) * 0.5 * w_f;
    let sy0 = (1.0 - clip_a[1] / clip_a[3]) * 0.5 * h_f;
    let sx1 = (clip_b[0] / clip_b[3] + 1.0) * 0.5 * w_f;
    let sy1 = (1.0 - clip_b[1] / clip_b[3]) * 0.5 * h_f;

    draw_line_2d(img, sx0, sy0, sx1, sy1, rgba);
}

fn draw_wireframe_overlays(
    frame: &mut RenderFrame,
    cards: &[LayerCard3D],
    lights: &[ResolvedLight],
    camera: &CameraState,
    opts: &Scene3DOptions,
) {
    let w = opts.width.max(frame.color.width).max(1) as f32;
    let h = opts.height.max(frame.color.height).max(1) as f32;
    let cx = w * 0.5;
    let grid_y = h;
    let half_extent = w * 0.75;
    let divisions = 10;

    // 1. 3D Gridded Ground Floor (XZ plane at y = comp_height).
    let grid_color = [0.35, 0.42, 0.50, 0.45];
    let axis_color = [0.45, 0.65, 0.85, 0.70];
    for i in -divisions..=divisions {
        let frac = (i as f32) / (divisions as f32);
        let offset = frac * half_extent;
        let col = if i == 0 { axis_color } else { grid_color };
        // Lines parallel to Z
        draw_line_3d(&mut frame.color, camera, [cx + offset, grid_y, -half_extent], [cx + offset, grid_y, half_extent], col);
        // Lines parallel to X
        draw_line_3d(&mut frame.color, camera, [cx - half_extent, grid_y, offset], [cx + half_extent, grid_y, offset], col);
    }

    // 2. Layer card wireframe outlines + RGB anchor gizmos.
    let card_outline = [0.85, 0.85, 0.92, 0.65];
    for card in cards {
        if card.width > 0.0 && card.height > 0.0 {
            let p0 = card.world_matrix.transform_point([0.0, 0.0, 0.0]);
            let p1 = card.world_matrix.transform_point([card.width, 0.0, 0.0]);
            let p2 = card.world_matrix.transform_point([card.width, card.height, 0.0]);
            let p3 = card.world_matrix.transform_point([0.0, card.height, 0.0]);
            draw_line_3d(&mut frame.color, camera, p0, p1, card_outline);
            draw_line_3d(&mut frame.color, camera, p1, p2, card_outline);
            draw_line_3d(&mut frame.color, camera, p2, p3, card_outline);
            draw_line_3d(&mut frame.color, camera, p3, p0, card_outline);
        }

        // 3D RGB axis gizmo at card anchor.
        let origin = card.world_matrix.transform_point(card.anchor);
        let axis_len = (w.min(h) * 0.08).max(20.0);
        let ax = card.world_matrix.transform_point([card.anchor[0] + axis_len, card.anchor[1], card.anchor[2]]);
        let ay = card.world_matrix.transform_point([card.anchor[0], card.anchor[1] + axis_len, card.anchor[2]]);
        let az = card.world_matrix.transform_point([card.anchor[0], card.anchor[1], card.anchor[2] + axis_len]);
        draw_line_3d(&mut frame.color, camera, origin, ax, [1.0, 0.2, 0.2, 0.9]);
        draw_line_3d(&mut frame.color, camera, origin, ay, [0.2, 1.0, 0.2, 0.9]);
        draw_line_3d(&mut frame.color, camera, origin, az, [0.25, 0.55, 1.0, 0.9]);
    }

    // 3. Reference Camera Frustum wireframe (drawn when in Ortho or Custom views).
    if !matches!(opts.camera_view, CameraView::ActiveCamera) {
        let zoom = w * (50.0 / 36.0);
        let cam_pos = [cx, h * 0.5, -zoom];
        let frustum_col = [0.95, 0.55, 0.85, 0.8];
        let corners = [[0.0, 0.0, 0.0], [w, 0.0, 0.0], [w, h, 0.0], [0.0, h, 0.0]];
        for c in &corners {
            draw_line_3d(&mut frame.color, camera, cam_pos, *c, frustum_col);
        }
        for i in 0..4 {
            draw_line_3d(&mut frame.color, camera, corners[i], corners[(i + 1) % 4], frustum_col);
        }
    }

    // 4. Light icons (Point starburst, Spot cone, Parallel rays, Ambient ring).
    for light in lights {
        let col = [light.color[0].clamp(0.2, 1.0), light.color[1].clamp(0.2, 1.0), light.color[2].clamp(0.2, 1.0), 0.9];
        let p = light.position;
        let icon_r = (w.min(h) * 0.04).max(14.0);
        match light.kind {
            LightKind::Point => {
                for axis in [[icon_r, 0.0, 0.0], [0.0, icon_r, 0.0], [0.0, 0.0, icon_r]] {
                    draw_line_3d(&mut frame.color, camera, vec3_sub(p, axis), vec3_add(p, axis), col);
                }
            }
            LightKind::Spot => {
                let dir = vec3_normalize(light.direction);
                let (t, b) = build_tangent_basis(dir);
                let cone_len = icon_r * 4.0;
                let cone_r = cone_len * (light.cone_angle_rad * 0.5).clamp(0.05, 1.3).tan().min(2.0);
                let base_center = vec3_add(p, vec3_scale(dir, cone_len));
                let segs = 8;
                let mut ring = Vec::with_capacity(segs);
                for s in 0..segs {
                    let ang = (s as f32 / segs as f32) * TAU;
                    let pt = vec3_add(base_center, vec3_add(vec3_scale(t, ang.cos() * cone_r), vec3_scale(b, ang.sin() * cone_r)));
                    ring.push(pt);
                }
                for s in 0..segs {
                    draw_line_3d(&mut frame.color, camera, p, ring[s], col);
                    draw_line_3d(&mut frame.color, camera, ring[s], ring[(s + 1) % segs], col);
                }
            }
            LightKind::Parallel => {
                let dir = vec3_normalize(light.direction);
                let (t, _) = build_tangent_basis(dir);
                let arrow_len = icon_r * 3.0;
                for offset in [-icon_r * 0.8, 0.0, icon_r * 0.8] {
                    let start = vec3_add(p, vec3_scale(t, offset));
                    let end = vec3_add(start, vec3_scale(dir, arrow_len));
                    draw_line_3d(&mut frame.color, camera, start, end, col);
                }
            }
            LightKind::Ambient => {
                let segs = 12;
                for s in 0..segs {
                    let a0 = (s as f32 / segs as f32) * TAU;
                    let a1 = ((s + 1) as f32 / segs as f32) * TAU;
                    let p0 = [p[0] + a0.cos() * icon_r, p[1] + a0.sin() * icon_r, p[2]];
                    let p1 = [p[0] + a1.cos() * icon_r, p[1] + a1.sin() * icon_r, p[2]];
                    draw_line_3d(&mut frame.color, camera, p0, p1, col);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Unified 3D Scene Renderer
// ---------------------------------------------------------------------------

/// Renders all 3D layer cards and 3D meshes into `frame` with:
/// - True per-pixel Z-buffered intersecting 3D cards (perspective-correct depth, world pos, UV, normal)
/// - Order-independent depth-sorted fragment blending across intersecting translucent cards
/// - Multi-sample soft ray-traced penumbra shadows (exact ray-plane local UV + alpha & light transmission)
/// - 3D mesh rasterization (`LayerCard3D::mesh3d`) sharing the unified Z-buffer
/// - Optional optical Depth-of-Field iris bokeh (`camera.depth_of_field && !opts.draft_3d`)
/// - Optional 3D viewport wireframe overlays (`opts.show_wireframes`)
pub fn render_3d_scene(cards: &[LayerCard3D], lights: &[ResolvedLight], camera: &CameraState, opts: &Scene3DOptions, frame: &mut RenderFrame) {
    if frame.color.is_empty() && opts.width > 0 && opts.height > 0 {
        frame.color = ImageF32::new(opts.width, opts.height);
    }
    if frame.color.is_empty() {
        return;
    }

    let width = frame.color.width as usize;
    let height = frame.color.height as usize;
    let w_f = width as f32;
    let h_f = height as f32;
    let near = camera.near.max(1e-3);

    frame.ensure_depth();
    if opts.compute_object_ids {
        frame.ensure_object_ids();
    }
    if opts.compute_normals {
        frame.ensure_normals();
    }

    // 1. Build shadow occluder table for all shadow-casting cards/meshes.
    let occluders: Vec<ShadowOccluder<'_>> = if opts.draft_3d || lights.iter().all(|l| !l.casts_shadows || l.kind == LightKind::Ambient) {
        Vec::new()
    } else {
        cards
            .iter()
            .enumerate()
            .filter_map(|(idx, card)| {
                if card.material.casts_shadows == 0 || card.opacity <= 1e-4 {
                    return None;
                }
                let inv_world = card.world_matrix.inverse()?;
                let ex = inv_world.transform_dir([1.0, 0.0, 0.0]);
                let ey = inv_world.transform_dir([0.0, 1.0, 0.0]);
                let ez = inv_world.transform_dir([0.0, 0.0, 1.0]);
                let local_x_scale = (ex[0] * ex[0] + ey[0] * ey[0] + ez[0] * ez[0]).sqrt();
                let local_y_scale = (ex[1] * ex[1] + ey[1] * ey[1] + ez[1] * ez[1]).sqrt();
                let local_z_scale = (ex[2] * ex[2] + ey[2] * ey[2] + ez[2] * ez[2]).sqrt();
                if let Some(ref mesh) = card.mesh3d {
                    let (aabb_min, aabb_max) = mesh.bounds()?;
                    Some(ShadowOccluder {
                        card_idx: idx,
                        inv_world,
                        opacity: card.opacity.clamp(0.0, 1.0),
                        light_transmission: card.material.light_transmission.clamp(0.0, 1.0),
                        image: &card.image,
                        mesh: Some(mesh),
                        geom: OccluderGeom::Mesh { aabb_min, aabb_max },
                        local_x_scale,
                        local_y_scale,
                        local_z_scale,
                    })
                } else if card.width > 0.0 && card.height > 0.0 {
                    let (nz_min_x, nz_min_y, nz_max_x, nz_max_y) = if !card.image.is_empty() {
                        let iw = card.image.width as usize;
                        let ih = card.image.height as usize;
                        match crate::model::kernels::nonzero_bounds(&card.image.data, iw, ih, 4) {
                            Some([x0, y0, x1, y1]) => {
                                let sx = card.width / (iw.saturating_sub(1).max(1) as f32);
                                let sy = card.height / (ih.saturating_sub(1).max(1) as f32);
                                (
                                    ((x0 as f32 - 1.0) * sx).max(0.0),
                                    ((y0 as f32 - 1.0) * sy).max(0.0),
                                    ((x1 as f32 + 1.0) * sx).min(card.width),
                                    ((y1 as f32 + 1.0) * sy).min(card.height),
                                )
                            }
                            None => return None, // completely transparent card cannot cast shadows
                        }
                    } else {
                        (0.0, 0.0, card.width, card.height)
                    };
                    Some(ShadowOccluder {
                        card_idx: idx,
                        inv_world,
                        opacity: card.opacity.clamp(0.0, 1.0),
                        light_transmission: card.material.light_transmission.clamp(0.0, 1.0),
                        image: &card.image,
                        mesh: None,
                        geom: OccluderGeom::CardPlane {
                            width: card.width,
                            height: card.height,
                            nz_min_x,
                            nz_min_y,
                            nz_max_x,
                            nz_max_y,
                        },
                        local_x_scale,
                        local_y_scale,
                        local_z_scale,
                    })
                } else {
                    None
                }
            })
            .collect()
    };

    // 2. Rasterize any 3D meshes into the shared Z-buffered RenderFrame first.
    for card in cards {
        if let Some(ref mesh) = card.mesh3d
            && card.opacity > 1e-4
            && card.material.casts_shadows != 2
        {
            let tex = if card.image.is_empty() { None } else { Some(&card.image) };
            rasterize_mesh_into_frame(mesh, &card.world_matrix, card.layer_uid, tex, &card.material, lights, camera, frame);
        }
    }

    // 3. Project all visible 3D layer cards into near-plane clipped screen triangles.
    let mut screen_tris: Vec<CardScreenTri> = Vec::with_capacity(cards.len() * 2);

    for (card_idx, card) in cards.iter().enumerate() {
        // Skip mesh-only cards, Shadow-Only (`casts_shadows == 2`) cards, invisible or empty cards.
        if card.mesh3d.is_some()
            || card.material.casts_shadows == 2
            || card.opacity <= 1e-4
            || card.width <= 0.0
            || card.height <= 0.0
            || card.image.is_empty()
        {
            continue;
        }

        let normal_mat = card.world_matrix.inverse().map(|inv| inv.transpose()).unwrap_or(card.world_matrix);
        let raw_n = normal_mat.transform_dir([0.0, 0.0, -1.0]);
        let world_normal = if vec3_len_sq(raw_n) > 1e-10 { vec3_normalize(raw_n) } else { [0.0, 0.0, -1.0] };

        let corners_local: [(Vec3, [f32; 2]); 4] = [
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([card.width, 0.0, 0.0], [1.0, 0.0]),
            ([card.width, card.height, 0.0], [1.0, 1.0]),
            ([0.0, card.height, 0.0], [0.0, 1.0]),
        ];

        let mut cv = [ClipVertex { world_pos: [0.0; 3], world_normal, uv: [0.0; 2], cam_z: 0.0 }; 4];
        for i in 0..4 {
            let wp = card.world_matrix.transform_point(corners_local[i].0);
            let cp = camera.view_matrix.transform_point(wp);
            cv[i] = ClipVertex { world_pos: wp, world_normal, uv: corners_local[i].1, cam_z: cp[2] };
        }

        let quad_tris = [[cv[0], cv[1], cv[2]], [cv[0], cv[2], cv[3]]];
        for qtri in quad_tris {
            let (clipped, count) = clip_triangle_near(qtri, near);
            for slot in clipped.into_iter().take(count).flatten() {
                let mut sx = [0.0_f32; 3];
                let mut sy = [0.0_f32; 3];
                let mut inv_w = [0.0_f32; 3];
                let mut cam_z = [0.0_f32; 3];
                let mut wp = [[0.0_f32; 3]; 3];
                let mut uv = [[0.0_f32; 2]; 3];

                let mut valid = true;
                for i in 0..3 {
                    let clip = camera.view_proj.mul_vec4([slot[i].world_pos[0], slot[i].world_pos[1], slot[i].world_pos[2], 1.0]);
                    if clip[3].abs() < 1e-6 || !clip[3].is_finite() {
                        valid = false;
                        break;
                    }
                    let iw = 1.0 / clip[3];
                    sx[i] = (clip[0] * iw + 1.0) * 0.5 * w_f;
                    sy[i] = (1.0 - clip[1] * iw) * 0.5 * h_f;
                    inv_w[i] = iw;
                    cam_z[i] = slot[i].cam_z;
                    wp[i] = slot[i].world_pos;
                    uv[i] = slot[i].uv;
                }
                if !valid {
                    continue;
                }

                let mut area = edge_fn(sx[0], sy[0], sx[1], sy[1], sx[2], sy[2]);
                if area.abs() < 1e-5 || !area.is_finite() {
                    continue;
                }
                if area < 0.0 {
                    sx.swap(1, 2);
                    sy.swap(1, 2);
                    inv_w.swap(1, 2);
                    cam_z.swap(1, 2);
                    wp.swap(1, 2);
                    uv.swap(1, 2);
                    area = -area;
                }

                let min_xf = sx[0].min(sx[1]).min(sx[2]).floor();
                let max_xf = sx[0].max(sx[1]).max(sx[2]).ceil();
                let min_yf = sy[0].min(sy[1]).min(sy[2]).floor();
                let max_yf = sy[0].max(sy[1]).max(sy[2]).ceil();

                if max_xf < 0.0 || max_yf < 0.0 || min_xf >= w_f || min_yf >= h_f {
                    continue;
                }

                screen_tris.push(CardScreenTri {
                    card_idx,
                    sx,
                    sy,
                    inv_w,
                    cam_z,
                    world_pos: wp,
                    world_normal,
                    uv,
                    inv_area: 1.0 / area,
                    min_x: (min_xf.max(0.0) as usize).min(width - 1),
                    max_x: (max_xf.min(w_f - 1.0).max(0.0) as usize).min(width - 1),
                    min_y: (min_yf.max(0.0) as usize).min(height - 1),
                    max_y: (max_yf.min(h_f - 1.0).max(0.0) as usize).min(height - 1),
                });
            }
        }
    }

    // 4. Scanline-parallel per-pixel Z-buffered rasterization + soft shadow ray tracing.
    if !screen_tris.is_empty() {
        let shadow_samples = opts.shadow_samples.max(1);
        let draft_3d = opts.draft_3d;
        let disk_offsets = build_disk_offsets(shadow_samples);
        let rot_lut = shadow_rot_lut();
        let local_lights: Vec<Vec<Vec3>> = lights
            .iter()
            .map(|l| occluders.iter().map(|occ| occ.inv_world.transform_point(l.position)).collect())
            .collect();

        let color_data = &mut frame.color.data;
        let depth_data = frame.depth.as_mut().expect("depth ensured");
        let ids_opt = frame.object_ids.as_deref_mut();
        let norms_opt = frame.normals.as_deref_mut();

        let proc_row = |y: usize,
                        color_row: &mut [f32],
                        depth_row: &mut [f32],
                        mut id_row: Option<&mut [u32]>,
                        mut norm_row: Option<&mut [Vec3]>| {
            let py = y as f32 + 0.5;
            let mut row_tris: Vec<&CardScreenTri> = Vec::with_capacity(screen_tris.len());
            let mut row_x0 = width;
            let mut row_x1 = 0usize;
            for tri in &screen_tris {
                if y >= tri.min_y && y <= tri.max_y {
                    row_tris.push(tri);
                    row_x0 = row_x0.min(tri.min_x);
                    row_x1 = row_x1.max(tri.max_x);
                }
            }
            if row_tris.is_empty() || row_x0 > row_x1 {
                return;
            }

            let mut hits: Vec<FragmentHit> = Vec::with_capacity(8);
            let mut shadow_factors: Vec<f32> = vec![1.0; lights.len()];
            let mut active_occs: Vec<(&ShadowOccluder<'_>, Vec3)> = Vec::with_capacity(occluders.len());

            for x in row_x0..=row_x1 {
                let px = x as f32 + 0.5;
                let prev_depth = depth_row[x];
                hits.clear();

                for tri in &row_tris {
                    if x < tri.min_x || x > tri.max_x {
                        continue;
                    }

                    let w0 = edge_fn(tri.sx[1], tri.sy[1], tri.sx[2], tri.sy[2], px, py) * tri.inv_area;
                    if w0 < -1e-5 {
                        continue;
                    }
                    let w1 = edge_fn(tri.sx[2], tri.sy[2], tri.sx[0], tri.sy[0], px, py) * tri.inv_area;
                    if w1 < -1e-5 {
                        continue;
                    }
                    let w2 = 1.0 - w0 - w1;
                    if w2 < -1e-5 {
                        continue;
                    }

                    let p0 = w0 * tri.inv_w[0];
                    let p1 = w1 * tri.inv_w[1];
                    let p2 = w2 * tri.inv_w[2];
                    let inv_w_sum = p0 + p1 + p2;
                    if inv_w_sum <= 1e-9 {
                        continue;
                    }
                    let w_interp = 1.0 / inv_w_sum;
                    let z_cam = (p0 * tri.cam_z[0] + p1 * tri.cam_z[1] + p2 * tri.cam_z[2]) * w_interp;

                    if z_cam < near || z_cam >= prev_depth {
                        continue;
                    }

                    if hits.iter().any(|h| h.card_idx == tri.card_idx) {
                        continue;
                    }

                    let card = &cards[tri.card_idx];
                    let sample = if card.image.width == 1 && card.image.height == 1 && card.image.data.len() >= 4 {
                        [card.image.data[0], card.image.data[1], card.image.data[2], card.image.data[3]]
                    } else {
                        let u = ((p0 * tri.uv[0][0] + p1 * tri.uv[1][0] + p2 * tri.uv[2][0]) * w_interp).clamp(0.0, 1.0);
                        let v = ((p0 * tri.uv[0][1] + p1 * tri.uv[1][1] + p2 * tri.uv[2][1]) * w_interp).clamp(0.0, 1.0);
                        let sx_tex = u * (card.image.width.saturating_sub(1)) as f32;
                        let sy_tex = v * (card.image.height.saturating_sub(1)) as f32;
                        card.image.sample_bilinear_clamped(sx_tex, sy_tex)
                    };
                    let alpha = (sample[3] * card.opacity).clamp(0.0, 1.0);
                    if alpha <= 1e-4 {
                        continue;
                    }

                    let wp = [
                        (p0 * tri.world_pos[0][0] + p1 * tri.world_pos[1][0] + p2 * tri.world_pos[2][0]) * w_interp,
                        (p0 * tri.world_pos[0][1] + p1 * tri.world_pos[1][1] + p2 * tri.world_pos[2][1]) * w_interp,
                        (p0 * tri.world_pos[0][2] + p1 * tri.world_pos[1][2] + p2 * tri.world_pos[2][2]) * w_interp,
                    ];

                    hits.push(FragmentHit {
                        z_cam,
                        card_idx: tri.card_idx,
                        world_pos: wp,
                        world_normal: tri.world_normal,
                        raw_rgba: [sample[0], sample[1], sample[2], alpha],
                    });
                }

                if hits.is_empty() {
                    continue;
                }

                if hits.len() > 1 {
                    hits.sort_by(|a, b| a.z_cam.total_cmp(&b.z_cam));
                }

                let mut visible_count = 0usize;
                let mut cum_alpha = 0.0_f32;
                for hit in &hits {
                    visible_count += 1;
                    let mode = cards[hit.card_idx].blend_mode;
                    if mode == BlendMode::Normal {
                        cum_alpha = cum_alpha + (1.0 - cum_alpha) * hit.raw_rgba[3];
                        if cum_alpha >= 0.999 {
                            break;
                        }
                    }
                }

                let c_idx = x * 4;
                let mut acc = if cum_alpha >= 0.999 {
                    [0.0, 0.0, 0.0, 0.0]
                } else {
                    [color_row[c_idx], color_row[c_idx + 1], color_row[c_idx + 2], color_row[c_idx + 3]]
                };

                for hit in hits[..visible_count].iter().rev() {
                    let card = &cards[hit.card_idx];
                    let shaded_rgb = if lights.is_empty() {
                        [hit.raw_rgba[0], hit.raw_rgba[1], hit.raw_rgba[2]]
                    } else {
                        if !draft_3d && card.material.accepts_shadows && !occluders.is_empty() {
                            for (l_idx, light) in lights.iter().enumerate() {
                                shadow_factors[l_idx] = compute_soft_shadow_factor(
                                    hit.world_pos,
                                    hit.world_normal,
                                    hit.card_idx,
                                    light,
                                    l_idx,
                                    x,
                                    y,
                                    &disk_offsets,
                                    rot_lut,
                                    &occluders,
                                    &local_lights[l_idx],
                                    &mut active_occs,
                                );
                            }
                        } else {
                            shadow_factors.fill(1.0);
                        }

                        shade_surface_point(
                            [hit.raw_rgba[0], hit.raw_rgba[1], hit.raw_rgba[2]],
                            hit.world_pos,
                            hit.world_normal,
                            camera.position,
                            &card.material,
                            lights,
                            &shadow_factors,
                        )
                    };

                    let src = [shaded_rgb[0], shaded_rgb[1], shaded_rgb[2], hit.raw_rgba[3]];
                    acc = composite_pixel(acc, src, card.blend_mode);
                }

                color_row[c_idx] = acc[0];
                color_row[c_idx + 1] = acc[1];
                color_row[c_idx + 2] = acc[2];
                color_row[c_idx + 3] = acc[3];

                let front = &hits[0];
                depth_row[x] = front.z_cam;
                if let Some(ref mut idr) = id_row {
                    idr[x] = cards[front.card_idx].layer_uid as u32;
                }
                if let Some(ref mut nr) = norm_row {
                    nr[x] = front.world_normal;
                }
            }
        };

        let use_par = rayon::current_thread_index().is_none() && height >= 16;
        match (ids_opt, norms_opt) {
            (Some(ids_data), Some(norms_data)) => {
                if use_par {
                    color_data
                        .par_chunks_exact_mut(width * 4)
                        .zip(depth_data.par_chunks_exact_mut(width))
                        .zip(ids_data.par_chunks_exact_mut(width))
                        .zip(norms_data.par_chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, (((c, d), id), n))| proc_row(y, c, d, Some(id), Some(n)));
                } else {
                    color_data
                        .chunks_exact_mut(width * 4)
                        .zip(depth_data.chunks_exact_mut(width))
                        .zip(ids_data.chunks_exact_mut(width))
                        .zip(norms_data.chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, (((c, d), id), n))| proc_row(y, c, d, Some(id), Some(n)));
                }
            }
            (Some(ids_data), None) => {
                if use_par {
                    color_data
                        .par_chunks_exact_mut(width * 4)
                        .zip(depth_data.par_chunks_exact_mut(width))
                        .zip(ids_data.par_chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, ((c, d), id))| proc_row(y, c, d, Some(id), None));
                } else {
                    color_data
                        .chunks_exact_mut(width * 4)
                        .zip(depth_data.chunks_exact_mut(width))
                        .zip(ids_data.chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, ((c, d), id))| proc_row(y, c, d, Some(id), None));
                }
            }
            (None, Some(norms_data)) => {
                if use_par {
                    color_data
                        .par_chunks_exact_mut(width * 4)
                        .zip(depth_data.par_chunks_exact_mut(width))
                        .zip(norms_data.par_chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, ((c, d), n))| proc_row(y, c, d, None, Some(n)));
                } else {
                    color_data
                        .chunks_exact_mut(width * 4)
                        .zip(depth_data.chunks_exact_mut(width))
                        .zip(norms_data.chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, ((c, d), n))| proc_row(y, c, d, None, Some(n)));
                }
            }
            (None, None) => {
                if use_par {
                    color_data
                        .par_chunks_exact_mut(width * 4)
                        .zip(depth_data.par_chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, (c, d))| proc_row(y, c, d, None, None));
                } else {
                    color_data
                        .chunks_exact_mut(width * 4)
                        .zip(depth_data.chunks_exact_mut(width))
                        .enumerate()
                        .for_each(|(y, (c, d))| proc_row(y, c, d, None, None));
                }
            }
        }
    }

    // 5. Optional optical Depth-of-Field iris bokeh pass.
    if camera.depth_of_field && !opts.draft_3d {
        apply_depth_of_field(frame, camera);
    }

    // 6. Optional 3D viewport wireframe overlays (drawn crisp after DoF).
    if opts.show_wireframes {
        draw_wireframe_overlays(frame, cards, lights, camera, opts);
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Comp, FrameRate, LightFalloff};
    use crate::render3d::camera::build_camera_state;

    #[test]
    fn intersecting_3d_cards_respect_per_pixel_z_buffer() {
        let w = 128_u32;
        let h = 128_u32;
        let comp = Comp::new(1, "IntersectComp", w, h, FrameRate::FPS_30, 1.0);
        let cam = build_camera_state(&comp, CameraView::ActiveCamera, w, h, 0.0);

        // Card A (Red): flat in the z=0 plane covering the full comp.
        let red_card = LayerCard3D {
            layer_uid: 10,
            image: ImageF32::filled(w, h, [1.0, 0.0, 0.0, 1.0]),
            world_matrix: Mat4::identity(),
            width: w as f32,
            height: h as f32,
            anchor: [w as f32 * 0.5, h as f32 * 0.5, 0.0],
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            material: ResolvedMaterial { accepts_lights: false, ..ResolvedMaterial::default() },
            mesh3d: None,
        };

        // Card B (Blue): rotated +60 deg around Y through the center (64, 64, 0).
        // With rotate_y(+60 deg), local +X (right side) moves toward -Z (IN FRONT of red card!),
        // and local -X (left side) moves toward +Z (BEHIND red card!).
        let blue_world = Mat4::translate(64.0, 64.0, 0.0)
            .mul(&Mat4::rotate_y(60.0_f32.to_radians()))
            .mul(&Mat4::translate(-64.0, -64.0, 0.0));

        let blue_card = LayerCard3D {
            layer_uid: 20,
            image: ImageF32::filled(w, h, [0.0, 0.0, 1.0, 1.0]),
            world_matrix: blue_world,
            width: w as f32,
            height: h as f32,
            anchor: [64.0, 64.0, 0.0],
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            material: ResolvedMaterial { accepts_lights: false, ..ResolvedMaterial::default() },
            mesh3d: None,
        };

        let opts = Scene3DOptions { width: w, height: h, camera_view: CameraView::ActiveCamera, draft_3d: false, show_wireframes: false, shadow_samples: 1, ..Default::default() };
        let mut frame = RenderFrame::new(w, h);
        render_3d_scene(&[red_card, blue_card], &[], &cam, &opts, &mut frame);

        // Left of center (x=48, y=64): Blue card is BEHIND z=0 -> Red card wins!
        let left_px = frame.color.get_pixel(48, 64);
        assert!(left_px[0] > 0.9 && left_px[2] < 0.1, "left side should be red, got {left_px:?}");
        assert_eq!(frame.object_ids.as_ref().unwrap()[64 * w as usize + 48], 10);

        // Right of center (x=80, y=64): Blue card is IN FRONT of z=0 -> Blue card wins!
        let right_px = frame.color.get_pixel(80, 64);
        assert!(right_px[2] > 0.9 && right_px[0] < 0.1, "right side should be blue, got {right_px:?}");
        assert_eq!(frame.object_ids.as_ref().unwrap()[64 * w as usize + 80], 20);
    }

    #[test]
    fn soft_ray_traced_shadow_penumbra_darkens_receiving_card() {
        let w = 128_u32;
        let h = 128_u32;
        let comp = Comp::new(1, "ShadowComp", w, h, FrameRate::FPS_30, 1.0);
        let cam = build_camera_state(&comp, CameraView::ActiveCamera, w, h, 0.0);

        // White receiving backdrop card at z = 0.
        let receiver = LayerCard3D {
            layer_uid: 1,
            image: ImageF32::filled(w, h, [1.0, 1.0, 1.0, 1.0]),
            world_matrix: Mat4::identity(),
            width: w as f32,
            height: h as f32,
            anchor: [64.0, 64.0, 0.0],
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            material: ResolvedMaterial {
                casts_shadows: 0,
                accepts_shadows: true,
                accepts_lights: true,
                diffuse: 1.0,
                specular_intensity: 0.0,
                ..ResolvedMaterial::default()
            },
            mesh3d: None,
        };

        // Shadow-Only (`casts_shadows = 2`) blocker card (32x32) floating at z = -80 in front of center!
        // Because casts_shadows == 2, it is invisible to the camera so we can inspect the shadow directly!
        let blocker = LayerCard3D {
            layer_uid: 2,
            image: ImageF32::filled(32, 32, [1.0, 1.0, 1.0, 1.0]),
            world_matrix: Mat4::translate(48.0, 48.0, -80.0),
            width: 32.0,
            height: 32.0,
            anchor: [16.0, 16.0, 0.0],
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            material: ResolvedMaterial { casts_shadows: 2, light_transmission: 0.0, ..ResolvedMaterial::default() },
            mesh3d: None,
        };

        // Soft shadow-casting point light at (64, 64, -240) with diffusion = 20.
        let light = ResolvedLight {
            uid: 3,
            kind: LightKind::Point,
            position: [64.0, 64.0, -240.0],
            direction: [0.0, 0.0, 1.0],
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            cone_angle_rad: 90.0_f32.to_radians(),
            cone_feather: 0.0,
            falloff: LightFalloff::None,
            radius: 500.0,
            falloff_distance: 500.0,
            casts_shadows: true,
            shadow_darkness: 1.0,
            shadow_diffusion: 20.0,
        };

        let opts = Scene3DOptions { width: w, height: h, camera_view: CameraView::ActiveCamera, draft_3d: false, show_wireframes: false, shadow_samples: 24, ..Default::default() };
        let mut frame = RenderFrame::new(w, h);
        render_3d_scene(&[receiver, blocker], &[light], &cam, &opts, &mut frame);

        // Deep umbra at center (64, 64) should be strongly darkened.
        let umbra = frame.color.get_pixel(64, 64)[0];
        // Unshadowed corner (8, 8) should be brightly lit.
        let lit = frame.color.get_pixel(8, 8)[0];
        assert!(lit > 0.7, "unshadowed region should be bright, got {lit}");
        assert!(umbra < 0.15, "umbra center should be dark, got {umbra}");

        // Penumbra edge (around x=40..44, y=64 — projected blocker half-width is 16 * 240/160 = 24 -> edge at x=40):
        // Verify at least one pixel near the shadow boundary has an intermediate soft penumbra value!
        let mut has_penumbra = false;
        for x in 30..=52 {
            let v = frame.color.get_pixel(x, 64)[0];
            if v > 0.15 && v < lit - 0.15 {
                has_penumbra = true;
                break;
            }
        }
        assert!(has_penumbra, "soft shadow with diffusion=20 should produce intermediate penumbra values");
    }

    #[test]
    fn wireframes_draw_visible_guides_on_empty_scene() {
        let w = 128_u32;
        let h = 128_u32;
        let comp = Comp::new(1, "WireComp", w, h, FrameRate::FPS_30, 1.0);
        let cam = build_camera_state(&comp, CameraView::Custom1, w, h, 0.0);
        let opts = Scene3DOptions { width: w, height: h, camera_view: CameraView::Custom1, draft_3d: true, show_wireframes: true, shadow_samples: 1, ..Default::default() };
        let mut frame = RenderFrame::new(w, h);
        render_3d_scene(&[], &[], &cam, &opts, &mut frame);

        let lit_pixels = frame.color.data.as_chunks::<4>().0.iter().filter(|p| p[3] > 0.1).count();
        assert!(lit_pixels > 50, "wireframe ground grid + frustum should draw visible pixels, got {lit_pixels}");
    }

    #[test]
    fn alpha_cutout_and_light_transmission_shadows() {
        let w = 64_u32;
        let h = 64_u32;
        let comp = Comp::new(1, "AlphaShadowComp", w, h, FrameRate::FPS_30, 1.0);
        let cam = build_camera_state(&comp, CameraView::ActiveCamera, w, h, 0.0);

        let receiver = LayerCard3D {
            layer_uid: 1,
            image: ImageF32::filled(w, h, [1.0, 1.0, 1.0, 1.0]),
            world_matrix: Mat4::identity(),
            width: w as f32,
            height: h as f32,
            anchor: [32.0, 32.0, 0.0],
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            material: ResolvedMaterial {
                casts_shadows: 0,
                accepts_shadows: true,
                accepts_lights: true,
                diffuse: 1.0,
                specular_intensity: 0.0,
                ..ResolvedMaterial::default()
            },
            mesh3d: None,
        };

        // Blocker image: left half transparent (alpha=0), right half opaque white (alpha=1).
        let mut blocker_img = ImageF32::new(w, h);
        for y in 0..h {
            for x in (w / 2)..w {
                blocker_img.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
            }
        }
        let blocker = LayerCard3D {
            layer_uid: 2,
            image: blocker_img,
            world_matrix: Mat4::translate(0.0, 0.0, -40.0),
            width: w as f32,
            height: h as f32,
            anchor: [32.0, 32.0, 0.0],
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            material: ResolvedMaterial { casts_shadows: 2, light_transmission: 0.5, ..ResolvedMaterial::default() },
            mesh3d: None,
        };

        // Parallel light straight along +Z so shadows project 1:1 onto receiver.
        let light = ResolvedLight {
            uid: 3,
            kind: LightKind::Parallel,
            position: [32.0, 32.0, -200.0],
            direction: [0.0, 0.0, 1.0],
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            cone_angle_rad: 1.0,
            cone_feather: 0.0,
            falloff: LightFalloff::None,
            radius: 500.0,
            falloff_distance: 500.0,
            casts_shadows: true,
            shadow_darkness: 1.0,
            shadow_diffusion: 0.0,
        };

        let opts = Scene3DOptions { width: w, height: h, camera_view: CameraView::ActiveCamera, draft_3d: false, show_wireframes: false, shadow_samples: 1, ..Default::default() };
        let mut frame = RenderFrame::new(w, h);
        render_3d_scene(&[receiver, blocker], &[light], &cam, &opts, &mut frame);

        // Left side (transparent blocker) receives full 1.0 lighting.
        let left_v = frame.color.get_pixel(16, 32)[0];
        // Right side (opaque white blocker with 50% light transmission) receives ~0.5 lighting!
        let right_v = frame.color.get_pixel(48, 32)[0];
        assert!((left_v - 1.0).abs() < 0.05, "transparent half should be unshadowed (~1.0), got {left_v}");
        assert!((right_v - 0.5).abs() < 0.05, "50% transmission half should be ~0.5, got {right_v}");
    }
}
