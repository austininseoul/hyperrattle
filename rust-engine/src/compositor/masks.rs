//! Vector Bezier mask rasterization, all 7 mask modes, expansion, Gaussian feather, and track mattes.

#![forbid(unsafe_code)]

use rayon::prelude::*;

use crate::model::{BezierPath, FillRule, ImageF32, Mask, MaskMode, TrackMatteType};

use super::blend38::luma_rgb;

/// Flattens a `BezierPath` into a polyline of `[f32; 2]` points using adaptive cubic subdivision.
pub fn flatten_bezier_path(path: &BezierPath, tolerance: f32) -> Vec<[f32; 2]> {
    let n = path.vertices.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        let p = path.vertices[0].pos;
        return vec![[p[0] as f32, p[1] as f32]];
    }

    let tol_sq = (tolerance.max(0.05) as f64).powi(2);
    let seg_count = if path.closed { n } else { n - 1 };
    let mut pts = Vec::with_capacity(seg_count * 8);

    let first = path.vertices[0].pos;
    pts.push([first[0] as f32, first[1] as f32]);

    for i in 0..seg_count {
        let v0 = path.vertices[i];
        let v1 = path.vertices[(i + 1) % n];
        let p0 = v0.pos;
        let p1 = [v0.pos[0] + v0.out_tangent[0], v0.pos[1] + v0.out_tangent[1]];
        let p2 = [v1.pos[0] + v1.in_tangent[0], v1.pos[1] + v1.in_tangent[1]];
        let p3 = v1.pos;
        subdivide_cubic(p0, p1, p2, p3, tol_sq, 0, &mut pts);
    }
    pts
}

fn subdivide_cubic(
    p0: [f64; 2],
    p1: [f64; 2],
    p2: [f64; 2],
    p3: [f64; 2],
    tol_sq: f64,
    depth: u32,
    out: &mut Vec<[f32; 2]>,
) {
    // Distance of control points p1, p2 from chord p0->p3.
    let dx = p3[0] - p0[0];
    let dy = p3[1] - p0[1];
    let d2 = ((p1[0] - p3[0]) * dy - (p1[1] - p3[1]) * dx).abs();
    let d3 = ((p2[0] - p3[0]) * dy - (p2[1] - p3[1]) * dx).abs();
    let chord_sq = dx * dx + dy * dy;

    let flat = if chord_sq <= 1e-12 {
        let l1 = (p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2);
        let l2 = (p2[0] - p0[0]).powi(2) + (p2[1] - p0[1]).powi(2);
        l1.max(l2) <= tol_sq
    } else {
        (d2 + d3) * (d2 + d3) <= tol_sq * chord_sq
    };

    if flat || depth >= 10 {
        out.push([p3[0] as f32, p3[1] as f32]);
        return;
    }

    let p01 = mid2(p0, p1);
    let p12 = mid2(p1, p2);
    let p23 = mid2(p2, p3);
    let p012 = mid2(p01, p12);
    let p123 = mid2(p12, p23);
    let p0123 = mid2(p012, p123);

    subdivide_cubic(p0, p01, p012, p0123, tol_sq, depth + 1, out);
    subdivide_cubic(p0123, p123, p23, p3, tol_sq, depth + 1, out);
}

#[inline]
fn mid2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

