// AUTO-GENERATED from crates/vector (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Pure Rattle fixed-point vector shape paths, Bezier evaluation, path operators
/// (Trim, Round Corners, Offset, ZigZag, Twist, Wiggle), and polygon/path mask rasterization.

use std::vec::Vec;
use crate::rt_core::geom::{FP_SCALE, MAX_DIM, clamp_u32};

/// Fixed-point Bezier circle kappa constant (`4*(sqrt(2)-1)/3 ≈ 0.5523`).
const KAPPA_FP: i64 = 5523;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathPoint {
    pub x: i32,
    pub y: i32,
    pub in_dx: i32,
    pub in_dy: i32,
    pub out_dx: i32,
    pub out_dy: i32,
}

#[derive(Clone, Debug)]
pub struct ShapePath {
    pub points: Vec<PathPoint>,
    pub closed: bool,
}

fn corner_pt(x: i32, y: i32) -> PathPoint {
    PathPoint { x, y, in_dx: 0, in_dy: 0, out_dx: 0, out_dy: 0 }
}

fn isqrt_u64(n: u64) -> u64 {
    if n < 2u64 {
        return n;
    }
    let mut x = n;
    let mut y = (x + 1u64) >> 1;
    while y < x {
        x = y;
        y = (x + n / x) >> 1;
    }
    x
}

fn abs_i64(v: i64) -> i64 {
    if v < 0 { 0i64 - v } else { v }
}

/// Fixed-point sine for millidegrees (`0..360000`), returning `[-10000, +10000]`.
/// Uses Bhaskara I approximation: `sin(x) ≈ 4x(180-x) / (40500 - x(180-x))` with `<0.17%` max error.
fn sin_mdeg_fp(mdeg: i32) -> i64 {
    let mut a: i64 = (mdeg as i64) % 360000i64;
    if a < 0 {
        a += 360000i64;
    }
    let mut sign: i64 = 1;
    if a >= 180000i64 {
        a -= 180000i64;
        sign = -1;
    }
    // Scale to tenths of a degree (`d` in `0..=1800`) to keep products compact and exact.
    let d: i64 = a / 100i64;
    let p: i64 = d * (1800i64 - d);
    let num: i64 = 40000i64 * p;
    let den: i64 = 4050000i64 - p;
    if den <= 0 {
        return 0;
    }
    sign * (num / den)
}

/// Fixed-point cosine for millidegrees (`0..360000`), returning `[-10000, +10000]`.
fn cos_mdeg_fp(mdeg: i32) -> i64 {
    sin_mdeg_fp(mdeg + 90000i32)
}

fn clamp_fp(t_fp: i64) -> i64 {
    if t_fp < 0 {
        0i64
    } else if t_fp > FP_SCALE {
        FP_SCALE
    } else {
        t_fp
    }
}

fn lerp_fp(a: i64, b: i64, t_fp: i64) -> i64 {
    a + ((b - a) * t_fp) / FP_SCALE
}

