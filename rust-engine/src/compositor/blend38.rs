//! All 38 EffectCraft / After Effects compositing blend modes in 32-bit float HDR.
//!
//! Operates on straight-alpha `[r, g, b, a]` pixels while preserving unclamped HDR headroom
//! where physically appropriate (`Add`, `LinearDodge`, `Divide`, `LuminescentPremul`, etc.).

#![forbid(unsafe_code)]

use rayon::prelude::*;

use crate::model::{BlendMode, ImageF32};

/// Rec. 709 / W3C compositing luminance coefficients.
#[inline]
pub fn luma_rgb(rgb: [f32; 3]) -> f32 {
    0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]
}

#[inline]
fn sat_rgb(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

#[inline]
fn clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = luma_rgb(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 && (l - n).abs() > 1e-6 {
        let f = l / (l - n);
        c[0] = l + (c[0] - l) * f;
        c[1] = l + (c[1] - l) * f;
        c[2] = l + (c[2] - l) * f;
    }
    if x > 1.0 && (x - l).abs() > 1e-6 {
        let f = (1.0 - l) / (x - l);
        c[0] = l + (c[0] - l) * f;
        c[1] = l + (c[1] - l) * f;
        c[2] = l + (c[2] - l) * f;
    }
    c
}

#[inline]
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - luma_rgb(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

#[inline]
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    // Identify indices of min, mid, max channels.
    let mut idx = [0usize, 1, 2];
    if c[idx[0]] > c[idx[1]] {
        idx.swap(0, 1);
    }
    if c[idx[1]] > c[idx[2]] {
        idx.swap(1, 2);
    }
    if c[idx[0]] > c[idx[1]] {
        idx.swap(0, 1);
    }
    let min_i = idx[0];
    let mid_i = idx[1];
    let max_i = idx[2];

    let mut out = [0.0_f32; 3];
    let span = c[max_i] - c[min_i];
    if span > 1e-6 {
        out[mid_i] = ((c[mid_i] - c[min_i]) * s) / span;
        out[max_i] = s;
        out[min_i] = 0.0;
    }
    out
}

#[inline]
fn hash_u32(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x as f32) / (u32::MAX as f32)
}

#[inline]
fn channel_color_burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 1e-6 {
        0.0
    } else {
        1.0 - ((1.0 - b) / s).min(1.0)
    }
}

#[inline]
fn channel_classic_color_burn(b: f32, s: f32) -> f32 {
    if s <= 1e-6 {
        0.0
    } else {
        (1.0 - (1.0 - b) / s).clamp(0.0, 1.0)
    }
}

#[inline]
fn channel_color_dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 - 1e-6 {
        1.0
    } else {
        (b / (1.0 - s)).min(1.0)
    }
}

#[inline]
fn channel_classic_color_dodge(b: f32, s: f32) -> f32 {
    if s >= 1.0 - 1e-6 {
        1.0
    } else {
        (b / (1.0 - s)).clamp(0.0, 1.0)
    }
}

#[inline]
fn channel_overlay(b: f32, s: f32) -> f32 {
    if b < 0.5 {
        2.0 * b * s
    } else {
        1.0 - 2.0 * (1.0 - b) * (1.0 - s)
    }
}

#[inline]
fn channel_soft_light(b: f32, s: f32) -> f32 {
    let bc = b.clamp(0.0, 1.0);
    if s <= 0.5 {
        bc - (1.0 - 2.0 * s) * bc * (1.0 - bc)
    } else {
        let d = if bc <= 0.25 {
            ((16.0 * bc - 12.0) * bc + 4.0) * bc
        } else {
            bc.sqrt()
        };
        bc + (2.0 * s - 1.0) * (d - bc)
    }
}

#[inline]
fn channel_hard_light(b: f32, s: f32) -> f32 {
    if s < 0.5 {
        2.0 * b * s
    } else {
        1.0 - 2.0 * (1.0 - b) * (1.0 - s)
    }
}

#[inline]
fn channel_vivid_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        channel_color_burn(b, 2.0 * s)
    } else {
        channel_color_dodge(b, 2.0 * s - 1.0)
    }
}

#[inline]
fn channel_pin_light(b: f32, s: f32) -> f32 {
    if s < 0.5 {
        b.min(2.0 * s)
    } else {
        b.max(2.0 * s - 1.0)
    }
}

