//! High-performance image kernels shared by the compositor, text engine and effects.
//!
//! The separable convolution here is a drop-in replacement for the naive
//! `for y { for x { for tap { acc += p * w } } }` loops it superseded: each output sample is
//! accumulated over the same taps in the same ascending order starting from `0.0`, so results are
//! numerically identical — it is just restructured to be fast:
//!
//! * **Auto region-of-interest** — only the bounding box of non-zero input (grown by the kernel
//!   radius) is convolved. A glow on a small title inside a 1920×1080 layer touches a fraction of
//!   the pixels. Pixels outside that box are provably zero for both edge modes.
//! * **Row-parallel** horizontal and vertical passes on the rayon pool.
//! * **Branch-free inner loops** over padded rows / whole row slices that LLVM auto-vectorises.

#![forbid(unsafe_code)]

use std::cell::Cell;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Rendering quality mode controlling exact vs. fast approximate preview paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RenderQuality {
    /// Exact reference math (bit-identical CPU kernels, full ray-traced soft shadows, 24-tap rays).
    #[default]
    Full,
    /// Fast interactive preview (pyramid blurs for large radii, 10-tap light rays, 3-sample soft shadows).
    Draft,
}

impl RenderQuality {
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" | "best" | "exact" | "final" => Some(Self::Full),
            "draft" | "fast" | "preview" => Some(Self::Draft),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Draft => "draft",
        }
    }
}

thread_local! {
    static THREAD_QUALITY: Cell<RenderQuality> = const { Cell::new(RenderQuality::Full) };
}

/// Returns the active thread-local render quality (`Full` by default).
#[inline]
pub fn active_quality() -> RenderQuality {
    THREAD_QUALITY.with(|c| c.get())
}

/// Runs `f` with a thread-local [`RenderQuality`] override, restoring the previous value on exit.
pub fn with_quality<R>(quality: RenderQuality, f: impl FnOnce() -> R) -> R {
    struct Reset(RenderQuality);
    impl Drop for Reset {
        fn drop(&mut self) {
            THREAD_QUALITY.with(|c| c.set(self.0));
        }
    }
    let prev = THREAD_QUALITY.with(|c| c.replace(quality));
    let _guard = Reset(prev);
    f()
}

/// Out-of-bounds sampling behaviour for convolution taps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Repeat the nearest edge pixel (`get_pixel_clamped`).
    Clamp,
    /// Treat samples outside the image as transparent black (`get_pixel`).
    Zero,
}

/// Normalised Gaussian weights for taps `-radius..=radius` (divides by the sum, like the legacy
/// per-effect kernels).
pub fn gaussian_weights(sigma: f32, radius: i32) -> Vec<f32> {
    let r = radius.max(0);
    let inv2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut k = Vec::with_capacity((2 * r + 1) as usize);
    let mut sum = 0.0_f32;
    for i in -r..=r {
        let wt = (-(i * i) as f32 * inv2s2).exp();
        k.push(wt);
        sum += wt;
    }
    for wt in &mut k {
        *wt /= sum;
    }
    k
}

/// Bounding box `[x0, y0, x1, y1)` of pixels with any non-zero channel, or `None` when all zero.
pub fn nonzero_bounds(data: &[f32], w: usize, h: usize, ch: usize) -> Option<[usize; 4]> {
    bounds_from_extents(&row_extents(data, w, h, ch))
}

/// Exact separable convolution of an interleaved `ch`-channel float buffer.
///
/// `kx` / `ky` are odd-length tap weights centred on the output pixel (`None` skips that pass).
/// Returns a new `w * h * ch` buffer.
pub fn convolve_separable(
    src: &[f32],
    w: usize,
    h: usize,
    ch: usize,
    kx: Option<&[f32]>,
    ky: Option<&[f32]>,
    edge: Edge,
) -> Vec<f32> {
    let total = w * h * ch;
    if total == 0 || src.len() < total {
        return src.to_vec();
    }
    if kx.is_none() && ky.is_none() {
        return src[..total].to_vec();
    }
    let extents = row_extents(src, w, h, ch);
    convolve_separable_with_extents(src, w, h, ch, kx, ky, edge, &extents)
}

