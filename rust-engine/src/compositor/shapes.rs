//! Full Vector Shape Layer renderer supporting all 19 EffectCraft `ShapeItem` types:
//! Group (nested transforms), Rect (w/ roundness), Ellipse, Polystar (Star & Polygon),
//! Path (cubic Bezier), Fill, Stroke (caps, joins, miter, dashes), GradientFill, GradientStroke,
//! TrimPaths, Repeater (per-copy transform + start/end opacity), RoundCorners, OffsetPaths,
//! ZigZag, Twist, WigglePaths, WiggleTransform, PuckerBloat, and MergePaths.

#![forbid(unsafe_code)]

use std::f32::consts::{PI, TAU};

use rayon::prelude::*;

use crate::model::{
    BezierPath, BlendMode, FillRule, GradientKind, GradientStop, ImageF32, LineCap, LineJoin, PropValue,
    MergePathsMode, PolystarKind, RepeaterComposite, ShapeItem, ShapeTransform, TrimMultipleShapes,
    WigglePoints, ZigZagPoints,
};

use super::blend38::{blend_pixel_f32, composite_image_blend};
use super::masks::{flatten_bezier_path, rasterize_polygons_ssaa_roi};
use super::styles::eval_gradient_stops;

/// 2D affine matrix `[a, b, c, d, tx, ty]` mapping `(x, y)` -> `(a*x + c*y + tx, b*x + d*y + ty)`.
#[derive(Clone, Copy, Debug)]
pub struct Mat2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Mat2D {
    fn default() -> Self {
        Self::identity()
    }
}