/// Evaluates the pure RGB blend function `B(dst_rgb, src_rgb)` for separable and non-separable modes.
#[inline]
fn eval_blend_rgb(b: [f32; 3], s: [f32; 3], mode: BlendMode) -> [f32; 3] {
    match mode {
        BlendMode::Normal | BlendMode::Dissolve | BlendMode::DancingDissolve => s,
        BlendMode::Darken => [b[0].min(s[0]), b[1].min(s[1]), b[2].min(s[2])],
        BlendMode::Multiply => [b[0] * s[0], b[1] * s[1], b[2] * s[2]],
        BlendMode::ColorBurn => [
            channel_color_burn(b[0], s[0]),
            channel_color_burn(b[1], s[1]),
            channel_color_burn(b[2], s[2]),
        ],
        BlendMode::ClassicColorBurn => [
            channel_classic_color_burn(b[0], s[0]),
            channel_classic_color_burn(b[1], s[1]),
            channel_classic_color_burn(b[2], s[2]),
        ],
        BlendMode::LinearBurn => [
            (b[0] + s[0] - 1.0).max(0.0),
            (b[1] + s[1] - 1.0).max(0.0),
            (b[2] + s[2] - 1.0).max(0.0),
        ],
        BlendMode::DarkerColor => {
            if luma_rgb(s) < luma_rgb(b) { s } else { b }
        }
        BlendMode::Add | BlendMode::LinearDodge => [b[0] + s[0], b[1] + s[1], b[2] + s[2]],
        BlendMode::Lighten => [b[0].max(s[0]), b[1].max(s[1]), b[2].max(s[2])],
        BlendMode::Screen => [
            b[0] + s[0] - b[0].clamp(0.0, 1.0) * s[0].clamp(0.0, 1.0),
            b[1] + s[1] - b[1].clamp(0.0, 1.0) * s[1].clamp(0.0, 1.0),
            b[2] + s[2] - b[2].clamp(0.0, 1.0) * s[2].clamp(0.0, 1.0),
        ],
        BlendMode::ColorDodge => [
            channel_color_dodge(b[0], s[0]),
            channel_color_dodge(b[1], s[1]),
            channel_color_dodge(b[2], s[2]),
        ],
        BlendMode::ClassicColorDodge => [
            channel_classic_color_dodge(b[0], s[0]),
            channel_classic_color_dodge(b[1], s[1]),
            channel_classic_color_dodge(b[2], s[2]),
        ],
        BlendMode::LighterColor => {
            if luma_rgb(s) > luma_rgb(b) { s } else { b }
        }
        BlendMode::Overlay => [
            channel_overlay(b[0], s[0]),
            channel_overlay(b[1], s[1]),
            channel_overlay(b[2], s[2]),
        ],
        BlendMode::SoftLight => [
            channel_soft_light(b[0], s[0]),
            channel_soft_light(b[1], s[1]),
            channel_soft_light(b[2], s[2]),
        ],
        BlendMode::HardLight => [
            channel_hard_light(b[0], s[0]),
            channel_hard_light(b[1], s[1]),
            channel_hard_light(b[2], s[2]),
        ],
        BlendMode::LinearLight => [
            b[0] + 2.0 * s[0] - 1.0,
            b[1] + 2.0 * s[1] - 1.0,
            b[2] + 2.0 * s[2] - 1.0,
        ],
        BlendMode::VividLight => [
            channel_vivid_light(b[0], s[0]),
            channel_vivid_light(b[1], s[1]),
            channel_vivid_light(b[2], s[2]),
        ],
        BlendMode::PinLight => [
            channel_pin_light(b[0], s[0]),
            channel_pin_light(b[1], s[1]),
            channel_pin_light(b[2], s[2]),
        ],
        BlendMode::HardMix => [
            if b[0] + s[0] >= 1.0 { 1.0 } else { 0.0 },
            if b[1] + s[1] >= 1.0 { 1.0 } else { 0.0 },
            if b[2] + s[2] >= 1.0 { 1.0 } else { 0.0 },
        ],
        BlendMode::Difference => [
            (b[0] - s[0]).abs(),
            (b[1] - s[1]).abs(),
            (b[2] - s[2]).abs(),
        ],
        BlendMode::ClassicDifference => [
            (b[0].clamp(0.0, 1.0) - s[0].clamp(0.0, 1.0)).abs(),
            (b[1].clamp(0.0, 1.0) - s[1].clamp(0.0, 1.0)).abs(),
            (b[2].clamp(0.0, 1.0) - s[2].clamp(0.0, 1.0)).abs(),
        ],
        BlendMode::Exclusion => [
            b[0] + s[0] - 2.0 * b[0] * s[0],
            b[1] + s[1] - 2.0 * b[1] * s[1],
            b[2] + s[2] - 2.0 * b[2] * s[2],
        ],
        BlendMode::Subtract => [
            (b[0] - s[0]).max(0.0),
            (b[1] - s[1]).max(0.0),
            (b[2] - s[2]).max(0.0),
        ],
        BlendMode::Divide => [
            if s[0] <= 1e-6 { if b[0] <= 0.0 { 0.0 } else { 1.0 } } else { b[0] / s[0] },
            if s[1] <= 1e-6 { if b[1] <= 0.0 { 0.0 } else { 1.0 } } else { b[1] / s[1] },
            if s[2] <= 1e-6 { if b[2] <= 0.0 { 0.0 } else { 1.0 } } else { b[2] / s[2] },
        ],
        BlendMode::Hue => {
            let bc = [b[0].clamp(0.0, 1.0), b[1].clamp(0.0, 1.0), b[2].clamp(0.0, 1.0)];
            let sc = [s[0].clamp(0.0, 1.0), s[1].clamp(0.0, 1.0), s[2].clamp(0.0, 1.0)];
            set_lum(set_sat(sc, sat_rgb(bc)), luma_rgb(bc))
        }
        BlendMode::Saturation => {
            let bc = [b[0].clamp(0.0, 1.0), b[1].clamp(0.0, 1.0), b[2].clamp(0.0, 1.0)];
            let sc = [s[0].clamp(0.0, 1.0), s[1].clamp(0.0, 1.0), s[2].clamp(0.0, 1.0)];
            set_lum(set_sat(bc, sat_rgb(sc)), luma_rgb(bc))
        }
        BlendMode::Color => {
            let bc = [b[0].clamp(0.0, 1.0), b[1].clamp(0.0, 1.0), b[2].clamp(0.0, 1.0)];
            let sc = [s[0].clamp(0.0, 1.0), s[1].clamp(0.0, 1.0), s[2].clamp(0.0, 1.0)];
            set_lum(sc, luma_rgb(bc))
        }
        BlendMode::Luminosity => {
            let bc = [b[0].clamp(0.0, 1.0), b[1].clamp(0.0, 1.0), b[2].clamp(0.0, 1.0)];
            let sc = [s[0].clamp(0.0, 1.0), s[1].clamp(0.0, 1.0), s[2].clamp(0.0, 1.0)];
            set_lum(bc, luma_rgb(sc))
        }
        // Alpha-special modes are handled directly in `blend_pixel_f32`.
        BlendMode::StencilAlpha
        | BlendMode::StencilLuma
        | BlendMode::SilhouetteAlpha
        | BlendMode::SilhouetteLuma
        | BlendMode::AlphaAdd
        | BlendMode::LuminescentPremul => s,
    }
}