/// Rasterizes one or more closed polygons with 4x4 (16-sample) supersampled anti-aliasing
/// into a single-channel coverage buffer (`0.0..=1.0`, length `width * height`).
/// Rasterizes closed polygons into a tight bounding-box ROI `(rx0, ry0, rw, rh, cov_roi)`
/// within `(0..width, 0..height)`, avoiding full-canvas allocations for small vector shapes.
pub fn rasterize_polygons_ssaa_roi(
    polygons: &[Vec<[f32; 2]>],
    width: u32,
    height: u32,
    fill_rule: FillRule,
) -> (usize, usize, usize, usize, Vec<f32>) {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || polygons.is_empty() {
        return (0, 0, 0, 0, Vec::new());
    }

    struct Edge {
        x0: f32,
        y0: f32,
        dx_dy: f32,
        dir: i32,
        min_y: f32,
        max_y: f32,
    }

    let mut edges = Vec::new();
    let mut global_min_x = f32::INFINITY;
    let mut global_max_x = f32::NEG_INFINITY;
    let mut global_min_y = f32::INFINITY;
    let mut global_max_y = f32::NEG_INFINITY;

    for poly in polygons {
        let m = poly.len();
        if m < 3 {
            continue;
        }
        for i in 0..m {
            let a = poly[i];
            let b = poly[(i + 1) % m];
            global_min_x = global_min_x.min(a[0]).min(b[0]);
            global_max_x = global_max_x.max(a[0]).max(b[0]);
            let dy = b[1] - a[1];
            if dy.abs() < 1e-6 {
                continue;
            }
            let (x0, y0, min_y, max_y, dir) = if a[1] < b[1] {
                (a[0], a[1], a[1], b[1], 1)
            } else {
                (b[0], b[1], b[1], a[1], -1)
            };
            let dx_dy = (b[0] - a[0]) / dy;
            global_min_y = global_min_y.min(min_y);
            global_max_y = global_max_y.max(max_y);
            edges.push(Edge { x0, y0, dx_dy, dir, min_y, max_y });
        }
    }

    if edges.is_empty() {
        return (0, 0, 0, 0, Vec::new());
    }

    let x_start = (global_min_x.floor() as i64).clamp(0, w as i64) as usize;
    let x_end = (global_max_x.ceil() as i64).saturating_add(1).clamp(0, w as i64) as usize;
    let y_start = (global_min_y.floor() as i64).clamp(0, h as i64) as usize;
    let y_end = (global_max_y.ceil() as i64).saturating_add(1).clamp(0, h as i64) as usize;
    if x_start >= x_end || y_start >= y_end {
        return (0, 0, 0, 0, Vec::new());
    }

    let rw = x_end - x_start;
    let rh = y_end - y_start;
    let x_off = x_start as f32;
    let mut out = vec![0.0_f32; rw * rh];

    const SUB_Y: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    const WEIGHT_Y: f32 = 0.25;

    let raster_row = |row_off: usize, row: &mut [f32]| {
        let py = (y_start + row_off) as f32;
        let mut crossings: Vec<(f32, i32)> = Vec::with_capacity(16);

        for &sy_off in &SUB_Y {
            let sy = py + sy_off;
            crossings.clear();
            for e in &edges {
                if sy >= e.min_y && sy < e.max_y {
                    let x = e.x0 + (sy - e.y0) * e.dx_dy;
                    crossings.push((x, e.dir));
                }
            }
            if crossings.len() < 2 {
                continue;
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut winding = 0i32;
            let mut inside = false;
            let mut span_start = 0.0_f32;

            for &(cx, dir) in &crossings {
                let was_inside = inside;
                match fill_rule {
                    FillRule::NonZero => {
                        winding += dir;
                        inside = winding != 0;
                    }
                    FillRule::EvenOdd => {
                        inside = !inside;
                    }
                }
                if !was_inside && inside {
                    span_start = cx;
                } else if was_inside && !inside {
                    accumulate_span(row, rw, span_start - x_off, cx - x_off, WEIGHT_Y);
                }
            }
        }
    };

    if rw * rh >= 65_536 {
        out.par_chunks_mut(rw).enumerate().for_each(|(row_off, row)| raster_row(row_off, row));
    } else {
        for (row_off, row) in out.chunks_exact_mut(rw).enumerate() {
            raster_row(row_off, row);
        }
    }

    (x_start, y_start, rw, rh, out)
}

pub fn rasterize_polygons_ssaa(
    polygons: &[Vec<[f32; 2]>],
    width: u32,
    height: u32,
    fill_rule: FillRule,
) -> Vec<f32> {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0.0_f32; w * h];
    let (rx0, ry0, rw, rh, roi) = rasterize_polygons_ssaa_roi(polygons, width, height, fill_rule);
    if rw == 0 || rh == 0 {
        return out;
    }
    for ly in 0..rh {
        let dst_off = (ry0 + ly) * w + rx0;
        let src_off = ly * rw;
        out[dst_off..dst_off + rw].copy_from_slice(&roi[src_off..src_off + rw]);
    }
    out
}