/// Constructs a rectangle path, optionally with rounded corners (`corner_radius > 0`).
pub fn rect_path(x: i32, y: i32, w: i32, h: i32, corner_radius: i32) -> ShapePath {
    let mut pts: Vec<PathPoint> = Vec::new();
    if w <= 0 || h <= 0 {
        return ShapePath { points: pts, closed: true };
    }
    let half_w = w / 2;
    let half_h = h / 2;
    let max_r = if half_w < half_h { half_w } else { half_h };
    let r = if corner_radius <= 0 {
        0
    } else if corner_radius > max_r {
        max_r
    } else {
        corner_radius
    };

    if r == 0 {
        pts.push(corner_pt(x, y));
        pts.push(corner_pt(x + w, y));
        pts.push(corner_pt(x + w, y + h));
        pts.push(corner_pt(x, y + h));
        return ShapePath { points: pts, closed: true };
    }

    let k = (((r as i64) * KAPPA_FP) / FP_SCALE) as i32;
    // Top-left to top-right
    pts.push(PathPoint { x: x + r, y, in_dx: 0 - k, in_dy: 0, out_dx: 0, out_dy: 0 });
    pts.push(PathPoint { x: x + w - r, y, in_dx: 0, in_dy: 0, out_dx: k, out_dy: 0 });
    // Right edge
    pts.push(PathPoint { x: x + w, y: y + r, in_dx: 0, in_dy: 0 - k, out_dx: 0, out_dy: 0 });
    pts.push(PathPoint { x: x + w, y: y + h - r, in_dx: 0, in_dy: 0, out_dx: 0, out_dy: k });
    // Bottom edge
    pts.push(PathPoint { x: x + w - r, y: y + h, in_dx: k, in_dy: 0, out_dx: 0, out_dy: 0 });
    pts.push(PathPoint { x: x + r, y: y + h, in_dx: 0, in_dy: 0, out_dx: 0 - k, out_dy: 0 });
    // Left edge
    pts.push(PathPoint { x, y: y + h - r, in_dx: 0, in_dy: k, out_dx: 0, out_dy: 0 });
    pts.push(PathPoint { x, y: y + r, in_dx: 0, in_dy: 0, out_dx: 0, out_dy: 0 - k });
    ShapePath { points: pts, closed: true }
}

/// Constructs a 4-point cubic Bezier ellipse centered at `(cx, cy)` with radii `(rx, ry)`.
pub fn ellipse_path(cx: i32, cy: i32, rx: i32, ry: i32) -> ShapePath {
    let mut pts: Vec<PathPoint> = Vec::with_capacity(4);
    let kx = (((rx as i64) * KAPPA_FP) / FP_SCALE) as i32;
    let ky = (((ry as i64) * KAPPA_FP) / FP_SCALE) as i32;
    // Top, Right, Bottom, Left (clockwise)
    pts.push(PathPoint { x: cx, y: cy - ry, in_dx: 0 - kx, in_dy: 0, out_dx: kx, out_dy: 0 });
    pts.push(PathPoint { x: cx + rx, y: cy, in_dx: 0, in_dy: 0 - ky, out_dx: 0, out_dy: ky });
    pts.push(PathPoint { x: cx, y: cy + ry, in_dx: kx, in_dy: 0, out_dx: 0 - kx, out_dy: 0 });
    pts.push(PathPoint { x: cx - rx, y: cy, in_dx: 0, in_dy: ky, out_dx: 0, out_dy: 0 - ky });
    ShapePath { points: pts, closed: true }
}

/// Constructs a regular polygon (`is_star == false`) or star (`is_star == true`).
/// `rot_mdeg` is initial rotation in millidegrees (`90000` == 90 degrees).
pub fn polystar_path(
    cx: i32,
    cy: i32,
    outer_r: i32,
    inner_r: i32,
    points: u32,
    is_star: bool,
    rot_mdeg: i32,
) -> ShapePath {
    let n = if points < 3 { 3u32 } else if points > 64 { 64u32 } else { points };
    let total = if is_star { n * 2 } else { n };
    let mut pts: Vec<PathPoint> = Vec::with_capacity(total as usize);
    let mut i: u32 = 0;
    while i < total {
        let ang = rot_mdeg - 90000i32 + (((i as i64) * 360000i64) / (total as i64)) as i32;
        let rad = if is_star && (i % 2 == 1) { inner_r } else { outer_r };
        let px = cx + (((rad as i64) * cos_mdeg_fp(ang)) / FP_SCALE) as i32;
        let py = cy + (((rad as i64) * sin_mdeg_fp(ang)) / FP_SCALE) as i32;
        pts.push(corner_pt(px, py));
        i += 1;
    }
    ShapePath { points: pts, closed: true }
}