/// Blends a single straight-alpha 32-bit float HDR pixel `src` over `dst` using any of the 38
/// EffectCraft blend modes.
///
/// - `opacity`: scalar in `0.0..=1.0`
/// - `seed`: deterministic pixel/frame hash seed used by `Dissolve` and `DancingDissolve`
#[inline]
pub fn blend_pixel_f32(
    dst: [f32; 4],
    src: [f32; 4],
    mode: BlendMode,
    opacity: f32,
    seed: u32,
) -> [f32; 4] {
    let op = opacity.clamp(0.0, 1.0);
    let da = dst[3].clamp(0.0, 1.0);
    let sa = (src[3] * op).clamp(0.0, 1.0);

    // Special alpha-channel / premul blend modes first.
    match mode {
        BlendMode::StencilAlpha => {
            // Keeps dst RGB; multiplies dst alpha by effective source alpha.
            return [dst[0], dst[1], dst[2], (da * sa).clamp(0.0, 1.0)];
        }
        BlendMode::StencilLuma => {
            let l = luma_rgb([src[0], src[1], src[2]]).clamp(0.0, 1.0);
            let mask = l * sa;
            return [dst[0], dst[1], dst[2], (da * mask).clamp(0.0, 1.0)];
        }
        BlendMode::SilhouetteAlpha => {
            return [dst[0], dst[1], dst[2], (da * (1.0 - sa)).clamp(0.0, 1.0)];
        }
        BlendMode::SilhouetteLuma => {
            let l = luma_rgb([src[0], src[1], src[2]]).clamp(0.0, 1.0);
            let mask = l * sa;
            return [dst[0], dst[1], dst[2], (da * (1.0 - mask)).clamp(0.0, 1.0)];
        }
        BlendMode::AlphaAdd => {
            if sa <= 1e-7 {
                return dst;
            }
            let out_a = (da + sa).clamp(0.0, 1.0);
            if out_a <= 1e-7 {
                return [0.0; 4];
            }
            let inv = 1.0 / out_a;
            let rem_d = (out_a - sa).max(0.0);
            return [
                (src[0] * sa + dst[0] * rem_d) * inv,
                (src[1] * sa + dst[1] * rem_d) * inv,
                (src[2] * sa + dst[2] * rem_d) * inv,
                out_a,
            ];
        }
        BlendMode::LuminescentPremul => {
            if sa <= 1e-7 && src[0].abs() <= 1e-7 && src[1].abs() <= 1e-7 && src[2].abs() <= 1e-7 {
                return dst;
            }
            // Additive luminescent premultiplied composite: adds source light without dimming dst,
            // while still allowing opaque alpha to occlude or contribute coverage.
            let out_a = (sa + da * (1.0 - sa)).clamp(0.0, 1.0);
            let premul_r = dst[0] * da + src[0] * op;
            let premul_g = dst[1] * da + src[1] * op;
            let premul_b = dst[2] * da + src[2] * op;
            if out_a <= 1e-7 {
                return [premul_r, premul_g, premul_b, 0.0];
            }
            let inv = 1.0 / out_a;
            return [premul_r * inv, premul_g * inv, premul_b * inv, out_a];
        }
        BlendMode::Dissolve | BlendMode::DancingDissolve => {
            if sa <= 1e-7 {
                return dst;
            }
            if sa >= 1.0 - 1e-6 {
                return [src[0], src[1], src[2], 1.0];
            }
            let threshold = hash_u32(seed);
            return if sa > threshold {
                [src[0], src[1], src[2], 1.0]
            } else {
                dst
            };
        }
        _ => {}
    }

    if sa <= 1e-7 {
        return dst;
    }

    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-7 {
        return [0.0; 4];
    }

    let b = [dst[0], dst[1], dst[2]];
    let s = [src[0], src[1], src[2]];
    let blended = eval_blend_rgb(b, s, mode);

    // Porter-Duff generalized compositing with blend function B(b, s):
    // C_out * a_out = sa*(1 - da)*s + da*(1 - sa)*b + sa*da*B(b, s)
    let w_src = sa * (1.0 - da);
    let w_dst = da * (1.0 - sa);
    let w_both = sa * da;
    let inv_a = 1.0 / out_a;

    [
        (w_src * s[0] + w_dst * b[0] + w_both * blended[0]) * inv_a,
        (w_src * s[1] + w_dst * b[1] + w_both * blended[1]) * inv_a,
        (w_src * s[2] + w_dst * b[2] + w_both * blended[2]) * inv_a,
        out_a.clamp(0.0, 1.0),
    ]
}

