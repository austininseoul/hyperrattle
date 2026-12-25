//! 32-bit floating-point HDR image surface, multi-channel render frame, and audio clip types.

use rayon::prelude::*;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// 32-bit linear/sRGB HDR RGBA image surface used across all effects and the compositor.
///
/// Pixel layout is interleaved RGBA (`[r, g, b, a]`), row-major, with `data.len() == width * height * 4`.
/// Alpha is straight unless explicitly premultiplied. HDR values (`> 1.0` or `< 0.0`) are preserved
/// without clamping in float storage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageF32 {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

impl Default for ImageF32 {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl ImageF32 {
    /// Creates a new image filled with transparent black (`[0.0, 0.0, 0.0, 0.0]`).
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        Self { width, height, data: vec![0.0; len] }
    }

    /// Creates a new image filled uniformly with `rgba` (unclamped HDR values allowed).
    pub fn filled(width: u32, height: u32, rgba: [f32; 4]) -> Self {
        let pixels = (width as usize).saturating_mul(height as usize);
        // `repeat` fills by doubling memcpy — far faster than a per-pixel push loop.
        let data = rgba.repeat(pixels);
        Self { width, height, data }
    }

    /// Returns true if either dimension is zero or the backing buffer is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.data.is_empty()
    }

    /// Total number of pixels (`width * height`).
    #[inline]
    pub fn pixel_count(&self) -> usize {
        (self.width as usize).saturating_mul(self.height as usize)
    }

    /// Reads the pixel at `(x, y)`, returning transparent black `[0.0; 4]` when out of bounds.
    #[inline]
    pub fn get_pixel(&self, x: i32, y: i32) -> [f32; 4] {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 4 > self.data.len() {
            return [0.0, 0.0, 0.0, 0.0];
        }
        [self.data[idx], self.data[idx + 1], self.data[idx + 2], self.data[idx + 3]]
    }

    /// Reads the pixel at `(x, y)`, clamping coordinates to `[0, width-1] x [0, height-1]`.
    #[inline]
    pub fn get_pixel_clamped(&self, x: i32, y: i32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let cx = x.clamp(0, self.width as i32 - 1);
        let cy = y.clamp(0, self.height as i32 - 1);
        self.get_pixel(cx, cy)
    }

    /// Writes `rgba` at `(x, y)` without clamping HDR values. Out-of-bounds writes are ignored.
    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [f32; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 4 <= self.data.len() {
            self.data[idx] = rgba[0];
            self.data[idx + 1] = rgba[1];
            self.data[idx + 2] = rgba[2];
            self.data[idx + 3] = rgba[3];
        }
    }

    /// Bilinear sample at floating-point pixel coordinates `(x, y)`, treating out-of-bounds as transparent black.
    #[inline]
    pub fn sample_bilinear(&self, x: f32, y: f32) -> [f32; 4] {
        if self.is_empty() || !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        let x0 = x.floor() as i32;
        let y0 = y.floor() as i32;
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;

        // Interior fast path: all four taps in bounds -> direct slice reads, no per-tap checks.
        let (p00, p10, p01, p11) = if x0 >= 0
            && y0 >= 0
            && x0 + 1 < self.width as i32
            && y0 + 1 < self.height as i32
            && self.data.len() >= self.pixel_count() * 4
        {
            let stride = self.width as usize * 4;
            let i0 = y0 as usize * stride + x0 as usize * 4;
            let i1 = i0 + stride;
            let d = &self.data;
            (
                [d[i0], d[i0 + 1], d[i0 + 2], d[i0 + 3]],
                [d[i0 + 4], d[i0 + 5], d[i0 + 6], d[i0 + 7]],
                [d[i1], d[i1 + 1], d[i1 + 2], d[i1 + 3]],
                [d[i1 + 4], d[i1 + 5], d[i1 + 6], d[i1 + 7]],
            )
        } else {
            (
                self.get_pixel(x0, y0),
                self.get_pixel(x0 + 1, y0),
                self.get_pixel(x0, y0 + 1),
                self.get_pixel(x0 + 1, y0 + 1),
            )
        };

        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;

        [
            p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
            p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
            p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
            p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11,
        ]
    }

    /// Bilinear sample at floating-point coordinates `(x, y)` with edge clamping.
    pub fn sample_bilinear_clamped(&self, x: f32, y: f32) -> [f32; 4] {
        if self.is_empty() || !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        let max_x = (self.width - 1) as f32;
        let max_y = (self.height - 1) as f32;
        let cx = x.clamp(0.0, max_x);
        let cy = y.clamp(0.0, max_y);

        let x0 = cx.floor() as i32;
        let y0 = cy.floor() as i32;
        let fx = cx - x0 as f32;
        let fy = cy - y0 as f32;

        let p00 = self.get_pixel_clamped(x0, y0);
        let p10 = self.get_pixel_clamped(x0 + 1, y0);
        let p01 = self.get_pixel_clamped(x0, y0 + 1);
        let p11 = self.get_pixel_clamped(x0 + 1, y0 + 1);

        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;

        [
            p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
            p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
            p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
            p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11,
        ]
    }

    /// Catmull-Rom bicubic sample (Keys cubic with `a = -0.5`) at `(x, y)` with edge clamping.
    ///
    /// Preserves HDR range without clamping intermediate or output channels.
    pub fn sample_bicubic(&self, x: f32, y: f32) -> [f32; 4] {
        if self.is_empty() || !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        let x0 = x.floor() as i32;
        let y0 = y.floor() as i32;
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;

        let wx = [catmull_rom_weight(fx + 1.0), catmull_rom_weight(fx), catmull_rom_weight(1.0 - fx), catmull_rom_weight(2.0 - fx)];
        let wy = [catmull_rom_weight(fy + 1.0), catmull_rom_weight(fy), catmull_rom_weight(1.0 - fy), catmull_rom_weight(2.0 - fy)];

        let mut acc = [0.0_f32; 4];
        for (j, &wy_j) in wy.iter().enumerate() {
            let sy = y0 + (j as i32) - 1;
            let mut row = [0.0_f32; 4];
            for (i, &wx_i) in wx.iter().enumerate() {
                let sx = x0 + (i as i32) - 1;
                let p = self.get_pixel_clamped(sx, sy);
                row[0] += p[0] * wx_i;
                row[1] += p[1] * wx_i;
                row[2] += p[2] * wx_i;
                row[3] += p[3] * wx_i;
            }
            acc[0] += row[0] * wy_j;
            acc[1] += row[1] * wy_j;
            acc[2] += row[2] * wy_j;
            acc[3] += row[3] * wy_j;
        }
        acc
    }

    /// Converts float RGBA directly to 8-bit RGBA (`0..=255`), clamping `0.0..=1.0` with proper rounding.
    pub fn to_rgba8(&self) -> Vec<u8> {
        self.data.iter().map(|&v| float_to_u8(v)).collect()
    }

    /// Creates an `ImageF32` directly from 8-bit RGBA bytes without transfer-function conversion.
    pub fn from_rgba8(width: u32, height: u32, data: &[u8]) -> Self {
        let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        let mut out = vec![0.0_f32; expected];
        let count = expected.min(data.len());
        for i in 0..count {
            out[i] = data[i] as f32 / 255.0;
        }
        Self { width, height, data: out }
    }

    /// Creates a linear-light `ImageF32` from sRGB 8-bit RGBA bytes (alpha stays linear).
    pub fn from_rgba8_srgb_to_linear(width: u32, height: u32, data: &[u8]) -> Self {
        let pixels = (width as usize).saturating_mul(height as usize);
        let mut out = vec![0.0_f32; pixels.saturating_mul(4)];
        let available_pixels = (data.len() / 4).min(pixels);
        for p in 0..available_pixels {
            let i = p * 4;
            out[i] = srgb_to_linear_channel(data[i] as f32 / 255.0);
            out[i + 1] = srgb_to_linear_channel(data[i + 1] as f32 / 255.0);
            out[i + 2] = srgb_to_linear_channel(data[i + 2] as f32 / 255.0);
            out[i + 3] = data[i + 3] as f32 / 255.0;
        }
        Self { width, height, data: out }
    }

    /// Converts linear-light float RGBA to sRGB 8-bit RGBA bytes (alpha stays linear).
    pub fn to_rgba8_linear_to_srgb(&self) -> Vec<u8> {
        let pixels = self.pixel_count().min(self.data.len() / 4);
        let mut out = vec![0_u8; pixels * 4];
        for p in 0..pixels {
            let i = p * 4;
            out[i] = float_to_u8(linear_to_srgb_channel(self.data[i]));
            out[i + 1] = float_to_u8(linear_to_srgb_channel(self.data[i + 1]));
            out[i + 2] = float_to_u8(linear_to_srgb_channel(self.data[i + 2]));
            out[i + 3] = float_to_u8(self.data[i + 3]);
        }
        out
    }

    /// Premultiplies RGB channels by alpha in place.
    pub fn premultiply(&mut self) {
        for px in self.data.chunks_exact_mut(4) {
            let a = px[3];
            px[0] *= a;
            px[1] *= a;
            px[2] *= a;
        }
    }

    /// Returns a premultiplied copy of this image.
    pub fn premultiplied(&self) -> Self {
        let mut copy = self.clone();
        copy.premultiply();
        copy
    }

    /// Unpremultiplies RGB channels by alpha in place. Pixels with `|a| <= 1e-7` have RGB zeroed.
    pub fn unpremultiply(&mut self) {
        for px in self.data.chunks_exact_mut(4) {
            let a = px[3];
            if a.abs() > 1e-7 {
                let inv = 1.0 / a;
                px[0] *= inv;
                px[1] *= inv;
                px[2] *= inv;
            } else {
                px[0] = 0.0;
                px[1] = 0.0;
                px[2] = 0.0;
            }
        }
    }

    /// Returns an unpremultiplied copy of this image.
    pub fn unpremultiplied(&self) -> Self {
        let mut copy = self.clone();
        copy.unpremultiply();
        copy
    }

    /// Crops a `(width x height)` region starting at `(x, y)`. Pixels outside the source become transparent black.
    pub fn crop(&self, x: i32, y: i32, width: u32, height: u32) -> Self {
        let mut out = Self::new(width, height);
        for dy in 0..height {
            let sy = y + dy as i32;
            if sy < 0 || sy >= self.height as i32 {
                continue;
            }
            for dx in 0..width {
                let sx = x + dx as i32;
                if sx < 0 || sx >= self.width as i32 {
                    continue;
                }
                out.set_pixel(dx, dy, self.get_pixel(sx, sy));
            }
        }
        out
    }

    /// Resizes the image to `(new_width x new_height)` using edge-clamped bilinear filtering.
    pub fn resize_bilinear(&self, new_width: u32, new_height: u32) -> Self {
        let mut out = Self::new(new_width, new_height);
        if self.is_empty() || new_width == 0 || new_height == 0 {
            return out;
        }
        let scale_x = self.width as f32 / new_width as f32;
        let scale_y = self.height as f32 / new_height as f32;
        for y in 0..new_height {
            let sy = (y as f32 + 0.5) * scale_y - 0.5;
            for x in 0..new_width {
                let sx = (x as f32 + 0.5) * scale_x - 0.5;
                out.set_pixel(x, y, self.sample_bilinear_clamped(sx, sy));
            }
        }
        out
    }

    /// Composites `src` over `self` at `(dst_x, dst_y)` using straight-alpha Porter-Duff Source-Over.
    ///
    /// HDR RGB values are preserved without clamping.
    pub fn blit_over(&mut self, src: &ImageF32, dst_x: i32, dst_y: i32, opacity: f32) {
        if self.is_empty() || src.is_empty() || opacity <= 0.0 {
            return;
        }
        let op = opacity.clamp(0.0, 1.0);
        let x_start = 0.max(-dst_x);
        let y_start = 0.max(-dst_y);
        let x_end = (src.width as i32).min(self.width as i32 - dst_x);
        let y_end = (src.height as i32).min(self.height as i32 - dst_y);
        if x_start >= x_end || y_start >= y_end {
            return;
        }

        // Row-parallel Source-Over (rows are independent).
        let dw = self.width as usize;
        let sw = src.width as usize;
        let (ys, ye) = ((y_start + dst_y) as usize, (y_end + dst_y) as usize);
        let src_data = &src.data;
        self.data[ys * dw * 4..ye * dw * 4]
            .par_chunks_mut(dw * 4)
            .enumerate()
            .for_each(|(off, drow)| {
                let sy = y_start as usize + off;
                let srow = &src_data[sy * sw * 4..(sy + 1) * sw * 4];
                // Fully transparent-black spans contribute nothing (sa == 0): find the live span
                // with a vectorisable scan instead of testing every pixel.
                let span = &srow[x_start as usize * 4..x_end as usize * 4];
                let Some(first) = span.iter().position(|v| *v != 0.0) else {
                    return;
                };
                let last = span.iter().rposition(|v| *v != 0.0).unwrap_or(first);
                let (lo, hi) = (x_start + (first / 4) as i32, x_start + (last / 4) as i32 + 1);
                for sx in lo..hi {
                    let dx = (sx + dst_x) as usize;
                    let si = sx as usize * 4;
                    let s = [srow[si], srow[si + 1], srow[si + 2], srow[si + 3]];
                    let sa = (s[3] * op).clamp(0.0, 1.0);
                    if sa <= 0.0 {
                        continue;
                    }
                    let di = dx * 4;
                    let d = [drow[di], drow[di + 1], drow[di + 2], drow[di + 3]];
                    let da = d[3].clamp(0.0, 1.0);
                    let out_a = sa + da * (1.0 - sa);
                    let px = if out_a <= 1e-7 {
                        [0.0; 4]
                    } else {
                        let inv_a = 1.0 / out_a;
                        let d_weight = da * (1.0 - sa);
                        let r = (s[0] * sa + d[0] * d_weight) * inv_a;
                        let g = (s[1] * sa + d[1] * d_weight) * inv_a;
                        let b = (s[2] * sa + d[2] * d_weight) * inv_a;
                        [r, g, b, out_a]
                    };
                    drow[di..di + 4].copy_from_slice(&px);
                }
            });
    }
}

