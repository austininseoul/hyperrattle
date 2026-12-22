// AUTO-GENERATED from crates/geom (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Fixed-point 2D/3D geometry, 4x4 homogeneous matrices, integer trig,
/// camera projection, ray-plane intersection, and rectangle math for RattleFX (L0).

pub const FP_SCALE: i64 = 10_000;
pub const MAX_DIM: u32 = 16_384;
pub const TILE_SIZE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vec2i {
    pub x: i64,
    pub y: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vec3i {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vec4i {
    pub x: i64,
    pub y: i64,
    pub z: i64,
    pub w: i64,
}

/// Row-major 4x4 fixed-point matrix (`FP_SCALE` = 1.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mat4i {
    pub m: [i64; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Vec2i {
    pub fn new(x: i64, y: i64) -> Vec2i {
        Vec2i { x, y }
    }

    pub fn zero() -> Vec2i {
        Vec2i { x: 0, y: 0 }
    }

    pub fn add(self, o: Vec2i) -> Vec2i {
        Vec2i { x: self.x + o.x, y: self.y + o.y }
    }

    pub fn sub(self, o: Vec2i) -> Vec2i {
        Vec2i { x: self.x - o.x, y: self.y - o.y }
    }
}

impl Vec3i {
    pub fn new(x: i64, y: i64, z: i64) -> Vec3i {
        Vec3i { x, y, z }
    }

    pub fn zero() -> Vec3i {
        Vec3i { x: 0, y: 0, z: 0 }
    }

    pub fn add(self, o: Vec3i) -> Vec3i {
        Vec3i {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
        }
    }

    pub fn sub(self, o: Vec3i) -> Vec3i {
        Vec3i {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
        }
    }

    pub fn scale_fp(self, s_fp: i64) -> Vec3i {
        Vec3i {
            x: fp_mul(self.x, s_fp),
            y: fp_mul(self.y, s_fp),
            z: fp_mul(self.z, s_fp),
        }
    }
}

impl Vec4i {
    pub fn new(x: i64, y: i64, z: i64, w: i64) -> Vec4i {
        Vec4i { x, y, z, w }
    }

    pub fn zero() -> Vec4i {
        Vec4i { x: 0, y: 0, z: 0, w: 0 }
    }
}

impl Rect {
    pub fn new(x: u32, y: u32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn empty() -> Rect {
        Rect { x: 0, y: 0, w: 0, h: 0 }
    }

    pub fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }
}

pub fn min_u32(a: u32, b: u32) -> u32
{
    if a < b { a } else { b }
}

pub fn max_u32(a: u32, b: u32) -> u32
{
    if a > b { a } else { b }
}

pub fn clamp_u32(v: u32, lo: u32, hi: u32) -> u32
{
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32
{
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub fn clamp_i64(v: i64, lo: i64, hi: i64) -> i64
{
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub fn abs_i64(v: i64) -> u64 {
    if v < 0 {
        (0u64).wrapping_sub(v as u64)
    } else {
        v as u64
    }
}

/// Fixed-point multiply `(a * b) / FP_SCALE` avoiding intermediate overflow for large operands.
pub fn fp_mul(a: i64, b: i64) -> i64 {
    let aq = a / FP_SCALE;
    let ar = a % FP_SCALE;
    let bq = b / FP_SCALE;
    let br = b % FP_SCALE;
    aq * b + ar * bq + (ar * br) / FP_SCALE
}

/// Fixed-point linear interpolation between `a` and `b` at `t_fp` (`0..=FP_SCALE`, allows extrapolation).
pub fn lerp_i64(a: i64, b: i64, t_fp: i64) -> i64 {
    let diff = b - a;
    let dq = diff / FP_SCALE;
    let dr = diff % FP_SCALE;
    let prod_r = dr * t_fp;
    let half = if prod_r >= 0 { FP_SCALE / 2 } else { 0 - (FP_SCALE / 2) };
    a + dq * t_fp + (prod_r + half) / FP_SCALE
}

/// Exact integer square root `floor(sqrt(n))` using Newton-Raphson iteration.
pub fn sqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    // Tight initial guess via bit-length avoids slow convergence for large 64-bit values.
    let mut shift: u32 = 64 - n.leading_zeros();
    if (shift & 1) == 1 {
        shift += 1;
    }
    let mut x: u64 = 1u64 << (shift / 2);
    loop {
        let y = (x + n / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
    }
}

/// Alias matching rattlecraft naming.
pub fn isqrt_u64(n: u64) -> u64 {
    sqrt_u64(n)
}

/// First-quadrant Bhaskara I sine approximation for `millideg` in `0..=90_000`.
/// Returns fixed-point value in `0..=10_000` (error < 0.0016).
fn sin_mdeg_q1(u: u64) -> i64 {
    let d = if u > 90_000u64 { 90_000u64 } else { u };
    let p: u64 = d * (180_000u64 - d);
    let num: u64 = 4u64 * p * (FP_SCALE as u64);
    let den: u64 = 40_500_000_000u64 - p;
    if den == 0 {
        0
    } else {
        ((num + den / 2) / den) as i64
    }
}

/// Fixed-point sine for angle in millidegrees (`0..360_000`, wraps all signed values).
/// Returns value in `-10_000..=10_000`.
pub fn sin_fp(millideg: i64) -> i64
{
    let mut a = millideg % 360_000;
    if a < 0 {
        a += 360_000;
    }
    let u = a as u64;
    if u <= 90_000u64 {
        sin_mdeg_q1(u)
    } else if u <= 180_000u64 {
        sin_mdeg_q1(180_000u64 - u)
    } else if u <= 270_000u64 {
        0 - sin_mdeg_q1(u - 180_000u64)
    } else {
        0 - sin_mdeg_q1(360_000u64 - u)
    }
}

/// Fixed-point cosine for angle in millidegrees (`0..360_000`, wraps all signed values).
/// Returns value in `-10_000..=10_000`.
pub fn cos_fp(millideg: i64) -> i64
{
    sin_fp(millideg + 90_000)
}

/// Fixed-point 3D dot product (`(a.x*b.x + a.y*b.y + a.z*b.z) / FP_SCALE`).
pub fn vec3_dot_fp(a: Vec3i, b: Vec3i) -> i64 {
    fp_mul(a.x, b.x) + fp_mul(a.y, b.y) + fp_mul(a.z, b.z)
}

/// Fixed-point 3D cross product.
pub fn vec3_cross_fp(a: Vec3i, b: Vec3i) -> Vec3i {
    Vec3i {
        x: fp_mul(a.y, b.z) - fp_mul(a.z, b.y),
        y: fp_mul(a.z, b.x) - fp_mul(a.x, b.z),
        z: fp_mul(a.x, b.y) - fp_mul(a.y, b.x),
    }
}

/// Fixed-point 3D Euclidean length (same fixed-point scale as components).
pub fn vec3_len_fp(v: Vec3i) -> i64 {
    let ax = abs_i64(v.x);
    let ay = abs_i64(v.y);
    let az = abs_i64(v.z);
    // Guard against u64 overflow if components exceed ~2e9 by shifting down & back up.
    let mx = if ax > ay { if ax > az { ax } else { az } } else { if ay > az { ay } else { az } };
    if mx == 0 {
        return 0;
    }
    if mx > 2_000_000_000u64 {
        let sx = ax >> 16;
        let sy = ay >> 16;
        let sz = az >> 16;
        return (sqrt_u64(sx * sx + sy * sy + sz * sz) << 16) as i64;
    }
    let sum = ax * ax + ay * ay + az * az;
    sqrt_u64(sum) as i64
}

/// Normalizes a 3D vector to fixed-point unit length (`FP_SCALE`). Returns zero vector if degenerate.
pub fn vec3_normalize_fp(v: Vec3i) -> Vec3i {
    let len = vec3_len_fp(v);
    if len == 0 {
        return Vec3i::zero();
    }
    Vec3i {
        x: (v.x * FP_SCALE) / len,
        y: (v.y * FP_SCALE) / len,
        z: (v.z * FP_SCALE) / len,
    }
}

pub fn mat4_identity() -> Mat4i {
    Mat4i {
        m: [
            FP_SCALE, 0, 0, 0,
            0, FP_SCALE, 0, 0,
            0, 0, FP_SCALE, 0,
            0, 0, 0, FP_SCALE,
        ],
    }
}

pub fn mat4_translate(tx: i64, ty: i64, tz: i64) -> Mat4i {
    Mat4i {
        m: [
            FP_SCALE, 0, 0, tx,
            0, FP_SCALE, 0, ty,
            0, 0, FP_SCALE, tz,
            0, 0, 0, FP_SCALE,
        ],
    }
}

pub fn mat4_scale(sx_fp: i64, sy_fp: i64, sz_fp: i64) -> Mat4i {
    Mat4i {
        m: [
            sx_fp, 0, 0, 0,
            0, sy_fp, 0, 0,
            0, 0, sz_fp, 0,
            0, 0, 0, FP_SCALE,
        ],
    }
}

pub fn mat4_rot_x(millideg: i64) -> Mat4i {
    let c = cos_fp(millideg);
    let s = sin_fp(millideg);
    Mat4i {
        m: [
            FP_SCALE, 0, 0, 0,
            0, c, 0 - s, 0,
            0, s, c, 0,
            0, 0, 0, FP_SCALE,
        ],
    }
}

pub fn mat4_rot_y(millideg: i64) -> Mat4i {
    let c = cos_fp(millideg);
    let s = sin_fp(millideg);
    Mat4i {
        m: [
            c, 0, s, 0,
            0, FP_SCALE, 0, 0,
            0 - s, 0, c, 0,
            0, 0, 0, FP_SCALE,
        ],
    }
}

pub fn mat4_rot_z(millideg: i64) -> Mat4i {
    let c = cos_fp(millideg);
    let s = sin_fp(millideg);
    Mat4i {
        m: [
            c, 0 - s, 0, 0,
            s, c, 0, 0,
            0, 0, FP_SCALE, 0,
            0, 0, 0, FP_SCALE,
        ],
    }
}

pub fn mat4_mul(a: Mat4i, b: Mat4i) -> Mat4i {
    let mut out = [0i64; 16];
    let mut r: usize = 0;
    while r < 4 {
        let mut c: usize = 0;
        while c < 4 {
            let sum = fp_mul(a.m[r * 4 + 0], b.m[0 * 4 + c])
                + fp_mul(a.m[r * 4 + 1], b.m[1 * 4 + c])
                + fp_mul(a.m[r * 4 + 2], b.m[2 * 4 + c])
                + fp_mul(a.m[r * 4 + 3], b.m[3 * 4 + c]);
            out[r * 4 + c] = sum;
            c += 1;
        }
        r += 1;
    }
    Mat4i { m: out }
}

pub fn mat4_transform_vec4(m: Mat4i, v: Vec4i) -> Vec4i {
    Vec4i {
        x: fp_mul(m.m[0], v.x) + fp_mul(m.m[1], v.y) + fp_mul(m.m[2], v.z) + fp_mul(m.m[3], v.w),
        y: fp_mul(m.m[4], v.x) + fp_mul(m.m[5], v.y) + fp_mul(m.m[6], v.z) + fp_mul(m.m[7], v.w),
        z: fp_mul(m.m[8], v.x) + fp_mul(m.m[9], v.y) + fp_mul(m.m[10], v.z) + fp_mul(m.m[11], v.w),
        w: fp_mul(m.m[12], v.x) + fp_mul(m.m[13], v.y) + fp_mul(m.m[14], v.z) + fp_mul(m.m[15], v.w),
    }
}

/// Transforms a 3D point by `m` (homogeneous `w = FP_SCALE`, with perspective divide if `w != FP_SCALE`).
pub fn mat4_transform_point(m: Mat4i, p: Vec3i) -> Vec3i {
    let x = fp_mul(m.m[0], p.x) + fp_mul(m.m[1], p.y) + fp_mul(m.m[2], p.z) + m.m[3];
    let y = fp_mul(m.m[4], p.x) + fp_mul(m.m[5], p.y) + fp_mul(m.m[6], p.z) + m.m[7];
    let z = fp_mul(m.m[8], p.x) + fp_mul(m.m[9], p.y) + fp_mul(m.m[10], p.z) + m.m[11];
    let w = fp_mul(m.m[12], p.x) + fp_mul(m.m[13], p.y) + fp_mul(m.m[14], p.z) + m.m[15];
    if w == FP_SCALE || w == 0 {
        Vec3i { x, y, z }
    } else {
        Vec3i {
            x: (x * FP_SCALE) / w,
            y: (y * FP_SCALE) / w,
            z: (z * FP_SCALE) / w,
        }
    }
}

/// Pinhole perspective projection of camera-space point `p` onto the image plane.
/// All arguments and outputs are in `FP_SCALE` fixed-point units.
pub fn project_point_fp(p: Vec3i, focal_len_fp: i64, cx_fp: i64, cy_fp: i64) -> Vec2i {
    if p.z <= 0 {
        return Vec2i { x: cx_fp, y: cy_fp };
    }
    let px = cx_fp + (p.x * focal_len_fp) / p.z;
    let py = cy_fp + (p.y * focal_len_fp) / p.z;
    Vec2i { x: px, y: py }
}

/// Computes forward intersection of a 3D ray with a plane in fixed-point coordinates.
/// Returns `None` if the ray is parallel to the plane or hits behind `ray_origin`.
pub fn ray_plane_intersect_fp(
    ray_origin: Vec3i,
    ray_dir: Vec3i,
    plane_point: Vec3i,
    plane_normal: Vec3i,
) -> Option<Vec3i> {
    let denom = vec3_dot_fp(ray_dir, plane_normal);
    if denom == 0 {
        return None;
    }
    let diff = plane_point.sub(ray_origin);
    let numer = vec3_dot_fp(diff, plane_normal);
    let t_fp = (numer * FP_SCALE) / denom;
    if t_fp < 0 {
        return None;
    }
    Some(Vec3i {
        x: ray_origin.x + fp_mul(ray_dir.x, t_fp),
        y: ray_origin.y + fp_mul(ray_dir.y, t_fp),
        z: ray_origin.z + fp_mul(ray_dir.z, t_fp),
    })
}

/// Clamps `r` to fit inside `[0, doc_w] x [0, doc_h]`.
pub fn clamp_rect(doc_w: u32, doc_h: u32, r: Rect) -> Rect
{
    let x = min_u32(r.x, doc_w);
    let y = min_u32(r.y, doc_h);
    let w = min_u32(r.w, doc_w - x);
    let h = min_u32(r.h, doc_h - y);
    Rect { x, y, w, h }
}

/// Intersection of two rectangles (empty if disjoint).
pub fn intersect_rect(a: Rect, b: Rect) -> Rect {
    let ax2 = (a.x as u64) + (a.w as u64);
    let ay2 = (a.y as u64) + (a.h as u64);
    let bx2 = (b.x as u64) + (b.w as u64);
    let by2 = (b.y as u64) + (b.h as u64);
    let x1 = max_u32(a.x, b.x) as u64;
    let y1 = max_u32(a.y, b.y) as u64;
    let x2 = if ax2 < bx2 { ax2 } else { bx2 };
    let y2 = if ay2 < by2 { ay2 } else { by2 };
    if x2 <= x1 || y2 <= y1 {
        Rect::empty()
    } else {
        Rect {
            x: x1 as u32,
            y: y1 as u32,
            w: (x2 - x1) as u32,
            h: (y2 - y1) as u32,
        }
    }
}

/// Bounding union of two rectangles.
pub fn union_rect(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let ax2 = (a.x as u64) + (a.w as u64);
    let ay2 = (a.y as u64) + (a.h as u64);
    let bx2 = (b.x as u64) + (b.w as u64);
    let by2 = (b.y as u64) + (b.h as u64);
    let x1 = min_u32(a.x, b.x) as u64;
    let y1 = min_u32(a.y, b.y) as u64;
    let x2 = if ax2 > bx2 { ax2 } else { bx2 };
    let y2 = if ay2 > by2 { ay2 } else { by2 };
    let w = if x2 - x1 > 4_294_967_295u64 { 4_294_967_295u32 } else { (x2 - x1) as u32 };
    let h = if y2 - y1 > 4_294_967_295u64 { 4_294_967_295u32 } else { (y2 - y1) as u32 };
    Rect { x: x1 as u32, y: y1 as u32, w, h }
}

pub fn point_in_rect(px: u32, py: u32, r: Rect) -> bool {
    px >= r.x
        && py >= r.y
        && (px as u64) < (r.x as u64) + (r.w as u64)
        && (py as u64) < (r.y as u64) + (r.h as u64)
}

pub fn tiles_needed(dim: u32) -> u32 {
    if dim == 0 {
        0
    } else {
        ((dim - 1) / TILE_SIZE) + 1
    }
}
