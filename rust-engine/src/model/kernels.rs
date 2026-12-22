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

use rayon::prelude::*;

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
    let rx = kx.map_or(0, |k| k.len() / 2);
    let ry = ky.map_or(0, |k| k.len() / 2);

    let mut out = vec![0.0_f32; total];
    let extents = row_extents(src, w, h, ch);
    let Some(b) = bounds_from_extents(&extents) else {
        return out;
    };
    // Region that can receive non-zero output (one guard pixel beyond the kernel reach).
    let x0 = b[0].saturating_sub(rx + 1);
    let x1 = (b[2] + rx + 1).min(w);
    let y0 = b[1].saturating_sub(ry + 1);
    let y1 = (b[3] + ry + 1).min(h);
    let cw = x1 - x0;
    let ch_rows = y1 - y0;
    let seg = cw * ch;
    let row_len = w * ch;

    // ---- Horizontal pass over rows y0..y1 -> tmp (ch_rows x seg, columns x0..x1) ----
    // Each row only computes the columns its own non-zero span can reach; the rest stay zero.
    // `tmp_ext[r]` records that written span (absolute columns) for the vertical pass.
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
                for (i, &wt) in k.iter().enumerate() {
                    let s = &pad[i * ch..i * ch + olen];
                    for (o, v) in oseg.iter_mut().zip(s) {
                        *o += *v * wt;
                    }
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
                        continue; // provably all-zero row
                    }
                    let Some((a, b)) = tmp_ext[sy - y0] else {
                        continue; // all-zero tmp row
                    };
                    let base = (sy - y0) * seg;
                    let trow = &tmp[base + (a - x0) * ch..base + (b - x0) * ch];
                    let oseg = &mut orow[a * ch..b * ch];
                    for (o, v) in oseg.iter_mut().zip(trow) {
                        *o += *v * wt;
                    }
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
