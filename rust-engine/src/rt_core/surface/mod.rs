// AUTO-GENERATED from crates/surface (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Bounded RGBA8 pixel surface, mask combination modes, track matte alpha math,
/// fixed-point bilinear sampling, and separable 1D/2D box blur for RattleFX.

use std::vec::Vec;
use crate::rt_core::color::Rgba8;
use crate::rt_core::shims::{copy_run, fill_bytes};
use crate::rt_core::geom::{FP_SCALE, MAX_DIM, clamp_u32};

#[derive(Clone, Debug)]
pub struct Surface8 {
    pub w: u32,
    pub h: u32,
    /// Tightly packed RGBA8 pixel buffer (`len == w * h * 4`).
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskMode {
    None,
    Add,
    Subtract,
    Intersect,
    Lighten,
    Darken,
    Difference,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackMatteMode {
    None,
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

/// Byte offset for pixel `(x, y)` in a tightly packed RGBA8 surface of width `w`.
pub fn pixel_offset(w: u32, x: u32, y: u32) -> usize
{
    ((y as usize) * (w as usize) + (x as usize)) * 4
}

fn fill_rgba_span(buf: &mut [u8], start: usize, byte_len: usize, r: u8, g: u8, b: u8, a: u8) {
    if byte_len < 4 || start + byte_len > buf.len() {
        return;
    }
    if r == g && g == b && b == a {
        fill_bytes(&mut buf[start..start + byte_len], r);
        return;
    }
    buf[start] = r;
    buf[start + 1] = g;
    buf[start + 2] = b;
    buf[start + 3] = a;
    let mut filled: usize = 4;
    while filled < byte_len {
        let rem = byte_len - filled;
        let step = if filled < rem { filled } else { rem };
        copy_run(buf, start, start + filled, step);
        filled += step;
    }
}

/// Allocates a transparent RGBA8 surface with dimensions clamped to `1..=MAX_DIM`.
pub fn surface_new(raw_w: u32, raw_h: u32) -> Surface8
{
    let w = clamp_u32(raw_w, 1, MAX_DIM);
    let h = clamp_u32(raw_h, 1, MAX_DIM);
    let total: usize = (w as usize) * (h as usize) * 4;
    let data: Vec<u8> = vec![0; total];
    Surface8 { w, h, data }
}

/// Deep-copies an RGBA8 surface.
pub fn surface_clone(surf: &Surface8) -> Surface8 {
    let mut data: Vec<u8> = Vec::with_capacity(surf.data.len());
    data.extend_from_slice(surf.data.as_slice());
    Surface8 { w: surf.w, h: surf.h, data }
}

/// Fills every pixel of `surf` with `(r, g, b, a)`.
pub fn surface_fill(surf: &mut Surface8, r: u8, g: u8, b: u8, a: u8) {
    let len = surf.data.len();
    fill_rgba_span(surf.data.as_mut_slice(), 0, len, r, g, b, a);
}

/// Reads the RGBA8 pixel at `(x, y)`, returning transparent black if out of bounds.
pub fn get_rgba(surf: &Surface8, x: u32, y: u32) -> Rgba8 {
    if x >= surf.w || y >= surf.h {
        return Rgba8 { r: 0, g: 0, b: 0, a: 0 };
    }
    let idx = pixel_offset(surf.w, x, y);
    let s = surf.data.as_slice();
    if idx + 3 >= s.len() {
        return Rgba8 { r: 0, g: 0, b: 0, a: 0 };
    }
    Rgba8 { r: s[idx], g: s[idx + 1], b: s[idx + 2], a: s[idx + 3] }
}

/// Writes the RGBA8 pixel at `(x, y)` if inside surface bounds.
pub fn set_rgba(surf: &mut Surface8, x: u32, y: u32, r: u8, g: u8, b: u8, a: u8) {
    if x >= surf.w || y >= surf.h {
        return;
    }
    let idx = pixel_offset(surf.w, x, y);
    let s = surf.data.as_mut_slice();
    if idx + 3 >= s.len() {
        return;
    }
    s[idx] = r;
    s[idx + 1] = g;
    s[idx + 2] = b;
    s[idx + 3] = a;
}

/// Samples `surf` at fixed-point coordinates `(x_fp, y_fp)` (scaled by `crate::rt_core::geom::FP_SCALE = 10000`)
/// using edge-clamped bilinear interpolation in pure integer math.
pub fn sample_bilinear_8(surf: &Surface8, x_fp: i64, y_fp: i64) -> Rgba8 {
    if surf.w == 0 || surf.h == 0 || surf.data.len() < 4 {
        return Rgba8 { r: 0, g: 0, b: 0, a: 0 };
    }
    let scale = FP_SCALE;
    let max_x_fp = ((surf.w - 1) as i64) * scale;
    let max_y_fp = ((surf.h - 1) as i64) * scale;
    let cx = if x_fp < 0 { 0 } else if x_fp > max_x_fp { max_x_fp } else { x_fp };
    let cy = if y_fp < 0 { 0 } else if y_fp > max_y_fp { max_y_fp } else { y_fp };

    let x0 = (cx / scale) as u32;
    let y0 = (cy / scale) as u32;
    let fx = (cx % scale) as u64;
    let fy = (cy % scale) as u64;
    let x1 = if x0 + 1 < surf.w { x0 + 1 } else { x0 };
    let y1 = if y0 + 1 < surf.h { y0 + 1 } else { y0 };

    let su = scale as u64;
    let ix = su - fx;
    let iy = su - fy;
    let w00 = ix * iy;
    let w10 = fx * iy;
    let w01 = ix * fy;
    let w11 = fx * fy;
    let denom = su * su;
    let half = denom / 2;

    let p00 = get_rgba(surf, x0, y0);
    let p10 = get_rgba(surf, x1, y0);
    let p01 = get_rgba(surf, x0, y1);
    let p11 = get_rgba(surf, x1, y1);

    let r = (w00 * (p00.r as u64) + w10 * (p10.r as u64) + w01 * (p01.r as u64) + w11 * (p11.r as u64) + half) / denom;
    let g = (w00 * (p00.g as u64) + w10 * (p10.g as u64) + w01 * (p01.g as u64) + w11 * (p11.g as u64) + half) / denom;
    let b = (w00 * (p00.b as u64) + w10 * (p10.b as u64) + w01 * (p01.b as u64) + w11 * (p11.b as u64) + half) / denom;
    let a = (w00 * (p00.a as u64) + w10 * (p10.a as u64) + w01 * (p01.a as u64) + w11 * (p11.a as u64) + half) / denom;

    Rgba8 {
        r: if r > 255 { 255u8 } else { r as u8 },
        g: if g > 255 { 255u8 } else { g as u8 },
        b: if b > 255 { 255u8 } else { b as u8 },
        a: if a > 255 { 255u8 } else { a as u8 },
    }
}

/// Alias matching design contract `crate::rt_core::surface::sample_bilinear`.
pub fn sample_bilinear(surf: &Surface8, x_fp: i64, y_fp: i64) -> Rgba8 {
    sample_bilinear_8(surf, x_fp, y_fp)
}

/// Combines an existing mask alpha `base` with a new mask value `mask` using `MaskMode`.
pub fn combine_mask_alpha(base: u8, mask: u8, mode: MaskMode) -> u8
{
    match mode {
        MaskMode::None => base,
        MaskMode::Add => {
            let s = (base as u32) + (mask as u32);
            if s > 255u32 { 255u8 } else { s as u8 }
        }
        MaskMode::Subtract => {
            if base > mask { base - mask } else { 0u8 }
        }
        MaskMode::Intersect => {
            (((base as u32) * (mask as u32) + 127u32) / 255u32) as u8
        }
        MaskMode::Lighten => {
            if base > mask { base } else { mask }
        }
        MaskMode::Darken => {
            if base < mask { base } else { mask }
        }
        MaskMode::Difference => {
            if base >= mask { base - mask } else { mask - base }
        }
    }
}

/// Applies an 8-bit mask buffer directly to the alpha channel of `surf`.
pub fn apply_mask_alpha(surf: &mut Surface8, mask: &[u8], mode: MaskMode) {
    let pixel_count = (surf.w as usize) * (surf.h as usize);
    let limit = if mask.len() < pixel_count { mask.len() } else { pixel_count };
    let data_pixels = surf.data.len() / 4;
    let n = if data_pixels < limit { data_pixels } else { limit };
    let s = surf.data.as_mut_slice();
    let mut i: usize = 0;
    while i < n {
        let a_idx = i * 4 + 3;
        s[a_idx] = combine_mask_alpha(s[a_idx], mask[i], mode);
        i += 1;
    }
}

/// Modulates a layer pixel's alpha `layer_a` by a track matte pixel using `TrackMatteMode`.
/// Luma modes compute Rec.709 luminance `(54*R + 183*G + 19*B + 128) >> 8` premultiplied by matte alpha.
pub fn apply_track_matte_alpha(
    layer_a: u8,
    matte_r: u8,
    matte_g: u8,
    matte_b: u8,
    matte_a: u8,
    mode: TrackMatteMode,
) -> u8
{
    match mode {
        TrackMatteMode::None => layer_a,
        TrackMatteMode::Alpha => {
            (((layer_a as u32) * (matte_a as u32) + 127u32) / 255u32) as u8
        }
        TrackMatteMode::AlphaInverted => {
            let inv = 255u32 - (matte_a as u32);
            (((layer_a as u32) * inv + 127u32) / 255u32) as u8
        }
        TrackMatteMode::Luma => {
            let raw_luma = ((matte_r as u32) * 54u32 + (matte_g as u32) * 183u32 + (matte_b as u32) * 19u32 + 128u32) >> 8;
            let clamped = if raw_luma > 255u32 { 255u32 } else { raw_luma };
            let eff = (clamped * (matte_a as u32) + 127u32) / 255u32;
            (((layer_a as u32) * eff + 127u32) / 255u32) as u8
        }
        TrackMatteMode::LumaInverted => {
            let raw_luma = ((matte_r as u32) * 54u32 + (matte_g as u32) * 183u32 + (matte_b as u32) * 19u32 + 128u32) >> 8;
            let clamped = if raw_luma > 255u32 { 255u32 } else { raw_luma };
            let eff = (clamped * (matte_a as u32) + 127u32) / 255u32;
            let inv = 255u32 - eff;
            (((layer_a as u32) * inv + 127u32) / 255u32) as u8
        }
    }
}

/// Applies a track matte surface `matte` onto `dst`'s alpha channel.
pub fn apply_track_matte(dst: &mut Surface8, matte: &Surface8, mode: TrackMatteMode) {
    let min_w = if dst.w < matte.w { dst.w } else { matte.w };
    let min_h = if dst.h < matte.h { dst.h } else { matte.h };
    let mut y: u32 = 0;
    while y < min_h {
        let mut x: u32 = 0;
        while x < min_w {
            let d = get_rgba(dst, x, y);
            let m = get_rgba(matte, x, y);
            let na = apply_track_matte_alpha(d.a, m.r, m.g, m.b, m.a, mode);
            set_rgba(dst, x, y, d.r, d.g, d.b, na);
            x += 1;
        }
        y += 1;
    }
}

/// 1D sliding-window box blur on an 8-bit alpha scanline with clamped borders.
pub fn box_blur_alpha_1d(src: &[u8], radius: u32) -> Vec<u8> {
    let n = src.len();
    if n == 0 {
        return Vec::new();
    }
    if radius == 0 {
        let mut out: Vec<u8> = Vec::with_capacity(n);
        out.extend_from_slice(src);
        return out;
    }
    let r = radius as usize;
    let win: u64 = (2 * r + 1) as u64;
    let half: u64 = win / 2;
    let mut out: Vec<u8> = vec![0; n];
    let out_s = out.as_mut_slice();

    // Seed running sum centered at index 0 with clamped left border
    let mut sum: u64 = (src[0] as u64) * ((r + 1) as u64);
    let mut k: usize = 1;
    while k <= r {
        let idx = if k < n { k } else { n - 1 };
        sum += src[idx] as u64;
        k += 1;
    }

    let mut i: usize = 0;
    while i < n {
        let avg = (sum + half) / win;
        out_s[i] = if avg > 255u64 { 255u8 } else { avg as u8 };

        // Slide window from i to i + 1
        let drop_idx = if i >= r { i - r } else { 0 };
        let add_idx = if i + r + 1 < n { i + r + 1 } else { n - 1 };
        sum = sum + (src[add_idx] as u64) - (src[drop_idx] as u64);
        i += 1;
    }
    out
}

/// Separable 2D box blur on an 8-bit `w * h` alpha mask using `box_blur_alpha_1d`.
pub fn box_blur_alpha(mask: &[u8], w: u32, h: u32, radius: u32) -> Vec<u8> {
    let wu = w as usize;
    let hu = h as usize;
    let total = wu * hu;
    if total == 0 || mask.len() < total {
        return Vec::new();
    }
    if radius == 0 {
        let mut copy: Vec<u8> = Vec::with_capacity(total);
        copy.extend_from_slice(&mask[0..total]);
        return copy;
    }

    // Horizontal pass
    let mut horiz: Vec<u8> = vec![0; total];
    let horiz_s = horiz.as_mut_slice();
    let mut y: usize = 0;
    while y < hu {
        let row_start = y * wu;
        let blurred_row = box_blur_alpha_1d(&mask[row_start..row_start + wu], radius);
        let br = blurred_row.as_slice();
        let mut x: usize = 0;
        while x < wu {
            horiz_s[row_start + x] = br[x];
            x += 1;
        }
        y += 1;
    }

    // Vertical pass
    let mut out: Vec<u8> = vec![0; total];
    let out_s = out.as_mut_slice();
    let mut col: Vec<u8> = vec![0; hu];
    let mut x: usize = 0;
    while x < wu {
        let col_s = col.as_mut_slice();
        let hs = horiz.as_slice();
        let mut cy: usize = 0;
        while cy < hu {
            col_s[cy] = hs[cy * wu + x];
            cy += 1;
        }
        let blurred_col = box_blur_alpha_1d(col.as_slice(), radius);
        let bc = blurred_col.as_slice();
        let mut oy: usize = 0;
        while oy < hu {
            out_s[oy * wu + x] = bc[oy];
            oy += 1;
        }
        x += 1;
    }
    out
}