/// Evaluates the cubic Bezier segment between `p0` and `p1` at fixed-point parameter `t_fp` in `0..=10000`
/// using overflow-safe 3-stage de Casteljau interpolation.
pub fn eval_cubic_pt(p0: PathPoint, p1: PathPoint, t_fp: i64) -> (i32, i32) {
    let t = clamp_fp(t_fp);
    let x0 = p0.x as i64;
    let y0 = p0.y as i64;
    let x1 = (p0.x as i64) + (p0.out_dx as i64);
    let y1 = (p0.y as i64) + (p0.out_dy as i64);
    let x2 = (p1.x as i64) + (p1.in_dx as i64);
    let y2 = (p1.y as i64) + (p1.in_dy as i64);
    let x3 = p1.x as i64;
    let y3 = p1.y as i64;

    let ax = lerp_fp(x0, x1, t);
    let ay = lerp_fp(y0, y1, t);
    let bx = lerp_fp(x1, x2, t);
    let by = lerp_fp(y1, y2, t);
    let cx = lerp_fp(x2, x3, t);
    let cy = lerp_fp(y2, y3, t);

    let dx = lerp_fp(ax, bx, t);
    let dy = lerp_fp(ay, by, t);
    let ex = lerp_fp(bx, cx, t);
    let ey = lerp_fp(by, cy, t);

    let fx = lerp_fp(dx, ex, t);
    let fy = lerp_fp(dy, ey, t);
    (fx as i32, fy as i32)
}

/// Flattens a `ShapePath` into a polyline using `steps_per_seg` subdivisions for curved segments.
pub fn flatten_path(path: &ShapePath, steps_per_seg: u32) -> Vec<(i32, i32)> {
    let n = path.points.len();
    let mut out: Vec<(i32, i32)> = Vec::new();
    if n == 0 {
        return out;
    }
    if n == 1 {
        let p = path.points[0];
        out.push((p.x, p.y));
        return out;
    }
    let steps = if steps_per_seg < 1 { 1u32 } else if steps_per_seg > 64 { 64u32 } else { steps_per_seg };
    let seg_count = if path.closed { n } else { n - 1 };
    let mut i: usize = 0;
    while i < seg_count {
        let p0 = path.points[i];
        let p1 = path.points[(i + 1) % n];
        out.push((p0.x, p0.y));
        let is_line = p0.out_dx == 0 && p0.out_dy == 0 && p1.in_dx == 0 && p1.in_dy == 0;
        if !is_line && steps > 1 {
            let mut s: u32 = 1;
            while s < steps {
                let t = ((s as i64) * FP_SCALE) / (steps as i64);
                out.push(eval_cubic_pt(p0, p1, t));
                s += 1;
            }
        }
        i += 1;
    }
    if !path.closed {
        let last = path.points[n - 1];
        out.push((last.x, last.y));
    }
    out
}

fn seg_dist_u64(x0: i32, y0: i32, x1: i32, y1: i32) -> u64 {
    let dx = (x1 as i64) - (x0 as i64);
    let dy = (y1 as i64) - (y0 as i64);
    isqrt_u64((dx * dx + dy * dy) as u64)
}