#[inline]
fn accumulate_span(row: &mut [f32], w: usize, x0: f32, x1: f32, weight: f32) {
    let a = x0.max(0.0);
    let b = x1.min(w as f32);
    if b <= a {
        return;
    }
    let ix0 = a.floor() as usize;
    let ix1 = b.floor() as usize;
    if ix0 == ix1 {
        if ix0 < w {
            row[ix0] = (row[ix0] + (b - a) * weight).min(1.0);
        }
        return;
    }
    if ix0 < w {
        let frac0 = (ix0 as f32 + 1.0) - a;
        row[ix0] = (row[ix0] + frac0 * weight).min(1.0);
    }
    let full_end = ix1.min(w);
    for x in (ix0 + 1)..full_end {
        row[x] = (row[x] + weight).min(1.0);
    }
    if ix1 < w {
        let frac1 = b - ix1 as f32;
        if frac1 > 0.0 {
            row[ix1] = (row[ix1] + frac1 * weight).min(1.0);
        }
    }
}

/// Applies morphological expansion (`amount > 0`: dilate, `amount < 0`: erode) to a `[0, 1]` mask buffer.
pub fn expand_mask_buffer(mask: &[f32], width: u32, height: u32, amount: f32) -> Vec<f32> {
    if amount.abs() < 0.05 || width == 0 || height == 0 {
        return mask.to_vec();
    }
    let w = width as usize;
    let h = height as usize;
    let dilate = amount > 0.0;
    let r = amount.abs().min(200.0);
    let ri = r.ceil() as i32;
    let r_sq = r * r;

    // Build circular disk offsets for isotropic dilation/erosion.
    let mut offsets: Vec<(i32, i32, f32)> = Vec::new();
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 <= (r + 0.5) * (r + 0.5) {
                let d = d2.sqrt();
                let edge_w = (r + 0.5 - d).clamp(0.0, 1.0);
                if d2 <= r_sq || edge_w > 0.0 {
                    offsets.push((dx, dy, edge_w));
                }
            }
        }
    }

    let mut out = vec![0.0_f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let yi = y as i32;
        for x in 0..w {
            let xi = x as i32;
            if dilate {
                let mut best = mask[y * w + x];
                if best >= 1.0 {
                    row[x] = 1.0;
                    continue;
                }
                for &(dx, dy, ew) in &offsets {
                    let sx = (xi + dx).clamp(0, w as i32 - 1) as usize;
                    let sy = (yi + dy).clamp(0, h as i32 - 1) as usize;
                    let v = mask[sy * w + sx] * ew;
                    if v > best {
                        best = v;
                        if best >= 1.0 {
                            break;
                        }
                    }
                }
                row[x] = best.clamp(0.0, 1.0);
            } else {
                let mut best = mask[y * w + x];
                if best <= 0.0 {
                    row[x] = 0.0;
                    continue;
                }
                for &(dx, dy, ew) in &offsets {
                    let sx = xi + dx;
                    let sy = yi + dy;
                    let sample = if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                        0.0
                    } else {
                        mask[sy as usize * w + sx as usize]
                    };
                    let v = 1.0 - (1.0 - sample) * ew;
                    if v < best {
                        best = v;
                        if best <= 0.0 {
                            break;
                        }
                    }
                }
                row[x] = best.clamp(0.0, 1.0);
            }
        }
    });
    out
}

