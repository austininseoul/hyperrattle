//! Animated GIF89a encoder & decoder (pure Rust, `#![forbid(unsafe_code)]`, parallel dirty-rect delta LZW).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io::Cursor;

use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;
use rayon::prelude::*;

use crate::model::ImageF32;

const TRANS_IDX: u8 = 255;

/// Animated GIF encoding options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GifOptions {
    /// Frames per second (converted to GIF 10ms ticks per frame).
    pub fps: f64,
    /// Loop count: `None` = infinite loop, `Some(0)` = play once, `Some(n)` = loop `n` times.
    pub repeat_count: Option<u16>,
    /// Quantization speed hint (`1` = highest quality, `30` = fastest; kept for API compatibility).
    pub speed: i32,
}

impl Default for GifOptions {
    fn default() -> Self {
        Self { fps: 15.0, repeat_count: None, speed: 10 }
    }
}

/// Global 255-color palette (index 255 reserved for transparency) with a 32x32x32 RGB555 LUT.
pub struct GifPalette {
    pub colors: [[u8; 3]; 256],
    lut: Vec<u8>,
    exact_map: Option<HashMap<[u8; 3], u8>>,
}

impl GifPalette {
    /// Builds a global 255-color palette from RGBA8 pixel slices using exact mapping for <=255
    /// colors or Median-Cut + parallel RGB555 lookup table otherwise.
    pub fn from_rgba_samples(samples: &[&[u8]]) -> Self {
        let mut exact: HashMap<[u8; 3], u8> = HashMap::new();
        let mut exact_overflow = false;
        let total_px: usize = samples.iter().map(|s| s.len() / 4).sum();
        let step = (total_px / 120_000).max(1);
        let mut hist: HashMap<u16, (u64, u64, u64, u64)> = HashMap::with_capacity(4096);

        for slice in samples {
            let n = slice.len() / 4;
            let mut i = 0usize;
            while i < n {
                let o = i * 4;
                if slice[o + 3] >= 128 {
                    let rgb = [slice[o], slice[o + 1], slice[o + 2]];
                    if !exact_overflow {
                        let next_id = exact.len();
                        if !exact.contains_key(&rgb) {
                            if next_id < 255 {
                                exact.insert(rgb, next_id as u8);
                            } else {
                                exact_overflow = true;
                            }
                        }
                    }
                    let key = ((u16::from(rgb[0] >> 3)) << 10)
                        | ((u16::from(rgb[1] >> 3)) << 5)
                        | u16::from(rgb[2] >> 3);
                    let e = hist.entry(key).or_insert((0, 0, 0, 0));
                    e.0 += u64::from(rgb[0]);
                    e.1 += u64::from(rgb[1]);
                    e.2 += u64::from(rgb[2]);
                    e.3 += 1;
                }
                i += step;
            }
        }

        let mut colors = [[0u8; 3]; 256];
        if !exact_overflow && !exact.is_empty() {
            for (&rgb, &idx) in &exact {
                colors[idx as usize] = rgb;
            }
            let n_col = exact.len();
            let lut = build_rgb555_lut(&colors[..n_col]);
            return Self { colors, lut, exact_map: Some(exact) };
        }

        if hist.is_empty() {
            return Self { colors, lut: vec![0u8; 32 * 32 * 32], exact_map: None };
        }

        // Median-cut over 5-bit quantized color buckets weighted by pixel frequency.
        #[derive(Clone, Copy)]
        struct Bin {
            r: u8,
            g: u8,
            b: u8,
            count: u64,
        }
        let mut bins: Vec<Bin> = hist
            .into_values()
            .map(|(sr, sg, sb, c)| Bin {
                r: (sr / c).min(255) as u8,
                g: (sg / c).min(255) as u8,
                b: (sb / c).min(255) as u8,
                count: c,
            })
            .collect();

        let mut boxes: Vec<(usize, usize)> = vec![(0, bins.len())];
        while boxes.len() < 255 {
            let mut best_i = None;
            let mut best_score = 0u64;
            let mut best_axis = 0usize;
            for (bi, &(lo, hi)) in boxes.iter().enumerate() {
                if hi - lo <= 1 {
                    continue;
                }
                let (mut r0, mut r1) = (255u8, 0u8);
                let (mut g0, mut g1) = (255u8, 0u8);
                let (mut b0, mut b1) = (255u8, 0u8);
                let mut weight = 0u64;
                for bin in &bins[lo..hi] {
                    r0 = r0.min(bin.r);
                    r1 = r1.max(bin.r);
                    g0 = g0.min(bin.g);
                    g1 = g1.max(bin.g);
                    b0 = b0.min(bin.b);
                    b1 = b1.max(bin.b);
                    weight += bin.count;
                }
                let dr = u64::from(r1 - r0) * 3;
                let dg = u64::from(g1 - g0) * 6;
                let db = u64::from(b1 - b0) * 2;
                let (axis, range) = if dg >= dr && dg >= db {
                    (1, dg)
                } else if dr >= db {
                    (0, dr)
                } else {
                    (2, db)
                };
                if range == 0 {
                    continue;
                }
                let score = range * (weight.isqrt().max(1));
                if score > best_score {
                    best_score = score;
                    best_i = Some(bi);
                    best_axis = axis;
                }
            }
            let Some(bi) = best_i else { break };
            let (lo, hi) = boxes[bi];
            bins[lo..hi].sort_unstable_by_key(|b| match best_axis {
                0 => b.r,
                1 => b.g,
                _ => b.b,
            });
            let total_w: u64 = bins[lo..hi].iter().map(|b| b.count).sum();
            let half = total_w / 2;
            let mut acc = 0u64;
            let mut split = lo + 1;
            for idx in lo..hi - 1 {
                acc += bins[idx].count;
                split = idx + 1;
                if acc >= half {
                    break;
                }
            }
            boxes[bi] = (lo, split);
            boxes.push((split, hi));
        }

        let n_col = boxes.len().min(255);
        for (ci, &(lo, hi)) in boxes[..n_col].iter().enumerate() {
            let (mut sr, mut sg, mut sb, mut w) = (0u64, 0u64, 0u64, 0u64);
            for bin in &bins[lo..hi] {
                sr += u64::from(bin.r) * bin.count;
                sg += u64::from(bin.g) * bin.count;
                sb += u64::from(bin.b) * bin.count;
                w += bin.count;
            }
            if w > 0 {
                colors[ci] = [(sr / w) as u8, (sg / w) as u8, (sb / w) as u8];
            }
        }
        let lut = build_rgb555_lut(&colors[..n_col]);
        Self { colors, lut, exact_map: None }
    }