/// Trims a path to the arc-length range `[start_fp, end_fp]` (in `0..=10000`) shifted by `offset_fp`.
pub fn trim_path(path: &ShapePath, start_fp: i64, end_fp: i64, offset_fp: i64) -> ShapePath {
    let poly = flatten_path(path, 8);
    let n = poly.len();
    if n < 2 {
        return ShapePath { points: Vec::new(), closed: false };
    }
    let mut lo = clamp_fp(start_fp);
    let mut hi = clamp_fp(end_fp);
    if lo > hi {
        let tmp = lo;
        lo = hi;
        hi = tmp;
    }
    if hi <= lo {
        return ShapePath { points: Vec::new(), closed: false };
    }

    // Build closed polyline if path was closed
    let mut verts: Vec<(i32, i32)> = Vec::with_capacity(n + 1);
    let mut i: usize = 0;
    while i < n {
        verts.push(poly[i]);
        i += 1;
    }
    if path.closed {
        verts.push(poly[0]);
    }

    let vn = verts.len();
    let mut cum: Vec<u64> = Vec::with_capacity(vn);
    let mut total_len: u64 = 0;
    cum.push(0);
    let mut j: usize = 1;
    while j < vn {
        let a = verts[j - 1];
        let b = verts[j];
        total_len += seg_dist_u64(a.0, a.1, b.0, b.1);
        cum.push(total_len);
        j += 1;
    }
    if total_len == 0 {
        return ShapePath { points: Vec::new(), closed: false };
    }

    // Normalize offset into [0, 10000)
    let mut off = offset_fp % FP_SCALE;
    if off < 0 {
        off += FP_SCALE;
    }
    let t0_raw = lo + off;
    let t1_raw = hi + off;

    let mut out_pts: Vec<PathPoint> = Vec::new();
    // Sample trimmed sub-range(s); wrap around if closed and span crosses 10000
    let wraps = path.closed && t1_raw > FP_SCALE;
    let pass_count: u32 = if wraps { 2 } else { 1 };
    let mut pass: u32 = 0;
    while pass < pass_count {
        let seg_lo = if pass == 0 {
            if t0_raw >= FP_SCALE { t0_raw - FP_SCALE } else { t0_raw }
        } else {
            0i64
        };
        let seg_hi = if pass == 0 {
            if wraps { FP_SCALE } else if t1_raw > FP_SCALE { FP_SCALE } else { t1_raw }
        } else {
            t1_raw - FP_SCALE
        };
        if seg_hi > seg_lo {
            let d_start = (total_len * (seg_lo as u64)) / (FP_SCALE as u64);
            let d_end = (total_len * (seg_hi as u64)) / (FP_SCALE as u64);
            let mut k: usize = 0;
            while k + 1 < vn {
                let c0 = cum[k];
                let c1 = cum[k + 1];
                if c1 > d_start && c0 < d_end && c1 > c0 {
                    let a = verts[k];
                    let b = verts[k + 1];
                    let seg_l = c1 - c0;
                    if c0 <= d_start && d_start <= c1 {
                        let frac = (((d_start - c0) * (FP_SCALE as u64)) / seg_l) as i64;
                        let sx = lerp_fp(a.0 as i64, b.0 as i64, frac) as i32;
                        let sy = lerp_fp(a.1 as i64, b.1 as i64, frac) as i32;
                        out_pts.push(corner_pt(sx, sy));
                    } else if c0 > d_start {
                        out_pts.push(corner_pt(a.0, a.1));
                    }
                    if c0 <= d_end && d_end <= c1 {
                        let frac = (((d_end - c0) * (FP_SCALE as u64)) / seg_l) as i64;
                        let ex = lerp_fp(a.0 as i64, b.0 as i64, frac) as i32;
                        let ey = lerp_fp(a.1 as i64, b.1 as i64, frac) as i32;
                        out_pts.push(corner_pt(ex, ey));
                    }
                }
                k += 1;
            }
        }
        pass += 1;
    }

    ShapePath { points: out_pts, closed: false }
}