/// Exact separable convolution reusing precomputed [`row_extents`] (avoids scanning `src` twice
/// when multiple blur radii share the same input buffer, such as Glow's dual-sigma halos).
#[allow(clippy::too_many_arguments)]
pub fn convolve_separable_with_extents(
    src: &[f32],
    w: usize,
    h: usize,
    ch: usize,
    kx: Option<&[f32]>,
    ky: Option<&[f32]>,
    edge: Edge,
    extents: &[Option<(usize, usize)>],
) -> Vec<f32> {
    let total = w * h * ch;
    if total == 0 || src.len() < total {
        return src.to_vec();
    }
    if kx.is_none() && ky.is_none() {
        return src[..total].to_vec();
    }
    let rx = kx.map_or(0, |k| k.len() / 2);
    let ry = ky.map_or(0, |k| k.len() / 2);

    let Some(b) = bounds_from_extents(extents) else {
        return vec![0.0_f32; total];
    };
    // Region that can receive non-zero output (one guard pixel beyond the kernel reach).
    let x0 = b[0].saturating_sub(rx + 1);
    let x1 = (b[2] + rx + 1).min(w);
    let y0 = b[1].saturating_sub(ry + 1);
    let y1 = (b[3] + ry + 1).min(h);

    // Draft quality: downsample-blur-upsample pyramid inside ROI for large radii.
    if active_quality() == RenderQuality::Draft && (rx >= 6 || ry >= 6) && (x1 - x0) >= 16 && (y1 - y0) >= 16 {
        let factor = if rx >= 18 || ry >= 18 { 4usize } else { 2usize };
        return convolve_draft_pyramid(src, w, h, ch, kx, ky, edge, [x0, y0, x1, y1], factor);
    }

    // GPU compute fast path (active when hardware GPU is available in Auto mode, or when forced).
    if let Some(gpu_out) = crate::gpu::try_convolve_separable(src, w, h, ch, kx, ky, edge, [x0, y0, x1, y1]) {
        return gpu_out;
    }

    let mut out = vec![0.0_f32; total];
    let cw = x1 - x0;
    let ch_rows = y1 - y0;
    let seg = cw * ch;
    let row_len = w * ch;

    // ---- Horizontal pass over rows y0..y1 -> tmp (ch_rows x seg, columns x0..x1) ----
    // Each row only computes the columns its own non-zero span can reach; the rest stay zero.
    // Taps are unrolled 4-at-a-time in exact ascending order, cutting memory traffic 4x while
    // remaining bit-identical to the 1-tap accumulation.
    let mut tmp = vec![0.0_f32; ch_rows * seg];
    let tmp_ext: Vec<Option<(usize, usize)>> = match kx {
        Some(k) => tmp
            .par_chunks_mut(seg)
            .enumerate()
            .map_init(Vec::<f32>::new, |pad, (r_off, trow)| {
                let y = y0 + r_off;
                let (e0, e1) = extents[y]?;
                let ox0 = e0.saturating_sub(rx + 1).max(x0);
                let ox1 = (e1 + rx + 1).min(x1);
                let ocw = ox1 - ox0;
                let pad_px = ocw + 2 * rx;
                pad.clear();
                pad.resize(pad_px * ch, 0.0);
                let srow = &src[y * row_len..(y + 1) * row_len];
                for p in 0..pad_px {
                    let sx = ox0 as isize + p as isize - rx as isize;
                    let dst = &mut pad[p * ch..(p + 1) * ch];
                    if sx >= 0 && (sx as usize) < w {
                        let s = sx as usize * ch;
                        dst.copy_from_slice(&srow[s..s + ch]);
                    } else if edge == Edge::Clamp {
                        let s = sx.clamp(0, w as isize - 1) as usize * ch;
                        dst.copy_from_slice(&srow[s..s + ch]);
                    }
                }
                let oseg = &mut trow[(ox0 - x0) * ch..(ox1 - x0) * ch];
                let olen = ocw * ch;
                let mut i = 0usize;
                while i + 4 <= k.len() {
                    let (w0, w1, w2, w3) = (k[i], k[i + 1], k[i + 2], k[i + 3]);
                    let s0 = &pad[i * ch..i * ch + olen];
                    let s1 = &pad[(i + 1) * ch..(i + 1) * ch + olen];
                    let s2 = &pad[(i + 2) * ch..(i + 2) * ch + olen];
                    let s3 = &pad[(i + 3) * ch..(i + 3) * ch + olen];
                    for idx in 0..olen {
                        let mut acc = oseg[idx];
                        acc += s0[idx] * w0;
                        acc += s1[idx] * w1;
                        acc += s2[idx] * w2;
                        acc += s3[idx] * w3;
                        oseg[idx] = acc;
                    }
                    i += 4;
                }
                while i < k.len() {
                    let wt = k[i];
                    let s = &pad[i * ch..i * ch + olen];
                    for (o, v) in oseg.iter_mut().zip(s) {
                        *o += *v * wt;
                    }
                    i += 1;
                }
                Some((ox0, ox1))
            })
            .collect(),
        None => tmp
            .par_chunks_mut(seg)
            .enumerate()
            .map(|(r_off, trow)| {
                let y = y0 + r_off;
                trow.copy_from_slice(&src[y * row_len + x0 * ch..y * row_len + x1 * ch]);
                extents[y]
            })
            .collect(),
    };

    // ---- Vertical pass: output rows y0..y1 ----
    let out_rows = &mut out[y0 * row_len..y1 * row_len];
    match ky {
        Some(k) => {
            out_rows.par_chunks_mut(row_len).enumerate().for_each(|(off, orow)| {
                let y = (y0 + off) as isize;
                // Gather active vertical taps in exact ascending order, then process 4 at a time
                // when they share the same horizontal span (common case for dense/bounded ROIs).
                let mut active: Vec<(usize, usize, usize, f32)> = Vec::with_capacity(k.len());
                for (i, &wt) in k.iter().enumerate() {
                    let mut sy = y + i as isize - ry as isize;
                    if sy < 0 || sy >= h as isize {
                        if edge == Edge::Zero {
                            continue;
                        }
                        sy = sy.clamp(0, h as isize - 1);
                    }
                    let sy = sy as usize;
                    if sy < y0 || sy >= y1 {
                        continue;
                    }
                    let Some((a, b)) = tmp_ext[sy - y0] else {
                        continue;
                    };
                    active.push((sy - y0, a, b, wt));
                }
                let mut idx = 0usize;
                while idx + 4 <= active.len() {
                    let (r0, a0, b0, w0) = active[idx];
                    let (r1, a1, b1, w1) = active[idx + 1];
                    let (r2, a2, b2, w2) = active[idx + 2];
                    let (r3, a3, b3, w3) = active[idx + 3];
                    if a0 == a1 && a1 == a2 && a2 == a3 && b0 == b1 && b1 == b2 && b2 == b3 {
                        let start = (a0 - x0) * ch;
                        let end = (b0 - x0) * ch;
                        let len = end - start;
                        let t0 = &tmp[r0 * seg + start..r0 * seg + end];
                        let t1 = &tmp[r1 * seg + start..r1 * seg + end];
                        let t2 = &tmp[r2 * seg + start..r2 * seg + end];
                        let t3 = &tmp[r3 * seg + start..r3 * seg + end];
                        let oseg = &mut orow[a0 * ch..b0 * ch];
                        for j in 0..len {
                            let mut acc = oseg[j];
                            acc += t0[j] * w0;
                            acc += t1[j] * w1;
                            acc += t2[j] * w2;
                            acc += t3[j] * w3;
                            oseg[j] = acc;
                        }
                        idx += 4;
                        continue;
                    }
                    let trow = &tmp[r0 * seg + (a0 - x0) * ch..r0 * seg + (b0 - x0) * ch];
                    let oseg = &mut orow[a0 * ch..b0 * ch];
                    for (o, v) in oseg.iter_mut().zip(trow) {
                        *o += *v * w0;
                    }
                    idx += 1;
                }
                while idx < active.len() {
                    let (r0, a0, b0, w0) = active[idx];
                    let trow = &tmp[r0 * seg + (a0 - x0) * ch..r0 * seg + (b0 - x0) * ch];
                    let oseg = &mut orow[a0 * ch..b0 * ch];
                    for (o, v) in oseg.iter_mut().zip(trow) {
                        *o += *v * w0;
                    }
                    idx += 1;
                }
            });
        }
        None => {
            out_rows.par_chunks_mut(row_len).enumerate().for_each(|(off, orow)| {
                orow[x0 * ch..x1 * ch].copy_from_slice(&tmp[off * seg..(off + 1) * seg]);
            });
        }
    }
    out
}