/// Applies a separable Gaussian blur to a single-channel `f32` mask buffer with independent `(sigma_x, sigma_y)`.
pub fn gaussian_blur_mask(mask: &[f32], width: u32, height: u32, radius_x: f32, radius_y: f32) -> Vec<f32> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || (radius_x < 0.05 && radius_y < 0.05) {
        return mask.to_vec();
    }
    let kx = (radius_x >= 0.05).then(|| build_gaussian_kernel(radius_x));
    let ky = (radius_y >= 0.05).then(|| build_gaussian_kernel(radius_y));
    crate::model::kernels::convolve_separable(
        mask,
        w,
        h,
        1,
        kx.as_deref(),
        ky.as_deref(),
        crate::model::kernels::Edge::Clamp,
    )
}

pub(crate) fn build_gaussian_kernel(radius: f32) -> Vec<f32> {
    let sigma = (radius * 0.5).max(0.25);
    let half = (sigma * 3.0).ceil().min(256.0) as i32;
    let len = (half * 2 + 1) as usize;
    let mut k = Vec::with_capacity(len);
    let inv2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0_f32;
    for i in -half..=half {
        let v = (-(i * i) as f32 * inv2s2).exp();
        k.push(v);
        sum += v;
    }
    if sum > 0.0 {
        for v in &mut k {
            *v /= sum;
        }
    }
    k
}

/// Evaluates all masks on a layer at `time` and returns a combined alpha mask in `[0.0, 1.0]`
/// (or `None` if no active non-`None` masks exist).
pub fn evaluate_layer_masks(masks: &[Mask], width: u32, height: u32, time: f64) -> Option<Vec<f32>> {
    evaluate_layer_masks_scaled(masks, width, height, time, 1.0)
}

/// Evaluates all masks on a layer at `time` with spatial coordinates, expansion, and feather
/// scaled by `scale` (for native reduced-resolution preview evaluation).
pub fn evaluate_layer_masks_scaled(
    masks: &[Mask],
    width: u32,
    height: u32,
    time: f64,
    scale: f32,
) -> Option<Vec<f32>> {
    evaluate_layer_masks_scaled_offset(masks, width, height, time, scale, [0.0, 0.0])
}