/// Rounds sharp corners of `path` by replacing each interior corner with a cubic Bezier arc of `radius`.
pub fn round_corners(path: &ShapePath, radius: i32) -> ShapePath {
    let n = path.points.len();
    if n < 3 || radius <= 0 {
        let mut copy: Vec<PathPoint> = Vec::with_capacity(n);
        let mut i: usize = 0;
        while i < n {
            copy.push(path.points[i]);
            i += 1;
        }
        return ShapePath { points: copy, closed: path.closed };
    }

    let mut out: Vec<PathPoint> = Vec::with_capacity(n * 2);
    let r64 = radius as i64;
    let mut i: usize = 0;
    while i < n {
        if !path.closed && (i == 0 || i + 1 == n) {
            out.push(path.points[i]);
            i += 1;
            continue;
        }
        let prev = path.points[(i + n - 1) % n];
        let curr = path.points[i];
        let next = path.points[(i + 1) % n];

        let v1x = (prev.x as i64) - (curr.x as i64);
        let v1y = (prev.y as i64) - (curr.y as i64);
        let v2x = (next.x as i64) - (curr.x as i64);
        let v2y = (next.y as i64) - (curr.y as i64);
        let l1 = isqrt_u64((v1x * v1x + v1y * v1y) as u64) as i64;
        let l2 = isqrt_u64((v2x * v2x + v2y * v2y) as u64) as i64;

        if l1 < 2 || l2 < 2 {
            out.push(curr);
            i += 1;
            continue;
        }
        let half1 = l1 / 2;
        let half2 = l2 / 2;
        let lim = if half1 < half2 { half1 } else { half2 };
        let d = if r64 < lim { r64 } else { lim };

        let p_in_x = (curr.x as i64) + (v1x * d) / l1;
        let p_in_y = (curr.y as i64) + (v1y * d) / l1;
        let p_out_x = (curr.x as i64) + (v2x * d) / l2;
        let p_out_y = (curr.y as i64) + (v2y * d) / l2;

        let h1x = (((curr.x as i64) - p_in_x) * KAPPA_FP) / FP_SCALE;
        let h1y = (((curr.y as i64) - p_in_y) * KAPPA_FP) / FP_SCALE;
        let h2x = (((curr.x as i64) - p_out_x) * KAPPA_FP) / FP_SCALE;
        let h2y = (((curr.y as i64) - p_out_y) * KAPPA_FP) / FP_SCALE;

        out.push(PathPoint {
            x: p_in_x as i32,
            y: p_in_y as i32,
            in_dx: 0,
            in_dy: 0,
            out_dx: h1x as i32,
            out_dy: h1y as i32,
        });
        out.push(PathPoint {
            x: p_out_x as i32,
            y: p_out_y as i32,
            in_dx: h2x as i32,
            in_dy: h2y as i32,
            out_dx: 0,
            out_dy: 0,
        });
        i += 1;
    }
    ShapePath { points: out, closed: path.closed }
}

/// Offsets (expands or contracts) every vertex of `path` along its miter-clamped outward normal by `amount`.
pub fn offset_path(path: &ShapePath, amount: i32) -> ShapePath {
    let n = path.points.len();
    let mut out: Vec<PathPoint> = Vec::with_capacity(n);
    if n < 2 || amount == 0 {
        let mut i: usize = 0;
        while i < n {
            out.push(path.points[i]);
            i += 1;
        }
        return ShapePath { points: out, closed: path.closed };
    }

    let amt = amount as i64;
    let max_shift = abs_i64(amt) * 2i64;
    let mut i: usize = 0;
    while i < n {
        let curr = path.points[i];
        let prev = if i == 0 {
            if path.closed { path.points[n - 1] } else { curr }
        } else {
            path.points[i - 1]
        };
        let next = if i + 1 == n {
            if path.closed { path.points[0] } else { curr }
        } else {
            path.points[i + 1]
        };

        // Edge 1 normal (perpendicular left of prev->curr)
        let e1x = (curr.x as i64) - (prev.x as i64);
        let e1y = (curr.y as i64) - (prev.y as i64);
        let l1 = isqrt_u64((e1x * e1x + e1y * e1y) as u64) as i64;
        let n1x = if l1 > 0 { (e1y * FP_SCALE) / l1 } else { 0 };
        let n1y = if l1 > 0 { (0i64 - e1x) * FP_SCALE / l1 } else { 0 };

        // Edge 2 normal (perpendicular left of curr->next)
        let e2x = (next.x as i64) - (curr.x as i64);
        let e2y = (next.y as i64) - (curr.y as i64);
        let l2 = isqrt_u64((e2x * e2x + e2y * e2y) as u64) as i64;
        let n2x = if l2 > 0 { (e2y * FP_SCALE) / l2 } else { 0 };
        let n2y = if l2 > 0 { (0i64 - e2x) * FP_SCALE / l2 } else { 0 };

        let bx = n1x + n2x;
        let by = n1y + n2y;
        let bl = isqrt_u64((bx * bx + by * by) as u64) as i64;

        let mut dx: i64 = 0;
        let mut dy: i64 = 0;
        if bl > 0 {
            dx = (bx * amt) / bl;
            dy = (by * amt) / bl;
            let dl = isqrt_u64((dx * dx + dy * dy) as u64) as i64;
            if dl > max_shift && dl > 0 {
                dx = (dx * max_shift) / dl;
                dy = (dy * max_shift) / dl;
            }
        }
        out.push(PathPoint {
            x: ((curr.x as i64) + dx) as i32,
            y: ((curr.y as i64) + dy) as i32,
            in_dx: curr.in_dx,
            in_dy: curr.in_dy,
            out_dx: curr.out_dx,
            out_dy: curr.out_dy,
        });
        i += 1;
    }
    ShapePath { points: out, closed: path.closed }
}