/// Fast approximate pyramid blur used exclusively in [`RenderQuality::Draft`]:
/// box-downsamples only the active ROI `[x0..x1, y0..y1)` by `factor` (2 or 4), convolves with
/// subsampled/renormalised kernels, and bilinear-upsamples back into `[x0..x1, y0..y1)`.
#[allow(clippy::too_many_arguments)]
fn convolve_draft_pyramid(
    src: &[f32],
    w: usize,
    h: usize,
    ch: usize,
    kx: Option<&[f32]>,
    ky: Option<&[f32]>,
    edge: Edge,
    roi: [usize; 4],
    factor: usize,
) -> Vec<f32> {
    let [x0, y0, x1, y1] = roi;
    let rw = x1 - x0;
    let rh = y1 - y0;
    let dw = rw.div_ceil(factor).max(1);
    let dh = rh.div_ceil(factor).max(1);
    let mut small = vec![0.0_f32; dw * dh * ch];
    let row_len = w * ch;
    let drow_len = dw * ch;

    small.par_chunks_mut(drow_len).enumerate().for_each(|(dy, drow)| {
        let sy0 = y0 + dy * factor;
        let sy1 = (sy0 + factor).min(y1);
        for dx in 0..dw {
            let sx0 = x0 + dx * factor;
            let sx1 = (sx0 + factor).min(x1);
            let cnt = ((sy1 - sy0) * (sx1 - sx0)) as f32;
            let inv = 1.0 / cnt.max(1.0);
            let di = dx * ch;
            for sy in sy0..sy1 {
                let sbase = sy * row_len;
                for sx in sx0..sx1 {
                    let si = sbase + sx * ch;
                    for c in 0..ch {
                        drow[di + c] += src[si + c];
                    }
                }
            }
            for c in 0..ch {
                drow[di + c] *= inv;
            }
        }
    });

    let downsample_kernel = |k: &[f32]| -> Vec<f32> {
        let r = k.len() / 2;
        let dr = (r / factor).max(1);
        let mut dk = Vec::with_capacity(2 * dr + 1);
        let mut sum = 0.0_f32;
        for i in -(dr as isize)..=(dr as isize) {
            let orig_i = (r as isize + i * factor as isize).clamp(0, k.len() as isize - 1) as usize;
            let v = k[orig_i];
            dk.push(v);
            sum += v;
        }
        if sum > 1e-8 {
            for v in &mut dk {
                *v /= sum;
            }
        }
        dk
    };

    let dkx = kx.map(downsample_kernel);
    let dky = ky.map(downsample_kernel);
    let blurred_small = with_quality(RenderQuality::Full, || {
        convolve_separable(&small, dw, dh, ch, dkx.as_deref(), dky.as_deref(), edge)
    });

    // Bilinear upsample back strictly into [x0..x1, y0..y1).
    let mut out = vec![0.0_f32; w * h * ch];
    let sx_scale = dw as f32 / rw as f32;
    let sy_scale = dh as f32 / rh as f32;
    out[y0 * row_len..y1 * row_len]
        .par_chunks_mut(row_len)
        .enumerate()
        .for_each(|(off_y, orow)| {
            let fy_full = ((off_y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (dh - 1) as f32);
            let sy0 = fy_full.floor() as usize;
            let sy1 = (sy0 + 1).min(dh - 1);
            let ty = fy_full - sy0 as f32;
            let wy0 = 1.0 - ty;
            let wy1 = ty;
            let r0 = &blurred_small[sy0 * drow_len..(sy0 + 1) * drow_len];
            let r1 = &blurred_small[sy1 * drow_len..(sy1 + 1) * drow_len];
            for off_x in 0..rw {
                let fx_full = ((off_x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (dw - 1) as f32);
                let sx0 = fx_full.floor() as usize;
                let sx1 = (sx0 + 1).min(dw - 1);
                let tx = fx_full - sx0 as f32;
                let w00 = (1.0 - tx) * wy0;
                let w10 = tx * wy0;
                let w01 = (1.0 - tx) * wy1;
                let w11 = tx * wy1;
                let o = &mut orow[(x0 + off_x) * ch..(x0 + off_x + 1) * ch];
                let i0 = sx0 * ch;
                let i1 = sx1 * ch;
                for c in 0..ch {
                    o[c] = r0[i0 + c] * w00 + r0[i1 + c] * w10 + r1[i0 + c] * w01 + r1[i1 + c] * w11;
                }
            }
        });
    out
}

/// Per-row `[first, last + 1)` pixel-column span of non-zero samples (`None` for all-zero rows).
pub fn row_extents(data: &[f32], w: usize, h: usize, ch: usize) -> Vec<Option<(usize, usize)>> {
    if w == 0 || h == 0 || ch == 0 || data.len() < w * h * ch {
        return Vec::new();
    }
    let row_len = w * ch;
    data[..h * row_len]
        .par_chunks(row_len)
        .map(|row| {
            let first = row.iter().position(|v| *v != 0.0)?;
            let last = row.iter().rposition(|v| *v != 0.0)?;
            Some((first / ch, last / ch + 1))
        })
        .collect()
}

fn bounds_from_extents(extents: &[Option<(usize, usize)>]) -> Option<[usize; 4]> {
    let mut b = [usize::MAX, usize::MAX, 0, 0];
    for (y, r) in extents.iter().enumerate() {
        if let Some((x0, x1)) = *r {
            b[0] = b[0].min(x0);
            b[2] = b[2].max(x1);
            if b[1] == usize::MAX {
                b[1] = y;
            }
            b[3] = y + 1;
        }
    }
    if b[1] == usize::MAX { None } else { Some(b) }
}

/// Applies `f(pixel_index, rgba)` to every RGBA pixel of `data` in parallel (row-chunked).
pub fn par_for_each_pixel(data: &mut [f32], width: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    if width == 0 {
        return;
    }
    let row_len = width * 4;
    data.par_chunks_mut(row_len).enumerate().for_each(|(y, row)| {
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            f(y * width + x, px);
        }
    });
}


/// Computes 3 integer box-blur radii whose combined variance closely matches `sigma^2`
/// (Peter Kovesi's exact discrete-variance box-filtering approximation to a Gaussian).
#[inline]
pub fn kovesi_box_radii(sigma: f32) -> [usize; 3] {
    if !sigma.is_finite() || sigma <= 0.0 {
        return [0, 0, 0];
    }
    let s2 = (sigma as f64) * (sigma as f64);
    let w_ideal = (4.0 * s2 + 1.0).sqrt();
    let mut wl = w_ideal.floor() as isize;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let wf = wl as f64;
    let m_ideal = (12.0 * s2 - 3.0 * wf * wf - 12.0 * wf - 9.0) / (-4.0 * wf - 4.0);
    let m = (m_ideal.round() as isize).clamp(0, 3) as usize;
    let rl = ((wl - 1) / 2) as usize;
    let ru = ((wu - 1) / 2) as usize;
    [
        if 0 < m { rl } else { ru },
        if 1 < m { rl } else { ru },
        if 2 < m { rl } else { ru },
    ]
}

#[inline]
fn allow_inner_par(pixels: usize) -> bool {
    rayon::current_thread_index().is_none() && pixels >= 65_536
}

fn box_h_4ch_into(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, edge: Edge) {
    if r == 0 || w == 0 || h == 0 {
        dst[..w * h * 4].copy_from_slice(&src[..w * h * 4]);
        return;
    }
    let norm = 1.0_f32 / (2 * r + 1) as f32;
    let clamp_edge = edge == Edge::Clamp;
    let row_len = w * 4;
    let proc_row = |(srow, drow): (&[f32], &mut [f32])| {
        let mut acc = [0.0_f32; 4];
        let inside = r.min(w - 1);
        for x in 0..=inside {
            let o = x * 4;
            acc[0] += srow[o];
            acc[1] += srow[o + 1];
            acc[2] += srow[o + 2];
            acc[3] += srow[o + 3];
        }
        if clamp_edge {
            let left_cnt = r as f32;
            let right_cnt = (r - inside) as f32;
            acc[0] += srow[0] * left_cnt;
            acc[1] += srow[1] * left_cnt;
            acc[2] += srow[2] * left_cnt;
            acc[3] += srow[3] * left_cnt;
            if right_cnt > 0.0 {
                let last = (w - 1) * 4;
                acc[0] += srow[last] * right_cnt;
                acc[1] += srow[last + 1] * right_cnt;
                acc[2] += srow[last + 2] * right_cnt;
                acc[3] += srow[last + 3] * right_cnt;
            }
        }
        let first = [srow[0], srow[1], srow[2], srow[3]];
        let last_off = (w - 1) * 4;
        let last = [srow[last_off], srow[last_off + 1], srow[last_off + 2], srow[last_off + 3]];

        let int_start = r.min(w);
        let int_end = w.saturating_sub(r + 1).max(int_start);

        for x in 0..int_start {
            let o = x * 4;
            drow[o] = acc[0] * norm;
            drow[o + 1] = acc[1] * norm;
            drow[o + 2] = acc[2] * norm;
            drow[o + 3] = acc[3] * norm;
            let add_idx = x + r + 1;
            let add = if add_idx < w {
                let a = add_idx * 4;
                [srow[a], srow[a + 1], srow[a + 2], srow[a + 3]]
            } else if clamp_edge {
                last
            } else {
                [0.0; 4]
            };
            let sub = if clamp_edge { first } else { [0.0; 4] };
            acc[0] += add[0] - sub[0];
            acc[1] += add[1] - sub[1];
            acc[2] += add[2] - sub[2];
            acc[3] += add[3] - sub[3];
        }

        for x in int_start..int_end {
            let o = x * 4;
            drow[o] = acc[0] * norm;
            drow[o + 1] = acc[1] * norm;
            drow[o + 2] = acc[2] * norm;
            drow[o + 3] = acc[3] * norm;
            let a = (x + r + 1) * 4;
            let s = (x - r) * 4;
            acc[0] += srow[a] - srow[s];
            acc[1] += srow[a + 1] - srow[s + 1];
            acc[2] += srow[a + 2] - srow[s + 2];
            acc[3] += srow[a + 3] - srow[s + 3];
        }

        for x in int_end..w {
            let o = x * 4;
            drow[o] = acc[0] * norm;
            drow[o + 1] = acc[1] * norm;
            drow[o + 2] = acc[2] * norm;
            drow[o + 3] = acc[3] * norm;
            let add_idx = x + r + 1;
            let add = if add_idx < w {
                let a = add_idx * 4;
                [srow[a], srow[a + 1], srow[a + 2], srow[a + 3]]
            } else if clamp_edge {
                last
            } else {
                [0.0; 4]
            };
            let sub = if x >= r {
                let s = (x - r) * 4;
                [srow[s], srow[s + 1], srow[s + 2], srow[s + 3]]
            } else if clamp_edge {
                first
            } else {
                [0.0; 4]
            };
            acc[0] += add[0] - sub[0];
            acc[1] += add[1] - sub[1];
            acc[2] += add[2] - sub[2];
            acc[3] += add[3] - sub[3];
        }
    };
    if allow_inner_par(w * h) {
        src[..h * row_len]
            .par_chunks_exact(row_len)
            .zip(dst[..h * row_len].par_chunks_exact_mut(row_len))
            .for_each(proc_row);
    } else {
        src[..h * row_len]
            .chunks_exact(row_len)
            .zip(dst[..h * row_len].chunks_exact_mut(row_len))
            .for_each(proc_row);
    }
}

fn box_v_4ch_into(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, edge: Edge) {
    if r == 0 || w == 0 || h == 0 {
        dst[..w * h * 4].copy_from_slice(&src[..w * h * 4]);
        return;
    }
    let norm = 1.0_f32 / (2 * r + 1) as f32;
    let clamp_edge = edge == Edge::Clamp;
    let row_len = w * 4;
    let block = (4 * r).clamp(64, 256);
    let first_row = &src[..row_len];
    let last_row = &src[(h - 1) * row_len..h * row_len];

    let proc_block = |(bi, dchunk): (usize, &mut [f32])| {
        let ya = (bi * block) as isize;
        let rows_in_chunk = dchunk.len() / row_len;
        let mut acc = vec![0.0_f32; row_len];
        let lo = ya - r as isize;
        let hi = ya + r as isize;
        let y_start = lo.max(0) as usize;
        let y_end = hi.min(h as isize - 1) as usize;
        for y in y_start..=y_end {
            let srow = &src[y * row_len..(y + 1) * row_len];
            for (a, &s) in acc.iter_mut().zip(srow) {
                *a += s;
            }
        }
        if clamp_edge {
            let above = (-lo).max(0) as f32;
            let below = (hi - (h as isize - 1)).max(0) as f32;
            if above > 0.0 {
                for (a, &s) in acc.iter_mut().zip(first_row) {
                    *a += s * above;
                }
            }
            if below > 0.0 {
                for (a, &s) in acc.iter_mut().zip(last_row) {
                    *a += s * below;
                }
            }
        }
        for yy in 0..rows_in_chunk {
            let y = ya + yy as isize;
            let drow = &mut dchunk[yy * row_len..(yy + 1) * row_len];
            for (d, &a) in drow.iter_mut().zip(&acc) {
                *d = a * norm;
            }
            let add_y = y + r as isize + 1;
            let sub_y = y - r as isize;
            let add_row = if add_y < 0 {
                clamp_edge.then_some(first_row)
            } else if add_y as usize >= h {
                clamp_edge.then_some(last_row)
            } else {
                Some(&src[add_y as usize * row_len..(add_y as usize + 1) * row_len])
            };
            let sub_row = if sub_y < 0 {
                clamp_edge.then_some(first_row)
            } else if sub_y as usize >= h {
                clamp_edge.then_some(last_row)
            } else {
                Some(&src[sub_y as usize * row_len..(sub_y as usize + 1) * row_len])
            };
            match (add_row, sub_row) {
                (Some(add), Some(sub)) => {
                    for ((a, &p), &q) in acc.iter_mut().zip(add).zip(sub) {
                        *a += p - q;
                    }
                }
                (Some(add), None) => {
                    for (a, &p) in acc.iter_mut().zip(add) {
                        *a += p;
                    }
                }
                (None, Some(sub)) => {
                    for (a, &q) in acc.iter_mut().zip(sub) {
                        *a -= q;
                    }
                }
                (None, None) => {}
            }
        }
    };
    if allow_inner_par(w * h) && h > block {
        dst[..h * row_len]
            .par_chunks_mut(block * row_len)
            .enumerate()
            .for_each(proc_block);
    } else {
        dst[..h * row_len]
            .chunks_mut(block * row_len)
            .enumerate()
            .for_each(proc_block);
    }
}

fn box_h_1ch_into(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, edge: Edge) {
    if r == 0 || w == 0 || h == 0 {
        dst[..w * h].copy_from_slice(&src[..w * h]);
        return;
    }
    let norm = 1.0_f32 / (2 * r + 1) as f32;
    let clamp_edge = edge == Edge::Clamp;
    let proc_row = |(srow, drow): (&[f32], &mut [f32])| {
        let mut acc = 0.0_f32;
        let inside = r.min(w - 1);
        for &v in &srow[..=inside] {
            acc += v;
        }
        let first = srow[0];
        let last = srow[w - 1];
        if clamp_edge {
            acc += first * (r as f32);
            let right_cnt = (r - inside) as f32;
            if right_cnt > 0.0 {
                acc += last * right_cnt;
            }
        }
        let int_start = r.min(w);
        let int_end = w.saturating_sub(r + 1).max(int_start);
        for x in 0..int_start {
            drow[x] = acc * norm;
            let add = if x + r + 1 < w { srow[x + r + 1] } else if clamp_edge { last } else { 0.0 };
            let sub = if clamp_edge { first } else { 0.0 };
            acc += add - sub;
        }
        for x in int_start..int_end {
            drow[x] = acc * norm;
            acc += srow[x + r + 1] - srow[x - r];
        }
        for x in int_end..w {
            drow[x] = acc * norm;
            let add = if x + r + 1 < w { srow[x + r + 1] } else if clamp_edge { last } else { 0.0 };
            let sub = if x >= r { srow[x - r] } else if clamp_edge { first } else { 0.0 };
            acc += add - sub;
        }
    };
    if allow_inner_par(w * h) {
        src[..w * h]
            .par_chunks_exact(w)
            .zip(dst[..w * h].par_chunks_exact_mut(w))
            .for_each(proc_row);
    } else {
        src[..w * h]
            .chunks_exact(w)
            .zip(dst[..w * h].chunks_exact_mut(w))
            .for_each(proc_row);
    }
}

fn box_v_1ch_into(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, edge: Edge) {
    if r == 0 || w == 0 || h == 0 {
        dst[..w * h].copy_from_slice(&src[..w * h]);
        return;
    }
    let norm = 1.0_f32 / (2 * r + 1) as f32;
    let clamp_edge = edge == Edge::Clamp;
    let block = (4 * r).clamp(64, 256);
    let first_row = &src[..w];
    let last_row = &src[(h - 1) * w..h * w];

    let proc_block = |(bi, dchunk): (usize, &mut [f32])| {
        let ya = (bi * block) as isize;
        let rows_in_chunk = dchunk.len() / w;
        let mut acc = vec![0.0_f32; w];
        let lo = ya - r as isize;
        let hi = ya + r as isize;
        for y in lo.max(0) as usize..=hi.min(h as isize - 1) as usize {
            let srow = &src[y * w..(y + 1) * w];
            for (a, &s) in acc.iter_mut().zip(srow) {
                *a += s;
            }
        }
        if clamp_edge {
            let above = (-lo).max(0) as f32;
            let below = (hi - (h as isize - 1)).max(0) as f32;
            if above > 0.0 {
                for (a, &s) in acc.iter_mut().zip(first_row) {
                    *a += s * above;
                }
            }
            if below > 0.0 {
                for (a, &s) in acc.iter_mut().zip(last_row) {
                    *a += s * below;
                }
            }
        }
        for yy in 0..rows_in_chunk {
            let y = ya + yy as isize;
            let drow = &mut dchunk[yy * w..(yy + 1) * w];
            for (d, &a) in drow.iter_mut().zip(&acc) {
                *d = a * norm;
            }
            let add_y = y + r as isize + 1;
            let sub_y = y - r as isize;
            let add_row = if add_y < 0 {
                clamp_edge.then_some(first_row)
            } else if add_y as usize >= h {
                clamp_edge.then_some(last_row)
            } else {
                Some(&src[add_y as usize * w..(add_y as usize + 1) * w])
            };
            let sub_row = if sub_y < 0 {
                clamp_edge.then_some(first_row)
            } else if sub_y as usize >= h {
                clamp_edge.then_some(last_row)
            } else {
                Some(&src[sub_y as usize * w..(sub_y as usize + 1) * w])
            };
            match (add_row, sub_row) {
                (Some(add), Some(sub)) => {
                    for ((a, &p), &q) in acc.iter_mut().zip(add).zip(sub) {
                        *a += p - q;
                    }
                }
                (Some(add), None) => {
                    for (a, &p) in acc.iter_mut().zip(add) {
                        *a += p;
                    }
                }
                (None, Some(sub)) => {
                    for (a, &q) in acc.iter_mut().zip(sub) {
                        *a -= q;
                    }
                }
                (None, None) => {}
            }
        }
    };
    if allow_inner_par(w * h) && h > block {
        dst[..w * h]
            .par_chunks_mut(block * w)
            .enumerate()
            .for_each(proc_block);
    } else {
        dst[..w * h]
            .chunks_mut(block * w)
            .enumerate()
            .for_each(proc_block);
    }
}

/// Multi-pass O(W*H) sliding-sum separable box blur on 4-channel RGBA buffers (ping-pong, row-major).
pub fn box_blur_4ch(src: &[f32], w: usize, h: usize, radii_x: &[usize], radii_y: &[usize], edge: Edge) -> Vec<f32> {
    let total = w * h * 4;
    if total == 0 || src.len() < total {
        return src.to_vec();
    }
    let any_x = radii_x.iter().any(|&r| r > 0);
    let any_y = radii_y.iter().any(|&r| r > 0);
    if !any_x && !any_y {
        return src[..total].to_vec();
    }
    let mut a = src[..total].to_vec();
    let mut b = vec![0.0_f32; total];
    for &rx in radii_x {
        if rx > 0 {
            box_h_4ch_into(&a, &mut b, w, h, rx, edge);
            std::mem::swap(&mut a, &mut b);
        }
    }
    for &ry in radii_y {
        if ry > 0 {
            box_v_4ch_into(&a, &mut b, w, h, ry, edge);
            std::mem::swap(&mut a, &mut b);
        }
    }
    a
}

/// Multi-pass O(W*H) sliding-sum separable box blur on 1-channel masks (ping-pong, row-major).
pub fn box_blur_1ch(src: &[f32], w: usize, h: usize, radii_x: &[usize], radii_y: &[usize], edge: Edge) -> Vec<f32> {
    let total = w * h;
    if total == 0 || src.len() < total {
        return src.to_vec();
    }
    let any_x = radii_x.iter().any(|&r| r > 0);
    let any_y = radii_y.iter().any(|&r| r > 0);
    if !any_x && !any_y {
        return src[..total].to_vec();
    }
    let mut a = src[..total].to_vec();
    let mut b = vec![0.0_f32; total];
    for &rx in radii_x {
        if rx > 0 {
            box_h_1ch_into(&a, &mut b, w, h, rx, edge);
            std::mem::swap(&mut a, &mut b);
        }
    }
    for &ry in radii_y {
        if ry > 0 {
            box_v_1ch_into(&a, &mut b, w, h, ry, edge);
            std::mem::swap(&mut a, &mut b);
        }
    }
    a
}

/// Fast Gaussian blur for 4-channel RGBA images: exact separable convolution for small `sigma <= 2.5`,
/// O(1)-per-pixel 3-pass sliding-sum box blur for larger `sigma > 2.5`.
pub fn gaussian_blur_4ch(src: &[f32], w: usize, h: usize, sigma_x: f32, sigma_y: f32, edge: Edge) -> Vec<f32> {
    let total = w * h * 4;
    if total == 0 || src.len() < total || (sigma_x <= 0.05 && sigma_y <= 0.05) {
        return src[..total.min(src.len())].to_vec();
    }
    let use_box_x = sigma_x > 2.5;
    let use_box_y = sigma_y > 2.5;
    if !use_box_x && !use_box_y {
        let kx = (sigma_x > 0.05).then(|| gaussian_weights(sigma_x, (sigma_x * 3.0).ceil().clamp(1.0, 96.0) as i32));
        let ky = (sigma_y > 0.05).then(|| gaussian_weights(sigma_y, (sigma_y * 3.0).ceil().clamp(1.0, 96.0) as i32));
        return convolve_separable(src, w, h, 4, kx.as_deref(), ky.as_deref(), edge);
    }
    let rx = if use_box_x { kovesi_box_radii(sigma_x) } else { [0; 3] };
    let ry = if use_box_y { kovesi_box_radii(sigma_y) } else { [0; 3] };
    let mut cur = box_blur_4ch(src, w, h, &rx, &ry, edge);
    let kx = (!use_box_x && sigma_x > 0.05)
        .then(|| gaussian_weights(sigma_x, (sigma_x * 3.0).ceil().clamp(1.0, 96.0) as i32));
    let ky = (!use_box_y && sigma_y > 0.05)
        .then(|| gaussian_weights(sigma_y, (sigma_y * 3.0).ceil().clamp(1.0, 96.0) as i32));
    if kx.is_some() || ky.is_some() {
        cur = convolve_separable(&cur, w, h, 4, kx.as_deref(), ky.as_deref(), edge);
    }
    cur
}

/// Fast Gaussian blur for 1-channel masks: exact for `sigma <= 2.5`, O(1) 3-pass box blur for `sigma > 2.5`.
pub fn gaussian_blur_1ch(src: &[f32], w: usize, h: usize, sigma_x: f32, sigma_y: f32, edge: Edge) -> Vec<f32> {
    let total = w * h;
    if total == 0 || src.len() < total || (sigma_x <= 0.05 && sigma_y <= 0.05) {
        return src[..total.min(src.len())].to_vec();
    }
    let use_box_x = sigma_x > 2.5;
    let use_box_y = sigma_y > 2.5;
    if !use_box_x && !use_box_y {
        let kx = (sigma_x > 0.05).then(|| gaussian_weights(sigma_x, (sigma_x * 3.0).ceil().clamp(1.0, 256.0) as i32));
        let ky = (sigma_y > 0.05).then(|| gaussian_weights(sigma_y, (sigma_y * 3.0).ceil().clamp(1.0, 256.0) as i32));
        return convolve_separable(src, w, h, 1, kx.as_deref(), ky.as_deref(), edge);
    }
    let rx = if use_box_x { kovesi_box_radii(sigma_x) } else { [0; 3] };
    let ry = if use_box_y { kovesi_box_radii(sigma_y) } else { [0; 3] };
    let mut cur = box_blur_1ch(src, w, h, &rx, &ry, edge);
    let kx = (!use_box_x && sigma_x > 0.05)
        .then(|| gaussian_weights(sigma_x, (sigma_x * 3.0).ceil().clamp(1.0, 256.0) as i32));
    let ky = (!use_box_y && sigma_y > 0.05)
        .then(|| gaussian_weights(sigma_y, (sigma_y * 3.0).ceil().clamp(1.0, 256.0) as i32));
    if kx.is_some() || ky.is_some() {
        cur = convolve_separable(&cur, w, h, 1, kx.as_deref(), ky.as_deref(), edge);
    }
    cur
}

/// 2x pyramid Gaussian blur for wide soft halos (`sigma >= 8.0` and `w, h >= 64`):
/// 2x2 box-downsample -> O(1) 3-pass box blur at `sigma * 0.5` -> bilinear upsample.
pub fn gaussian_blur_4ch_wide(src: &[f32], w: usize, h: usize, sigma: f32, edge: Edge) -> Vec<f32> {
    if sigma < 8.0 || w < 64 || h < 64 {
        return gaussian_blur_4ch(src, w, h, sigma, sigma, edge);
    }
    let dw = w.div_ceil(2);
    let dh = h.div_ceil(2);
    let mut half = vec![0.0_f32; dw * dh * 4];
    for dy in 0..dh {
        let y0 = dy * 2;
        let y1 = (y0 + 1).min(h - 1);
        let r0 = &src[y0 * w * 4..(y0 + 1) * w * 4];
        let r1 = &src[y1 * w * 4..(y1 + 1) * w * 4];
        let drow = &mut half[dy * dw * 4..(dy + 1) * dw * 4];
        for dx in 0..dw {
            let x0 = dx * 2;
            let x1 = (x0 + 1).min(w - 1);
            let p00 = x0 * 4;
            let p01 = x1 * 4;
            let o = dx * 4;
            for c in 0..4 {
                drow[o + c] = 0.25 * (r0[p00 + c] + r0[p01 + c] + r1[p00 + c] + r1[p01 + c]);
            }
        }
    }
    let blurred = gaussian_blur_4ch(&half, dw, dh, sigma * 0.5, sigma * 0.5, edge);
    let mut out = vec![0.0_f32; w * h * 4];
    let sx_scale = dw as f32 / w as f32;
    let sy_scale = dh as f32 / h as f32;
    let upsample_row = |(y, orow): (usize, &mut [f32])| {
        let fy_coord = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (dh - 1) as f32);
        let y0 = fy_coord as usize;
        let y1 = (y0 + 1).min(dh - 1);
        let fy = fy_coord - y0 as f32;
        let wy0 = 1.0 - fy;
        let row0 = &blurred[y0 * dw * 4..(y0 + 1) * dw * 4];
        let row1 = &blurred[y1 * dw * 4..(y1 + 1) * dw * 4];
        for x in 0..w {
            let fx_coord = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (dw - 1) as f32);
            let x0 = fx_coord as usize;
            let x1 = (x0 + 1).min(dw - 1);
            let fx = fx_coord - x0 as f32;
            let wx0 = 1.0 - fx;
            let i0 = x0 * 4;
            let i1 = x1 * 4;
            let o = x * 4;
            for c in 0..4 {
                let top = row0[i0 + c] * wx0 + row0[i1 + c] * fx;
                let bot = row1[i0 + c] * wx0 + row1[i1 + c] * fx;
                orow[o + c] = top * wy0 + bot * fy;
            }
        }
    };
    if allow_inner_par(w * h) {
        out.par_chunks_exact_mut(w * 4).enumerate().for_each(upsample_row);
    } else {
        out.chunks_exact_mut(w * 4).enumerate().for_each(upsample_row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference naive implementation (the code this module replaced).
    fn naive(src: &[f32], w: usize, h: usize, ch: usize, kx: &[f32], ky: &[f32], edge: Edge) -> Vec<f32> {
        let fetch = |buf: &[f32], x: isize, y: isize, c: usize| -> f32 {
            let (mut x, mut y) = (x, y);
            if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
                if edge == Edge::Zero {
                    return 0.0;
                }
                x = x.clamp(0, w as isize - 1);
                y = y.clamp(0, h as isize - 1);
            }
            buf[(y as usize * w + x as usize) * ch + c]
        };
        let rx = (kx.len() / 2) as isize;
        let ry = (ky.len() / 2) as isize;
        let mut tmp = vec![0.0; w * h * ch];
        for y in 0..h {
            for x in 0..w {
                for c in 0..ch {
                    let mut acc = 0.0_f32;
                    for (i, &wt) in kx.iter().enumerate() {
                        acc += fetch(src, x as isize + i as isize - rx, y as isize, c) * wt;
                    }
                    tmp[(y * w + x) * ch + c] = acc;
                }
            }
        }
        let mut out = vec![0.0; w * h * ch];
        for y in 0..h {
            for x in 0..w {
                for c in 0..ch {
                    let mut acc = 0.0_f32;
                    for (i, &wt) in ky.iter().enumerate() {
                        acc += fetch(&tmp, x as isize, y as isize + i as isize - ry, c) * wt;
                    }
                    out[(y * w + x) * ch + c] = acc;
                }
            }
        }
        out
    }

    #[test]
    fn fast_convolution_is_bit_identical_to_naive_for_both_edges_and_rois() {
        let (w, h) = (61, 37);
        for ch in [1usize, 4] {
            for (case, fill_all) in [(0, false), (1, true)] {
                let mut src = vec![0.0_f32; w * h * ch];
                for y in 0..h {
                    for x in 0..w {
                        let ring = (x as i32 - 30).pow(2) + (y as i32 - 18).pow(2);
                        let inside = fill_all || ((20..31).contains(&x) && (2..9).contains(&y)) || (90..140).contains(&ring) || (x == 60 && y == 36);
                        if inside {
                            for c in 0..ch {
                                src[(y * w + x) * ch + c] = ((x * 7 + y * 13 + c * 5 + case) % 17) as f32 * 0.37 - 1.1;
                            }
                        }
                    }
                }
                for edge in [Edge::Clamp, Edge::Zero] {
                    let kx = gaussian_weights(2.3, 6);
                    let ky = gaussian_weights(4.1, 11);
                    let fast = convolve_separable(&src, w, h, ch, Some(&kx), Some(&ky), edge);
                    let slow = naive(&src, w, h, ch, &kx, &ky, edge);
                    for (a, b) in fast.iter().zip(&slow) {
                        assert_eq!(a, b, "ch={ch} edge={edge:?} fill_all={fill_all}");
                    }
                }
            }
        }
    }

    #[test]
    fn all_zero_input_short_circuits() {
        let src = vec![0.0_f32; 32 * 32 * 4];
        let k = gaussian_weights(3.0, 8);
        let out = convolve_separable(&src, 32, 32, 4, Some(&k), Some(&k), Edge::Clamp);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(nonzero_bounds(&src, 32, 32, 4), None);
    }
}