/// Converts a single sRGB channel (`0..1`, extended-range supported) to linear light (IEC 61966-2-1).
#[inline]
pub fn srgb_to_linear_channel(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let sign = v.signum();
    let abs = v.abs();
    let lin = if abs <= 0.04045 { abs / 12.92 } else { ((abs + 0.055) / 1.055).powf(2.4) };
    sign * lin
}

/// Converts a single linear-light channel to sRGB (IEC 61966-2-1, extended-range supported).
#[inline]
pub fn linear_to_srgb_channel(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let sign = v.signum();
    let abs = v.abs();
    let srgb = if abs <= 0.003_130_8 { abs * 12.92 } else { 1.055 * abs.powf(1.0 / 2.4) - 0.055 };
    sign * srgb
}

#[inline]
fn float_to_u8(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn catmull_rom_weight(t: f32) -> f32 {
    let x = t.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

/// Multi-channel render frame carrying color plus optional auxiliary AOV buffers
/// (Z-depth, Cryptomatte object IDs, world/camera normals, and arbitrary named EXR channels).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RenderFrame {
    pub color: ImageF32,
    pub depth: Option<Vec<f32>>,
    pub object_ids: Option<Vec<u32>>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub extra_channels: HashMap<String, Vec<f32>>,
}

impl RenderFrame {
    /// Creates an empty render frame with a transparent black color buffer of size `width x height`.
    pub fn new(width: u32, height: u32) -> Self {
        Self { color: ImageF32::new(width, height), depth: None, object_ids: None, normals: None, extra_channels: HashMap::new() }
    }

    /// Wraps an existing `ImageF32` as a `RenderFrame` with no auxiliary channels.
    pub fn from_image(color: ImageF32) -> Self {
        Self { color, depth: None, object_ids: None, normals: None, extra_channels: HashMap::new() }
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.color.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.color.height
    }

    /// Ensures the depth buffer exists (initialized to `+inf`) and returns a mutable reference.
    pub fn ensure_depth(&mut self) -> &mut Vec<f32> {
        let count = self.color.pixel_count();
        self.depth.get_or_insert_with(|| vec![f32::INFINITY; count])
    }

    /// Ensures the object ID buffer exists (initialized to `0`) and returns a mutable reference.
    pub fn ensure_object_ids(&mut self) -> &mut Vec<u32> {
        let count = self.color.pixel_count();
        self.object_ids.get_or_insert_with(|| vec![0; count])
    }

    /// Ensures the normal buffer exists (initialized to `[0, 0, 1]`) and returns a mutable reference.
    pub fn ensure_normals(&mut self) -> &mut Vec<[f32; 3]> {
        let count = self.color.pixel_count();
        self.normals.get_or_insert_with(|| vec![[0.0, 0.0, 1.0]; count])
    }
}

/// Interleaved 32-bit floating-point audio clip with unclamped headroom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved f32 samples (`-1.0..=1.0` nominal, unclamped HDR headroom).
    pub samples: Vec<f32>,
}