/// Applies a Zig Zag path operator displacing each segment into `ridges_per_seg` alternating peaks.
pub fn zigzag_path(path: &ShapePath, size: i32, ridges_per_seg: u32, smooth: bool) -> ShapePath {
    let n = path.points.len();
    if n < 2 || ridges_per_seg == 0 || size == 0 {
        let mut copy: Vec<PathPoint> = Vec::with_capacity(n);
        let mut i: usize = 0;
        while i < n {
            copy.push(path.points[i]);
            i += 1;
        }
        return ShapePath { points: copy, closed: path.closed };
    }

    let ridges = if ridges_per_seg > 32 { 32u32 } else { ridges_per_seg };
    let steps = ridges * 2;
    let seg_count = if path.closed { n } else { n - 1 };
    let mut out: Vec<PathPoint> = Vec::new();
    let sz = size as i64;

    let mut i: usize = 0;
    while i < seg_count {
        let p0 = path.points[i];
        let p1 = path.points[(i + 1) % n];
        let ex = (p1.x as i64) - (p0.x as i64);
        let ey = (p1.y as i64) - (p0.y as i64);
        let len = isqrt_u64((ex * ex + ey * ey) as u64) as i64;
        let nx = if len > 0 { (0i64 - ey) * FP_SCALE / len } else { 0 };
        let ny = if len > 0 { (ex * FP_SCALE) / len } else { 0 };
        let step_tx = if smooth && steps > 0 { ex / ((steps as i64) * 3i64) } else { 0 };
        let step_ty = if smooth && steps > 0 { ey / ((steps as i64) * 3i64) } else { 0 };

        let mut s: u32 = 0;
        while s < steps {
            let t = ((s as i64) * FP_SCALE) / (steps as i64);
            let base = eval_cubic_pt(p0, p1, t);
            let sign: i64 = if s % 2 == 0 { 1 } else { -1 };
            let px = (base.0 as i64) + (nx * sz * sign) / FP_SCALE;
            let py = (base.1 as i64) + (ny * sz * sign) / FP_SCALE;
            out.push(PathPoint {
                x: px as i32,
                y: py as i32,
                in_dx: (0i64 - step_tx) as i32,
                in_dy: (0i64 - step_ty) as i32,
                out_dx: step_tx as i32,
                out_dy: step_ty as i32,
            });
            s += 1;
        }
        i += 1;
    }
    if !path.closed {
        out.push(path.points[n - 1]);
    }
    ShapePath { points: out, closed: path.closed }
}

