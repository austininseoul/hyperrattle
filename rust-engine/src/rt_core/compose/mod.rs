// AUTO-GENERATED from crates/compose (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Layer compositing, motion-blur shutter tick scheduling, and 8-bit layer styles
/// (Color Overlay, Stroke Outline, Drop Shadow) for RattleFX.

use std::vec::Vec;
use crate::rt_core::color::{BlendMode, Rgba8, blend_pixel};
use crate::rt_core::surface::{
    Surface8, box_blur_alpha, get_rgba, set_rgba, surface_clone, surface_new,
};

/// All 9 EffectCraft / RattleFX layer styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerStyleKind {
    DropShadow,
    InnerShadow,
    OuterGlow,
    InnerGlow,
    BevelEmboss,
    Satin,
    ColorOverlay,
    GradientOverlay,
    Stroke,
}

/// Motion blur shutter specification (angle in degrees `0..=720`, phase in degrees, sample count `>= 1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShutterConfig {
    pub angle_deg: u32,
    pub phase_deg: i32,
    pub samples: u32,
}

/// Computes the composition timestamp (in ticks) for motion-blur sample `sample_idx` around `center_ticks`.
/// Follows standard After Effects shutter geometry:
/// `shutter_len = frame_ticks * angle_deg / 360`,
/// `shutter_start = center_ticks + frame_ticks * phase_deg / 360`.
pub fn shutter_sample_ticks(
    center_ticks: i64,
    frame_ticks: i64,
    cfg: ShutterConfig,
    sample_idx: u32,
) -> i64 {
    let shutter_len = (frame_ticks * (cfg.angle_deg as i64)) / 360i64;
    let shutter_start = center_ticks + (frame_ticks * (cfg.phase_deg as i64)) / 360i64;
    if cfg.samples <= 1u32 {
        return shutter_start + shutter_len / 2i64;
    }
    let last = cfg.samples - 1u32;
    let idx = if sample_idx > last { last } else { sample_idx };
    shutter_start + (shutter_len * (idx as i64)) / (last as i64)
}

/// Straight-alpha Porter-Duff Src-Over of one pixel with opacity modulation (`0..=255`).
fn over_pixel_8(dst: Rgba8, src: Rgba8, opacity: u8) -> Rgba8 {
    let sa = ((src.a as u32) * (opacity as u32) + 127u32) / 255u32;
    if sa == 0 {
        return dst;
    }
    if sa == 255 && dst.a == 0 {
        return Rgba8 { r: src.r, g: src.g, b: src.b, a: 255u8 };
    }
    let da = dst.a as u32;
    let inv_sa = 255u32 - sa;
    let da_term = (da * inv_sa + 127u32) / 255u32;
    let out_a = sa + da_term;
    if out_a == 0 {
        return Rgba8 { r: 0, g: 0, b: 0, a: 0 };
    }
    let half = out_a / 2u32;
    let r = ((src.r as u32) * sa + (dst.r as u32) * da_term + half) / out_a;
    let g = ((src.g as u32) * sa + (dst.g as u32) * da_term + half) / out_a;
    let b = ((src.b as u32) * sa + (dst.b as u32) * da_term + half) / out_a;
    Rgba8 {
        r: if r > 255u32 { 255u8 } else { r as u8 },
        g: if g > 255u32 { 255u8 } else { g as u8 },
        b: if b > 255u32 { 255u8 } else { b as u8 },
        a: if out_a > 255u32 { 255u8 } else { out_a as u8 },
    }
}

/// Composites `src` over `dst` at `(0, 0)` using Porter-Duff Src-Over and `opacity` (`0..=255`).
pub fn composite_over_8(dst: &mut Surface8, src: &Surface8, opacity: u8) {
    if opacity == 0 {
        return;
    }
    let min_w = if dst.w < src.w { dst.w } else { src.w };
    let min_h = if dst.h < src.h { dst.h } else { src.h };
    let mut y: u32 = 0;
    while y < min_h {
        let mut x: u32 = 0;
        while x < min_w {
            let sp = get_rgba(src, x, y);
            if sp.a > 0 {
                let dp = get_rgba(dst, x, y);
                let out = over_pixel_8(dp, sp, opacity);
                set_rgba(dst, x, y, out.r, out.g, out.b, out.a);
            }
            x += 1;
        }
        y += 1;
    }
}