    /// Quantizes an `ImageF32` frame directly into 1-byte palette indices (`255` = transparent).
    pub fn quantize_f32(&self, frame: &ImageF32) -> Vec<u8> {
        let n = (frame.width as usize) * (frame.height as usize);
        let mut out = vec![TRANS_IDX; n];
        let lut = &self.lut;
        if let Some(ref exact) = self.exact_map {
            for (dst, px) in out.iter_mut().zip(frame.data.chunks_exact(4)) {
                if px[3] >= 0.5 {
                    let r = (px[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    let g = (px[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    let b = (px[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    *dst = exact.get(&[r, g, b]).copied().unwrap_or_else(|| {
                        lut[(((r as usize) >> 3) << 10) | (((g as usize) >> 3) << 5) | ((b as usize) >> 3)]
                    });
                }
            }
        } else {
            for (dst, px) in out.iter_mut().zip(frame.data.chunks_exact(4)) {
                if px[3] >= 0.5 {
                    let r = ((px[0].clamp(0.0, 1.0) * 31.0 + 0.5) as usize).min(31);
                    let g = ((px[1].clamp(0.0, 1.0) * 31.0 + 0.5) as usize).min(31);
                    let b = ((px[2].clamp(0.0, 1.0) * 31.0 + 0.5) as usize).min(31);
                    *dst = lut[(r << 10) | (g << 5) | b];
                }
            }
        }
        out
    }
}

fn build_rgb555_lut(palette: &[[u8; 3]]) -> Vec<u8> {
    let mut lut = vec![0u8; 32 * 32 * 32];
    if palette.is_empty() {
        return lut;
    }
    lut.par_chunks_exact_mut(32 * 32).enumerate().for_each(|(r5, slice)| {
        let r = ((r5 << 3) | (r5 >> 2)) as i32;
        for g5 in 0..32 {
            let g = ((g5 << 3) | (g5 >> 2)) as i32;
            let row = &mut slice[g5 * 32..(g5 + 1) * 32];
            for (b5, slot) in row.iter_mut().enumerate() {
                let b = ((b5 << 3) | (b5 >> 2)) as i32;
                let mut best_i = 0u8;
                let mut best_d = i32::MAX;
                for (pi, c) in palette.iter().enumerate() {
                    let dr = r - i32::from(c[0]);
                    let dg = g - i32::from(c[1]);
                    let db = b - i32::from(c[2]);
                    let d = dr * dr * 3 + dg * dg * 6 + db * db * 2;
                    if d < best_d {
                        best_d = d;
                        best_i = pi as u8;
                    }
                }
                *slot = best_i;
            }
        }
    });
    lut
}

fn lzw_compress_gif(indices: &[u8]) -> Vec<u8> {
    const MIN_CODE_SIZE: u8 = 8;
    const CLEAR: u16 = 256;
    const EOI: u16 = 257;
    const MAX_CODE: u16 = 4096;
    const HASH_SIZE: usize = 8192;
    const HASH_MASK: usize = HASH_SIZE - 1;

    let mut out = Vec::with_capacity(indices.len() / 2 + 64);
    out.push(MIN_CODE_SIZE);

    let mut sub = [0u8; 255];
    let mut sub_len = 0usize;
    let mut bit_buf: u64 = 0;
    let mut bit_cnt: u32 = 0;

    let mut push_code = |code: u16, code_size: u32, out: &mut Vec<u8>| {
        bit_buf |= u64::from(code) << bit_cnt;
        bit_cnt += code_size;
        while bit_cnt >= 8 {
            sub[sub_len] = (bit_buf & 0xff) as u8;
            sub_len += 1;
            bit_buf >>= 8;
            bit_cnt -= 8;
            if sub_len == 255 {
                out.push(255);
                out.extend_from_slice(&sub);
                sub_len = 0;
            }
        }
    };

    // O(1)-clear open-addressed hash table keyed by (prefix << 8 | byte) with generation tag.
    let mut ht_key = vec![0u32; HASH_SIZE];
    let mut ht_val = vec![0u16; HASH_SIZE];
    let mut ht_gen = vec![0u16; HASH_SIZE];
    let mut cur_gen: u16 = 1;

    let mut code_size: u32 = 9;
    let mut next_code: u16 = 258;
    push_code(CLEAR, code_size, &mut out);

    if let Some(&first) = indices.first() {
        let mut prefix = u16::from(first);
        for &byte in &indices[1..] {
            let combined = (u32::from(prefix) << 8) | u32::from(byte);
            let mut h = ((combined.wrapping_mul(2654435761)) >> 19) as usize & HASH_MASK;
            let mut found = None;
            loop {
                if ht_gen[h] != cur_gen {
                    break;
                }
                if ht_key[h] == combined {
                    found = Some(ht_val[h]);
                    break;
                }
                h = (h + 1) & HASH_MASK;
            }
            if let Some(code) = found {
                prefix = code;
            } else {
                push_code(prefix, code_size, &mut out);
                if next_code < MAX_CODE {
                    ht_gen[h] = cur_gen;
                    ht_key[h] = combined;
                    ht_val[h] = next_code;
                    if next_code == (1u16 << code_size) && code_size < 12 {
                        code_size += 1;
                    }
                    next_code += 1;
                } else {
                    push_code(CLEAR, code_size, &mut out);
                    cur_gen = cur_gen.wrapping_add(1);
                    if cur_gen == 0 {
                        ht_gen.fill(0);
                        cur_gen = 1;
                    }
                    code_size = 9;
                    next_code = 258;
                }
                prefix = u16::from(byte);
            }
        }
        push_code(prefix, code_size, &mut out);
    }

    push_code(EOI, code_size, &mut out);
    if bit_cnt > 0 {
        sub[sub_len] = (bit_buf & 0xff) as u8;
        sub_len += 1;
    }
    if sub_len > 0 {
        out.push(sub_len as u8);
        out.extend_from_slice(&sub[..sub_len]);
    }
    out.push(0); // block terminator
    out
}

/// Encodes already-quantized 1-byte/px frames (`255` = transparent) into a dirty-rect delta GIF89a.
pub fn encode_gif_indexed(
    width: u32,
    height: u32,
    palette: &GifPalette,
    indexed: &[Vec<u8>],
    options: &GifOptions,
) -> Result<Vec<u8>, String> {
    if indexed.is_empty() || width == 0 || height == 0 {
        return Err("Cannot encode empty animated GIF".to_string());
    }
    let w = width as usize;
    let h = height as usize;
    let fps = if options.fps.is_finite() && options.fps > 0.0 { options.fps } else { 15.0 };
    let base_delay_cs = (100.0 / fps).round().clamp(1.0, 65535.0) as u32;

    struct PendingFrame {
        left: u16,
        top: u16,
        fw: u16,
        fh: u16,
        delay_cs: u32,
        disposal: u8,
        pixels: Vec<u8>,
    }

    let mut pending: Vec<PendingFrame> = Vec::with_capacity(indexed.len());
    pending.push(PendingFrame {
        left: 0,
        top: 0,
        fw: width.min(u16::MAX as u32) as u16,
        fh: height.min(u16::MAX as u32) as u16,
        delay_cs: base_delay_cs,
        disposal: 1,
        pixels: indexed[0].clone(),
    });

    for i in 1..indexed.len() {
        let prev = &indexed[i - 1];
        let curr = &indexed[i];
        let mut x0 = w;
        let mut y0 = h;
        let mut x1 = 0usize;
        let mut y1 = 0usize;
        let mut cleared_to_trans = false;

        for y in 0..h {
            let row_off = y * w;
            let pr = &prev[row_off..row_off + w];
            let cr = &curr[row_off..row_off + w];
            if pr == cr {
                continue;
            }
            if y < y0 {
                y0 = y;
            }
            y1 = y + 1;
            for x in 0..w {
                if pr[x] != cr[x] {
                    if x < x0 {
                        x0 = x;
                    }
                    if x + 1 > x1 {
                        x1 = x + 1;
                    }
                    if pr[x] != TRANS_IDX && cr[x] == TRANS_IDX {
                        cleared_to_trans = true;
                    }
                }
            }
        }

        if x1 == 0 || y1 == 0 {
            // Identical frame: emit a 1x1 transparent delta frame (~22 bytes) so frame count stays exact.
            pending.push(PendingFrame {
                left: 0,
                top: 0,
                fw: 1,
                fh: 1,
                delay_cs: base_delay_cs,
                disposal: 1,
                pixels: vec![TRANS_IDX],
            });
            continue;
        }

        if cleared_to_trans {
            let full_w = width.min(u16::MAX as u32) as u16;
            let full_h = height.min(u16::MAX as u32) as u16;
            if let Some(last) = pending.last_mut() {
                // Disposal 2 only clears `last`'s own rectangle; promote `last` to full canvas
                // so pixels outside a prior delta/1x1-hold rect cannot ghost onto the cleared frame.
                if last.left != 0 || last.top != 0 || last.fw != full_w || last.fh != full_h {
                    last.left = 0;
                    last.top = 0;
                    last.fw = full_w;
                    last.fh = full_h;
                    last.pixels = prev.clone();
                }
                last.disposal = 2;
            }
            pending.push(PendingFrame {
                left: 0,
                top: 0,
                fw: full_w,
                fh: full_h,
                delay_cs: base_delay_cs,
                disposal: 1,
                pixels: curr.clone(),
            });
        } else {
            let dw = x1 - x0;
            let dh = y1 - y0;
            let mut sub_px = Vec::with_capacity(dw * dh);
            for y in y0..y1 {
                let row_off = y * w;
                let pr = &prev[row_off + x0..row_off + x1];
                let cr = &curr[row_off + x0..row_off + x1];
                for (&p, &c) in pr.iter().zip(cr) {
                    sub_px.push(if p == c { TRANS_IDX } else { c });
                }
            }
            pending.push(PendingFrame {
                left: x0 as u16,
                top: y0 as u16,
                fw: dw as u16,
                fh: dh as u16,
                delay_cs: base_delay_cs,
                disposal: 1,
                pixels: sub_px,
            });
        }
    }

    let compressed: Vec<Vec<u8>> = pending.par_iter().map(|f| lzw_compress_gif(&f.pixels)).collect();

    let est_size: usize = 800 + compressed.iter().map(|c| c.len() + 24).sum::<usize>();
    let mut out = Vec::with_capacity(est_size);
    // Header + Logical Screen Descriptor
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&(width.min(u16::MAX as u32) as u16).to_le_bytes());
    out.extend_from_slice(&(height.min(u16::MAX as u32) as u16).to_le_bytes());
    out.push(0xF7); // GCT present, 8-bit color resolution, 256 entries
    out.push(TRANS_IDX); // background color index
    out.push(0); // pixel aspect ratio
    // Global Color Table (256 * 3 bytes)
    for rgb in &palette.colors {
        out.extend_from_slice(rgb);
    }
    // Netscape 2.0 Application Extension (looping)
    let loops = match options.repeat_count {
        None => Some(0u16),
        Some(0) => None,
        Some(n) => Some(n),
    };
    if let Some(loop_cnt) = loops {
        out.extend_from_slice(&[0x21, 0xFF, 0x0B]);
        out.extend_from_slice(b"NETSCAPE2.0");
        out.extend_from_slice(&[0x03, 0x01]);
        out.extend_from_slice(&loop_cnt.to_le_bytes());
        out.push(0x00);
    }

    for (pf, lzw) in pending.iter().zip(&compressed) {
        // Graphic Control Extension
        let packed = ((pf.disposal & 0x07) << 2) | 0x01; // transparent color flag = 1
        out.extend_from_slice(&[0x21, 0xF9, 0x04, packed]);
        out.extend_from_slice(&(pf.delay_cs.min(65535) as u16).to_le_bytes());
        out.push(TRANS_IDX);
        out.push(0x00);
        // Image Descriptor
        out.push(0x2C);
        out.extend_from_slice(&pf.left.to_le_bytes());
        out.extend_from_slice(&pf.top.to_le_bytes());
        out.extend_from_slice(&pf.fw.to_le_bytes());
        out.extend_from_slice(&pf.fh.to_le_bytes());
        out.push(0x00); // no local color table, not interlaced
        out.extend_from_slice(lzw);
    }

    out.push(0x3B); // GIF trailer
    Ok(out)
}

/// Encodes a sequence of `ImageF32` frames to an animated GIF89a byte buffer.
///
/// Preserves binary transparency (pixels with alpha < 0.5 become transparent), per-frame
/// delay from `options.fps`, dirty-rect delta compression, and the Netscape 2.0 loop extension.
pub fn encode_gif(frames: &[ImageF32], options: &GifOptions) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("Cannot encode animated GIF with zero frames".to_string());
    }
    let w = frames[0].width;
    let h = frames[0].height;
    for (idx, f) in frames.iter().enumerate() {
        if f.is_empty() {
            return Err(format!("GIF frame {idx} has zero dimensions"));
        }
    }
    // Sample up to 12 evenly spaced frames to construct the global palette.
    let n = frames.len();
    let sample_step = (n / 12).max(1);
    let sample_rgba: Vec<Vec<u8>> = (0..n)
        .step_by(sample_step)
        .collect::<Vec<_>>()
        .par_iter()
        .map(|&i| frames[i].to_rgba8())
        .collect();
    let refs: Vec<&[u8]> = sample_rgba.iter().map(|v| v.as_slice()).collect();
    let palette = GifPalette::from_rgba_samples(&refs);
    let indexed: Vec<Vec<u8>> = frames.par_iter().map(|f| palette.quantize_f32(f)).collect();
    encode_gif_indexed(w, h, &palette, &indexed, options)
}

/// Decodes an animated GIF byte buffer into `(frames, frame_delays_ms)`.
pub fn decode_gif(bytes: &[u8]) -> Result<(Vec<ImageF32>, Vec<u32>), String> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|e| format!("GIF decode error: {e}"))?;
    let raw_frames = decoder.into_frames().collect_frames().map_err(|e| format!("GIF frame decode error: {e}"))?;
    let mut images = Vec::with_capacity(raw_frames.len());
    let mut delays = Vec::with_capacity(raw_frames.len());
    for f in raw_frames {
        let (num, den) = f.delay().numer_denom_ms();
        let ms = if den == 0 { 100 } else { num / den };
        let rgba = f.into_buffer();
        let w = rgba.width();
        let h = rgba.height();
        images.push(ImageF32::from_rgba8(w, h, rgba.as_raw()));
        delays.push(ms);
    }
    Ok((images, delays))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_gif_roundtrip_with_transparency() {
        let mut f0 = ImageF32::filled(16, 16, [1.0, 0.0, 0.0, 1.0]);
        f0.set_pixel(0, 0, [0.0, 0.0, 0.0, 0.0]);
        let f1 = ImageF32::filled(16, 16, [0.0, 0.0, 1.0, 1.0]);
        let bytes = encode_gif(&[f0, f1], &GifOptions { fps: 10.0, repeat_count: None, speed: 10 }).unwrap();
        assert!(bytes.starts_with(b"GIF89a"));
        let (decoded, delays) = decode_gif(&bytes).unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(delays.len(), 2);
        assert_eq!(decoded[0].width, 16);
        assert!(decoded[0].get_pixel(8, 8)[0] > 0.8);
        assert!(decoded[1].get_pixel(8, 8)[2] > 0.8);
    }

    #[test]
    fn animated_gif_delta_and_duplicate_merge_roundtrip() {
        let f0 = ImageF32::filled(64, 48, [0.1, 0.2, 0.8, 1.0]);
        let f1 = f0.clone();
        let mut f2 = f0.clone();
        for y in 10..20 {
            for x in 12..28 {
                f2.set_pixel(x, y, [0.95, 0.3, 0.1, 1.0]);
            }
        }
        let bytes = encode_gif(&[f0, f1, f2], &GifOptions { fps: 10.0, repeat_count: None, speed: 10 }).unwrap();
        let (decoded, delays) = decode_gif(&bytes).unwrap();
        assert_eq!(decoded.len(), 3); // frame count preserved with 1x1 transparent hold delta
        assert_eq!(delays, vec![100, 100, 100]);
        assert!(bytes.len() < 1500, "expected compact delta GIF, got {} bytes", bytes.len());
        assert!(decoded[1].get_pixel(16, 14)[2] > 0.7);
        assert!(decoded[2].get_pixel(16, 14)[0] > 0.85);
        assert!(decoded[2].get_pixel(2, 2)[2] > 0.7);
    }

    #[test]
    fn transparent_gif_no_ghost_after_hold_and_small_delta() {
        // Case 1: opaque -> identical hold (1x1) -> fully transparent
        let opaque = ImageF32::filled(32, 24, [0.9, 0.2, 0.1, 1.0]);
        let hold = opaque.clone();
        let clear = ImageF32::new(32, 24);
        let bytes = encode_gif(&[opaque.clone(), hold, clear.clone()], &GifOptions { fps: 10.0, repeat_count: None, speed: 10 }).unwrap();
        let (dec, _) = decode_gif(&bytes).unwrap();
        assert_eq!(dec.len(), 3);
        assert!(dec[0].get_pixel(16, 12)[3] > 0.5);
        assert!(dec[1].get_pixel(16, 12)[3] > 0.5);
        assert!(dec[2].get_pixel(16, 12)[3] < 0.1, "ghost pixel left after hold->clear");
        assert!(dec[2].get_pixel(0, 0)[3] < 0.1, "ghost pixel at origin after hold->clear");

        // Case 2: opaque -> small 2x2 delta -> fully transparent
        let mut small_delta = opaque.clone();
        small_delta.set_pixel(10, 10, [0.1, 0.8, 0.2, 1.0]);
        small_delta.set_pixel(11, 10, [0.1, 0.8, 0.2, 1.0]);
        let bytes2 = encode_gif(&[opaque, small_delta, clear], &GifOptions { fps: 10.0, repeat_count: None, speed: 10 }).unwrap();
        let (dec2, _) = decode_gif(&bytes2).unwrap();
        assert_eq!(dec2.len(), 3);
        assert!(dec2[2].get_pixel(2, 2)[3] < 0.1, "ghost pixel outside small delta rect");
        assert!(dec2[2].get_pixel(10, 10)[3] < 0.1, "ghost pixel inside small delta rect");
    }
}