/// Twists every point and Bezier handle of `path` around `(cx, cy)` by `angle_mdeg` scaled by `dist / max_radius`.
pub fn twist_path(path: &ShapePath, angle_mdeg: i32, cx: i32, cy: i32, max_radius: i32) -> ShapePath {
    let n = path.points.len();
    let mut out: Vec<PathPoint> = Vec::with_capacity(n);
    let rad = if max_radius <= 0 { 1i64 } else { max_radius as i64 };
    let mut i: usize = 0;
    while i < n {
        let p = path.points[i];
        let dx = (p.x as i64) - (cx as i64);
        let dy = (p.y as i64) - (cy as i64);
        let dist = isqrt_u64((dx * dx + dy * dy) as u64) as i64;
        let ang = (((angle_mdeg as i64) * dist) / rad) as i32;
        let c = cos_mdeg_fp(ang);
        let s = sin_mdeg_fp(ang);

        let rx = (cx as i64) + (dx * c - dy * s) / FP_SCALE;
        let ry = (cy as i64) + (dx * s + dy * c) / FP_SCALE;
        let in_x = ((p.in_dx as i64) * c - (p.in_dy as i64) * s) / FP_SCALE;
        let in_y = ((p.in_dx as i64) * s + (p.in_dy as i64) * c) / FP_SCALE;
        let out_x = ((p.out_dx as i64) * c - (p.out_dy as i64) * s) / FP_SCALE;
        let out_y = ((p.out_dx as i64) * s + (p.out_dy as i64) * c) / FP_SCALE;

        out.push(PathPoint {
            x: rx as i32,
            y: ry as i32,
            in_dx: in_x as i32,
            in_dy: in_y as i32,
            out_dx: out_x as i32,
            out_dy: out_y as i32,
        });
        i += 1;
    }
    ShapePath { points: out, closed: path.closed }
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352du32);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68bu32);
    x ^= x >> 16;
    x
}

/// Deterministic integer PRNG wiggle path operator: subdivides each segment by `detail` and jitters within `[-size, +size]`.
pub fn wiggle_path(path: &ShapePath, size: i32, detail: u32, seed: u32) -> ShapePath {
    let n = path.points.len();
    if n < 2 || size == 0 {
        let mut copy: Vec<PathPoint> = Vec::with_capacity(n);
        let mut i: usize = 0;
        while i < n {
            copy.push(path.points[i]);
            i += 1;
        }
        return ShapePath { points: copy, closed: path.closed };
    }
    let subdiv = if detail < 1 { 1u32 } else if detail > 32 { 32u32 } else { detail };
    let span = (abs_i64(size as i64) * 2i64 + 1i64) as u32;
    let abs_sz = abs_i64(size as i64);
    let seg_count = if path.closed { n } else { n - 1 };
    let mut out: Vec<PathPoint> = Vec::new();
    let mut idx_counter: u32 = 0;

    let mut i: usize = 0;
    while i < seg_count {
        let p0 = path.points[i];
        let p1 = path.points[(i + 1) % n];
        let mut s: u32 = 0;
        while s < subdiv {
            let t = ((s as i64) * FP_SCALE) / (subdiv as i64);
            let pt = eval_cubic_pt(p0, p1, t);
            let hx = hash_u32(seed ^ idx_counter.wrapping_mul(2654435761u32));
            let hy = hash_u32(seed ^ (idx_counter + 1u32).wrapping_mul(2246822519u32));
            let jx = ((hx % span) as i64) - abs_sz;
            let jy = ((hy % span) as i64) - abs_sz;
            out.push(corner_pt(((pt.0 as i64) + jx) as i32, ((pt.1 as i64) + jy) as i32));
            idx_counter += 2;
            s += 1;
        }
        i += 1;
    }
    if !path.closed {
        let last = path.points[n - 1];
        let hx = hash_u32(seed ^ idx_counter.wrapping_mul(2654435761u32));
        let hy = hash_u32(seed ^ (idx_counter + 1u32).wrapping_mul(2246822519u32));
        let jx = ((hx % span) as i64) - abs_sz;
        let jy = ((hy % span) as i64) - abs_sz;
        out.push(corner_pt(((last.x as i64) + jx) as i32, ((last.y as i64) + jy) as i32));
    }
    ShapePath { points: out, closed: path.closed }
}