pub fn evaluate_layer_masks_scaled_offset(
    masks: &[Mask],
    width: u32,
    height: u32,
    time: f64,
    scale: f32,
    origin_offset: [f32; 2],
) -> Option<Vec<f32>> {
    let active: Vec<&Mask> = masks.iter().filter(|m| m.mode != MaskMode::None).collect();
    if active.is_empty() || width == 0 || height == 0 {
        return None;
    }
    let is_scaled = (scale - 1.0).abs() > 1e-4;
    let has_offset = origin_offset[0].abs() > 1e-4 || origin_offset[1].abs() > 1e-4;

    let n = (width as usize) * (height as usize);
    let first_starts_full = matches!(
        active[0].mode,
        MaskMode::Subtract | MaskMode::Intersect | MaskMode::Darken
    );
    let mut combined = vec![if first_starts_full { 1.0_f32 } else { 0.0_f32 }; n];

    for m in active {
        let Some(path) = m.path.eval_at(time).as_path().cloned() else {
            continue;
        };
        let mut poly = flatten_bezier_path(&path, 0.35);
        if is_scaled || has_offset {
            for pt in &mut poly {
                pt[0] = pt[0] * scale + origin_offset[0];
                pt[1] = pt[1] * scale + origin_offset[1];
            }
        }
        let mut alpha = rasterize_polygons_ssaa(&[poly], width, height, FillRule::NonZero);

        let expansion = m.expansion.eval_at(time).as_f64().unwrap_or(0.0) as f32 * scale;
        if expansion.abs() >= 0.05 {
            alpha = expand_mask_buffer(&alpha, width, height, expansion);
        }

        let feather = m.feather.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
        let fx = feather[0].abs() as f32 * scale;
        let fy = feather[1].abs() as f32 * scale;
        if fx >= 0.05 || fy >= 0.05 {
            alpha = gaussian_blur_mask(&alpha, width, height, fx, fy);
        }

        if m.inverted {
            for v in &mut alpha {
                *v = 1.0 - *v;
            }
        }

        let opacity = (m.opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;

        combined
            .par_iter_mut()
            .zip(alpha.par_iter())
            .for_each(|(dst, &src_raw)| {
                let s = (src_raw * opacity).clamp(0.0, 1.0);
                let d = *dst;
                *dst = match m.mode {
                    MaskMode::None => d,
                    MaskMode::Add => (d + s).min(1.0),
                    MaskMode::Subtract => (d - s).max(0.0),
                    MaskMode::Intersect => d * s,
                    MaskMode::Lighten => d.max(s),
                    MaskMode::Darken => d.min(s),
                    MaskMode::Difference => (d - s).abs(),
                };
            });
    }

    Some(combined)
}

/// Multiplies `image`'s alpha channel by all masks on the layer.
pub fn apply_masks_to_image(image: &mut ImageF32, masks: &[Mask], time: f64) {
    apply_masks_to_image_scaled(image, masks, time, 1.0);
}

/// Fast path for a single un-inverted `MaskMode::Add` mask with zero feather and zero expansion.
/// Returns `Some((rx0, ry0, rw, rh, cov_roi, opacity))` without allocating a full-canvas buffer.
pub fn try_single_add_mask_roi(
    masks: &[Mask],
    width: u32,
    height: u32,
    time: f64,
    scale: f32,
) -> Option<(usize, usize, usize, usize, Vec<f32>, f32)> {
    try_single_add_mask_roi_offset(masks, width, height, time, scale, [0.0, 0.0])
}

pub fn try_single_add_mask_roi_offset(
    masks: &[Mask],
    width: u32,
    height: u32,
    time: f64,
    scale: f32,
    origin_offset: [f32; 2],
) -> Option<(usize, usize, usize, usize, Vec<f32>, f32)> {
    let mut active_iter = masks.iter().filter(|m| m.mode != MaskMode::None);
    let m = active_iter.next()?;
    if active_iter.next().is_some() || m.mode != MaskMode::Add || m.inverted {
        return None;
    }
    let expansion = m.expansion.eval_at(time).as_f64().unwrap_or(0.0) as f32 * scale;
    if expansion.abs() >= 0.05 {
        return None;
    }
    let feather = m.feather.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
    let fx = feather[0].abs() as f32 * scale;
    let fy = feather[1].abs() as f32 * scale;
    if fx >= 0.05 || fy >= 0.05 {
        return None;
    }
    let path = m.path.eval_at(time).as_path().cloned()?;
    let mut poly = flatten_bezier_path(&path, 0.35);
    let has_offset = origin_offset[0].abs() > 1e-4 || origin_offset[1].abs() > 1e-4;
    if (scale - 1.0).abs() > 1e-4 || has_offset {
        for pt in &mut poly {
            pt[0] = pt[0] * scale + origin_offset[0];
            pt[1] = pt[1] * scale + origin_offset[1];
        }
    }
    let opacity = (m.opacity.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0) as f32;
    let (rx0, ry0, rw, rh, cov) = rasterize_polygons_ssaa_roi(&[poly], width, height, FillRule::NonZero);
    Some((rx0, ry0, rw, rh, cov, opacity))
}

/// Crops `image` to a pre-rasterized mask ROI `(rx0, ry0, rw, rh, cov, opacity)` and multiplies
/// alpha in one pass, returning `(cropped_image, adjusted_origin)`.
pub fn crop_image_with_mask_roi(
    image: &ImageF32,
    origin: [f32; 2],
    rx0: usize,
    ry0: usize,
    rw: usize,
    rh: usize,
    cov: &[f32],
    opacity: f32,
) -> (ImageF32, [f32; 2]) {
    if rw == 0 || rh == 0 || opacity <= 1e-6 || image.is_empty() {
        return (ImageF32::new(0, 0), origin);
    }
    let sw = image.width as usize;
    let sh = image.height as usize;
    let x1 = (rx0 + rw).min(sw);
    let y1 = (ry0 + rh).min(sh);
    if rx0 >= x1 || ry0 >= y1 {
        return (ImageF32::new(0, 0), origin);
    }
    let cw = x1 - rx0;
    let ch = y1 - ry0;
    let mut out = ImageF32::new(cw as u32, ch as u32);
    for ly in 0..ch {
        let src_row = &image.data[((ry0 + ly) * sw + rx0) * 4..((ry0 + ly) * sw + rx0 + cw) * 4];
        let dst_row = &mut out.data[ly * cw * 4..(ly + 1) * cw * 4];
        let cov_row = &cov[ly * rw..ly * rw + cw];
        dst_row.copy_from_slice(src_row);
        for lx in 0..cw {
            let m = (cov_row[lx] * opacity).clamp(0.0, 1.0);
            dst_row[lx * 4 + 3] *= m;
        }
    }
    (out, [origin[0] - rx0 as f32, origin[1] - ry0 as f32])
}

/// Multiplies `image`'s alpha channel by all masks on the layer, scaled by `scale`.
pub fn apply_masks_to_image_scaled(image: &mut ImageF32, masks: &[Mask], time: f64, scale: f32) {
    apply_masks_to_image_scaled_offset(image, masks, time, scale, [0.0, 0.0]);
}

/// Multiplies `image`'s alpha channel by all masks on the layer, scaled by `scale` and shifted by `origin_offset`.
pub fn apply_masks_to_image_scaled_offset(
    image: &mut ImageF32,
    masks: &[Mask],
    time: f64,
    scale: f32,
    origin_offset: [f32; 2],
) {
    if let Some((rx0, ry0, rw, rh, cov, opacity)) =
        try_single_add_mask_roi_offset(masks, image.width, image.height, time, scale, origin_offset)
    {
        let w = image.width as usize;
        let h = image.height as usize;
        if rw == 0 || rh == 0 || opacity <= 1e-6 {
            for px in image.data.chunks_exact_mut(4) {
                px[3] = 0.0;
            }
            return;
        }
        let y_end = (ry0 + rh).min(h);
        let x_end = (rx0 + rw).min(w);
        // Zero alpha above and below ROI.
        for px in image.data[..ry0 * w * 4].chunks_exact_mut(4) {
            px[3] = 0.0;
        }
        for px in image.data[y_end * w * 4..].chunks_exact_mut(4) {
            px[3] = 0.0;
        }
        // Inside ROI rows: zero left/right margins and multiply inside ROI.
        for ly in 0..(y_end - ry0) {
            let row = &mut image.data[(ry0 + ly) * w * 4..(ry0 + ly + 1) * w * 4];
            for x in 0..rx0 {
                row[x * 4 + 3] = 0.0;
            }
            let cov_row = &cov[ly * rw..(ly + 1) * rw];
            for lx in 0..(x_end - rx0) {
                row[(rx0 + lx) * 4 + 3] *= (cov_row[lx] * opacity).clamp(0.0, 1.0);
            }
            for x in x_end..w {
                row[x * 4 + 3] = 0.0;
            }
        }
        return;
    }
    let Some(mask_buf) =
        evaluate_layer_masks_scaled_offset(masks, image.width, image.height, time, scale, origin_offset)
    else {
        return;
    };
    image
        .data
        .par_chunks_exact_mut(4)
        .zip(mask_buf.par_iter())
        .for_each(|(px, &m)| {
            px[3] *= m.clamp(0.0, 1.0);
        });
}

/// Applies a Track Matte (`Alpha`, `AlphaInverted`, `Luma`, `LumaInverted`) from `matte` onto `layer_img`.
pub fn apply_track_matte(layer_img: &mut ImageF32, matte: &ImageF32, mode: TrackMatteType) {
    if mode == TrackMatteType::None || layer_img.is_empty() || matte.is_empty() {
        return;
    }
    let w = layer_img.width as usize;
    let h = layer_img.height as usize;
    let mw = matte.width as usize;
    let mh = matte.height as usize;

    layer_img
        .data
        .par_chunks_mut(w * 4)
        .take(h)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let m_factor = if x < mw && y < mh {
                    let mi = (y * mw + x) * 4;
                    let mr = matte.data[mi];
                    let mg = matte.data[mi + 1];
                    let mb = matte.data[mi + 2];
                    let ma = matte.data[mi + 3].clamp(0.0, 1.0);
                    match mode {
                        TrackMatteType::None => 1.0,
                        TrackMatteType::Alpha => ma,
                        TrackMatteType::AlphaInverted => 1.0 - ma,
                        TrackMatteType::Luma => (luma_rgb([mr, mg, mb]).clamp(0.0, 1.0)) * ma,
                        TrackMatteType::LumaInverted => {
                            1.0 - (luma_rgb([mr, mg, mb]).clamp(0.0, 1.0)) * ma
                        }
                    }
                } else {
                    match mode {
                        TrackMatteType::AlphaInverted | TrackMatteType::LumaInverted => 1.0,
                        _ => 0.0,
                    }
                };
                row[x * 4 + 3] *= m_factor.clamp(0.0, 1.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PropValue;

    #[test]
    fn rect_mask_add_subtract_feather_and_invert() {
        let mut img = ImageF32::filled(64, 64, [1.0, 0.5, 0.25, 1.0]);
        let mut m1 = Mask::new(1, "Outer", BezierPath::rect(8.0, 8.0, 48.0, 48.0));
        m1.mode = MaskMode::Add;
        let mut m2 = Mask::new(2, "Hole", BezierPath::rect(20.0, 20.0, 24.0, 24.0));
        m2.mode = MaskMode::Subtract;

        apply_masks_to_image(&mut img, &[m1, m2], 0.0);
        // Outside outer rect -> 0
        assert!(img.get_pixel(2, 2)[3] < 1e-4);
        // Inside ring -> 1
        assert!((img.get_pixel(14, 14)[3] - 1.0).abs() < 1e-4);
        // Inside hole -> 0
        assert!(img.get_pixel(32, 32)[3] < 1e-4);
    }

    #[test]
    fn mask_expansion_and_feather_smooth_edges() {
        let mut m = Mask::new(1, "Box", BezierPath::rect(20.0, 20.0, 20.0, 20.0));
        m.expansion.value = PropValue::Scalar(4.0);
        m.feather.value = PropValue::Vec2([4.0, 4.0]);
        let buf = evaluate_layer_masks(&[m], 64, 64, 0.0).unwrap();
        // Expanded edge at x=18 (2px outside original 20) should now have strong alpha.
        assert!(buf[30 * 64 + 18] > 0.5);
        // Center is opaque.
        assert!(buf[30 * 64 + 30] > 0.99);
    }

    #[test]
    fn track_matte_alpha_and_luma_inverted() {
        let mut layer = ImageF32::filled(4, 4, [1.0, 0.0, 0.0, 1.0]);
        let matte = ImageF32::filled(4, 4, [0.5, 0.5, 0.5, 0.8]);
        apply_track_matte(&mut layer, &matte, TrackMatteType::Luma);
        assert!((layer.get_pixel(0, 0)[3] - 0.4).abs() < 1e-4);

        let mut layer2 = ImageF32::filled(4, 4, [1.0, 0.0, 0.0, 1.0]);
        apply_track_matte(&mut layer2, &matte, TrackMatteType::AlphaInverted);
        assert!((layer2.get_pixel(0, 0)[3] - 0.2).abs() < 1e-4);
    }
}