/// Design-contract alias for `composite_over_8`.
pub fn composite_over(dst: &mut Surface8, src: &Surface8, opacity: u8) {
    composite_over_8(dst, src, opacity);
}

/// Composites `src` onto `dst` at offset `(dx, dy)` using any of the 38 `crate::rt_core::color::BlendMode` modes
/// and `opacity` (`0..=255`).
pub fn composite_layer_blend(
    dst: &mut Surface8,
    src: &Surface8,
    dx: i32,
    dy: i32,
    mode: BlendMode,
    opacity: u8,
) {
    if opacity == 0 || src.w == 0 || src.h == 0 || dst.w == 0 || dst.h == 0 {
        return;
    }
    let dw = dst.w as i64;
    let dh = dst.h as i64;
    let sw = src.w as i64;
    let sh = src.h as i64;
    let ox = dx as i64;
    let oy = dy as i64;

    let x_start_i = if ox > 0 { ox } else { 0i64 };
    let y_start_i = if oy > 0 { oy } else { 0i64 };
    let x_end_i = if ox + sw < dw { ox + sw } else { dw };
    let y_end_i = if oy + sh < dh { oy + sh } else { dh };

    if x_start_i >= x_end_i || y_start_i >= y_end_i {
        return;
    }

    let mut y = y_start_i;
    while y < y_end_i {
        let sy = (y - oy) as u32;
        let dy_u = y as u32;
        let mut x = x_start_i;
        while x < x_end_i {
            let sx = (x - ox) as u32;
            let dx_u = x as u32;
            let dp = get_rgba(dst, dx_u, dy_u);
            let sp = get_rgba(src, sx, sy);
            let seed = dx_u
                .wrapping_mul(73856093u32)
                ^ dy_u.wrapping_mul(19349663u32);
            let blended = blend_pixel(dp, sp, mode, opacity, seed);
            set_rgba(dst, dx_u, dy_u, blended.r, blended.g, blended.b, blended.a);
            x += 1;
        }
        y += 1;
    }
}

/// Design-contract alias for `composite_layer_blend`.
pub fn composite_layer_with_mode(
    dst: &mut Surface8,
    src: &Surface8,
    dx: i32,
    dy: i32,
    mode: BlendMode,
    opacity: u8,
) {
    composite_layer_blend(dst, src, dx, dy, mode, opacity);
}

/// Layer Style: Color Overlay. Blends `col` RGB into all non-transparent pixels of `surf`
/// by `opacity` (`0..=255`) while preserving the layer's original alpha silhouette.
pub fn apply_color_overlay_8(surf: &mut Surface8, col: Rgba8, opacity: u8) {
    let eff = ((col.a as u32) * (opacity as u32) + 127u32) / 255u32;
    if eff == 0 {
        return;
    }
    let inv = 255u32 - eff;
    let mut y: u32 = 0;
    while y < surf.h {
        let mut x: u32 = 0;
        while x < surf.w {
            let p = get_rgba(surf, x, y);
            if p.a > 0 {
                let nr = ((p.r as u32) * inv + (col.r as u32) * eff + 127u32) / 255u32;
                let ng = ((p.g as u32) * inv + (col.g as u32) * eff + 127u32) / 255u32;
                let nb = ((p.b as u32) * inv + (col.b as u32) * eff + 127u32) / 255u32;
                set_rgba(surf, x, y, nr as u8, ng as u8, nb as u8, p.a);
            }
            x += 1;
        }
        y += 1;
    }
}

