//! 3D math primitives (`Vec3`, `Vec4`, `Mat4`), After Effects 3D layer transform hierarchy,
//! 1-node/2-node camera evaluation, orthographic & custom viewport cameras, orbit/pan/dolly tools,
//! and Depth-of-Field polygonal/circular iris bokeh post-processing.

use std::f32::consts::{PI, TAU};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::model::{Comp, IrisShape, Layer, LayerKind, PropValue, RenderFrame};

/// 3-component 32-bit float vector `[x, y, z]`.
pub type Vec3 = [f32; 3];

/// 4-component 32-bit float vector `[x, y, z, w]`.
pub type Vec4 = [f32; 4];

// ---------------------------------------------------------------------------
// Vec3 Helpers
// ---------------------------------------------------------------------------

#[inline]
pub fn vec3_add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub fn vec3_sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub fn vec3_scale(v: Vec3, s: f32) -> Vec3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

#[inline]
pub fn vec3_dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub fn vec3_cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[inline]
pub fn vec3_len_sq(v: Vec3) -> f32 {
    vec3_dot(v, v)
}

#[inline]
pub fn vec3_len(v: Vec3) -> f32 {
    vec3_len_sq(v).sqrt()
}

#[inline]
pub fn vec3_normalize(v: Vec3) -> Vec3 {
    let len = vec3_len(v);
    if len > 1e-8 && len.is_finite() {
        let inv = 1.0 / len;
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[inline]
pub fn vec3_lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

// ---------------------------------------------------------------------------
// Mat4 (Row-Major 4x4 Matrix, Right-Multiplies Column Vectors: M * v)
// ---------------------------------------------------------------------------

/// Row-major 4x4 homogeneous transformation matrix (`self.0[row][col]`).
///
/// Matrices multiply column vectors on the right (`M * v`), so `A.mul(&B)` applies `B` first, then `A`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Mat4 {
    /// Identity 4x4 matrix.
    pub const fn identity() -> Self {
        Self([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    /// Matrix multiplication `self * rhs`.
    #[inline]
    pub fn mul(&self, rhs: &Self) -> Self {
        let a = &self.0;
        let b = &rhs.0;
        let mut out = [[0.0_f32; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
            }
        }
        Self(out)
    }

    /// Multiplies `self` by a homogeneous 4D column vector `v`.
    #[inline]
    pub fn mul_vec4(&self, v: Vec4) -> Vec4 {
        let m = &self.0;
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2] + m[0][3] * v[3],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2] + m[1][3] * v[3],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2] + m[2][3] * v[3],
            m[3][0] * v[0] + m[3][1] * v[1] + m[3][2] * v[2] + m[3][3] * v[3],
        ]
    }

    /// Transforms a 3D point `(x, y, z, 1.0)` with perspective divide when `w != 1`.
    #[inline]
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let h = self.mul_vec4([p[0], p[1], p[2], 1.0]);
        if h[3].abs() > 1e-12 && (h[3] - 1.0).abs() > 1e-7 {
            let inv_w = 1.0 / h[3];
            [h[0] * inv_w, h[1] * inv_w, h[2] * inv_w]
        } else {
            [h[0], h[1], h[2]]
        }
    }

    /// Transforms a 3D direction vector `(x, y, z, 0.0)` (ignores translation).
    #[inline]
    pub fn transform_dir(&self, d: Vec3) -> Vec3 {
        let m = &self.0;
        [
            m[0][0] * d[0] + m[0][1] * d[1] + m[0][2] * d[2],
            m[1][0] * d[0] + m[1][1] * d[1] + m[1][2] * d[2],
            m[2][0] * d[0] + m[2][1] * d[1] + m[2][2] * d[2],
        ]
    }

    /// Returns the transpose of `self`.
    #[inline]
    pub fn transpose(&self) -> Self {
        let m = &self.0;
        Self([
            [m[0][0], m[1][0], m[2][0], m[3][0]],
            [m[0][1], m[1][1], m[2][1], m[3][1]],
            [m[0][2], m[1][2], m[2][2], m[3][2]],
            [m[0][3], m[1][3], m[2][3], m[3][3]],
        ])
    }

    /// Computes the exact inverse using `f64` Gauss-Jordan elimination with partial pivoting.
    /// Returns `None` if the matrix is singular or non-finite.
    pub fn inverse(&self) -> Option<Self> {
        let mut aug = [[0.0_f64; 8]; 4];
        for r in 0..4 {
            for c in 0..4 {
                let v = self.0[r][c] as f64;
                if !v.is_finite() {
                    return None;
                }
                aug[r][c] = v;
            }
            aug[r][4 + r] = 1.0;
        }

        for col in 0..4 {
            let mut pivot_row = col;
            let mut max_val = aug[col][col].abs();
            for (row, aug_row) in aug.iter().enumerate().skip(col + 1) {
                let v = aug_row[col].abs();
                if v > max_val {
                    max_val = v;
                    pivot_row = row;
                }
            }
            if max_val < 1e-12 {
                return None;
            }
            if pivot_row != col {
                aug.swap(col, pivot_row);
            }
            let inv_pivot = 1.0 / aug[col][col];
            for cell in &mut aug[col] {
                *cell *= inv_pivot;
            }
            for row in 0..4 {
                if row == col {
                    continue;
                }
                let factor = aug[row][col];
                if factor.abs() > 0.0 {
                    for c in 0..8 {
                        aug[row][c] -= factor * aug[col][c];
                    }
                }
            }
        }

        let mut out = [[0.0_f32; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                let v = aug[r][4 + c] as f32;
                if !v.is_finite() {
                    return None;
                }
                out[r][c] = v;
            }
        }
        Some(Self(out))
    }

    /// Translation matrix.
    #[inline]
    pub const fn translate(tx: f32, ty: f32, tz: f32) -> Self {
        Self([[1.0, 0.0, 0.0, tx], [0.0, 1.0, 0.0, ty], [0.0, 0.0, 1.0, tz], [0.0, 0.0, 0.0, 1.0]])
    }

    /// Scale matrix.
    #[inline]
    pub const fn scale(sx: f32, sy: f32, sz: f32) -> Self {
        Self([[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, sz, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    /// Rotation around the X axis by `rad` radians.
    #[inline]
    pub fn rotate_x(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self([[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    /// Rotation around the Y axis by `rad` radians.
    #[inline]
    pub fn rotate_y(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self([[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    /// Rotation around the Z axis by `rad` radians.
    #[inline]
    pub fn rotate_z(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self([[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }

    /// View matrix placing camera at `eye`, looking at `target`, with camera-up hint `up`.
    ///
    /// Camera space uses `+X` = screen right, `+Y` = screen up, `+Z` = forward distance in front
    /// of the camera (`z_cam > 0` for visible points). This pairs cleanly with both After Effects
    /// world space (`+X` right, `+Y` down, `+Z` into screen, `up = [0, -1, 0]`) and standard Y-up
    /// spaces (`up = [0, 1, 0]`).
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let fwd_raw = vec3_sub(target, eye);
        let forward = if vec3_len_sq(fwd_raw) > 1e-10 { vec3_normalize(fwd_raw) } else { [0.0, 0.0, 1.0] };

        let up_hint = if vec3_len_sq(up) > 1e-10 { vec3_normalize(up) } else { [0.0, -1.0, 0.0] };
        let mut right_raw = vec3_cross(forward, up_hint);
        if vec3_len_sq(right_raw) < 1e-8 {
            // Degenerate: forward is parallel to up hint; pick an orthogonal fallback up.
            let fallback = if forward[1].abs() < 0.9 { [0.0, -1.0, 0.0] } else { [0.0, 0.0, 1.0] };
            right_raw = vec3_cross(forward, fallback);
        }
        let right = vec3_normalize(right_raw);
        let true_up = vec3_normalize(vec3_cross(right, forward));

        Self([
            [right[0], right[1], right[2], -vec3_dot(right, eye)],
            [true_up[0], true_up[1], true_up[2], -vec3_dot(true_up, eye)],
            [forward[0], forward[1], forward[2], -vec3_dot(forward, eye)],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// Perspective projection matrix mapping `+Z` camera-space `[near, far]` to NDC `z in [0, 1]`
    /// with `clip_w = +z_cam` (linear positive camera-space depth).
    pub fn perspective(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let half = (fov_y_rad * 0.5).clamp(1e-4, PI * 0.499);
        let f = 1.0 / half.tan();
        let asp = aspect.max(1e-4);
        let n = near.max(1e-4);
        let fr = far.max(n + 1e-3);
        let span = fr - n;
        Self([
            [f / asp, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, fr / span, -(fr * n) / span],
            [0.0, 0.0, 1.0, 0.0],
        ])
    }

    /// Orthographic projection matrix mapping camera-space `[left, right] x [bottom, top] x [near, far]`
    /// to NDC `[-1, 1] x [-1, 1] x [0, 1]`.
    pub fn ortho(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Self {
        let rl = (right - left).abs().max(1e-5) * if right >= left { 1.0 } else { -1.0 };
        let tb = (top - bottom).abs().max(1e-5) * if top >= bottom { 1.0 } else { -1.0 };
        let fn_span = (far - near).abs().max(1e-5) * if far >= near { 1.0 } else { -1.0 };
        Self([
            [2.0 / rl, 0.0, 0.0, -(right + left) / rl],
            [0.0, 2.0 / tb, 0.0, -(top + bottom) / tb],
            [0.0, 0.0, 1.0 / fn_span, -near / fn_span],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
}

impl std::ops::Mul<Mat4> for Mat4 {
    type Output = Mat4;

    #[inline]
    fn mul(self, rhs: Mat4) -> Mat4 {
        Mat4::mul(&self, &rhs)
    }
}

impl std::ops::Mul<&Mat4> for &Mat4 {
    type Output = Mat4;

    #[inline]
    fn mul(self, rhs: &Mat4) -> Mat4 {
        Mat4::mul(self, rhs)
    }
}

// ---------------------------------------------------------------------------
// Camera Views & State
// ---------------------------------------------------------------------------

/// Composition 3D viewport camera selection (active camera, 6 orthographic, 3 custom perspective views).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CameraView {
    #[default]
    ActiveCamera,
    Front,
    Left,
    Top,
    Back,
    Right,
    Bottom,
    Custom1,
    Custom2,
    Custom3,
}

/// Fully resolved camera transforms and optical depth-of-field parameters for a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraState {
    pub position: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub view_matrix: Mat4,
    pub proj_matrix: Mat4,
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    pub fov_y_rad: f32,
    pub zoom: f32,
    pub is_ortho: bool,
    pub near: f32,
    pub far: f32,
    pub depth_of_field: bool,
    pub focus_distance: f32,
    pub aperture: f32,
    pub blur_level: f32,
    pub iris_shape: IrisShape,
    pub iris_rotation: f32,
    pub highlight_gain: f32,
    pub highlight_threshold: f32,
}

// ---------------------------------------------------------------------------
// Layer Transform Hierarchy
// ---------------------------------------------------------------------------

/// Evaluates a layer's local-to-parent 4x4 matrix at `time` in After Effects transform order:
/// `Translate(Pos) * Orientation(XYZ) * RotZ * RotY * RotX * Scale(Scale/100) * Translate(-Anchor)`.
pub fn eval_layer_local_matrix(
    layer: &Layer,
    time: f64,
    pos_override: Option<[f64; 3]>,
    anchor_override: Option<[f64; 3]>,
    scale_override: Option<[f64; 3]>,
    orient_override: Option<[f64; 3]>,
    rot_override: Option<[f64; 3]>,
) -> Mat4 {
    let pos = pos_override.unwrap_or_else(|| layer.transform.eval_position(time));
    let anchor = anchor_override.unwrap_or_else(|| layer.transform.anchor_point.eval_at(time).as_vec3().unwrap_or([0.0; 3]));
    let scale = scale_override.unwrap_or_else(|| match layer.transform.scale.eval_at(time) {
        PropValue::Vec3(v) => v,
        PropValue::Vec2([x, y]) => [x, y, 100.0],
        PropValue::Scalar(s) => [s, s, s],
        _ => [100.0, 100.0, 100.0],
    });
    let orient = orient_override.unwrap_or_else(|| layer.transform.orientation.eval_at(time).as_vec3().unwrap_or([0.0; 3]));
    let rot = rot_override.unwrap_or_else(|| {
        let rx = layer.transform.x_rotation.eval_at(time).as_f64().unwrap_or(0.0);
        let ry = layer.transform.y_rotation.eval_at(time).as_f64().unwrap_or(0.0);
        let rz = layer.transform.z_rotation.eval_at(time).as_f64().unwrap_or(0.0);
        [rx, ry, rz]
    });

    let t_pos = Mat4::translate(pos[0] as f32, pos[1] as f32, pos[2] as f32);
    let r_orient = Mat4::rotate_z((orient[2] as f32).to_radians())
        .mul(&Mat4::rotate_y((orient[1] as f32).to_radians()))
        .mul(&Mat4::rotate_x((orient[0] as f32).to_radians()));
    let r_xyz = Mat4::rotate_z((rot[2] as f32).to_radians())
        .mul(&Mat4::rotate_y((rot[1] as f32).to_radians()))
        .mul(&Mat4::rotate_x((rot[0] as f32).to_radians()));
    let s_mat = Mat4::scale((scale[0] / 100.0) as f32, (scale[1] / 100.0) as f32, (scale[2] / 100.0) as f32);
    let t_anchor = Mat4::translate(-(anchor[0] as f32), -(anchor[1] as f32), -(anchor[2] as f32));

    t_pos.mul(&r_orient).mul(&r_xyz).mul(&s_mat).mul(&t_anchor)
}

/// Evaluates a layer's complete world transform matrix by composing its full parenting chain
/// from root ancestor down to `layer_uid`, with cycle protection.
pub fn build_layer_world_matrix(comp: &Comp, layer_uid: u64, time: f64) -> Mat4 {
    let mut chain: Vec<&Layer> = Vec::new();
    let mut visited: Vec<u64> = Vec::new();
    let max_depth = comp.layers.len().max(1);
    let mut curr_id = Some(layer_uid);

    while let Some(uid) = curr_id {
        if visited.contains(&uid) || chain.len() >= max_depth {
            break;
        }
        let Some(layer) = comp.layer_by_id(uid) else {
            break;
        };
        visited.push(uid);
        chain.push(layer);
        curr_id = layer.parent_id;
    }

    if chain.is_empty() {
        return Mat4::identity();
    }

    let mut world = Mat4::identity();
    for layer in chain.iter().rev() {
        let local = eval_layer_local_matrix(layer, time, None, None, None, None, None);
        world = world.mul(&local);
    }
    world
}

/// Evaluates a rotation-only matrix for `Orientation(XYZ) * RotZ * RotY * RotX`.
pub(crate) fn eval_layer_rotation_matrix(layer: &Layer, time: f64) -> Mat4 {
    let orient = layer.transform.orientation.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
    let rx = layer.transform.x_rotation.eval_at(time).as_f64().unwrap_or(0.0);
    let ry = layer.transform.y_rotation.eval_at(time).as_f64().unwrap_or(0.0);
    let rz = layer.transform.z_rotation.eval_at(time).as_f64().unwrap_or(0.0);

    let r_orient = Mat4::rotate_z((orient[2] as f32).to_radians())
        .mul(&Mat4::rotate_y((orient[1] as f32).to_radians()))
        .mul(&Mat4::rotate_x((orient[0] as f32).to_radians()));
    let r_xyz = Mat4::rotate_z((rz as f32).to_radians())
        .mul(&Mat4::rotate_y((ry as f32).to_radians()))
        .mul(&Mat4::rotate_x((rx as f32).to_radians()));
    r_orient.mul(&r_xyz)
}

// ---------------------------------------------------------------------------
// Camera State Construction
// ---------------------------------------------------------------------------

/// Builds the complete [`CameraState`] for `comp` at `time` and render target size `(width, height)`.
///
/// Supports:
/// - `CameraView::ActiveCamera`: active 3D Camera layer (both `OneNode` and `TwoNode`, including
///   parenting chains and DoF/iris settings), or a default 50mm comp camera when none is active.
/// - All 6 orthographic views (`Front`, `Back`, `Left`, `Right`, `Top`, `Bottom`).
/// - All 3 angled perspective custom views (`Custom1`, `Custom2`, `Custom3`).
pub fn build_camera_state(comp: &Comp, view: CameraView, width: u32, height: u32, time: f64) -> CameraState {
    let rw = width.max(1) as f32;
    let rh = height.max(1) as f32;
    let aspect = rw / rh;
    let cw = comp.width.max(1) as f32;
    let ch = comp.height.max(1) as f32;
    let cx = cw * 0.5;
    let cy = ch * 0.5;
    let default_zoom = cw * (50.0 / 36.0);

    match view {
        CameraView::ActiveCamera => {
            let active_cam = comp.layers.iter().find(|l| l.kind == LayerKind::Camera && l.enabled && l.is_active_at(time));

            if let Some(cam_layer) = active_cam
                && let Some(ref cam_opts) = cam_layer.camera
            {
                let zoom = cam_opts.zoom.eval_at(time).as_f64().unwrap_or(default_zoom as f64).max(1.0) as f32;
                let parent_world = cam_layer.parent_id.map(|pid| build_layer_world_matrix(comp, pid, time)).unwrap_or_else(Mat4::identity);
                let local_pos = cam_layer.transform.eval_position(time);
                let pos_local_v = [local_pos[0] as f32, local_pos[1] as f32, local_pos[2] as f32];
                let world_pos = parent_world.transform_point(pos_local_v);

                let rot_local = eval_layer_rotation_matrix(cam_layer, time);

                let (world_target, world_up) = match cam_opts.kind {
                    crate::model::CameraKind::OneNode => {
                        let fwd_local = rot_local.transform_dir([0.0, 0.0, 1.0]);
                        let up_local = rot_local.transform_dir([0.0, -1.0, 0.0]);
                        let fwd_world = vec3_normalize(parent_world.transform_dir(fwd_local));
                        let up_world = vec3_normalize(parent_world.transform_dir(up_local));
                        (vec3_add(world_pos, vec3_scale(fwd_world, zoom)), up_world)
                    }
                    crate::model::CameraKind::TwoNode => {
                        let poi = cam_opts.point_of_interest.eval_at(time).as_vec3().unwrap_or([cx as f64, cy as f64, 0.0]);
                        let world_poi = parent_world.transform_point([poi[0] as f32, poi[1] as f32, poi[2] as f32]);
                        let base_up = vec3_normalize(parent_world.transform_dir([0.0, -1.0, 0.0]));

                        // Check if local orientation/rotation is non-identity; if so, apply it in the POI frame.
                        let is_rot_identity = (rot_local.0[0][0] - 1.0).abs() < 1e-5
                            && (rot_local.0[1][1] - 1.0).abs() < 1e-5
                            && (rot_local.0[2][2] - 1.0).abs() < 1e-5;
                        if is_rot_identity {
                            (world_poi, base_up)
                        } else {
                            let to_poi = vec3_sub(world_poi, world_pos);
                            let dist = vec3_len(to_poi).max(1.0);
                            let base_fwd = vec3_normalize(to_poi);
                            let mut right_raw = vec3_cross(base_fwd, base_up);
                            if vec3_len_sq(right_raw) < 1e-8 {
                                right_raw = vec3_cross(base_fwd, [0.0, 0.0, 1.0]);
                            }
                            let base_right = vec3_normalize(right_raw);
                            let ortho_up = vec3_normalize(vec3_cross(base_right, base_fwd));

                            // Local camera basis: +X right, +Y down (-ortho_up), +Z forward
                            let f_loc = rot_local.transform_dir([0.0, 0.0, 1.0]);
                            let u_loc = rot_local.transform_dir([0.0, -1.0, 0.0]);

                            let map_basis = |v: Vec3| -> Vec3 {
                                vec3_add(
                                    vec3_add(vec3_scale(base_right, v[0]), vec3_scale(ortho_up, -v[1])),
                                    vec3_scale(base_fwd, v[2]),
                                )
                            };
                            let final_fwd = vec3_normalize(map_basis(f_loc));
                            let final_up = vec3_normalize(map_basis(u_loc));
                            (vec3_add(world_pos, vec3_scale(final_fwd, dist)), final_up)
                        }
                    }
                };

                let fov_y_rad = 2.0 * ((ch * 0.5) / zoom).atan();
                let near = 1.0_f32;
                let far = (zoom * 100.0).max(100_000.0);
                let view_matrix = Mat4::look_at(world_pos, world_target, world_up);
                let proj_matrix = Mat4::perspective(fov_y_rad, aspect, near, far);
                let view_proj = proj_matrix.mul(&view_matrix);
                let inv_view_proj = view_proj.inverse().unwrap_or_else(Mat4::identity);

                let depth_of_field = cam_opts.depth_of_field.eval_at(time).as_bool().unwrap_or(false);
                let focus_distance = cam_opts.focus_distance.eval_at(time).as_f64().unwrap_or(zoom as f64).max(1.0) as f32;
                let aperture = cam_opts.aperture.eval_at(time).as_f64().unwrap_or(50.0).max(0.0) as f32;
                let blur_level = cam_opts.blur_level.eval_at(time).as_f64().unwrap_or(100.0).max(0.0) as f32;
                let iris_shape = cam_opts.iris_shape;
                let iris_rotation = cam_opts.iris_rotation.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let highlight_gain = cam_opts.highlight_gain.eval_at(time).as_f64().unwrap_or(0.0).max(0.0) as f32;
                let highlight_threshold = cam_opts.highlight_threshold.eval_at(time).as_f64().unwrap_or(1.0).max(0.0) as f32;

                return CameraState {
                    position: world_pos,
                    target: world_target,
                    up: world_up,
                    view_matrix,
                    proj_matrix,
                    view_proj,
                    inv_view_proj,
                    fov_y_rad,
                    zoom,
                    is_ortho: false,
                    near,
                    far,
                    depth_of_field,
                    focus_distance,
                    aperture,
                    blur_level,
                    iris_shape,
                    iris_rotation,
                    highlight_gain,
                    highlight_threshold,
                };
            }

            // Default 50mm composition camera when no active Camera layer exists.
            let position = [cx, cy, -default_zoom];
            let target = [cx, cy, 0.0];
            let up = [0.0, -1.0, 0.0];
            let fov_y_rad = 2.0 * ((ch * 0.5) / default_zoom).atan();
            let near = 1.0_f32;
            let far = (default_zoom * 100.0).max(100_000.0);
            let view_matrix = Mat4::look_at(position, target, up);
            let proj_matrix = Mat4::perspective(fov_y_rad, aspect, near, far);
            let view_proj = proj_matrix.mul(&view_matrix);
            let inv_view_proj = view_proj.inverse().unwrap_or_else(Mat4::identity);

            CameraState {
                position,
                target,
                up,
                view_matrix,
                proj_matrix,
                view_proj,
                inv_view_proj,
                fov_y_rad,
                zoom: default_zoom,
                is_ortho: false,
                near,
                far,
                depth_of_field: false,
                focus_distance: default_zoom,
                aperture: 50.0,
                blur_level: 100.0,
                iris_shape: IrisShape::FastRectangle,
                iris_rotation: 0.0,
                highlight_gain: 0.0,
                highlight_threshold: 1.0,
            }
        }

        CameraView::Front | CameraView::Back | CameraView::Left | CameraView::Right | CameraView::Top | CameraView::Bottom => {
            let center = [cx, cy, 0.0];
            let dist = cw.max(ch) * 2.0;
            let (position, up) = match view {
                CameraView::Front => ([cx, cy, -dist], [0.0, -1.0, 0.0]),
                CameraView::Back => ([cx, cy, dist], [0.0, -1.0, 0.0]),
                CameraView::Left => ([cx - dist, cy, 0.0], [0.0, -1.0, 0.0]),
                CameraView::Right => ([cx + dist, cy, 0.0], [0.0, -1.0, 0.0]),
                CameraView::Top => ([cx, cy - dist, 0.0], [0.0, 0.0, 1.0]),
                CameraView::Bottom => ([cx, cy + dist, 0.0], [0.0, 0.0, -1.0]),
                _ => unreachable!(),
            };
            let half_h = ch * 0.5;
            let half_w = half_h * aspect;
            let near = 0.1_f32;
            let far = dist * 6.0;
            let view_matrix = Mat4::look_at(position, center, up);
            let proj_matrix = Mat4::ortho(-half_w, half_w, -half_h, half_h, near, far);
            let view_proj = proj_matrix.mul(&view_matrix);
            let inv_view_proj = view_proj.inverse().unwrap_or_else(Mat4::identity);

            CameraState {
                position,
                target: center,
                up,
                view_matrix,
                proj_matrix,
                view_proj,
                inv_view_proj,
                fov_y_rad: 0.0,
                zoom: default_zoom,
                is_ortho: true,
                near,
                far,
                depth_of_field: false,
                focus_distance: dist,
                aperture: 0.0,
                blur_level: 0.0,
                iris_shape: IrisShape::FastRectangle,
                iris_rotation: 0.0,
                highlight_gain: 0.0,
                highlight_threshold: 1.0,
            }
        }

        CameraView::Custom1 | CameraView::Custom2 | CameraView::Custom3 => {
            let center = [cx, cy, 0.0];
            let dist = default_zoom * 1.15;
            let base_pos = [cx, cy, -dist];
            let (yaw_deg, pitch_deg) = match view {
                CameraView::Custom1 => (-35.0_f32, 22.0_f32),
                CameraView::Custom2 => (40.0_f32, 18.0_f32),
                CameraView::Custom3 => (140.0_f32, 25.0_f32),
                _ => unreachable!(),
            };
            let position = orbit_camera(base_pos, center, yaw_deg.to_radians(), pitch_deg.to_radians());
            let up = [0.0, -1.0, 0.0];
            let fov_y_rad = 2.0 * ((ch * 0.5) / default_zoom).atan();
            let near = 1.0_f32;
            let far = (default_zoom * 100.0).max(100_000.0);
            let view_matrix = Mat4::look_at(position, center, up);
            let proj_matrix = Mat4::perspective(fov_y_rad, aspect, near, far);
            let view_proj = proj_matrix.mul(&view_matrix);
            let inv_view_proj = view_proj.inverse().unwrap_or_else(Mat4::identity);

            CameraState {
                position,
                target: center,
                up,
                view_matrix,
                proj_matrix,
                view_proj,
                inv_view_proj,
                fov_y_rad,
                zoom: default_zoom,
                is_ortho: false,
                near,
                far,
                depth_of_field: false,
                focus_distance: dist,
                aperture: 50.0,
                blur_level: 100.0,
                iris_shape: IrisShape::FastRectangle,
                iris_rotation: 0.0,
                highlight_gain: 0.0,
                highlight_threshold: 1.0,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Orbit / Pan / Dolly Interactive Camera Tools
// ---------------------------------------------------------------------------

/// Orbits camera `pos` around `target` by `yaw_rad` (azimuth around vertical axis) and
/// `pitch_rad` (elevation angle, clamped to `±89°`), preserving exact distance to `target`.
pub fn orbit_camera(pos: Vec3, target: Vec3, yaw_rad: f32, pitch_rad: f32) -> Vec3 {
    let rel = vec3_sub(pos, target);
    let r = vec3_len(rel);
    if r < 1e-6 || !r.is_finite() {
        return pos;
    }

    // AE world: -Y is screen up, -Z is default front camera offset from target.
    let azimuth = rel[0].atan2(-rel[2]);
    let elevation = (-rel[1] / r).clamp(-1.0, 1.0).asin();

    let max_pitch = 89.0_f32.to_radians();
    let new_az = azimuth + yaw_rad;
    let new_el = (elevation + pitch_rad).clamp(-max_pitch, max_pitch);

    let cos_el = new_el.cos();
    let new_rel = [r * cos_el * new_az.sin(), -r * new_el.sin(), -r * cos_el * new_az.cos()];
    vec3_add(target, new_rel)
}

/// Pans both camera `pos` and `target` parallel to the camera image plane by `(dx, dy)`.
pub fn pan_camera(pos: Vec3, target: Vec3, dx: f32, dy: f32) -> (Vec3, Vec3) {
    let forward = vec3_normalize(vec3_sub(target, pos));
    let mut right_raw = vec3_cross(forward, [0.0, -1.0, 0.0]);
    if vec3_len_sq(right_raw) < 1e-8 {
        right_raw = vec3_cross(forward, [0.0, 0.0, 1.0]);
    }
    let right = vec3_normalize(right_raw);
    let up = vec3_normalize(vec3_cross(right, forward));

    let delta = vec3_add(vec3_scale(right, dx), vec3_scale(up, dy));
    (vec3_add(pos, delta), vec3_add(target, delta))
}

/// Dollies camera `pos` toward or away from `target` by scaling its distance by `factor`
/// (`factor < 1.0` moves closer; `factor > 1.0` pulls back).
pub fn dolly_camera(pos: Vec3, target: Vec3, factor: f32) -> Vec3 {
    let f = factor.max(0.01);
    let rel = vec3_sub(pos, target);
    vec3_add(target, vec3_scale(rel, f))
}

// ---------------------------------------------------------------------------
// Depth of Field (Circle of Confusion + Polygonal/Circular Iris Bokeh + Highlight Gain)
// ---------------------------------------------------------------------------

/// Evaluates whether normalized point `(ux, uy)` lies inside the unit aperture polygon for `shape`.
#[inline]
fn point_in_iris(ux: f32, uy: f32, shape: IrisShape, rot_rad: f32) -> bool {
    let (s, c) = (-rot_rad).sin_cos();
    let rx = ux * c - uy * s;
    let ry = ux * s + uy * c;

    if matches!(shape, IrisShape::FastRectangle) {
        return rx.abs() <= 1.0 && ry.abs() <= 1.0;
    }

    let sides: u32 = match shape {
        IrisShape::FastRectangle => 4,
        IrisShape::Triangle => 3,
        IrisShape::Square => 4,
        IrisShape::Pentagon => 5,
        IrisShape::Hexagon => 6,
        IrisShape::Heptagon => 7,
        IrisShape::Octagon => 8,
        IrisShape::Nonagon => 9,
        IrisShape::Decagon => 10,
    };

    let r = rx.hypot(ry);
    if r <= 1e-6 {
        return true;
    }
    let sector = TAU / (sides as f32);
    let half_sector = sector * 0.5;
    let mut theta = ry.atan2(rx);
    if theta < 0.0 {
        theta += TAU;
    }
    let local_angle = (theta % sector) - half_sector;
    let max_r = half_sector.cos() / local_angle.cos().max(1e-4);
    r <= max_r
}

/// Precomputes normalized unit iris sample offsets `(ox, oy)` using a low-discrepancy Vogel disk
/// filtered by the requested [`IrisShape`] and `iris_rotation`.
fn build_iris_taps(shape: IrisShape, iris_rotation_deg: f32, max_samples: usize) -> Vec<[f32; 2]> {
    const GOLDEN_ANGLE: f32 = 2.399_963_2; // pi * (3 - sqrt(5))
    let rot_rad = iris_rotation_deg.to_radians();
    let mut taps = Vec::with_capacity(max_samples);

    if matches!(shape, IrisShape::FastRectangle) {
        // Uniform rotated square grid for FastRectangle bokeh.
        let side = (max_samples as f32).sqrt().round().max(5.0) as i32;
        let half = (side - 1) as f32 * 0.5;
        let (s, c) = rot_rad.sin_cos();
        for iy in 0..side {
            for ix in 0..side {
                let gx = (ix as f32 - half) / half.max(1.0);
                let gy = (iy as f32 - half) / half.max(1.0);
                taps.push([gx * c - gy * s, gx * s + gy * c]);
            }
        }
        return taps;
    }

    // Oversample candidate Vogel spiral points inside the circumcircle and keep those inside the polygon.
    let candidates = max_samples * 2;
    for i in 0..candidates {
        let frac = (i as f32 + 0.5) / (candidates as f32);
        let r = frac.sqrt();
        let angle = i as f32 * GOLDEN_ANGLE;
        let ux = r * angle.cos();
        let uy = r * angle.sin();
        if point_in_iris(ux, uy, shape, rot_rad) {
            taps.push([ux, uy]);
            if taps.len() >= max_samples {
                break;
            }
        }
    }
    if taps.is_empty() {
        taps.push([0.0, 0.0]);
    }
    taps
}

/// Computes pixel Circle of Confusion radius in pixels from linear camera-space depth `z`.
#[inline]
pub fn compute_coc_radius(z: f32, camera: &CameraState) -> f32 {
    const MAX_COC_PX: f32 = 48.0;
    let aperture_px = camera.aperture * (camera.blur_level / 100.0);
    if aperture_px <= 1e-4 {
        return 0.0;
    }
    let focus = camera.focus_distance.max(1.0);
    let focal = camera.zoom.max(1.0);
    if !z.is_finite() || z <= 0.0 {
        return (aperture_px * (focal / focus)).min(MAX_COC_PX);
    }
    let coc = aperture_px * ((z - focus).abs() / z.max(1.0)) * (focal / focus);
    coc.clamp(0.0, MAX_COC_PX)
}

/// Applies optical Depth of Field to `frame` using `frame.depth`, polygonal/rectangular iris
/// bokeh sampling, depth-aware bleed weighting, and specular highlight gain.
pub fn apply_depth_of_field(frame: &mut RenderFrame, camera: &CameraState) {
    if !camera.depth_of_field || camera.aperture <= 1e-4 || camera.blur_level <= 1e-4 || frame.color.is_empty() {
        return;
    }
    let Some(ref depth_buf) = frame.depth else {
        return;
    };

    let width = frame.color.width as usize;
    let height = frame.color.height as usize;
    let pixel_count = width * height;
    if depth_buf.len() < pixel_count || frame.color.data.len() < pixel_count * 4 {
        return;
    }

    // Precompute per-pixel CoC radius.
    let coc_buf: Vec<f32> = depth_buf.par_iter().take(pixel_count).map(|&z| compute_coc_radius(z, camera)).collect();
    let max_scene_coc = coc_buf.par_iter().copied().reduce(|| 0.0_f32, f32::max);
    if max_scene_coc <= 0.35 {
        return;
    }

    let taps = build_iris_taps(camera.iris_shape, camera.iris_rotation, 49);
    let src = &frame.color.data;
    let hl_gain = camera.highlight_gain.max(0.0);
    let hl_thresh = camera.highlight_threshold.max(0.0);

    let mut out = vec![0.0_f32; pixel_count * 4];
    out.par_chunks_exact_mut(width * 4).enumerate().for_each(|(y, out_row)| {
        for x in 0..width {
            let idx = y * width + x;
            let c_coc = coc_buf[idx];
            let c_z = depth_buf[idx];

            // Fast path for sharp in-focus pixels with no nearby foreground bleed.
            if c_coc <= 0.35 {
                let p = idx * 4;
                out_row[x * 4] = src[p];
                out_row[x * 4 + 1] = src[p + 1];
                out_row[x * 4 + 2] = src[p + 2];
                out_row[x * 4 + 3] = src[p + 3];
                continue;
            }

            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;
            let mut w_sum = 0.0_f32;

            for &[ox, oy] in &taps {
                let sx_f = x as f32 + ox * c_coc;
                let sy_f = y as f32 + oy * c_coc;
                let sx = (sx_f.round() as isize).clamp(0, width as isize - 1) as usize;
                let sy = (sy_f.round() as isize).clamp(0, height as isize - 1) as usize;
                let s_idx = sy * width + sx;
                let s_z = depth_buf[s_idx];
                let s_coc = coc_buf[s_idx];

                let dist = (ox * ox + oy * oy).sqrt() * c_coc;
                // Depth-aware bokeh weight: prevent sharp foreground from leaking into background
                // unless its own CoC reaches this pixel, and allow background samples at center CoC.
                let mut w = if s_z + 1.0 < c_z {
                    // Sample is in front of center: contributes only if its CoC reaches center.
                    if s_coc >= dist { 1.0 } else { (s_coc / dist.max(1e-4)).clamp(0.0, 1.0) }
                } else {
                    1.0
                };

                // Slight center bias so edges stay smooth.
                if w <= 1e-4 {
                    continue;
                }

                let sp = s_idx * 4;
                let sr = src[sp];
                let sg = src[sp + 1];
                let sb = src[sp + 2];
                let sa = src[sp + 3];

                if hl_gain > 0.0 && sa > 1e-4 {
                    let luma = 0.2126 * sr + 0.7152 * sg + 0.0722 * sb;
                    if luma > hl_thresh {
                        let boost = 1.0 + hl_gain * (luma - hl_thresh);
                        w *= boost;
                    }
                }

                acc_r += sr * sa * w;
                acc_g += sg * sa * w;
                acc_b += sb * sa * w;
                acc_a += sa * w;
                w_sum += w;
            }

            if w_sum > 1e-6 {
                let out_a = (acc_a / w_sum).clamp(0.0, 1.0);
                if acc_a > 1e-6 {
                    let inv_a = 1.0 / acc_a;
                    out_row[x * 4] = acc_r * inv_a;
                    out_row[x * 4 + 1] = acc_g * inv_a;
                    out_row[x * 4 + 2] = acc_b * inv_a;
                    out_row[x * 4 + 3] = out_a;
                } else {
                    out_row[x * 4] = 0.0;
                    out_row[x * 4 + 1] = 0.0;
                    out_row[x * 4 + 2] = 0.0;
                    out_row[x * 4 + 3] = 0.0;
                }
            } else {
                let p = idx * 4;
                out_row[x * 4] = src[p];
                out_row[x * 4 + 1] = src[p + 1];
                out_row[x * 4 + 2] = src[p + 2];
                out_row[x * 4 + 3] = src[p + 3];
            }
        }
    });

    frame.color.data = out;
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CameraKind, FrameRate, ImageF32};

    fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn mat4_mul_inverse_and_transforms() {
        let t = Mat4::translate(10.0, -5.0, 25.0);
        let r = Mat4::rotate_z(0.6).mul(&Mat4::rotate_y(-0.4)).mul(&Mat4::rotate_x(0.3));
        let s = Mat4::scale(2.0, 0.5, 3.0);
        let m = t.mul(&r).mul(&s);
        let inv = m.inverse().expect("transform should be invertible");
        let prod = m.mul(&inv);

        for (row, prod_row) in prod.0.iter().enumerate() {
            for (col, &cell) in prod_row.iter().enumerate() {
                let expected = if row == col { 1.0 } else { 0.0 };
                assert!(approx_eq(cell, expected, 1e-4), "cell ({row},{col}) = {cell}");
            }
        }

        let p = [3.0, 4.0, -2.0];
        let p_world = m.transform_point(p);
        let p_back = inv.transform_point(p_world);
        for i in 0..3 {
            assert!(approx_eq(p[i], p_back[i], 1e-4));
        }

        let d = [1.0, 0.0, 0.0];
        let d_t = t.transform_dir(d);
        assert_eq!(d_t, d);
    }

    #[test]
    fn default_camera_projects_z0_plane_one_to_one() {
        let comp = Comp::new(1, "TestComp", 640, 480, FrameRate::FPS_30, 5.0);
        let cam = build_camera_state(&comp, CameraView::ActiveCamera, 640, 480, 0.0);
        assert!(!cam.is_ortho);

        // Center of z=0 plane projects to NDC (0, 0).
        let center_clip = cam.view_proj.mul_vec4([320.0, 240.0, 0.0, 1.0]);
        assert!(approx_eq(center_clip[0] / center_clip[3], 0.0, 1e-4));
        assert!(approx_eq(center_clip[1] / center_clip[3], 0.0, 1e-4));
        assert!(approx_eq(center_clip[3], cam.zoom, 1e-2));

        // Top-left (0, 0, 0) projects to NDC (-1, +1) -> screen (0, 0).
        let tl_clip = cam.view_proj.mul_vec4([0.0, 0.0, 0.0, 1.0]);
        assert!(approx_eq(tl_clip[0] / tl_clip[3], -1.0, 1e-4));
        assert!(approx_eq(tl_clip[1] / tl_clip[3], 1.0, 1e-4));

        // Bottom-right (640, 480, 0) projects to NDC (+1, -1) -> screen (640, 480).
        let br_clip = cam.view_proj.mul_vec4([640.0, 480.0, 0.0, 1.0]);
        assert!(approx_eq(br_clip[0] / br_clip[3], 1.0, 1e-4));
        assert!(approx_eq(br_clip[1] / br_clip[3], -1.0, 1e-4));
    }

    #[test]
    fn all_camera_views_and_one_node_two_node_cameras() {
        let mut comp = Comp::new(1, "CamComp", 800, 600, FrameRate::FPS_30, 5.0);

        // All 6 ortho + 3 custom views produce valid invertible matrices.
        let ortho_views = [CameraView::Front, CameraView::Back, CameraView::Left, CameraView::Right, CameraView::Top, CameraView::Bottom];
        for v in ortho_views {
            let st = build_camera_state(&comp, v, 800, 600, 0.0);
            assert!(st.is_ortho);
            let check = st.view_proj.mul(&st.inv_view_proj);
            assert!(approx_eq(check.0[0][0], 1.0, 1e-3));
        }

        for v in [CameraView::Custom1, CameraView::Custom2, CameraView::Custom3] {
            let st = build_camera_state(&comp, v, 800, 600, 0.0);
            assert!(!st.is_ortho);
            assert!(vec3_len(vec3_sub(st.position, st.target)) > 100.0);
        }

        // Active TwoNode camera layer
        let mut cam_layer = Layer::new_camera(10, "Main Cam", 800, 600, 5.0);
        cam_layer.transform.position.value = PropValue::Vec3([400.0, 300.0, -900.0]);
        if let Some(ref mut c) = cam_layer.camera {
            c.kind = CameraKind::TwoNode;
            c.point_of_interest.value = PropValue::Vec3([500.0, 300.0, 0.0]);
        }
        comp.layers.push(cam_layer);
        let st2 = build_camera_state(&comp, CameraView::ActiveCamera, 800, 600, 0.0);
        assert!(approx_eq(st2.target[0], 500.0, 1e-3));

        // Switch to OneNode camera rotated 90 deg around Y
        if let Some(ref mut c) = comp.layers[0].camera {
            c.kind = CameraKind::OneNode;
        }
        comp.layers[0].transform.y_rotation.value = PropValue::Scalar(90.0);
        let st1 = build_camera_state(&comp, CameraView::ActiveCamera, 800, 600, 0.0);
        let fwd = vec3_normalize(vec3_sub(st1.target, st1.position));
        assert!(approx_eq(fwd[0], 1.0, 1e-3), "OneNode rotated +90Y should look along +X, got {fwd:?}");
    }

    #[test]
    fn parenting_chain_and_cycle_protection() {
        let mut comp = Comp::new(1, "ParentComp", 800, 600, FrameRate::FPS_30, 5.0);
        let mut parent = Layer::new_null(1, "Parent", 800, 600, 5.0);
        parent.transform.position.value = PropValue::Vec3([100.0, 200.0, 50.0]);
        parent.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);

        let mut child = Layer::new_null(2, "Child", 800, 600, 5.0);
        child.parent_id = Some(1);
        child.transform.position.value = PropValue::Vec3([30.0, 40.0, 10.0]);
        child.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);

        comp.layers.push(parent);
        comp.layers.push(child);

        let w = build_layer_world_matrix(&comp, 2, 0.0);
        let pt = w.transform_point([0.0, 0.0, 0.0]);
        assert!(approx_eq(pt[0], 130.0, 1e-4));
        assert!(approx_eq(pt[1], 240.0, 1e-4));
        assert!(approx_eq(pt[2], 60.0, 1e-4));

        // Create a cycle 1 -> 2 -> 1 and verify it terminates safely.
        comp.layers[0].parent_id = Some(2);
        let _cyclic = build_layer_world_matrix(&comp, 2, 0.0);
    }

    #[test]
    fn orbit_pan_dolly_helpers() {
        let target = [400.0, 300.0, 0.0];
        let pos = [400.0, 300.0, -500.0];
        let orb = orbit_camera(pos, target, PI * 0.5, 0.0);
        assert!(approx_eq(vec3_len(vec3_sub(orb, target)), 500.0, 1e-3));
        assert!(approx_eq(orb[0], 900.0, 1e-2));

        let (p2, t2) = pan_camera(pos, target, 50.0, 25.0);
        assert!(approx_eq(p2[0] - pos[0], 50.0, 1e-3));
        assert!(approx_eq(t2[0] - target[0], 50.0, 1e-3));

        let dol = dolly_camera(pos, target, 0.5);
        assert!(approx_eq(vec3_len(vec3_sub(dol, target)), 250.0, 1e-3));
    }

    #[test]
    fn depth_of_field_blurs_out_of_focus_and_preserves_in_focus() {
        let comp = Comp::new(1, "DoFComp", 64, 64, FrameRate::FPS_30, 1.0);
        let mut cam = build_camera_state(&comp, CameraView::ActiveCamera, 64, 64, 0.0);
        cam.depth_of_field = true;
        cam.focus_distance = 100.0;
        cam.zoom = 100.0;
        cam.aperture = 16.0;
        cam.blur_level = 100.0;
        cam.iris_shape = IrisShape::Hexagon;
        cam.highlight_gain = 1.5;
        cam.highlight_threshold = 0.8;

        // Sharp frame: pixel at focus distance (z = 100.0) stays crisp.
        let mut sharp_frame = RenderFrame::from_image(ImageF32::filled(64, 64, [0.0, 0.0, 0.0, 1.0]));
        sharp_frame.color.set_pixel(32, 32, [2.0, 2.0, 2.0, 1.0]);
        sharp_frame.depth = Some(vec![100.0; 64 * 64]);
        apply_depth_of_field(&mut sharp_frame, &cam);
        assert!(sharp_frame.color.get_pixel(32, 32)[0] > 1.9);
        assert!(sharp_frame.color.get_pixel(35, 32)[0] < 0.01);

        // Out-of-focus frame: bright dot at z = 250.0 spreads into a bokeh disc!
        let mut blur_frame = RenderFrame::from_image(ImageF32::filled(64, 64, [0.0, 0.0, 0.0, 1.0]));
        for y in 30..=34 {
            for x in 30..=34 {
                blur_frame.color.set_pixel(x, y, [2.0, 2.0, 2.0, 1.0]);
            }
        }
        blur_frame.depth = Some(vec![250.0; 64 * 64]);
        apply_depth_of_field(&mut blur_frame, &cam);
        // Neighbors outside the original 5x5 bright patch now receive bokeh light.
        assert!(blur_frame.color.get_pixel(37, 32)[0] > 0.05);
        assert!(blur_frame.color.get_pixel(32, 32)[0] < 2.0);
    }

    #[test]
    fn eval_layer_local_matrix_follows_ae_order_and_overrides() {
        let layer = Layer::new_solid(1, "Card", 100, 100, [1.0, 1.0, 1.0, 1.0], 5.0);
        // Anchor = [50, 50, 0], Scale = [200, 100, 100], RotZ = 90 deg, Pos = [300, 400, 10]
        let m = eval_layer_local_matrix(
            &layer,
            0.0,
            Some([300.0, 400.0, 10.0]),
            Some([50.0, 50.0, 0.0]),
            Some([200.0, 100.0, 100.0]),
            Some([0.0, 0.0, 0.0]),
            Some([0.0, 0.0, 90.0]),
        );
        // Anchor maps exactly to Pos.
        let p_anchor = m.transform_point([50.0, 50.0, 0.0]);
        assert!(approx_eq(p_anchor[0], 300.0, 1e-4));
        assert!(approx_eq(p_anchor[1], 400.0, 1e-4));
        assert!(approx_eq(p_anchor[2], 10.0, 1e-4));

        // Local point [60, 50, 0] -> (-anchor) = [10, 0, 0] -> (scale 200%) = [20, 0, 0]
        // -> (RotZ +90 deg) = [0, 20, 0] -> (+pos) = [300, 420, 10].
        let p_right = m.transform_point([60.0, 50.0, 0.0]);
        assert!(approx_eq(p_right[0], 300.0, 1e-4));
        assert!(approx_eq(p_right[1], 420.0, 1e-4));
        assert!(approx_eq(p_right[2], 10.0, 1e-4));
    }
}