impl Default for AudioClip {
    fn default() -> Self {
        Self { sample_rate: 48_000, channels: 2, samples: Vec::new() }
    }
}

impl AudioClip {
    /// Creates a silent clip of `duration_secs` seconds.
    pub fn silence(sample_rate: u32, channels: u16, duration_secs: f64) -> Self {
        let frames = if duration_secs > 0.0 && sample_rate > 0 { (duration_secs * sample_rate as f64).round() as usize } else { 0 };
        let total = frames.saturating_mul(channels as usize);
        Self { sample_rate, channels, samples: vec![0.0; total] }
    }

    /// Number of multi-channel sample frames.
    #[inline]
    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            return 0;
        }
        self.samples.len() / (self.channels as usize)
    }

    /// Duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return 0.0;
        }
        self.frame_count() as f64 / self.sample_rate as f64
    }

    /// Peak amplitude across all channels in dBFS (`f64::NEG_INFINITY` for digital silence).
    pub fn peak_dbfs(&self) -> f64 {
        let mut peak = 0.0_f64;
        for &s in &self.samples {
            let a = (s as f64).abs();
            if a > peak {
                peak = a;
            }
        }
        if peak <= 0.0 { f64::NEG_INFINITY } else { 20.0 * peak.log10() }
    }

    /// Root-mean-square level across all samples in dBFS (`f64::NEG_INFINITY` for digital silence).
    pub fn rms_dbfs(&self) -> f64 {
        if self.samples.is_empty() {
            return f64::NEG_INFINITY;
        }
        let sum_sq: f64 = self.samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / self.samples.len() as f64).sqrt();
        if rms <= 0.0 { f64::NEG_INFINITY } else { 20.0 * rms.log10() }
    }

    /// Linearly interpolated sample for `channel` at `time_secs` seconds (`0.0` outside clip bounds).
    pub fn sample_at(&self, time_secs: f64, channel: u16) -> f32 {
        if self.sample_rate == 0 || self.channels == 0 || channel >= self.channels || !time_secs.is_finite() || time_secs < 0.0 {
            return 0.0;
        }
        let frames = self.frame_count();
        if frames == 0 {
            return 0.0;
        }
        let pos = time_secs * self.sample_rate as f64;
        let idx0 = pos.floor() as usize;
        if idx0 >= frames {
            return 0.0;
        }
        let frac = (pos - idx0 as f64) as f32;
        let ch = channel as usize;
        let stride = self.channels as usize;
        let s0 = self.samples[idx0 * stride + ch];
        let idx1 = idx0 + 1;
        if idx1 >= frames {
            return s0 * (1.0 - frac);
        }
        let s1 = self.samples[idx1 * stride + ch];
        s0 + (s1 - s0) * frac
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_values_are_preserved_without_clamping() {
        let mut img = ImageF32::filled(4, 4, [2.5, -0.25, 10.0, 1.0]);
        img.set_pixel(1, 1, [4.0, 0.5, -1.0, 0.8]);
        assert_eq!(img.get_pixel(1, 1), [4.0, 0.5, -1.0, 0.8]);
        assert_eq!(img.get_pixel(-1, 0), [0.0; 4]);
        let s = img.sample_bilinear(0.5, 0.5);
        assert!(s[0] > 2.5);
        let u8s = img.to_rgba8();
        assert_eq!(u8s[0], 255);
        assert_eq!(u8s[1], 0);
    }

    #[test]
    fn srgb_roundtrip_and_premultiply() {
        let raw = vec![128, 64, 255, 128];
        let lin = ImageF32::from_rgba8_srgb_to_linear(1, 1, &raw);
        let px = lin.get_pixel(0, 0);
        assert!(px[0] > 0.21 && px[0] < 0.22);
        assert!((px[3] - 128.0 / 255.0).abs() < 1e-4);
        let back = lin.to_rgba8_linear_to_srgb();
        assert_eq!(back, raw);

        let mut pm = lin.premultiplied();
        assert!((pm.get_pixel(0, 0)[0] - px[0] * px[3]).abs() < 1e-6);
        pm.unpremultiply();
        assert!((pm.get_pixel(0, 0)[0] - px[0]).abs() < 1e-5);
    }

    #[test]
    fn crop_resize_bicubic_and_blit_over() {
        let mut dst = ImageF32::filled(8, 8, [0.0, 0.0, 1.0, 1.0]);
        let src = ImageF32::filled(4, 4, [2.0, 0.0, 0.0, 0.5]);
        dst.blit_over(&src, 2, 2, 1.0);
        let p = dst.get_pixel(3, 3);
        assert!((p[0] - 1.0).abs() < 1e-5);
        assert!((p[2] - 0.5).abs() < 1e-5);
        assert!((p[3] - 1.0).abs() < 1e-5);

        let cropped = dst.crop(2, 2, 4, 4);
        assert_eq!(cropped.width, 4);
        assert_eq!(cropped.get_pixel(1, 1), p);

        let resized = cropped.resize_bilinear(8, 8);
        assert_eq!(resized.width, 8);
        let bc = resized.sample_bicubic(3.5, 3.5);
        assert!((bc[0] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn audio_clip_metrics_and_sampling() {
        let mut clip = AudioClip::silence(48_000, 2, 1.0);
        assert_eq!(clip.frame_count(), 48_000);
        assert!((clip.duration_secs() - 1.0).abs() < 1e-9);
        assert!(clip.peak_dbfs().is_infinite());
        assert!(clip.rms_dbfs().is_infinite());

        clip.samples[0] = 0.0;
        clip.samples[2] = 1.0;
        assert!((clip.sample_at(0.5 / 48_000.0, 0) - 0.5).abs() < 1e-6);
        assert!((clip.peak_dbfs() - 0.0).abs() < 1e-6);
        assert!(clip.rms_dbfs() < 0.0);
    }
}

/// Compact 8-bit planar YUV 4:2:0 decoded video frame (~3 MB at 1080p vs 33 MB float RGBA).
#[derive(Clone, Debug, PartialEq)]
pub struct Yuv420Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    /// Optional full-resolution 8-bit alpha plane (`width * height`), used by WebM VP9+alpha (`alpha_mode=1`).
    pub a: Option<Vec<u8>>,
    pub pts_secs: f64,
    pub bt601: bool,
}

impl Yuv420Frame {
    /// Converts this YUV 4:2:0 frame directly to an sRGB `[0.0..1.0]` RGBA [`ImageF32`].
    pub fn to_image_f32(&self) -> ImageF32 {
        let w = self.width as usize;
        let h = self.height as usize;
        let cw = w.div_ceil(2);
        let ch = h.div_ceil(2);
        let mut out = ImageF32::new(self.width, self.height);
        if w == 0 || h == 0 || self.y.len() < w * h || self.u.len() < cw * ch || self.v.len() < cw * ch {
            return out;
        }
        let lut = yuv_rgb_lut(self.bt601);
        let alpha = self.a.as_deref().filter(|a| a.len() >= w * h);
        let dst = &mut out.data;
        let pairs = w / 2;
        let has_odd = (w & 1) != 0;
        for row in 0..h {
            let cy = (row >> 1).min(ch - 1);
            let y_row = &self.y[row * w..(row + 1) * w];
            let u_row = &self.u[cy * cw..(cy + 1) * cw];
            let v_row = &self.v[cy * cw..(cy + 1) * cw];
            let a_row = alpha.map(|a| &a[row * w..(row + 1) * w]);
            let d_row = &mut dst[row * w * 4..(row + 1) * w * 4];
            for cx in 0..pairs {
                let u = u_row[cx] as usize;
                let v = v_row[cx] as usize;
                let dr = lut.cr_r[v];
                let dg = lut.cb_g[u] + lut.cr_g[v];
                let db = lut.cb_b[u];
                let x0 = cx * 2;
                let l0 = lut.y[y_row[x0] as usize];
                let o0 = x0 * 4;
                d_row[o0] = (l0 + dr).clamp(0.0, 1.0);
                d_row[o0 + 1] = (l0 + dg).clamp(0.0, 1.0);
                d_row[o0 + 2] = (l0 + db).clamp(0.0, 1.0);
                d_row[o0 + 3] = a_row.map_or(1.0, |ar| f32::from(ar[x0]) / 255.0);

                let l1 = lut.y[y_row[x0 + 1] as usize];
                let o1 = o0 + 4;
                d_row[o1] = (l1 + dr).clamp(0.0, 1.0);
                d_row[o1 + 1] = (l1 + dg).clamp(0.0, 1.0);
                d_row[o1 + 2] = (l1 + db).clamp(0.0, 1.0);
                d_row[o1 + 3] = a_row.map_or(1.0, |ar| f32::from(ar[x0 + 1]) / 255.0);
            }
            if has_odd {
                let x = w - 1;
                let cx = (x >> 1).min(cw - 1);
                let u = u_row[cx] as usize;
                let v = v_row[cx] as usize;
                let l = lut.y[y_row[x] as usize];
                let o = x * 4;
                d_row[o] = (l + lut.cr_r[v]).clamp(0.0, 1.0);
                d_row[o + 1] = (l + lut.cb_g[u] + lut.cr_g[v]).clamp(0.0, 1.0);
                d_row[o + 2] = (l + lut.cb_b[u]).clamp(0.0, 1.0);
                d_row[o + 3] = a_row.map_or(1.0, |ar| f32::from(ar[x]) / 255.0);
            }
        }
        out
    }
}

/// Precomputed 256-entry L1-resident YUV420 -> linear/sRGB f32 lookup tables.
pub struct YuvRgbLut {
    pub y: [f32; 256],
    pub cr_r: [f32; 256],
    pub cb_g: [f32; 256],
    pub cr_g: [f32; 256],
    pub cb_b: [f32; 256],
}

/// Returns the static BT.601 or BT.709 limited-range YUV->RGB lookup table.
#[inline]
pub fn yuv_rgb_lut(bt601: bool) -> &'static YuvRgbLut {
    use std::sync::OnceLock;
    fn build(kr_v: f32, kg_u: f32, kg_v: f32, kb_u: f32) -> YuvRgbLut {
        let inv_y = 1.0_f32 / 219.0_f32;
        let inv_c = 1.0_f32 / 224.0_f32;
        let mut lut = YuvRgbLut {
            y: [0.0; 256],
            cr_r: [0.0; 256],
            cb_g: [0.0; 256],
            cr_g: [0.0; 256],
            cb_b: [0.0; 256],
        };
        for i in 0..256 {
            lut.y[i] = (i as f32 - 16.0) * inv_y;
            let c = (i as f32 - 128.0) * inv_c;
            lut.cr_r[i] = kr_v * c;
            lut.cb_g[i] = kg_u * c;
            lut.cr_g[i] = kg_v * c;
            lut.cb_b[i] = kb_u * c;
        }
        lut
    }
    static LUT_709: OnceLock<YuvRgbLut> = OnceLock::new();
    static LUT_601: OnceLock<YuvRgbLut> = OnceLock::new();
    if bt601 {
        LUT_601.get_or_init(|| build(1.402, -0.344_136, -0.714_136, 1.772))
    } else {
        LUT_709.get_or_init(|| build(1.5748, -0.187_324, -0.468_124, 1.8556))
    }
}

/// On-demand / parallel-GOP video frame source backing [`DecodedVideo`].
pub trait LazyVideoSource: Send + Sync {
    fn frame_at(&self, t: f64) -> Option<std::sync::Arc<Yuv420Frame>>;
    fn prefetch_range(&self, min_t: f64, max_t: f64);
    fn decode_audio(&self) -> Option<AudioClip> {
        None
    }
}

/// Zero-copy handle to a decoded [`Yuv420Frame`] (either borrowed from eager storage or ref-counted from lazy storage).
pub enum VideoFrameRef<'a> {
    Borrowed(&'a Yuv420Frame),
    Owned(std::sync::Arc<Yuv420Frame>),
}

impl<'a> std::ops::Deref for VideoFrameRef<'a> {
    type Target = Yuv420Frame;
    #[inline]
    fn deref(&self) -> &Yuv420Frame {
        match self {
            VideoFrameRef::Borrowed(f) => f,
            VideoFrameRef::Owned(f) => f,
        }
    }
}

/// Decoded video stream held compactly in planar YUV 4:2:0 for O(1) random-access sampling
/// (supports both eager `frames` and lazy on-demand / parallel-GOP decoding).
#[derive(Clone)]
pub struct DecodedVideo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
    pub frames: Vec<Yuv420Frame>,
    pub(crate) lazy: Option<std::sync::Arc<dyn LazyVideoSource>>,
}