/// Composites `src` over `dst` across the full frame using `rayon` parallel scanlines.
pub fn composite_image_blend(
    dst: &mut ImageF32,
    src: &ImageF32,
    mode: BlendMode,
    opacity: f32,
    frame_seed: u32,
) {
    if dst.is_empty() || src.is_empty() {
        return;
    }
    if crate::gpu::try_composite_blend(dst, src, mode, opacity, frame_seed) {
        return;
    }
    let w = dst.width.min(src.width) as usize;
    let h = dst.height.min(src.height) as usize;
    let dst_stride = dst.width as usize * 4;
    let src_stride = src.width as usize * 4;
    let dancing = mode == BlendMode::DancingDissolve;
    let seed_mix = if dancing { frame_seed.wrapping_mul(0x9E37_79B9) } else { 0 };

    // Every mode except the four stencil/silhouette modes returns `dst` untouched for a fully
    // transparent-black source pixel, so those pixels (typically most of a comp-sized layer
    // buffer holding a small title or shape) can be skipped without changing the result.
    let skip_empty = !matches!(
        mode,
        BlendMode::StencilAlpha | BlendMode::StencilLuma | BlendMode::SilhouetteAlpha | BlendMode::SilhouetteLuma
    );

    dst.data
        .par_chunks_mut(dst_stride)
        .take(h)
        .enumerate()
        .for_each(|(y, dst_row)| {
            let src_row = &src.data[y * src_stride..y * src_stride + w * 4];
            let y_hash = (y as u32).wrapping_mul(0x27D4_EB2D) ^ seed_mix;
            let (x_begin, x_end) = if skip_empty {
                let Some(first) = src_row.iter().position(|v| *v != 0.0) else {
                    return;
                };
                let last = src_row.iter().rposition(|v| *v != 0.0).unwrap_or(first);
                (first / 4, last / 4 + 1)
            } else {
                (0, w)
            };
            if mode == BlendMode::Normal {
                for x in x_begin..x_end {
                    let i = x * 4;
                    let sa = (src_row[i + 3] * opacity).clamp(0.0, 1.0);
                    if sa <= 1e-7 {
                        continue;
                    }
                    let sr = src_row[i];
                    let sg = src_row[i + 1];
                    let sb = src_row[i + 2];
                    let da = dst_row[i + 3].clamp(0.0, 1.0);
                    if sa >= 1.0 - 1e-6 || da <= 1e-7 {
                        dst_row[i] = sr;
                        dst_row[i + 1] = sg;
                        dst_row[i + 2] = sb;
                        dst_row[i + 3] = sa;
                    } else {
                        let inv_sa = 1.0 - sa;
                        let out_a = sa + da * inv_sa;
                        let inv_oa = 1.0 / out_a;
                        let da_w = da * inv_sa;
                        dst_row[i] = (sr * sa + dst_row[i] * da_w) * inv_oa;
                        dst_row[i + 1] = (sg * sa + dst_row[i + 1] * da_w) * inv_oa;
                        dst_row[i + 2] = (sb * sa + dst_row[i + 2] * da_w) * inv_oa;
                        dst_row[i + 3] = out_a;
                    }
                }
            } else {
                for x in x_begin..x_end {
                    let i = x * 4;
                    let d = [dst_row[i], dst_row[i + 1], dst_row[i + 2], dst_row[i + 3]];
                    let s = [src_row[i], src_row[i + 1], src_row[i + 2], src_row[i + 3]];
                    let px_seed = y_hash ^ (x as u32).wrapping_mul(0x1656_67B1);
                    let out = blend_pixel_f32(d, s, mode, opacity, px_seed);
                    dst_row[i] = out[0];
                    dst_row[i + 1] = out[1];
                    dst_row[i + 2] = out[2];
                    dst_row[i + 3] = out[3];
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_38_blend_modes_produce_finite_values() {
        let dst = [0.4, 0.6, 0.2, 0.8];
        let src = [0.7, 0.3, 0.9, 0.5];
        assert_eq!(BlendMode::ALL.len(), 38);
        for &mode in BlendMode::all() {
            let out = blend_pixel_f32(dst, src, mode, 0.75, 42);
            for c in out {
                assert!(c.is_finite(), "Non-finite result for mode {mode:?}: {out:?}");
            }
            assert!(out[3] >= 0.0 && out[3] <= 1.0, "Alpha out of bounds for {mode:?}: {}", out[3]);
        }
    }

    #[test]
    fn hdr_add_and_multiply_and_stencil_behave_accurately() {
        let dst = [0.8, 0.5, 0.2, 1.0];
        let src = [0.9, 0.5, 0.5, 1.0];

        let added = blend_pixel_f32(dst, src, BlendMode::Add, 1.0, 0);
        assert!((added[0] - 1.7).abs() < 1e-5, "HDR Add should exceed 1.0: {added:?}");

        let mult = blend_pixel_f32(dst, src, BlendMode::Multiply, 1.0, 0);
        assert!((mult[0] - 0.72).abs() < 1e-5);
        assert!((mult[1] - 0.25).abs() < 1e-5);

        let stencil = blend_pixel_f32(dst, [1.0, 1.0, 1.0, 0.25], BlendMode::StencilAlpha, 1.0, 0);
        assert!((stencil[0] - 0.8).abs() < 1e-5);
        assert!((stencil[3] - 0.25).abs() < 1e-5);

        let sil = blend_pixel_f32(dst, [1.0, 1.0, 1.0, 0.25], BlendMode::SilhouetteAlpha, 1.0, 0);
        assert!((sil[3] - 0.75).abs() < 1e-5);

        // Dissolve vs DancingDissolve respond to seed.
        let mut hits = 0usize;
        for s in 0..1000u32 {
            let p = blend_pixel_f32([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 0.5], BlendMode::DancingDissolve, 1.0, s);
            if p[0] > 0.5 {
                hits += 1;
            }
        }
        assert!(hits > 400 && hits < 600, "Dissolve distribution off: {hits}");
    }
}