/// Layer Style: Outer Stroke Outline. Dilates the alpha silhouette of `surf` by Euclidean radius
/// `width` pixels, draws `col` beneath, and composites the original `surf` cleanly over it.
pub fn apply_stroke_outline_8(surf: &Surface8, width: u32, col: Rgba8) -> Surface8 {
    if width == 0 || col.a == 0 {
        return surface_clone(surf);
    }
    let rad = if width > 32u32 { 32u32 } else { width };
    let r_i = rad as i32;
    let r2 = (r_i as i64) * (r_i as i64);

    let mut out = surface_new(surf.w, surf.h);
    let mut y: u32 = 0;
    while y < surf.h {
        let mut x: u32 = 0;
        while x < surf.w {
            let mut max_a: u8 = 0;
            let mut ky: i32 = 0 - r_i;
            while ky <= r_i {
                let sy_i = (y as i32) + ky;
                if sy_i >= 0 && sy_i < (surf.h as i32) {
                    let mut kx: i32 = 0 - r_i;
                    while kx <= r_i {
                        let d2 = (kx as i64) * (kx as i64) + (ky as i64) * (ky as i64);
                        if d2 <= r2 {
                            let sx_i = (x as i32) + kx;
                            if sx_i >= 0 && sx_i < (surf.w as i32) {
                                let a = get_rgba(surf, sx_i as u32, sy_i as u32).a;
                                if a > max_a {
                                    max_a = a;
                                }
                            }
                        }
                        kx += 1;
                    }
                }
                ky += 1;
            }
            if max_a > 0 {
                let sa = (((max_a as u32) * (col.a as u32) + 127u32) / 255u32) as u8;
                set_rgba(&mut out, x, y, col.r, col.g, col.b, sa);
            }
            x += 1;
        }
        y += 1;
    }
    composite_over_8(&mut out, surf, 255u8);
    out
}

/// Layer Style: Drop Shadow. Extracts `surf`'s alpha mask, blurs it via separable box blur
/// (`blur_radius`), shifts it by `(dx, dy)`, renders `shadow_col` at `opacity`, and composites `surf` on top.
pub fn apply_drop_shadow_8(
    surf: &Surface8,
    dx: i32,
    dy: i32,
    blur_radius: u32,
    shadow_col: Rgba8,
    opacity: u8,
) -> Surface8 {
    let total = (surf.w as usize) * (surf.h as usize);
    let mut alpha_buf: Vec<u8> = vec![0; total];
    let ab = alpha_buf.as_mut_slice();
    let mut y: u32 = 0;
    while y < surf.h {
        let row = (y as usize) * (surf.w as usize);
        let mut x: u32 = 0;
        while x < surf.w {
            ab[row + (x as usize)] = get_rgba(surf, x, y).a;
            x += 1;
        }
        y += 1;
    }

    let rad = if blur_radius > 64u32 { 64u32 } else { blur_radius };
    // Two box-blur passes approximate a smooth tent/Gaussian shadow falloff.
    let pass1 = box_blur_alpha(alpha_buf.as_slice(), surf.w, surf.h, rad);
    let blurred = if rad > 0 {
        box_blur_alpha(pass1.as_slice(), surf.w, surf.h, rad)
    } else {
        pass1
    };

    let mut out = surface_new(surf.w, surf.h);
    let bs = blurred.as_slice();
    let eff_op = ((shadow_col.a as u32) * (opacity as u32) + 127u32) / 255u32;

    if eff_op > 0 && bs.len() >= total {
        let mut sy: u32 = 0;
        while sy < surf.h {
            let dst_y = (sy as i64) + (dy as i64);
            if dst_y >= 0 && dst_y < (surf.h as i64) {
                let row = (sy as usize) * (surf.w as usize);
                let mut sx: u32 = 0;
                while sx < surf.w {
                    let dst_x = (sx as i64) + (dx as i64);
                    if dst_x >= 0 && dst_x < (surf.w as i64) {
                        let a = bs[row + (sx as usize)];
                        if a > 0 {
                            let sa = (((a as u32) * eff_op + 127u32) / 255u32) as u8;
                            set_rgba(&mut out, dst_x as u32, dst_y as u32, shadow_col.r, shadow_col.g, shadow_col.b, sa);
                        }
                    }
                    sx += 1;
                }
            }
            sy += 1;
        }
    }

    composite_over_8(&mut out, surf, 255u8);
    out
}
