//! Frame conversion pipeline: `ImageF32` (32-bit float HDR) -> `rune::Pixels` RGBA8 with:
//! - Exposure EV adjustment (`2^ev`)
//! - Channel isolation (`RGB`, `Red`, `Green`, `Blue`, `Alpha`)
//! - Optional transparency checkerboard backdrop
//! - Live 64-bin RGB + Luma histogram extraction for Histogram & Levels widgets.

use rattlefx_engine::model::ImageF32;
use rune::Pixels;

use crate::state::{HistogramBins, ViewerChannel};

#[inline]
fn linear_to_srgb_u8(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn float_to_u8(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Converts a 32-bit float HDR `ImageF32` into display RGBA8 `rune::Pixels` plus a 64-bin histogram.
pub fn image_to_pixels(
    img: &ImageF32,
    channel: ViewerChannel,
    exposure_ev: f32,
    checkerboard: bool,
    assume_linear: bool,
) -> (Pixels, HistogramBins) {
    let w = img.width;
    let h = img.height;
    if w == 0 || h == 0 || img.data.len() < (w as usize) * (h as usize) * 4 {
        return (Pixels::new(), HistogramBins::default());
    }

    let gain = if exposure_ev.abs() > 1e-4 { 2.0_f32.powf(exposure_ev) } else { 1.0 };
    let count = (w as usize) * (h as usize);
    let mut rgba = vec![0_u8; count * 4];
    let mut hr = [0_u32; 64];
    let mut hg = [0_u32; 64];
    let mut hb = [0_u32; 64];
    let mut hl = [0_u32; 64];

    for y in 0..h as usize {
        for x in 0..w as usize {
            let idx = (y * (w as usize) + x) * 4;
            let r = (img.data[idx] * gain).max(0.0);
            let g = (img.data[idx + 1] * gain).max(0.0);
            let b = (img.data[idx + 2] * gain).max(0.0);
            let a = img.data[idx + 3].clamp(0.0, 1.0);

            let (er, eg, eb) = if assume_linear {
                (linear_to_srgb_u8(r), linear_to_srgb_u8(g), linear_to_srgb_u8(b))
            } else {
                (float_to_u8(r), float_to_u8(g), float_to_u8(b))
            };
            let ea = float_to_u8(a);

            // Accumulate histogram bins (subsampled every 2nd pixel for speed on 1080p frames).
            if ((x | y) & 1) == 0 {
                let br = (er as usize * 63) / 255;
                let bg = (eg as usize * 63) / 255;
                let bb = (eb as usize * 63) / 255;
                let lum = ((0.2126 * er as f32 + 0.7152 * eg as f32 + 0.0722 * eb as f32) * 63.0 / 255.0).round() as usize;
                hr[br.min(63)] += 1;
                hg[bg.min(63)] += 1;
                hb[bb.min(63)] += 1;
                hl[lum.min(63)] += 1;
            }

            let (mut or, mut og, mut ob, mut oa) = match channel {
                ViewerChannel::Rgb => (er, eg, eb, ea),
                ViewerChannel::Red => (er, er, er, 255),
                ViewerChannel::Green => (eg, eg, eg, 255),
                ViewerChannel::Blue => (eb, eb, eb, 255),
                ViewerChannel::Alpha => (ea, ea, ea, 255),
            };

            if checkerboard && channel == ViewerChannel::Rgb && oa < 255 {
                let tile = ((x / 8) + (y / 8)) & 1;
                let bg_c = if tile == 0 { 52.0_f32 } else { 76.0_f32 };
                let af = oa as f32 / 255.0;
                or = (or as f32 * af + bg_c * (1.0 - af)).round() as u8;
                og = (og as f32 * af + bg_c * (1.0 - af)).round() as u8;
                ob = (ob as f32 * af + bg_c * (1.0 - af)).round() as u8;
                oa = 255;
            }

            rgba[idx] = or;
            rgba[idx + 1] = og;
            rgba[idx + 2] = ob;
            rgba[idx + 3] = oa;
        }
    }

    let max_bin = hr
        .iter()
        .chain(hg.iter())
        .chain(hb.iter())
        .chain(hl.iter())
        .copied()
        .max()
        .unwrap_or(1)
        .max(1) as f32;

    let mut bins = HistogramBins::default();
    for i in 0..64 {
        bins.r[i] = hr[i] as f32 / max_bin;
        bins.g[i] = hg[i] as f32 / max_bin;
        bins.b[i] = hb[i] as f32 / max_bin;
        bins.luma[i] = hl[i] as f32 / max_bin;
    }

    (Pixels::from_rgba(w, h, rgba), bins)
}

/// Builds a small horizontal RGBA color gradient strip (`width x 1`) for slider tracks.
pub fn gradient_strip(width: u32, stops: &[(f32, [f64; 4])]) -> Pixels {
    let w = width.max(16) as usize;
    let mut rgba = vec![0_u8; w * 4];
    for x in 0..w {
        let t = x as f32 / (w - 1).max(1) as f32;
        let c = sample_gradient(stops, t);
        let idx = x * 4;
        rgba[idx] = float_to_u8(c[0] as f32);
        rgba[idx + 1] = float_to_u8(c[1] as f32);
        rgba[idx + 2] = float_to_u8(c[2] as f32);
        rgba[idx + 3] = float_to_u8(c[3] as f32);
    }
    Pixels::from_rgba(w as u32, 1, rgba)
}

pub fn sample_gradient(stops: &[(f32, [f64; 4])], t: f32) -> [f64; 4] {
    if stops.is_empty() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    if stops.len() == 1 || t <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (p0, c0) = pair[0];
        let (p1, c1) = pair[1];
        if t <= p1 {
            let span = (p1 - p0).max(1e-5);
            let f = ((t - p0) / span).clamp(0.0, 1.0) as f64;
            return [
                c0[0] + (c1[0] - c0[0]) * f,
                c0[1] + (c1[1] - c0[1]) * f,
                c0[2] + (c1[2] - c0[2]) * f,
                c0[3] + (c1[3] - c0[3]) * f,
            ];
        }
    }
    stops.last().unwrap().1
}