/// Exact integer even-odd ray-casting point-in-polygon test (zero floats, zero division).
pub fn point_in_polygon(px: i32, py: i32, poly: &[(i32, i32)]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let qx = px as i64;
    let qy = py as i64;
    let mut inside = false;
    let mut i: usize = 0;
    let mut j: usize = n - 1;
    while i < n {
        let xi = poly[i].0 as i64;
        let yi = poly[i].1 as i64;
        let xj = poly[j].0 as i64;
        let yj = poly[j].1 as i64;

        let straddles = (yi > qy) != (yj > qy);
        if straddles {
            let dy = yj - yi;
            let lhs = (qx - xi) * dy;
            let rhs = (xj - xi) * (qy - yi);
            let crosses = if dy > 0 { lhs < rhs } else { lhs > rhs };
            if crosses {
                inside = !inside;
            }
        }
        j = i;
        i += 1;
    }
    inside
}

/// Rasterizes a closed polygon into an 8-bit `w * h` alpha mask (`0..=255`) using 2x2 subpixel AA.
pub fn rasterize_polygon_mask(raw_w: u32, raw_h: u32, poly: &[(i32, i32)]) -> Vec<u8> {
    let w = clamp_u32(raw_w, 1, MAX_DIM);
    let h = clamp_u32(raw_h, 1, MAX_DIM);
    let total = (w as usize) * (h as usize);
    let mut mask: Vec<u8> = vec![0; total];
    if poly.len() < 3 {
        return mask;
    }

    // Build 4x-scaled polygon for 2x2 subpixel sampling at pixel offsets (+1, +3) inside [4*x, 4*x+4)
    let mut scaled: Vec<(i32, i32)> = Vec::with_capacity(poly.len());
    let mut min_x: i32 = poly[0].0;
    let mut max_x: i32 = poly[0].0;
    let mut min_y: i32 = poly[0].1;
    let mut max_y: i32 = poly[0].1;
    let mut k: usize = 0;
    while k < poly.len() {
        let vx = poly[k].0;
        let vy = poly[k].1;
        if vx < min_x { min_x = vx; }
        if vx > max_x { max_x = vx; }
        if vy < min_y { min_y = vy; }
        if vy > max_y { max_y = vy; }
        scaled.push((vx * 4, vy * 4));
        k += 1;
    }

    let x0: u32 = if min_x <= 0 { 0 } else if min_x >= (w as i32) { w } else { min_x as u32 };
    let y0: u32 = if min_y <= 0 { 0 } else if min_y >= (h as i32) { h } else { min_y as u32 };
    let x1: u32 = if max_x + 1 <= 0 { 0 } else if max_x + 1 >= (w as i32) { w } else { (max_x + 1) as u32 };
    let y1: u32 = if max_y + 1 <= 0 { 0 } else if max_y + 1 >= (h as i32) { h } else { (max_y + 1) as u32 };

    let sp = scaled.as_slice();
    let out = mask.as_mut_slice();
    let mut y = y0;
    while y < y1 {
        let sy0 = (y as i32) * 4 + 1;
        let sy1 = (y as i32) * 4 + 3;
        let row = (y as usize) * (w as usize);
        let mut x = x0;
        while x < x1 {
            let sx0 = (x as i32) * 4 + 1;
            let sx1 = (x as i32) * 4 + 3;
            let mut hits: u32 = 0;
            if point_in_polygon(sx0, sy0, sp) { hits += 1; }
            if point_in_polygon(sx1, sy0, sp) { hits += 1; }
            if point_in_polygon(sx0, sy1, sp) { hits += 1; }
            if point_in_polygon(sx1, sy1, sp) { hits += 1; }
            let alpha: u8 = match hits {
                0 => 0u8,
                1 => 64u8,
                2 => 128u8,
                3 => 191u8,
                _ => 255u8,
            };
            out[row + (x as usize)] = alpha;
            x += 1;
        }
        y += 1;
    }
    mask
}

/// Flattens a Bezier `ShapePath` and rasterizes it into an 8-bit `w * h` anti-aliased alpha mask.
pub fn rasterize_path_mask(w: u32, h: u32, path: &ShapePath) -> Vec<u8> {
    let poly = flatten_path(path, 12);
    rasterize_polygon_mask(w, h, poly.as_slice())
}