impl Mat2D {
    pub const fn identity() -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 }
    }

    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx, ty }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, tx: 0.0, ty: 0.0 }
    }

    pub fn rotate(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
    }

    pub fn skew(skew_deg: f32, axis_deg: f32) -> Self {
        if skew_deg.abs() < 1e-5 {
            return Self::identity();
        }
        let axis = axis_deg.to_radians();
        let sk = skew_deg.to_radians().tan();
        let r_neg = Self::rotate(-axis);
        let sh = Self { a: 1.0, b: 0.0, c: -sk, d: 1.0, tx: 0.0, ty: 0.0 };
        let r_pos = Self::rotate(axis);
        r_pos.mul(sh).mul(r_neg)
    }

    pub fn mul(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    #[inline]
    pub fn transform_point(self, p: [f32; 2]) -> [f32; 2] {
        [self.a * p[0] + self.c * p[1] + self.tx, self.b * p[0] + self.d * p[1] + self.ty]
    }

    pub fn from_shape_transform(tr: &ShapeTransform, time: f64) -> (Self, f32) {
        let anc = tr.anchor_point.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
        let pos = tr.position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
        let sc = tr.scale.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
        let rot = tr.rotation.eval_at(time).as_f64().unwrap_or(0.0) as f32;
        let sk = tr.skew.eval_at(time).as_f64().unwrap_or(0.0) as f32;
        let sk_ax = tr.skew_axis.eval_at(time).as_f64().unwrap_or(0.0) as f32;
        let op = (tr.opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;

        let m = Self::translate(pos[0] as f32, pos[1] as f32)
            .mul(Self::rotate(rot.to_radians()))
            .mul(Self::skew(sk, sk_ax))
            .mul(Self::scale(sc[0] as f32 * 0.01, sc[1] as f32 * 0.01))
            .mul(Self::translate(-anc[0] as f32, -anc[1] as f32));
        (m, op)
    }

    /// Evaluates the `copy_idx`-th repeater transform (`copy_idx` can be fractional with `offset`).
    pub fn from_repeater_copy(tr: &ShapeTransform, copy_idx: f32, time: f64) -> Self {
        let anc = tr.anchor_point.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
        let pos = tr.position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
        let sc = tr.scale.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
        let rot = tr.rotation.eval_at(time).as_f64().unwrap_or(0.0) as f32;
        let sx = (sc[0] as f32 * 0.01).powf(copy_idx);
        let sy = (sc[1] as f32 * 0.01).powf(copy_idx);

        Self::translate(pos[0] as f32 * copy_idx, pos[1] as f32 * copy_idx)
            .mul(Self::translate(anc[0] as f32, anc[1] as f32))
            .mul(Self::rotate((rot * copy_idx).to_radians()))
            .mul(Self::scale(sx, sy))
            .mul(Self::translate(-anc[0] as f32, -anc[1] as f32))
    }

    fn avg_scale(self) -> f32 {
        let sx = (self.a * self.a + self.b * self.b).sqrt();
        let sy = (self.c * self.c + self.d * self.d).sqrt();
        0.5 * (sx + sy)
    }
}

/// Flattened vector subpath in group-local coordinates.
#[derive(Clone, Debug)]
struct PolyPath {
    pts: Vec<[f32; 2]>,
    closed: bool,
}

impl PolyPath {
    fn transformed(&self, m: Mat2D) -> Self {
        Self {
            pts: self.pts.iter().map(|&p| m.transform_point(p)).collect(),
            closed: self.closed,
        }
    }
}

/// Renders all shape items of a Shape Layer into an `ImageF32` of `(width x height)`.
/// `origin_offset` places shape coordinate `(0, 0)` at that pixel position in the output image.
pub fn render_shape_layer(
    items: &[ShapeItem],
    width: u32,
    height: u32,
    time: f64,
    origin_offset: [f32; 2],
) -> ImageF32 {
    render_shape_layer_scaled(items, width, height, time, origin_offset, 1.0)
}

/// Renders all shape items into `(width x height)` with an additional root uniform `scale`
/// (used for native Half/Third/Quarter reduced-resolution preview evaluation).
pub fn render_shape_layer_scaled(
    items: &[ShapeItem],
    width: u32,
    height: u32,
    time: f64,
    origin_offset: [f32; 2],
    scale: f32,
) -> ImageF32 {
    let mut out = ImageF32::new(width, height);
    if width == 0 || height == 0 || items.is_empty() {
        return out;
    }
    let root_xf = if (scale - 1.0).abs() <= 1e-4 {
        Mat2D::translate(origin_offset[0], origin_offset[1])
    } else {
        Mat2D::translate(origin_offset[0], origin_offset[1]).mul(Mat2D::scale(scale, scale))
    };
    render_shape_list(items, root_xf, 1.0, time, &mut out);
    out
}

/// Renders a shape layer into a tightly cropped `ImageF32` clipped to `(max_width x max_height)`,
/// returning `(image, adjusted_origin_offset)` with identical world coordinates and far less memory.
pub fn render_shape_layer_tight(
    items: &[ShapeItem],
    max_width: u32,
    max_height: u32,
    time: f64,
    origin_offset: [f32; 2],
    scale: f32,
) -> (ImageF32, [f32; 2]) {
    render_shape_layer_tight_padded(items, max_width, max_height, time, origin_offset, scale, 0.0)
}

/// Like [`render_shape_layer_tight`] with `extra_pad` transparent pixels around the shape bounds
/// so subsequent spatial effects (such as Gaussian blur) expand without clipping.
pub fn render_shape_layer_tight_padded(
    items: &[ShapeItem],
    max_width: u32,
    max_height: u32,
    time: f64,
    origin_offset: [f32; 2],
    scale: f32,
    extra_pad: f32,
) -> (ImageF32, [f32; 2]) {
    if max_width == 0 || max_height == 0 || items.is_empty() {
        return (ImageF32::new(0, 0), origin_offset);
    }
    let root_xf = if (scale - 1.0).abs() <= 1e-4 {
        Mat2D::translate(origin_offset[0], origin_offset[1])
    } else {
        Mat2D::translate(origin_offset[0], origin_offset[1]).mul(Mat2D::scale(scale, scale))
    };
    let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut max_pad: f32 = 2.0;
    if !estimate_shape_list_bounds(items, root_xf, time, &mut bounds, &mut max_pad) {
        return (render_shape_layer_scaled(items, max_width, max_height, time, origin_offset, scale), origin_offset);
    }
    let extra = if extra_pad.is_finite() { extra_pad.max(0.0) } else { 0.0 };
    let pad = max_pad + extra + 2.0;
    let Some((bx0, by0, bw, bh)) = compute_tight_shape_box(bounds, pad, max_width, max_height) else {
        return (ImageF32::new(0, 0), origin_offset);
    };
    let shifted_origin = [origin_offset[0] - bx0 as f32, origin_offset[1] - by0 as f32];
    if !shifted_origin[0].is_finite() || !shifted_origin[1].is_finite() {
        return (ImageF32::new(0, 0), origin_offset);
    }
    let out = render_shape_layer_scaled(items, bw, bh, time, shifted_origin, scale);
    (out, shifted_origin)
}

const MAX_TIGHT_SHAPE_PIXELS: u64 = 64_000_000;

fn compute_tight_shape_box(
    bounds: [f32; 4],
    pad: f32,
    max_width: u32,
    max_height: u32,
) -> Option<(i64, i64, u32, u32)> {
    if !bounds.iter().all(|v| v.is_finite()) || !pad.is_finite() {
        return None;
    }
    let pad = f64::from(pad.max(0.0));
    let f_bx0 = (f64::from(bounds[0]) - pad).floor();
    let f_by0 = (f64::from(bounds[1]) - pad).floor();
    let f_bx1 = (f64::from(bounds[2]) + pad).ceil();
    let f_by1 = (f64::from(bounds[3]) + pad).ceil();
    if !f_bx0.is_finite() || !f_by0.is_finite() || !f_bx1.is_finite() || !f_by1.is_finite() {
        return None;
    }
    let bx0 = f_bx0 as i64;
    let by0 = f_by0 as i64;
    let bx1 = f_bx1 as i64;
    let by1 = f_by1 as i64;
    let raw_w = bx1.saturating_sub(bx0);
    let raw_h = by1.saturating_sub(by0);
    if raw_w <= 0 || raw_h <= 0 {
        return None;
    }
    let max_dim = i64::from(max_width.max(max_height).saturating_mul(4).clamp(4096, 16384));
    let mut bw = raw_w.clamp(0, max_dim) as u32;
    let mut bh = raw_h.clamp(0, max_dim) as u32;
    if bw == 0 || bh == 0 {
        return None;
    }
    let area = u64::from(bw).saturating_mul(u64::from(bh));
    if area > MAX_TIGHT_SHAPE_PIXELS {
        let ratio = (MAX_TIGHT_SHAPE_PIXELS as f64 / area as f64).sqrt();
        bw = ((f64::from(bw) * ratio).floor() as u32).max(1);
        bh = ((f64::from(bh) * ratio).floor() as u32).max(1);
        while u64::from(bw).saturating_mul(u64::from(bh)) > MAX_TIGHT_SHAPE_PIXELS {
            if bw >= bh && bw > 1 {
                bw -= 1;
            } else if bh > 1 {
                bh -= 1;
            } else {
                break;
            }
        }
    }
    Some((bx0, by0, bw, bh))
}

fn include_pt(bounds: &mut [f32; 4], p: [f32; 2]) {
    bounds[0] = bounds[0].min(p[0]);
    bounds[1] = bounds[1].min(p[1]);
    bounds[2] = bounds[2].max(p[0]);
    bounds[3] = bounds[3].max(p[1]);
}

fn include_rect(bounds: &mut [f32; 4], xf: Mat2D, cx: f32, cy: f32, hw: f32, hh: f32) {
    include_pt(bounds, xf.transform_point([cx - hw, cy - hh]));
    include_pt(bounds, xf.transform_point([cx + hw, cy - hh]));
    include_pt(bounds, xf.transform_point([cx + hw, cy + hh]));
    include_pt(bounds, xf.transform_point([cx - hw, cy + hh]));
}

/// Returns `false` when an unbounded procedural modifier requires full-canvas evaluation.
fn estimate_shape_list_bounds(
    items: &[ShapeItem],
    parent_xf: Mat2D,
    time: f64,
    bounds: &mut [f32; 4],
    max_pad: &mut f32,
) -> bool {
    let xf_scale = parent_xf.avg_scale().max(1e-3);
    for item in items {
        if !item.enabled() {
            continue;
        }
        match item {
            ShapeItem::Repeater { .. }
            | ShapeItem::WiggleTransform { .. }
            | ShapeItem::WigglePaths { .. }
            | ShapeItem::Twist { .. }
            | ShapeItem::ZigZag { .. }
            | ShapeItem::PuckerBloat { .. }
            | ShapeItem::OffsetPaths { .. } => return false,
            ShapeItem::Group { items: g_items, transform, .. } => {
                let (g_mat, _) = Mat2D::from_shape_transform(transform, time);
                if !estimate_shape_list_bounds(g_items, parent_xf.mul(g_mat), time, bounds, max_pad) {
                    return false;
                }
            }
            ShapeItem::Rect { size, position, .. } => {
                let sz = size.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
                let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                include_rect(bounds, parent_xf, pos[0] as f32, pos[1] as f32, sz[0].abs() as f32 * 0.5, sz[1].abs() as f32 * 0.5);
            }
            ShapeItem::Ellipse { size, position, .. } => {
                let sz = size.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
                let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                include_rect(bounds, parent_xf, pos[0] as f32, pos[1] as f32, sz[0].abs() as f32 * 0.5, sz[1].abs() as f32 * 0.5);
            }
            ShapeItem::Polystar { position, outer_radius, inner_radius, .. } => {
                let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                let r = (outer_radius.eval_at(time).as_f64().unwrap_or(100.0).abs())
                    .max(inner_radius.eval_at(time).as_f64().unwrap_or(50.0).abs()) as f32;
                include_rect(bounds, parent_xf, pos[0] as f32, pos[1] as f32, r, r);
            }
            ShapeItem::Path { path, .. } => {
                if let PropValue::Path(bp) = path.eval_at(time) {
                    for v in &bp.vertices {
                        let p = [v.pos[0] as f32, v.pos[1] as f32];
                        let p_in = [(v.pos[0] + v.in_tangent[0]) as f32, (v.pos[1] + v.in_tangent[1]) as f32];
                        let p_out = [(v.pos[0] + v.out_tangent[0]) as f32, (v.pos[1] + v.out_tangent[1]) as f32];
                        include_pt(bounds, parent_xf.transform_point(p));
                        include_pt(bounds, parent_xf.transform_point(p_in));
                        include_pt(bounds, parent_xf.transform_point(p_out));
                    }
                }
            }
            ShapeItem::Stroke { width, miter_limit, .. }
            | ShapeItem::GradientStroke { width, miter_limit, .. } => {
                let sw = (width.eval_at(time).as_f64().unwrap_or(2.0).max(0.0) as f32) * xf_scale;
                let ml = miter_limit.eval_at(time).as_f64().unwrap_or(4.0).clamp(1.0, 10.0) as f32;
                *max_pad = max_pad.max(sw * ml * 0.5 + 2.0);
            }
            ShapeItem::Fill { .. }
            | ShapeItem::GradientFill { .. }
            | ShapeItem::TrimPaths { .. }
            | ShapeItem::RoundCorners { .. }
            | ShapeItem::MergePaths { .. } => {}
        }
    }
    true
}

/// Evaluates a list of shape items (such as a Group's contents or top-level layer contents).
///
/// In AE / EffectCraft shape stacks:
/// - Path generators (`Rect`, `Ellipse`, `Polystar`, `Path`) accumulate into the active path list.
/// - Path modifiers (`TrimPaths`, `RoundCorners`, `OffsetPaths`, `ZigZag`, `Twist`, `WigglePaths`,
///   `PuckerBloat`, `MergePaths`) modify all accumulated paths above them.
/// - Paint operations (`Fill`, `Stroke`, `GradientFill`, `GradientStroke`) paint the accumulated paths
///   (bottom-to-top in AE stack order, so items earlier in the list appear on top of later paints;
///   we paint in reverse paint order or composite paints cleanly).
/// - `Repeater` and `WiggleTransform` duplicate/transform the rendered contents (and/or paths) of the group!
fn render_shape_list(
    items: &[ShapeItem],
    parent_xf: Mat2D,
    parent_opacity: f32,
    time: f64,
    canvas: &mut ImageF32,
) {
    if parent_opacity <= 1e-5 {
        return;
    }

    // Check if this list contains any Repeater or WiggleTransform modifiers that act on the whole group.
    let mut repeater_indices = Vec::new();
    let mut wiggle_xfs = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        if !item.enabled() {
            continue;
        }
        match item {
            ShapeItem::Repeater { .. } => repeater_indices.push(idx),
            ShapeItem::WiggleTransform { .. } => wiggle_xfs.push(idx),
            _ => {}
        }
    }

    // Apply WiggleTransform modifiers to parent_xf if present.
    let mut eff_xf = parent_xf;
    let eff_op = parent_opacity;
    for &wi in &wiggle_xfs {
        if let ShapeItem::WiggleTransform {
            wiggles_per_second,
            temporal_phase,
            spatial_phase,
            lock_dimensions,
            random_seed,
            transform,
            ..
        } = &items[wi]
        {
            let wps = wiggles_per_second.eval_at(time).as_f64().unwrap_or(2.0);
            let t_phase = temporal_phase.eval_at(time).as_f64().unwrap_or(0.0);
            let s_phase = spatial_phase.eval_at(time).as_f64().unwrap_or(0.0);
            let seed = random_seed.eval_at(time).as_f64().unwrap_or(1.0) as u32;
            let phase = time * wps + t_phase / 360.0 + s_phase / 360.0;
            let wx = smooth_noise_1d(phase, seed.wrapping_add(1)) as f32;
            let wy = if *lock_dimensions { wx } else { smooth_noise_1d(phase, seed.wrapping_add(7)) as f32 };
            let wr = smooth_noise_1d(phase, seed.wrapping_add(19)) as f32;
            let ws = smooth_noise_1d(phase, seed.wrapping_add(31)) as f32;

            let pos = transform.position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
            let sc = transform.scale.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
            let rot = transform.rotation.eval_at(time).as_f64().unwrap_or(0.0) as f32;
            let anc = transform.anchor_point.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
            let sx = 1.0 + (sc[0] as f32 * 0.01 - 1.0) * ws;
            let sy = 1.0 + (sc[1] as f32 * 0.01 - 1.0) * if *lock_dimensions { ws } else { wy };

            let wmat = Mat2D::translate(pos[0] as f32 * wx, pos[1] as f32 * wy)
                .mul(Mat2D::translate(anc[0] as f32, anc[1] as f32))
                .mul(Mat2D::rotate((rot * wr).to_radians()))
                .mul(Mat2D::scale(sx, sy))
                .mul(Mat2D::translate(-anc[0] as f32, -anc[1] as f32));
            eff_xf = eff_xf.mul(wmat);
        }
    }

    // If there is a Repeater, invoke the non-repeater prefix for each copy!
    if let Some(&rep_idx) = repeater_indices.first() {
        if let ShapeItem::Repeater {
            copies,
            offset,
            composite,
            transform,
            start_opacity,
            end_opacity,
            ..
        } = &items[rep_idx]
        {
            let count = (copies.eval_at(time).as_f64().unwrap_or(3.0).round() as i32).clamp(0, 256) as usize;
            let off = offset.eval_at(time).as_f64().unwrap_or(0.0) as f32;
            let start_op = (start_opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;
            let end_op = (end_opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;

            // Build slice without the repeater so recursion terminates cleanly.
            let mut sub_items: Vec<ShapeItem> = items[..rep_idx].to_vec();
            sub_items.extend_from_slice(&items[rep_idx + 1..]);

            let indices: Vec<usize> = match composite {
                RepeaterComposite::Below => (0..count).rev().collect(),
                RepeaterComposite::Above => (0..count).collect(),
            };
            for ci in indices {
                let frac = if count <= 1 { 0.0 } else { ci as f32 / (count - 1) as f32 };
                let copy_op = eff_op * (start_op + (end_op - start_op) * frac);
                let copy_xf = eff_xf.mul(Mat2D::from_repeater_copy(transform, ci as f32 + off, time));
                render_shape_list(&sub_items, copy_xf, copy_op, time, canvas);
            }
            return;
        }
    }

    // Standard evaluation pass:
    // 1. Collect all path generators & apply path modifiers in sequence, plus collect nested groups & paints.
    let mut paths: Vec<PolyPath> = Vec::new();
    let mut merge_mode: Option<MergePathsMode> = None;
    let mut paints: Vec<&ShapeItem> = Vec::new();
    let mut groups: Vec<&ShapeItem> = Vec::new();

    for item in items {
        if !item.enabled() {
            continue;
        }
        match item {
            ShapeItem::Group { .. } => groups.push(item),
            ShapeItem::Rect { size, position, roundness, reversed, .. } => {
                let sz = size.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
                let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                let rad = roundness.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let mut p = build_rect_poly(pos[0] as f32, pos[1] as f32, sz[0] as f32, sz[1] as f32, rad);
                if *reversed {
                    p.pts.reverse();
                }
                paths.push(p);
            }
            ShapeItem::Ellipse { size, position, reversed, .. } => {
                let sz = size.eval_at(time).as_vec2().unwrap_or([100.0, 100.0]);
                let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                let mut p = build_ellipse_poly(pos[0] as f32, pos[1] as f32, sz[0] as f32 * 0.5, sz[1] as f32 * 0.5);
                if *reversed {
                    p.pts.reverse();
                }
                paths.push(p);
            }
            ShapeItem::Polystar {
                kind,
                points,
                position,
                rotation,
                inner_radius,
                outer_radius,
                inner_roundness,
                outer_roundness,
                reversed,
                ..
            } => {
                let n_pts = points.eval_at(time).as_f64().unwrap_or(5.0).max(3.0) as f32;
                let pos = position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                let rot = rotation.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let ir = inner_radius.eval_at(time).as_f64().unwrap_or(50.0) as f32;
                let or = outer_radius.eval_at(time).as_f64().unwrap_or(100.0) as f32;
                let i_rnd = inner_roundness.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let o_rnd = outer_roundness.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let mut p = build_polystar_poly(*kind, n_pts, [pos[0] as f32, pos[1] as f32], rot, ir, or, i_rnd, o_rnd);
                if *reversed {
                    p.pts.reverse();
                }
                paths.push(p);
            }
            ShapeItem::Path { path, reversed, .. } => {
                if let Some(bp) = path.eval_at(time).as_path() {
                    let mut pts = flatten_bezier_path(bp, 0.4);
                    if *reversed {
                        pts.reverse();
                    }
                    paths.push(PolyPath { pts, closed: bp.closed });
                }
            }
            // Path Modifiers
            ShapeItem::TrimPaths { start, end, offset, mode, .. } => {
                let s = start.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let e = end.eval_at(time).as_f64().unwrap_or(100.0) as f32;
                let o = offset.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                paths = apply_trim_paths(&paths, s, e, o, *mode);
            }
            ShapeItem::RoundCorners { radius, .. } => {
                let r = radius.eval_at(time).as_f64().unwrap_or(0.0).max(0.0) as f32;
                if r > 0.05 {
                    paths = paths.into_iter().map(|p| apply_round_corners(&p, r)).collect();
                }
            }
            ShapeItem::OffsetPaths { amount, line_join, miter_limit, copies, copy_offset, .. } => {
                let amt = amount.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let ml = miter_limit.eval_at(time).as_f64().unwrap_or(4.0) as f32;
                let n_copies = (copies.eval_at(time).as_f64().unwrap_or(1.0).round() as i32).clamp(1, 32) as usize;
                let c_off = copy_offset.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                if amt.abs() > 0.05 || n_copies > 1 {
                    let mut out_paths = Vec::with_capacity(paths.len() * n_copies);
                    for p in &paths {
                        for ci in 0..n_copies {
                            let d = amt * (ci as f32 + 1.0 + c_off);
                            out_paths.push(apply_offset_path(p, d, *line_join, ml));
                        }
                    }
                    paths = out_paths;
                }
            }
            ShapeItem::ZigZag { size, ridges_per_segment, points, .. } => {
                let sz = size.eval_at(time).as_f64().unwrap_or(10.0) as f32;
                let rps = ridges_per_segment.eval_at(time).as_f64().unwrap_or(5.0).max(1.0) as f32;
                if sz.abs() > 0.01 {
                    paths = paths.into_iter().map(|p| apply_zigzag(&p, sz, rps, *points)).collect();
                }
            }
            ShapeItem::Twist { angle, center, .. } => {
                let ang = angle.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                let ctr = center.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                if ang.abs() > 0.01 {
                    paths = paths
                        .into_iter()
                        .map(|p| apply_twist(&p, ang, [ctr[0] as f32, ctr[1] as f32]))
                        .collect();
                }
            }
            ShapeItem::WigglePaths {
                size,
                detail,
                points,
                wiggles_per_second,
                correlation,
                temporal_phase,
                spatial_phase,
                random_seed,
                ..
            } => {
                let sz = size.eval_at(time).as_f64().unwrap_or(10.0) as f32;
                let det = detail.eval_at(time).as_f64().unwrap_or(10.0).max(1.0) as f32;
                let wps = wiggles_per_second.eval_at(time).as_f64().unwrap_or(2.0);
                let corr = (correlation.eval_at(time).as_f64().unwrap_or(50.0) * 0.01).clamp(0.0, 1.0) as f32;
                let tp = temporal_phase.eval_at(time).as_f64().unwrap_or(0.0);
                let sp = spatial_phase.eval_at(time).as_f64().unwrap_or(0.0);
                let seed = random_seed.eval_at(time).as_f64().unwrap_or(1.0) as u32;
                if sz.abs() > 0.01 {
                    paths = paths
                        .into_iter()
                        .map(|p| apply_wiggle_path(&p, sz, det, *points, time * wps + tp / 360.0, sp as f32, corr, seed))
                        .collect();
                }
            }
            ShapeItem::PuckerBloat { amount, .. } => {
                let amt = amount.eval_at(time).as_f64().unwrap_or(0.0) as f32;
                if amt.abs() > 0.01 {
                    paths = paths.into_iter().map(|p| apply_pucker_bloat(&p, amt)).collect();
                }
            }
            ShapeItem::MergePaths { mode, .. } => {
                merge_mode = Some(*mode);
            }
            // Paints
            ShapeItem::Fill { .. }
            | ShapeItem::Stroke { .. }
            | ShapeItem::GradientFill { .. }
            | ShapeItem::GradientStroke { .. } => paints.push(item),
            ShapeItem::Repeater { .. } | ShapeItem::WiggleTransform { .. } => {}
        }
    }

    // Render nested Groups in reverse stack order (later items in AE list are behind earlier items).
    for g in groups.into_iter().rev() {
        if let ShapeItem::Group { blend_mode, items: g_items, transform, .. } = g {
            let (g_mat, g_op) = Mat2D::from_shape_transform(transform, time);
            let combined_xf = eff_xf.mul(g_mat);
            if *blend_mode == BlendMode::Normal {
                render_shape_list(g_items, combined_xf, eff_op * g_op, time, canvas);
            } else {
                let mut tmp = ImageF32::new(canvas.width, canvas.height);
                render_shape_list(g_items, combined_xf, eff_op * g_op, time, &mut tmp);
                composite_image_blend(canvas, &tmp, *blend_mode, 1.0, 201);
            }
        }
    }

    if paths.is_empty() || paints.is_empty() {
        return;
    }

    let world_paths: Vec<PolyPath> = paths.iter().map(|p| p.transformed(eff_xf)).collect();
    let xf_scale = eff_xf.avg_scale().max(1e-3);

    // Paint in reverse AE order so earlier paint items sit on top of later paint items.
    for paint in paints.into_iter().rev() {
        match paint {
            ShapeItem::Fill { blend_mode, color, opacity, fill_rule, .. } => {
                let col = color.eval_at(time).as_color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32 * eff_op;
                if op <= 1e-5 {
                    continue;
                }
                let (rx0, ry0, rw, rh, cov) =
                    rasterize_merged_paths_roi(&world_paths, canvas.width, canvas.height, *fill_rule, merge_mode);
                if rw > 0 && rh > 0 {
                    composite_solid_coverage_roi(
                        canvas,
                        rx0,
                        ry0,
                        rw,
                        rh,
                        &cov,
                        [col[0] as f32, col[1] as f32, col[2] as f32, col[3] as f32],
                        *blend_mode,
                        op,
                    );
                }
            }
            ShapeItem::GradientFill {
                blend_mode,
                kind,
                start_point,
                end_point,
                highlight_length,
                highlight_angle,
                stops,
                opacity,
                fill_rule,
                ..
            } => {
                let sp = eff_xf.transform_point(to_f32_2(start_point.eval_at(time).as_vec2().unwrap_or([-100.0, 0.0])));
                let ep = eff_xf.transform_point(to_f32_2(end_point.eval_at(time).as_vec2().unwrap_or([100.0, 0.0])));
                let hl_len = (highlight_length.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(-0.99, 0.99) as f32;
                let hl_ang = (highlight_angle.eval_at(time).as_f64().unwrap_or(0.0) as f32).to_radians();
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32 * eff_op;
                if op <= 1e-5 {
                    continue;
                }
                let (rx0, ry0, rw, rh, cov) =
                    rasterize_merged_paths_roi(&world_paths, canvas.width, canvas.height, *fill_rule, merge_mode);
                if rw > 0 && rh > 0 {
                    composite_gradient_coverage_roi(
                        canvas, rx0, ry0, rw, rh, &cov, *kind, sp, ep, hl_len, hl_ang, stops, *blend_mode, op,
                    );
                }
            }
            ShapeItem::Stroke {
                blend_mode,
                color,
                opacity,
                width,
                line_cap,
                line_join,
                miter_limit,
                dashes,
                dash_offset,
                ..
            } => {
                let col = color.eval_at(time).as_color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32 * eff_op;
                let sw = (width.eval_at(time).as_f64().unwrap_or(2.0).max(0.0) as f32) * xf_scale;
                if sw <= 0.05 || op <= 1e-5 {
                    continue;
                }
                let ml = miter_limit.eval_at(time).as_f64().unwrap_or(4.0).max(1.0) as f32;
                let dash_lens: Vec<f32> = dashes
                    .iter()
                    .filter_map(|p| p.eval_at(time).as_f64().map(|v| (v as f32 * xf_scale).max(0.0)))
                    .filter(|&v| v > 0.05)
                    .collect();
                let d_off = dash_offset.eval_at(time).as_f64().unwrap_or(0.0) as f32 * xf_scale;

                let stroke_polys = expand_strokes(&world_paths, sw, *line_cap, *line_join, ml, &dash_lens, d_off);
                let (rx0, ry0, rw, rh, cov) =
                    rasterize_polygons_ssaa_roi(&stroke_polys, canvas.width, canvas.height, FillRule::NonZero);
                if rw > 0 && rh > 0 {
                    composite_solid_coverage_roi(
                        canvas,
                        rx0,
                        ry0,
                        rw,
                        rh,
                        &cov,
                        [col[0] as f32, col[1] as f32, col[2] as f32, col[3] as f32],
                        *blend_mode,
                        op,
                    );
                }
            }
            ShapeItem::GradientStroke {
                blend_mode,
                kind,
                start_point,
                end_point,
                highlight_length,
                highlight_angle,
                stops,
                opacity,
                width,
                line_cap,
                line_join,
                miter_limit,
                dashes,
                dash_offset,
                ..
            } => {
                let sp = eff_xf.transform_point(to_f32_2(start_point.eval_at(time).as_vec2().unwrap_or([-100.0, 0.0])));
                let ep = eff_xf.transform_point(to_f32_2(end_point.eval_at(time).as_vec2().unwrap_or([100.0, 0.0])));
                let hl_len = (highlight_length.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(-0.99, 0.99) as f32;
                let hl_ang = (highlight_angle.eval_at(time).as_f64().unwrap_or(0.0) as f32).to_radians();
                let op = (opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32 * eff_op;
                let sw = (width.eval_at(time).as_f64().unwrap_or(2.0).max(0.0) as f32) * xf_scale;
                if sw <= 0.05 || op <= 1e-5 {
                    continue;
                }
                let ml = miter_limit.eval_at(time).as_f64().unwrap_or(4.0).max(1.0) as f32;
                let dash_lens: Vec<f32> = dashes
                    .iter()
                    .filter_map(|p| p.eval_at(time).as_f64().map(|v| (v as f32 * xf_scale).max(0.0)))
                    .filter(|&v| v > 0.05)
                    .collect();
                let d_off = dash_offset.eval_at(time).as_f64().unwrap_or(0.0) as f32 * xf_scale;

                let stroke_polys = expand_strokes(&world_paths, sw, *line_cap, *line_join, ml, &dash_lens, d_off);
                let (rx0, ry0, rw, rh, cov) =
                    rasterize_polygons_ssaa_roi(&stroke_polys, canvas.width, canvas.height, FillRule::NonZero);
                if rw > 0 && rh > 0 {
                    composite_gradient_coverage_roi(
                        canvas, rx0, ry0, rw, rh, &cov, *kind, sp, ep, hl_len, hl_ang, stops, *blend_mode, op,
                    );
                }
            }
            _ => {}
        }
    }
}

#[inline]
fn to_f32_2(v: [f64; 2]) -> [f32; 2] {
    [v[0] as f32, v[1] as f32]
}

fn rasterize_merged_paths_roi(
    paths: &[PolyPath],
    width: u32,
    height: u32,
    fill_rule: FillRule,
    merge: Option<MergePathsMode>,
) -> (usize, usize, usize, usize, Vec<f32>) {
    let polys: Vec<Vec<[f32; 2]>> = paths.iter().map(|p| p.pts.clone()).collect();
    let Some(mode) = merge else {
        return rasterize_polygons_ssaa_roi(&polys, width, height, fill_rule);
    };
    if mode == MergePathsMode::Merge || polys.len() <= 1 {
        return rasterize_polygons_ssaa_roi(&polys, width, height, fill_rule);
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for poly in &polys {
        for p in poly {
            min_x = min_x.min(p[0]);
            max_x = max_x.max(p[0]);
            min_y = min_y.min(p[1]);
            max_y = max_y.max(p[1]);
        }
    }
    if !min_x.is_finite() {
        return (0, 0, 0, 0, Vec::new());
    }
    let rx0 = (min_x.floor() as i32).clamp(0, width as i32) as usize;
    let rx1 = (max_x.ceil() as i32 + 1).clamp(0, width as i32) as usize;
    let ry0 = (min_y.floor() as i32).clamp(0, height as i32) as usize;
    let ry1 = (max_y.ceil() as i32 + 1).clamp(0, height as i32) as usize;
    if rx0 >= rx1 || ry0 >= ry1 {
        return (0, 0, 0, 0, Vec::new());
    }
    let rw = rx1 - rx0;
    let rh = ry1 - ry0;
    let mut acc = vec![0.0_f32; rw * rh];
    let (p0x, p0y, p0w, p0h, p0c) = rasterize_polygons_ssaa_roi(&[polys[0].clone()], width, height, fill_rule);
    for ly in 0..p0h {
        let dst = (p0y + ly - ry0) * rw + (p0x - rx0);
        acc[dst..dst + p0w].copy_from_slice(&p0c[ly * p0w..(ly + 1) * p0w]);
    }
    for poly in &polys[1..] {
        let (cx0, cy0, cw, ch, cur) = rasterize_polygons_ssaa_roi(&[poly.clone()], width, height, fill_rule);
        match mode {
            MergePathsMode::Merge | MergePathsMode::Add => {
                for ly in 0..ch {
                    let dst_off = (cy0 + ly - ry0) * rw + (cx0 - rx0);
                    let src_off = ly * cw;
                    for lx in 0..cw {
                        let d = acc[dst_off + lx];
                        let s = cur[src_off + lx];
                        acc[dst_off + lx] = (d + s - d * s).clamp(0.0, 1.0);
                    }
                }
            }
            MergePathsMode::Subtract => {
                for ly in 0..ch {
                    let dst_off = (cy0 + ly - ry0) * rw + (cx0 - rx0);
                    let src_off = ly * cw;
                    for lx in 0..cw {
                        acc[dst_off + lx] = (acc[dst_off + lx] * (1.0 - cur[src_off + lx])).clamp(0.0, 1.0);
                    }
                }
            }
            MergePathsMode::Intersect => {
                let mut next = vec![0.0_f32; rw * rh];
                for ly in 0..ch {
                    let dst_off = (cy0 + ly - ry0) * rw + (cx0 - rx0);
                    let src_off = ly * cw;
                    for lx in 0..cw {
                        next[dst_off + lx] = (acc[dst_off + lx] * cur[src_off + lx]).clamp(0.0, 1.0);
                    }
                }
                acc = next;
            }
            MergePathsMode::ExcludeIntersections => {
                for ly in 0..ch {
                    let dst_off = (cy0 + ly - ry0) * rw + (cx0 - rx0);
                    let src_off = ly * cw;
                    for lx in 0..cw {
                        let d = acc[dst_off + lx];
                        let s = cur[src_off + lx];
                        acc[dst_off + lx] = (d + s - 2.0 * d * s).clamp(0.0, 1.0);
                    }
                }
            }
        }
    }
    (rx0, ry0, rw, rh, acc)
}

#[inline]
fn blend_normal_inline(row: &mut [f32], i: usize, sr: f32, sg: f32, sb: f32, sa: f32) {
    if sa <= 1e-7 {
        return;
    }
    let da = row[i + 3].clamp(0.0, 1.0);
    if sa >= 1.0 - 1e-6 || da <= 1e-7 {
        row[i] = sr;
        row[i + 1] = sg;
        row[i + 2] = sb;
        row[i + 3] = sa;
    } else {
        let inv_sa = 1.0 - sa;
        let out_a = sa + da * inv_sa;
        let inv_oa = 1.0 / out_a;
        let da_w = da * inv_sa;
        row[i] = (sr * sa + row[i] * da_w) * inv_oa;
        row[i + 1] = (sg * sa + row[i + 1] * da_w) * inv_oa;
        row[i + 2] = (sb * sa + row[i + 2] * da_w) * inv_oa;
        row[i + 3] = out_a;
    }
}

#[allow(clippy::too_many_arguments)]
fn composite_solid_coverage_roi(
    canvas: &mut ImageF32,
    rx0: usize,
    ry0: usize,
    rw: usize,
    rh: usize,
    cov: &[f32],
    color: [f32; 4],
    mode: BlendMode,
    opacity: f32,
) {
    let w = canvas.width as usize;
    let slice = &mut canvas.data[ry0 * w * 4..(ry0 + rh) * w * 4];
    let paint_row = |ly: usize, row: &mut [f32]| {
        let y = ry0 + ly;
        let cov_row = &cov[ly * rw..(ly + 1) * rw];
        if mode == BlendMode::Normal {
            let ca = color[3] * opacity;
            for lx in 0..rw {
                let c = cov_row[lx];
                if c <= 1e-5 {
                    continue;
                }
                let sa = (ca * c).clamp(0.0, 1.0);
                blend_normal_inline(row, (rx0 + lx) * 4, color[0], color[1], color[2], sa);
            }
        } else {
            for lx in 0..rw {
                let c = cov_row[lx];
                if c <= 1e-5 {
                    continue;
                }
                let x = rx0 + lx;
                let i = x * 4;
                let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                let src = [color[0], color[1], color[2], (color[3] * c).clamp(0.0, 1.0)];
                let out = blend_pixel_f32(dst, src, mode, opacity, (x + y * w) as u32);
                row[i] = out[0];
                row[i + 1] = out[1];
                row[i + 2] = out[2];
                row[i + 3] = out[3];
            }
        }
    };
    if rw * rh >= 65_536 {
        slice.par_chunks_mut(w * 4).enumerate().for_each(|(ly, row)| paint_row(ly, row));
    } else {
        for (ly, row) in slice.chunks_exact_mut(w * 4).enumerate() {
            paint_row(ly, row);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn composite_gradient_coverage_roi(
    canvas: &mut ImageF32,
    rx0: usize,
    ry0: usize,
    rw: usize,
    rh: usize,
    cov: &[f32],
    kind: GradientKind,
    sp: [f32; 2],
    ep: [f32; 2],
    hl_len: f32,
    hl_ang: f32,
    stops: &[GradientStop],
    mode: BlendMode,
    opacity: f32,
) {
    let w = canvas.width as usize;
    let dx = ep[0] - sp[0];
    let dy = ep[1] - sp[1];
    let len_sq = (dx * dx + dy * dy).max(1e-4);
    let len = len_sq.sqrt();
    let base_ang = dy.atan2(dx) + hl_ang;
    let fx = sp[0] + base_ang.cos() * len * hl_len;
    let fy = sp[1] + base_ang.sin() * len * hl_len;

    let slice = &mut canvas.data[ry0 * w * 4..(ry0 + rh) * w * 4];
    let paint_row = |ly: usize, row: &mut [f32]| {
        let y = ry0 + ly;
        let cov_row = &cov[ly * rw..(ly + 1) * rw];
        let py = y as f32 + 0.5;
        for lx in 0..rw {
            let c = cov_row[lx];
            if c <= 1e-5 {
                continue;
            }
            let x = rx0 + lx;
            let px = x as f32 + 0.5;
            let t = match kind {
                GradientKind::Linear => ((px - sp[0]) * dx + (py - sp[1]) * dy) / len_sq,
                GradientKind::Radial => {
                    let rx = px - fx;
                    let ry = py - fy;
                    (rx * rx + ry * ry).sqrt() / len
                }
            };
            let gc = eval_gradient_stops(stops, t);
            let i = x * 4;
            if mode == BlendMode::Normal {
                let sa = (gc[3] * c * opacity).clamp(0.0, 1.0);
                blend_normal_inline(row, i, gc[0], gc[1], gc[2], sa);
            } else {
                let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                let src = [gc[0], gc[1], gc[2], (gc[3] * c).clamp(0.0, 1.0)];
                let out = blend_pixel_f32(dst, src, mode, opacity, (x + y * w) as u32);
                row[i] = out[0];
                row[i + 1] = out[1];
                row[i + 2] = out[2];
                row[i + 3] = out[3];
            }
        }
    };
    if rw * rh >= 65_536 {
        slice.par_chunks_mut(w * 4).enumerate().for_each(|(ly, row)| paint_row(ly, row));
    } else {
        for (ly, row) in slice.chunks_exact_mut(w * 4).enumerate() {
            paint_row(ly, row);
        }
    }
}

// ---------------------------------------------------------------------------
// Shape Path Generators
// ---------------------------------------------------------------------------

fn build_rect_poly(cx: f32, cy: f32, w: f32, h: f32, roundness: f32) -> PolyPath {
    let hw = w.abs() * 0.5;
    let hh = h.abs() * 0.5;
    let r = roundness.max(0.0).min(hw).min(hh);
    if r <= 0.1 {
        return PolyPath {
            pts: vec![
                [cx - hw, cy - hh],
                [cx + hw, cy - hh],
                [cx + hw, cy + hh],
                [cx - hw, cy + hh],
            ],
            closed: true,
        };
    }
    let segs = ((r * 0.5).ceil() as usize).clamp(4, 24);
    let corners = [
        (cx + hw - r, cy - hh + r, -PI * 0.5, 0.0),
        (cx + hw - r, cy + hh - r, 0.0, PI * 0.5),
        (cx - hw + r, cy + hh - r, PI * 0.5, PI),
        (cx - hw + r, cy - hh + r, PI, 1.5 * PI),
    ];
    let mut pts = Vec::with_capacity(4 * (segs + 1));
    for (ox, oy, a0, a1) in corners {
        for i in 0..=segs {
            let a = a0 + (a1 - a0) * (i as f32 / segs as f32);
            pts.push([ox + a.cos() * r, oy + a.sin() * r]);
        }
    }
    PolyPath { pts, closed: true }
}

fn build_ellipse_poly(cx: f32, cy: f32, rx: f32, ry: f32) -> PolyPath {
    let rx = rx.abs();
    let ry = ry.abs();
    let perim = TAU * (0.5 * (rx * rx + ry * ry)).sqrt();
    let segs = ((perim / 3.0).ceil() as usize).clamp(24, 256);
    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let a = TAU * (i as f32 / segs as f32) - PI * 0.5;
        pts.push([cx + a.cos() * rx, cy + a.sin() * ry]);
    }
    PolyPath { pts, closed: true }
}

#[allow(clippy::too_many_arguments)]
fn build_polystar_poly(
    kind: PolystarKind,
    points: f32,
    center: [f32; 2],
    rotation_deg: f32,
    inner_r: f32,
    outer_r: f32,
    inner_roundness: f32,
    outer_roundness: f32,
) -> PolyPath {
    let n = points.round().clamp(3.0, 128.0) as usize;
    let rot = rotation_deg.to_radians() - PI * 0.5;

    let mut vertices = Vec::with_capacity(if kind == PolystarKind::Star { n * 2 } else { n });
    match kind {
        PolystarKind::Polygon => {
            let step = TAU / n as f32;
            let k = (outer_roundness * 0.01).clamp(-1.0, 1.0) * outer_r * 0.25;
            for i in 0..n {
                let a = rot + step * i as f32;
                let p = [center[0] + a.cos() * outer_r, center[1] + a.sin() * outer_r];
                let tx = -a.sin() * k;
                let ty = a.cos() * k;
                vertices.push(crate::model::BezierVertex::new(
                    [p[0] as f64, p[1] as f64],
                    [-tx as f64, -ty as f64],
                    [tx as f64, ty as f64],
                ));
            }
        }
        PolystarKind::Star => {
            let step = PI / n as f32;
            let k_out = (outer_roundness * 0.01).clamp(-1.0, 1.0) * outer_r * 0.25;
            let k_in = (inner_roundness * 0.01).clamp(-1.0, 1.0) * inner_r * 0.25;
            for i in 0..(n * 2) {
                let a = rot + step * i as f32;
                let (r, k) = if i % 2 == 0 { (outer_r, k_out) } else { (inner_r, k_in) };
                let p = [center[0] + a.cos() * r, center[1] + a.sin() * r];
                let tx = -a.sin() * k;
                let ty = a.cos() * k;
                vertices.push(crate::model::BezierVertex::new(
                    [p[0] as f64, p[1] as f64],
                    [-tx as f64, -ty as f64],
                    [tx as f64, ty as f64],
                ));
            }
        }
    }

    let bp = BezierPath { vertices, closed: true };
    PolyPath { pts: flatten_bezier_path(&bp, 0.4), closed: true }
}

// ---------------------------------------------------------------------------
// Shape Path Modifiers
// ---------------------------------------------------------------------------

fn polyline_segments_with_lengths(p: &PolyPath) -> (Vec<([f32; 2], [f32; 2], f32)>, f32) {
    let n = p.pts.len();
    if n < 2 {
        return (Vec::new(), 0.0);
    }
    let count = if p.closed { n } else { n - 1 };
    let mut segs = Vec::with_capacity(count);
    let mut total = 0.0_f32;
    for i in 0..count {
        let a = p.pts[i];
        let b = p.pts[(i + 1) % n];
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len > 1e-6 {
            segs.push((a, b, len));
            total += len;
        }
    }
    (segs, total)
}

fn slice_polyline(p: &PolyPath, mut t0: f32, mut t1: f32) -> Vec<PolyPath> {
    let (segs, total) = polyline_segments_with_lengths(p);
    if total <= 1e-5 || (t1 - t0).abs() <= 1e-5 {
        return Vec::new();
    }
    if t0 > t1 {
        std::mem::swap(&mut t0, &mut t1);
    }
    if t1 - t0 >= 1.0 - 1e-5 {
        return vec![p.clone()];
    }

    // Wrap into [0, 1) and handle wrap-around across seam.
    let s = t0.rem_euclid(1.0);
    let span = (t1 - t0).clamp(0.0, 1.0);
    let intervals: Vec<(f32, f32)> = if s + span <= 1.0 {
        vec![(s, s + span)]
    } else {
        vec![(s, 1.0), (0.0, s + span - 1.0)]
    };

    let mut result = Vec::new();
    for (u0, u1) in intervals {
        let d0 = u0 * total;
        let d1 = u1 * total;
        let mut pts = Vec::new();
        let mut acc = 0.0_f32;
        for &(a, b, len) in &segs {
            let next = acc + len;
            if next >= d0 && acc <= d1 {
                let f0 = ((d0 - acc) / len).clamp(0.0, 1.0);
                let f1 = ((d1 - acc) / len).clamp(0.0, 1.0);
                let p0 = [a[0] + (b[0] - a[0]) * f0, a[1] + (b[1] - a[1]) * f0];
                let p1 = [a[0] + (b[0] - a[0]) * f1, a[1] + (b[1] - a[1]) * f1];
                if pts.is_empty() {
                    pts.push(p0);
                }
                pts.push(p1);
            }
            acc = next;
        }
        if pts.len() >= 2 {
            result.push(PolyPath { pts, closed: false });
        }
    }
    result
}

fn apply_trim_paths(
    paths: &[PolyPath],
    start_pct: f32,
    end_pct: f32,
    offset_deg: f32,
    mode: TrimMultipleShapes,
) -> Vec<PolyPath> {
    let off = offset_deg / 360.0;
    let s = start_pct.clamp(0.0, 100.0) * 0.01 + off;
    let e = end_pct.clamp(0.0, 100.0) * 0.01 + off;
    if (e - s).abs() <= 1e-5 {
        return Vec::new();
    }
    match mode {
        TrimMultipleShapes::Simultaneously => {
            let mut out = Vec::new();
            for p in paths {
                out.extend(slice_polyline(p, s, e));
            }
            out
        }
        TrimMultipleShapes::Individually => {
            let lens: Vec<f32> = paths.iter().map(|p| polyline_segments_with_lengths(p).1).collect();
            let total: f32 = lens.iter().sum();
            if total <= 1e-5 {
                return Vec::new();
            }
            let (t0, t1) = if s <= e { (s, e) } else { (e, s) };
            let start_d = t0.rem_euclid(1.0) * total;
            let span_d = (t1 - t0).clamp(0.0, 1.0) * total;
            let end_d = start_d + span_d;
            let mut out = Vec::new();
            let mut acc = 0.0_f32;
            for (p, &len) in paths.iter().zip(lens.iter()) {
                if len <= 1e-5 {
                    continue;
                }
                let next = acc + len;
                // Check overlap in [start_d, end_d] and wrapped [start_d - total, end_d - total]
                for shift in [0.0, -total] {
                    let a = (start_d + shift).max(acc);
                    let b = (end_d + shift).min(next);
                    if b > a + 1e-4 {
                        out.extend(slice_polyline(p, (a - acc) / len, (b - acc) / len));
                    }
                }
                acc = next;
            }
            out
        }
    }
}

fn apply_round_corners(p: &PolyPath, radius: f32) -> PolyPath {
    let n = p.pts.len();
    if n < 3 {
        return p.clone();
    }
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        if !p.closed && (i == 0 || i + 1 == n) {
            out.push(p.pts[i]);
            continue;
        }
        let prev = p.pts[(i + n - 1) % n];
        let curr = p.pts[i];
        let next = p.pts[(i + 1) % n];
        let v1 = [prev[0] - curr[0], prev[1] - curr[1]];
        let v2 = [next[0] - curr[0], next[1] - curr[1]];
        let l1 = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt();
        let l2 = (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
        if l1 < 1e-4 || l2 < 1e-4 {
            out.push(curr);
            continue;
        }
        let d = radius.min(l1 * 0.45).min(l2 * 0.45);
        let a = [curr[0] + v1[0] / l1 * d, curr[1] + v1[1] / l1 * d];
        let b = [curr[0] + v2[0] / l2 * d, curr[1] + v2[1] / l2 * d];
        // Quadratic Bezier fillet from a -> curr -> b.
        const STEPS: usize = 5;
        for s in 0..=STEPS {
            let t = s as f32 / STEPS as f32;
            let u = 1.0 - t;
            out.push([
                u * u * a[0] + 2.0 * u * t * curr[0] + t * t * b[0],
                u * u * a[1] + 2.0 * u * t * curr[1] + t * t * b[1],
            ]);
        }
    }
    PolyPath { pts: out, closed: p.closed }
}

fn apply_offset_path(p: &PolyPath, amount: f32, join: LineJoin, miter_limit: f32) -> PolyPath {
    let n = p.pts.len();
    if n < 2 {
        return p.clone();
    }
    // Determine polygon winding sign so positive `amount` expands outward.
    let mut area2 = 0.0_f32;
    if p.closed && n >= 3 {
        for i in 0..n {
            let a = p.pts[i];
            let b = p.pts[(i + 1) % n];
            area2 += a[0] * b[1] - b[0] * a[1];
        }
    }
    let sign = if area2 >= 0.0 { 1.0_f32 } else { -1.0_f32 };
    let off = amount * sign;

    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let prev = if i == 0 {
            if p.closed { p.pts[n - 1] } else { p.pts[0] }
        } else {
            p.pts[i - 1]
        };
        let curr = p.pts[i];
        let next = if i + 1 == n {
            if p.closed { p.pts[0] } else { p.pts[n - 1] }
        } else {
            p.pts[i + 1]
        };

        let n1 = edge_outward_normal(prev, curr);
        let n2 = edge_outward_normal(curr, next);
        let (n1, n2) = match (n1, n2) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, a),
            (None, Some(b)) => (b, b),
            (None, None) => {
                out.push(curr);
                continue;
            }
        };
        let bx = n1[0] + n2[0];
        let by = n1[1] + n2[1];
        let blen = (bx * bx + by * by).sqrt();
        if blen < 1e-4 {
            out.push([curr[0] + n1[0] * off, curr[1] + n1[1] * off]);
            continue;
        }
        let bnx = bx / blen;
        let bny = by / blen;
        let cos_half = (bnx * n1[0] + bny * n1[1]).max(0.1);
        let miter = (1.0 / cos_half).min(miter_limit.max(1.0));
        match join {
            LineJoin::Miter => {
                out.push([curr[0] + bnx * off * miter, curr[1] + bny * off * miter]);
            }
            LineJoin::Bevel => {
                out.push([curr[0] + n1[0] * off, curr[1] + n1[1] * off]);
                out.push([curr[0] + n2[0] * off, curr[1] + n2[1] * off]);
            }
            LineJoin::Round => {
                let a0 = n1[1].atan2(n1[0]);
                let mut da = n2[1].atan2(n2[0]) - a0;
                while da > PI {
                    da -= TAU;
                }
                while da < -PI {
                    da += TAU;
                }
                let steps = ((da.abs() / 0.35).ceil() as usize).clamp(2, 10);
                for s in 0..=steps {
                    let a = a0 + da * (s as f32 / steps as f32);
                    out.push([curr[0] + a.cos() * off, curr[1] + a.sin() * off]);
                }
            }
        }
    }
    PolyPath { pts: out, closed: p.closed }
}

fn edge_outward_normal(a: [f32; 2], b: [f32; 2]) -> Option<[f32; 2]> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let l = (dx * dx + dy * dy).sqrt();
    if l < 1e-5 {
        None
    } else {
        // Right-hand normal for clockwise screen Y-down coords.
        Some([dy / l, -dx / l])
    }
}

fn apply_zigzag(p: &PolyPath, size: f32, ridges_per_seg: f32, style: ZigZagPoints) -> PolyPath {
    let n = p.pts.len();
    if n < 2 {
        return p.clone();
    }
    let segs = if p.closed { n } else { n - 1 };
    let subdivs = ((ridges_per_seg.round() as usize).max(1)) * 2;
    let mut out = Vec::with_capacity(segs * subdivs);

    for i in 0..segs {
        let a = p.pts[i];
        let b = p.pts[(i + 1) % n];
        let Some(norm) = edge_outward_normal(a, b) else {
            continue;
        };
        let steps = if style == ZigZagPoints::Smooth { subdivs * 3 } else { subdivs };
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let bx = a[0] + (b[0] - a[0]) * t;
            let by = a[1] + (b[1] - a[1]) * t;
            let wave = match style {
                ZigZagPoints::Corner => {
                    let phase = (t * ridges_per_seg * 2.0) % 2.0;
                    if phase < 1.0 { 2.0 * phase - 1.0 } else { 3.0 - 2.0 * phase }
                }
                ZigZagPoints::Smooth => (t * ridges_per_seg * TAU).sin(),
            };
            out.push([bx + norm[0] * size * wave, by + norm[1] * size * wave]);
        }
    }
    if !p.closed {
        out.push(*p.pts.last().unwrap());
    }
    PolyPath { pts: out, closed: p.closed }
}

fn apply_twist(p: &PolyPath, angle_deg: f32, center: [f32; 2]) -> PolyPath {
    let max_r = p
        .pts
        .iter()
        .map(|pt| ((pt[0] - center[0]).powi(2) + (pt[1] - center[1]).powi(2)).sqrt())
        .fold(1.0_f32, f32::max);
    let ang_rad = angle_deg.to_radians();
    // Subdivide long edges first so twist bends edges smoothly.
    let sub = subdivide_polyline(p, 8.0);
    let pts = sub
        .pts
        .into_iter()
        .map(|pt| {
            let rx = pt[0] - center[0];
            let ry = pt[1] - center[1];
            let r = (rx * rx + ry * ry).sqrt();
            let theta = ang_rad * (r / max_r);
            let (s, c) = theta.sin_cos();
            [center[0] + rx * c - ry * s, center[1] + rx * s + ry * c]
        })
        .collect();
    PolyPath { pts, closed: p.closed }
}

#[allow(clippy::too_many_arguments)]
fn apply_wiggle_path(
    p: &PolyPath,
    size: f32,
    detail: f32,
    _style: WigglePoints,
    time_phase: f64,
    spatial_phase: f32,
    correlation: f32,
    seed: u32,
) -> PolyPath {
    let step = (200.0 / detail.max(1.0)).clamp(4.0, 40.0);
    let sub = subdivide_polyline(p, step);
    let mut prev_dx = 0.0_f32;
    let mut prev_dy = 0.0_f32;
    let pts = sub
        .pts
        .into_iter()
        .enumerate()
        .map(|(i, pt)| {
            let s_idx = (i as f32 + spatial_phase * 0.1) as f64;
            let nx = smooth_noise_1d(time_phase + s_idx * 0.37, seed.wrapping_add(i as u32 * 3)) as f32;
            let ny = smooth_noise_1d(time_phase + s_idx * 0.37, seed.wrapping_add(i as u32 * 3 + 97)) as f32;
            let dx = prev_dx * correlation + nx * size * (1.0 - correlation * 0.5);
            let dy = prev_dy * correlation + ny * size * (1.0 - correlation * 0.5);
            prev_dx = dx;
            prev_dy = dy;
            [pt[0] + dx, pt[1] + dy]
        })
        .collect();
    PolyPath { pts, closed: p.closed }
}

fn apply_pucker_bloat(p: &PolyPath, amount_pct: f32) -> PolyPath {
    if p.pts.is_empty() {
        return p.clone();
    }
    let mut cx = 0.0_f32;
    let mut cy = 0.0_f32;
    for pt in &p.pts {
        cx += pt[0];
        cy += pt[1];
    }
    cx /= p.pts.len() as f32;
    cy /= p.pts.len() as f32;

    let factor = (amount_pct * 0.01).clamp(-2.0, 2.0);
    let n = p.pts.len();
    let segs = if p.closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(segs * 6);
    for i in 0..segs {
        let a = p.pts[i];
        let b = p.pts[(i + 1) % n];
        // Pull vertices inward (bloat pushes edges outward, pucker pulls edges inward).
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let ctrl = [mid[0] + (mid[0] - cx) * factor, mid[1] + (mid[1] - cy) * factor];
        let pa = [a[0] - (a[0] - cx) * factor * 0.35, a[1] - (a[1] - cy) * factor * 0.35];
        let pb = [b[0] - (b[0] - cx) * factor * 0.35, b[1] - (b[1] - cy) * factor * 0.35];
        const STEPS: usize = 6;
        for s in 0..STEPS {
            let t = s as f32 / STEPS as f32;
            let u = 1.0 - t;
            out.push([
                u * u * pa[0] + 2.0 * u * t * ctrl[0] + t * t * pb[0],
                u * u * pa[1] + 2.0 * u * t * ctrl[1] + t * t * pb[1],
            ]);
        }
    }
    if !p.closed {
        let last = *p.pts.last().unwrap();
        out.push([last[0] - (last[0] - cx) * factor * 0.35, last[1] - (last[1] - cy) * factor * 0.35]);
    }
    PolyPath { pts: out, closed: p.closed }
}

fn subdivide_polyline(p: &PolyPath, max_seg_len: f32) -> PolyPath {
    let n = p.pts.len();
    if n < 2 {
        return p.clone();
    }
    let segs = if p.closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..segs {
        let a = p.pts[i];
        let b = p.pts[(i + 1) % n];
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let steps = ((len / max_seg_len).ceil() as usize).max(1).min(32);
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    if !p.closed {
        out.push(*p.pts.last().unwrap());
    }
    PolyPath { pts: out, closed: p.closed }
}

fn smooth_noise_1d(t: f64, seed: u32) -> f64 {
    let i0 = t.floor() as i64;
    let f = t - i0 as f64;
    let u = f * f * (3.0 - 2.0 * f);
    let h = |k: i64| -> f64 {
        let mut x = (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (seed as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 30;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 27;
        (x as f64 / u64::MAX as f64) * 2.0 - 1.0
    };
    h(i0) + (h(i0 + 1) - h(i0)) * u
}

// ---------------------------------------------------------------------------
// Stroke Expansion (Caps, Joins, Miter, Dashes)
// ---------------------------------------------------------------------------

fn expand_strokes(
    paths: &[PolyPath],
    width: f32,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    dashes: &[f32],
    dash_offset: f32,
) -> Vec<Vec<[f32; 2]>> {
    let half = width * 0.5;
    let mut dashed_paths: Vec<PolyPath> = Vec::new();
    if dashes.is_empty() {
        dashed_paths.extend_from_slice(paths);
    } else {
        for p in paths {
            dashed_paths.extend(dash_polyline(p, dashes, dash_offset));
        }
    }

    let mut polys = Vec::new();
    for p in &dashed_paths {
        let n = p.pts.len();
        if n < 2 {
            continue;
        }
        let segs = if p.closed { n } else { n - 1 };
        let mut seg_norms: Vec<([f32; 2], [f32; 2], [f32; 2])> = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = p.pts[i];
            let b = p.pts[(i + 1) % n];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len > 1e-5 {
                let nx = -dy / len;
                let ny = dx / len;
                seg_norms.push((a, b, [nx, ny]));
                // Quad for segment itself.
                polys.push(vec![
                    [a[0] + nx * half, a[1] + ny * half],
                    [b[0] + nx * half, b[1] + ny * half],
                    [b[0] - nx * half, b[1] - ny * half],
                    [a[0] - nx * half, a[1] - ny * half],
                ]);
            }
        }
        if seg_norms.is_empty() {
            continue;
        }

        // Line joins between consecutive segments.
        let join_count = if p.closed { seg_norms.len() } else { seg_norms.len().saturating_sub(1) };
        for i in 0..join_count {
            let (_, pt, n1) = seg_norms[i];
            let (_, _, n2) = seg_norms[(i + 1) % seg_norms.len()];
            match join {
                LineJoin::Round => {
                    polys.push(build_circle_cap(pt, half));
                }
                LineJoin::Bevel => {
                    polys.push(vec![
                        pt,
                        [pt[0] + n1[0] * half, pt[1] + n1[1] * half],
                        [pt[0] + n2[0] * half, pt[1] + n2[1] * half],
                    ]);
                    polys.push(vec![
                        pt,
                        [pt[0] - n1[0] * half, pt[1] - n1[1] * half],
                        [pt[0] - n2[0] * half, pt[1] - n2[1] * half],
                    ]);
                }
                LineJoin::Miter => {
                    for sgn in [1.0_f32, -1.0_f32] {
                        let a1 = [n1[0] * sgn, n1[1] * sgn];
                        let a2 = [n2[0] * sgn, n2[1] * sgn];
                        let bx = a1[0] + a2[0];
                        let by = a1[1] + a2[1];
                        let bl = (bx * bx + by * by).sqrt();
                        if bl > 1e-4 {
                            let bnx = bx / bl;
                            let bny = by / bl;
                            let cos_h = (bnx * a1[0] + bny * a1[1]).max(0.05);
                            let ratio = 1.0 / cos_h;
                            if ratio <= miter_limit {
                                polys.push(vec![
                                    pt,
                                    [pt[0] + a1[0] * half, pt[1] + a1[1] * half],
                                    [pt[0] + bnx * half * ratio, pt[1] + bny * half * ratio],
                                    [pt[0] + a2[0] * half, pt[1] + a2[1] * half],
                                ]);
                            } else {
                                polys.push(vec![
                                    pt,
                                    [pt[0] + a1[0] * half, pt[1] + a1[1] * half],
                                    [pt[0] + a2[0] * half, pt[1] + a2[1] * half],
                                ]);
                            }
                        }
                    }
                }
            }
        }

        // Line caps for open paths.
        if !p.closed {
            let (first_a, first_b, first_n) = seg_norms[0];
            let (last_a, last_b, last_n) = *seg_norms.last().unwrap();
            match cap {
                LineCap::Butt => {}
                LineCap::Round => {
                    polys.push(build_circle_cap(first_a, half));
                    polys.push(build_circle_cap(last_b, half));
                }
                LineCap::Projecting => {
                    let d0 = normalize2([first_a[0] - first_b[0], first_a[1] - first_b[1]]);
                    let d1 = normalize2([last_b[0] - last_a[0], last_b[1] - last_a[1]]);
                    polys.push(vec![
                        [first_a[0] + first_n[0] * half, first_a[1] + first_n[1] * half],
                        [first_a[0] + first_n[0] * half + d0[0] * half, first_a[1] + first_n[1] * half + d0[1] * half],
                        [first_a[0] - first_n[0] * half + d0[0] * half, first_a[1] - first_n[1] * half + d0[1] * half],
                        [first_a[0] - first_n[0] * half, first_a[1] - first_n[1] * half],
                    ]);
                    polys.push(vec![
                        [last_b[0] + last_n[0] * half, last_b[1] + last_n[1] * half],
                        [last_b[0] + last_n[0] * half + d1[0] * half, last_b[1] + last_n[1] * half + d1[1] * half],
                        [last_b[0] - last_n[0] * half + d1[0] * half, last_b[1] - last_n[1] * half + d1[1] * half],
                        [last_b[0] - last_n[0] * half, last_b[1] - last_n[1] * half],
                    ]);
                }
            }
        }
    }
    polys
}

fn build_circle_cap(center: [f32; 2], radius: f32) -> Vec<[f32; 2]> {
    let segs = ((radius * 1.5).ceil() as usize).clamp(8, 24);
    (0..segs)
        .map(|i| {
            let a = TAU * (i as f32 / segs as f32);
            [center[0] + a.cos() * radius, center[1] + a.sin() * radius]
        })
        .collect()
}

fn normalize2(v: [f32; 2]) -> [f32; 2] {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if l > 1e-6 { [v[0] / l, v[1] / l] } else { [0.0, 0.0] }
}

fn dash_polyline(p: &PolyPath, dashes: &[f32], offset: f32) -> Vec<PolyPath> {
    let pattern: Vec<f32> = if dashes.len() % 2 == 1 {
        dashes.iter().chain(dashes.iter()).copied().collect()
    } else {
        dashes.to_vec()
    };
    let pat_len: f32 = pattern.iter().sum();
    if pat_len <= 1e-4 {
        return vec![p.clone()];
    }
    let (segs, total) = polyline_segments_with_lengths(p);
    if total <= 1e-4 {
        return Vec::new();
    }

    let mut pos = -offset.rem_euclid(pat_len);
    let mut pat_idx = 0usize;
    let mut out = Vec::new();
    while pos < total {
        let len = pattern[pat_idx % pattern.len()];
        let is_dash = pat_idx % 2 == 0;
        let next = pos + len;
        if is_dash && next > 0.0 {
            let a = pos.max(0.0) / total;
            let b = next.min(total) / total;
            if b > a + 1e-5 {
                out.extend(slice_polyline(&PolyPath { pts: p.pts.clone(), closed: p.closed }, a, b));
            }
        }
        pos = next;
        pat_idx += 1;
        if pat_idx > 10_000 {
            break;
        }
    }
    let _ = segs;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PropValue, Property};

    #[test]
    fn shape_group_rect_fill_stroke_and_repeater_render() {
        let items = vec![ShapeItem::Group {
            uid: 1,
            name: "Group 1".to_string(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            transform: ShapeTransform::default(),
            items: vec![
                ShapeItem::Rect {
                    uid: 2,
                    name: "Rect".to_string(),
                    enabled: true,
                    size: Property::new(3, "Size", "", PropValue::Vec2([20.0, 20.0])),
                    position: Property::new(4, "Position", "", PropValue::Vec2([0.0, 0.0])),
                    roundness: Property::new(5, "Roundness", "", PropValue::Scalar(4.0)),
                    reversed: false,
                },
                ShapeItem::Fill {
                    uid: 6,
                    name: "Fill".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: Property::new(7, "Color", "", PropValue::Color([1.0, 0.2, 0.1, 1.0])),
                    opacity: Property::new(8, "Opacity", "", PropValue::Scalar(100.0)),
                    fill_rule: FillRule::NonZero,
                },
                ShapeItem::Repeater {
                    uid: 9,
                    name: "Repeater".to_string(),
                    enabled: true,
                    copies: Property::new(10, "Copies", "", PropValue::Scalar(3.0)),
                    offset: Property::new(11, "Offset", "", PropValue::Scalar(0.0)),
                    composite: RepeaterComposite::Above,
                    transform: {
                        let mut t = ShapeTransform::default();
                        t.position.value = PropValue::Vec2([30.0, 0.0]);
                        t
                    },
                    start_opacity: Property::new(12, "StartOp", "", PropValue::Scalar(100.0)),
                    end_opacity: Property::new(13, "EndOp", "", PropValue::Scalar(40.0)),
                },
            ],
        }];

        let img = render_shape_layer(&items, 128, 64, 0.0, [24.0, 32.0]);
        // Copy 0 at x=24 -> full opacity red
        assert!(img.get_pixel(24, 32)[3] > 0.95);
        // Copy 1 at x=54 -> ~0.7 opacity
        let c1 = img.get_pixel(54, 32)[3];
        assert!(c1 > 0.55 && c1 < 0.85, "Expected ~0.7 opacity, got {c1}");
        // Copy 2 at x=84 -> ~0.4 opacity
        let c2 = img.get_pixel(84, 32)[3];
        assert!(c2 > 0.25 && c2 < 0.55, "Expected ~0.4 opacity, got {c2}");
    }

    #[test]
    fn polystar_trim_paths_and_dashed_stroke_render() {
        let items = vec![
            ShapeItem::Polystar {
                uid: 1,
                name: "Star".to_string(),
                enabled: true,
                kind: PolystarKind::Star,
                points: Property::new(2, "Pts", "", PropValue::Scalar(5.0)),
                position: Property::new(3, "Pos", "", PropValue::Vec2([0.0, 0.0])),
                rotation: Property::new(4, "Rot", "", PropValue::Scalar(0.0)),
                inner_radius: Property::new(5, "IR", "", PropValue::Scalar(16.0)),
                outer_radius: Property::new(6, "OR", "", PropValue::Scalar(36.0)),
                inner_roundness: Property::new(7, "IRnd", "", PropValue::Scalar(0.0)),
                outer_roundness: Property::new(8, "ORnd", "", PropValue::Scalar(0.0)),
                reversed: false,
            },
            ShapeItem::TrimPaths {
                uid: 9,
                name: "Trim".to_string(),
                enabled: true,
                start: Property::new(10, "Start", "", PropValue::Scalar(0.0)),
                end: Property::new(11, "End", "", PropValue::Scalar(50.0)),
                offset: Property::new(12, "Offset", "", PropValue::Scalar(0.0)),
                mode: TrimMultipleShapes::Simultaneously,
            },
            ShapeItem::Stroke {
                uid: 13,
                name: "Stroke".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(14, "Color", "", PropValue::Color([0.0, 1.0, 0.5, 1.0])),
                opacity: Property::new(15, "Op", "", PropValue::Scalar(100.0)),
                width: Property::new(16, "Width", "", PropValue::Scalar(4.0)),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                miter_limit: Property::new(17, "Miter", "", PropValue::Scalar(4.0)),
                dashes: vec![Property::new(18, "Dash", "", PropValue::Scalar(10.0))],
                dash_offset: Property::new(19, "DOff", "", PropValue::Scalar(0.0)),
            },
        ];

        let img = render_shape_layer(&items, 100, 100, 0.0, [50.0, 50.0]);
        let non_empty = img.data.chunks_exact(4).filter(|p| p[3] > 0.1).count();
        assert!(non_empty > 50, "Expected visible trimmed stroked star, got {non_empty} pixels");
    }

    #[test]
    fn tight_shape_bounds_saturate_and_cap_huge_and_negative_extents() {
        let (_, _, bw, bh) = compute_tight_shape_box(
            [-1.0e20, -1.0e20, 1.0e20, 1.0e20],
            10.0,
            4096,
            4096,
        )
        .expect("huge opposing bounds should clamp cleanly");
        assert!(bw <= 16384 && bh <= 16384);
        assert!(u64::from(bw) * u64::from(bh) <= MAX_TIGHT_SHAPE_PIXELS);

        assert!(compute_tight_shape_box([100.0, 100.0, -50.0, -50.0], 0.0, 1920, 1080).is_none());
        assert!(compute_tight_shape_box([f32::NAN, 0.0, 10.0, 10.0], 2.0, 1920, 1080).is_none());
        assert!(compute_tight_shape_box([0.0, 0.0, f32::INFINITY, 10.0], 2.0, 1920, 1080).is_none());

        let items = vec![
            ShapeItem::Rect {
                uid: 1,
                name: "Wide".to_string(),
                enabled: true,
                size: Property::new(2, "Size", "", PropValue::Vec2([1.0e12, 12.0])),
                position: Property::new(3, "Pos", "", PropValue::Vec2([-5.0e11, -200.0])),
                roundness: Property::new(4, "Rnd", "", PropValue::Scalar(0.0)),
                reversed: false,
            },
            ShapeItem::Fill {
                uid: 5,
                name: "Fill".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(6, "Color", "", PropValue::Color([1.0, 0.2, 0.2, 1.0])),
                opacity: Property::new(7, "Op", "", PropValue::Scalar(100.0)),
                fill_rule: FillRule::NonZero,
            },
        ];
        let (img, origin) = render_shape_layer_tight_padded(&items, 128, 128, 0.0, [64.0, 64.0], 1.0, 4.0);
        assert!(img.width > 0 && img.width <= 4096);
        assert!(img.height > 0 && img.height <= 4096);
        assert!(u64::from(img.width) * u64::from(img.height) <= MAX_TIGHT_SHAPE_PIXELS);
        assert!(origin[0].is_finite() && origin[1].is_finite());
    }
}