impl std::fmt::Debug for DecodedVideo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecodedVideo")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("fps", &self.fps)
            .field("duration", &self.duration)
            .field("frames_len", &self.frames.len())
            .field("is_lazy", &self.lazy.is_some())
            .finish()
    }
}

impl PartialEq for DecodedVideo {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.fps == other.fps
            && self.duration == other.duration
            && self.frames == other.frames
            && self.lazy.is_some() == other.lazy.is_some()
    }
}

impl DecodedVideo {
    /// Creates an eager [`DecodedVideo`] from pre-decoded frames.
    pub fn from_frames(width: u32, height: u32, fps: f64, duration: f64, frames: Vec<Yuv420Frame>) -> Self {
        Self { width, height, fps, duration, frames, lazy: None }
    }

    /// Creates a lazy on-demand [`DecodedVideo`] backed by `source` (0 frames decoded up front).
    pub fn from_lazy(
        width: u32,
        height: u32,
        fps: f64,
        duration: f64,
        source: std::sync::Arc<dyn LazyVideoSource>,
    ) -> Self {
        Self { width, height, fps, duration, frames: Vec::new(), lazy: Some(source) }
    }

    /// Prefetches all frames covering `[min_t, max_t]` (parallel across GOPs when multi-GOP).
    pub fn prefetch_range(&self, min_t: f64, max_t: f64) {
        if let Some(ref src) = self.lazy {
            src.prefetch_range(min_t, max_t);
        }
    }

    /// Lazily decodes embedded audio if this video is backed by an MP4 container with an audio track.
    pub fn decode_audio(&self) -> Option<AudioClip> {
        self.lazy.as_ref().and_then(|s| s.decode_audio())
    }

    /// Returns the nearest decoded [`Yuv420Frame`] at source time `t` without copying pixel data.
    pub fn frame_at(&self, t: f64) -> Option<VideoFrameRef<'_>> {
        if let Some(ref src) = self.lazy {
            return src.frame_at(t).map(VideoFrameRef::Owned);
        }
        if self.frames.is_empty() {
            return None;
        }
        let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
        let idx = self.frames.partition_point(|f| f.pts_secs <= t + 1e-4);
        let chosen = if idx == 0 {
            0
        } else if idx >= self.frames.len() {
            self.frames.len() - 1
        } else {
            let prev = idx - 1;
            if (t - self.frames[prev].pts_secs).abs() <= (self.frames[idx].pts_secs - t).abs() {
                prev
            } else {
                idx
            }
        };
        Some(VideoFrameRef::Borrowed(&self.frames[chosen]))
    }

    /// Samples the nearest decoded frame at source time `t` (seconds) and converts it to [`ImageF32`].
    pub fn sample_at(&self, t: f64) -> Option<ImageF32> {
        self.frame_at(t).map(|f| f.to_image_f32())
    }
}
