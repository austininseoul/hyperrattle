//! Pure-Rust OpenEXR 2.0 scanline writer and reader.
//!
//! Implements the OpenEXR 2.0 single-part scanline specification directly without C/C++ bindings:
//! - Valid magic (`0x76 0x2f 0x31 0x01`), version 2 flags, standard header attributes
//!   (`channels`, `compression`, `dataWindow`, `displayWindow`, `lineOrder`,
//!   `pixelAspectRatio`, `screenWindowCenter`, `screenWindowWidth`, `chromaticities`).
//! - IEEE-754 binary16 (`f16`) half-float and 32-bit `f32` / `u32` channel encoding.
//! - Compression modes: `None`, `Rle`, `Zips` (1-line zlib), `Zip` (16-line zlib) with
//!   OpenEXR byte reordering and delta prediction.
//! - Multi-channel `RenderFrame` support: `R`, `G`, `B`, `A`, optional `Z` depth,
//!   `CryptoObject` IDs, `N.X`/`N.Y`/`N.Z` normals, and arbitrary named float AOV channels.
//! - Preserves full unclamped HDR values (`> 1.0` and `< 0.0`) losslessly across round-trips.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use rayon::prelude::*;

use crate::model::{ColorSpace, ImageF32, RenderFrame};

/// OpenEXR 2.0 magic bytes (`0x76, 0x2f, 0x31, 0x01`, i.e. 20000630 LE).
pub const EXR_MAGIC: [u8; 4] = [0x76, 0x2f, 0x31, 0x01];

/// Supported OpenEXR scanline compression methods.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExrCompression {
    None = 0,
    Rle = 1,
    Zips = 2,
    #[default]
    Zip = 3,
}

impl ExrCompression {
    pub fn from_u8(v: u8) -> Result<Self, String> {
        match v {
            0 => Ok(Self::None),
            1 => Ok(Self::Rle),
            2 => Ok(Self::Zips),
            3 => Ok(Self::Zip),
            other => Err(format!("Unsupported OpenEXR compression mode: {other}")),
        }
    }

    pub const fn lines_per_block(self) -> usize {
        match self {
            Self::None | Self::Rle | Self::Zips => 1,
            Self::Zip => 16,
        }
    }
}

/// OpenEXR channel sample type (`pixelType` in `chlist`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExrPixelType {
    Uint = 0,
    Half = 1,
    #[default]
    Float = 2,
}

impl ExrPixelType {
    pub fn from_i32(v: i32) -> Result<Self, String> {
        match v {
            0 => Ok(Self::Uint),
            1 => Ok(Self::Half),
            2 => Ok(Self::Float),
            other => Err(format!("Unsupported OpenEXR pixel type: {other}")),
        }
    }

    pub const fn byte_size(self) -> usize {
        match self {
            Self::Half => 2,
            Self::Uint | Self::Float => 4,
        }
    }
}

/// CIE xy chromaticity coordinates for primaries and white point (`chromaticities` attribute).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExrChromaticities {
    pub red: [f32; 2],
    pub green: [f32; 2],
    pub blue: [f32; 2],
    pub white: [f32; 2],
}

impl Default for ExrChromaticities {
    fn default() -> Self {
        Self::REC709_SRGB
    }
}

impl ExrChromaticities {
    /// Rec.709 / sRGB primaries with D65 white point.
    pub const REC709_SRGB: Self = Self {
        red: [0.64, 0.33],
        green: [0.30, 0.60],
        blue: [0.15, 0.06],
        white: [0.3127, 0.3290],
    };

    /// ACEScg (AP1) primaries with ACES D60 white point.
    pub const ACES_AP1: Self = Self {
        red: [0.713, 0.293],
        green: [0.165, 0.830],
        blue: [0.128, 0.044],
        white: [0.32168, 0.33767],
    };

    /// ACES2065-1 (AP0) primaries with ACES D60 white point.
    pub const ACES_AP0: Self = Self {
        red: [0.7347, 0.2653],
        green: [0.0000, 1.0000],
        blue: [0.0001, -0.0770],
        white: [0.32168, 0.33767],
    };

    pub fn for_color_space(cs: ColorSpace) -> Self {
        match cs {
            ColorSpace::AcesCg => Self::ACES_AP1,
            ColorSpace::Srgb | ColorSpace::Linear | ColorSpace::Rec709 => Self::REC709_SRGB,
        }
    }

    pub fn is_aces_ap1(&self) -> bool {
        (self.red[0] - 0.713).abs() < 0.01 && (self.green[1] - 0.830).abs() < 0.01
    }

    pub fn is_aces_ap0(&self) -> bool {
        (self.red[0] - 0.7347).abs() < 0.01 && (self.green[1] - 1.0).abs() < 0.01
    }
}

/// Descriptor for one channel in an OpenEXR `chlist`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExrChannelDesc {
    pub name: String,
    pub pixel_type: ExrPixelType,
    pub p_linear: u8,
    pub x_sampling: i32,
    pub y_sampling: i32,
}

/// Writer configuration for OpenEXR export.
#[derive(Clone, Debug, PartialEq)]
pub struct ExrWriteOptions {
    pub compression: ExrCompression,
    pub pixel_type: ExrPixelType,
    pub chromaticities: ExrChromaticities,
    pub pixel_aspect_ratio: f32,
    pub include_alpha: bool,
}

impl Default for ExrWriteOptions {
    fn default() -> Self {
        Self {
            compression: ExrCompression::Zip,
            pixel_type: ExrPixelType::Float,
            chromaticities: ExrChromaticities::REC709_SRGB,
            pixel_aspect_ratio: 1.0,
            include_alpha: true,
        }
    }
}

/// Parsed OpenEXR header metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct ExrHeader {
    pub width: u32,
    pub height: u32,
    pub data_window: [i32; 4],
    pub display_window: [i32; 4],
    pub compression: ExrCompression,
    pub line_order: u8,
    pub pixel_aspect_ratio: f32,
    pub screen_window_center: [f32; 2],
    pub screen_window_width: f32,
    pub chromaticities: Option<ExrChromaticities>,
    pub channels: Vec<ExrChannelDesc>,
}

/// Decoded OpenEXR file with header and multi-channel `RenderFrame`.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedExr {
    pub header: ExrHeader,
    pub frame: RenderFrame,
}

// ---------------------------------------------------------------------------
// IEEE-754 binary16 (f16) <-> f32 exact pure-Rust conversion
// ---------------------------------------------------------------------------

/// Converts a 32-bit IEEE-754 float to a 16-bit IEEE-754 half-float (round-to-nearest-even).
pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;

    if exp == 0xff {
        // Infinity or NaN
        if mant == 0 {
            return sign | 0x7c00;
        }
        let nan_mant = ((mant >> 13) as u16).max(1);
        return sign | 0x7c00 | nan_mant;
    }

    let half_exp = exp - 127 + 15;
    if half_exp >= 31 {
        // Overflow to infinity
        return sign | 0x7c00;
    }
    if half_exp <= 0 {
        // Subnormal or underflow to zero
        if half_exp < -10 {
            return sign;
        }
        let m = mant | 0x0080_0000;
        let shift = (14 - half_exp) as u32;
        let half_mant = m >> shift;
        let rem = m & ((1u32 << shift) - 1);
        let halfway = 1u32 << (shift - 1);
        let rounded = if rem > halfway || (rem == halfway && (half_mant & 1) != 0) {
            half_mant + 1
        } else {
            half_mant
        };
        return sign | (rounded as u16);
    }

    // Normal number with round-to-nearest-even
    let round_bit = 0x0000_1000u32;
    let sticky = mant & 0x0000_0fff;
    let lsb = (mant >> 13) & 1;
    let mut half_mant = mant >> 13;
    if (mant & round_bit) != 0 && (sticky != 0 || lsb != 0) {
        half_mant += 1;
        if half_mant == 0x0400 {
            // Mantissa overflow increments exponent
            let new_exp = half_exp + 1;
            if new_exp >= 31 {
                return sign | 0x7c00;
            }
            return sign | ((new_exp as u16) << 10);
        }
    }
    sign | ((half_exp as u16) << 10) | (half_mant as u16)
}

/// Converts a 16-bit IEEE-754 half-float to a 32-bit IEEE-754 float.
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1f) as u32;
    let mant = (bits & 0x03ff) as u32;

    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        // Normalize subnormal
        let mut m = mant;
        let mut e: i32 = -14;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03ff;
        let f_exp = ((e + 127) as u32) << 23;
        let f_mant = m << 13;
        return f32::from_bits(sign | f_exp | f_mant);
    }
    if exp == 31 {
        if mant == 0 {
            return f32::from_bits(sign | 0x7f80_0000);
        }
        return f32::from_bits(sign | 0x7fc0_0000 | (mant << 13));
    }

    let f_exp = (exp + 112) << 23;
    let f_mant = mant << 13;
    f32::from_bits(sign | f_exp | f_mant)
}

// ---------------------------------------------------------------------------
// OpenEXR Byte Reordering, Delta Predictor, and RLE / Zlib Compression
// ---------------------------------------------------------------------------

fn exr_reorder_and_predict(src: &[u8]) -> Vec<u8> {
    let n = src.len();
    let mut out = vec![0u8; n];
    let half = n.div_ceil(2);
    {
        let (lo, hi) = out.split_at_mut(half);
        let pairs = n / 2;
        for p in 0..pairs {
            lo[p] = src[p * 2];
            hi[p] = src[p * 2 + 1];
        }
        if (n & 1) != 0 {
            lo[pairs] = src[n - 1];
        }
    }
    // Delta predictor (in-place from back to front)
    for i in (1..n).rev() {
        out[i] = out[i].wrapping_sub(out[i - 1]).wrapping_add(128);
    }
    out
}

fn exr_unpredict_and_unreorder(src: &[u8]) -> Vec<u8> {
    let n = src.len();
    let mut buf = src.to_vec();
    for i in 1..n {
        let d = (buf[i - 1] as i32) + (buf[i] as i32) - 128;
        buf[i] = (d & 0xff) as u8;
    }
    let mut out = vec![0u8; n];
    let half = n.div_ceil(2);
    for i in 0..n {
        if i % 2 == 0 {
            out[i] = buf[i / 2];
        } else {
            out[i] = buf[half + i / 2];
        }
    }
    out
}

fn exr_rle_compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let n = data.len();
    let mut i = 0usize;
    while i < n {
        // Check for a run of >= 3 identical bytes
        let mut run = 1usize;
        while i + run < n && run < 128 && data[i + run] == data[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((run - 1) as u8); // signed >= 0 -> repeat (count + 1) times
            out.push(data[i]);
            i += run;
        } else {
            let lit_start = i;
            i += 1;
            while i < n && (i - lit_start) < 127 {
                if i + 2 < n && data[i] == data[i + 1] && data[i] == data[i + 2] {
                    break;
                }
                i += 1;
            }
            let lit_len = i - lit_start;
            out.push((-(lit_len as i8)) as u8); // signed < 0 -> literal run of -header bytes
            out.extend_from_slice(&data[lit_start..i]);
        }
    }
    out
}

fn exr_rle_decompress(src: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0usize;
    while i < src.len() {
        let count = src[i] as i8;
        i += 1;
        if count < 0 {
            let lit = (count as i16).unsigned_abs() as usize;
            let Some(end) = i.checked_add(lit) else {
                return Err("OpenEXR RLE literal offset overflow".to_string());
            };
            if end > src.len() {
                return Err("Truncated OpenEXR RLE literal run".to_string());
            }
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else {
            let run = (count as usize) + 1;
            if i >= src.len() {
                return Err("Truncated OpenEXR RLE repeat run".to_string());
            }
            let val = src[i];
            i += 1;
            let Some(new_len) = out.len().checked_add(run) else {
                return Err("OpenEXR RLE output length overflow".to_string());
            };
            if new_len > expected_len {
                return Err("OpenEXR RLE output exceeded scanline block size".to_string());
            }
            out.resize(new_len, val);
        }
        if out.len() > expected_len {
            return Err("OpenEXR RLE output exceeded scanline block size".to_string());
        }
    }
    if out.len() != expected_len {
        return Err(format!("OpenEXR RLE size mismatch: got {}, expected {expected_len}", out.len()));
    }
    Ok(out)
}

fn compress_block(raw: &[u8], comp: ExrCompression) -> Result<Vec<u8>, String> {
    match comp {
        ExrCompression::None => Ok(raw.to_vec()),
        ExrCompression::Rle => {
            let pre = exr_reorder_and_predict(raw);
            let rle = exr_rle_compress(&pre);
            // OpenEXR stores raw uncompressed data if compressed size >= raw size.
            if rle.len() >= raw.len() { Ok(raw.to_vec()) } else { Ok(rle) }
        }
        ExrCompression::Zips | ExrCompression::Zip => {
            let pre = exr_reorder_and_predict(raw);
            let mut enc = ZlibEncoder::new(Vec::with_capacity(pre.len() / 2), Compression::fast());
            enc.write_all(&pre).map_err(|e| format!("EXR zlib write error: {e}"))?;
            let compressed = enc.finish().map_err(|e| format!("EXR zlib finish error: {e}"))?;
            if compressed.len() >= raw.len() { Ok(raw.to_vec()) } else { Ok(compressed) }
        }
    }
}

fn decompress_block(packed: &[u8], expected_len: usize, comp: ExrCompression) -> Result<Vec<u8>, String> {
    if packed.len() == expected_len {
        // OpenEXR convention: if packed_size == raw_size, block was stored uncompressed.
        return Ok(packed.to_vec());
    }
    match comp {
        ExrCompression::None => Err(format!("OpenEXR uncompressed block size mismatch: {} vs {expected_len}", packed.len())),
        ExrCompression::Rle => {
            let rle = exr_rle_decompress(packed, expected_len)?;
            Ok(exr_unpredict_and_unreorder(&rle))
        }
        ExrCompression::Zips | ExrCompression::Zip => {
            let mut dec = ZlibDecoder::new(packed).take((expected_len as u64).saturating_add(1));
            let mut pre = Vec::with_capacity(expected_len.min(16 * 1024 * 1024));
            dec.read_to_end(&mut pre).map_err(|e| format!("OpenEXR zlib decode error: {e}"))?;
            if pre.len() != expected_len {
                return Err(format!("OpenEXR zlib decompressed size mismatch: {} vs {expected_len}", pre.len()));
            }
            Ok(exr_unpredict_and_unreorder(&pre))
        }
    }
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

enum ChannelData<'a> {
    RgbaChannel { image: &'a ImageF32, comp_idx: usize, pixel_type: ExrPixelType },
    FloatSlice { data: &'a [f32], pixel_type: ExrPixelType },
    UintSlice { data: &'a [u32] },
    NormalComponent { data: &'a [[f32; 3]], comp_idx: usize },
}

struct WriteChannel<'a> {
    desc: ExrChannelDesc,
    source: ChannelData<'a>,
}

/// Encodes an `ImageF32` (RGBA) to OpenEXR 2.0 bytes with the given options.
pub fn write_exr_image(image: &ImageF32, options: &ExrWriteOptions) -> Result<Vec<u8>, String> {
    let w = image.width;
    let h = image.height;
    if w == 0 || h == 0 {
        return Err("Cannot write OpenEXR with zero width or height".to_string());
    }
    let pixel_count = (w as usize) * (h as usize);
    if image.data.len() < pixel_count * 4 {
        return Err("OpenEXR color buffer shorter than width * height * 4".to_string());
    }
    let color_pt = match options.pixel_type {
        ExrPixelType::Half => ExrPixelType::Half,
        _ => ExrPixelType::Float,
    };
    let mut channels: Vec<WriteChannel<'_>> = Vec::with_capacity(4);
    for (name, idx) in [("R", 0), ("G", 1), ("B", 2)] {
        channels.push(WriteChannel {
            desc: ExrChannelDesc { name: name.to_string(), pixel_type: color_pt, p_linear: 0, x_sampling: 1, y_sampling: 1 },
            source: ChannelData::RgbaChannel { image, comp_idx: idx, pixel_type: color_pt },
        });
    }
    if options.include_alpha {
        channels.push(WriteChannel {
            desc: ExrChannelDesc { name: "A".to_string(), pixel_type: color_pt, p_linear: 0, x_sampling: 1, y_sampling: 1 },
            source: ChannelData::RgbaChannel { image, comp_idx: 3, pixel_type: color_pt },
        });
    }
    write_exr_channels(w, h, channels, options)
}

/// Encodes a multi-channel `RenderFrame` (`R, G, B, A`, optional `Z`, `CryptoObject`, `N.X/Y/Z`,
/// and any `extra_channels`) to OpenEXR 2.0 bytes.
pub fn write_exr_frame(frame: &RenderFrame, options: &ExrWriteOptions) -> Result<Vec<u8>, String> {
    let w = frame.width();
    let h = frame.height();
    if w == 0 || h == 0 {
        return Err("Cannot write OpenEXR with zero width or height".to_string());
    }
    let pixel_count = (w as usize) * (h as usize);
    if frame.color.data.len() < pixel_count * 4 {
        return Err("OpenEXR color buffer shorter than width * height * 4".to_string());
    }

    let color_pt = match options.pixel_type {
        ExrPixelType::Half => ExrPixelType::Half,
        _ => ExrPixelType::Float,
    };

    let mut channels: Vec<WriteChannel<'_>> = Vec::new();
    let mut push_rgba = |name: &str, idx: usize| {
        channels.push(WriteChannel {
            desc: ExrChannelDesc { name: name.to_string(), pixel_type: color_pt, p_linear: 0, x_sampling: 1, y_sampling: 1 },
            source: ChannelData::RgbaChannel { image: &frame.color, comp_idx: idx, pixel_type: color_pt },
        });
    };
    push_rgba("R", 0);
    push_rgba("G", 1);
    push_rgba("B", 2);
    if options.include_alpha {
        push_rgba("A", 3);
    }

    if let Some(ref depth) = frame.depth
        && depth.len() >= pixel_count
    {
        channels.push(WriteChannel {
            desc: ExrChannelDesc { name: "Z".to_string(), pixel_type: ExrPixelType::Float, p_linear: 0, x_sampling: 1, y_sampling: 1 },
            source: ChannelData::FloatSlice { data: depth, pixel_type: ExrPixelType::Float },
        });
    }

    if let Some(ref ids) = frame.object_ids
        && ids.len() >= pixel_count
    {
        channels.push(WriteChannel {
            desc: ExrChannelDesc {
                name: "CryptoObject".to_string(),
                pixel_type: ExrPixelType::Uint,
                p_linear: 0,
                x_sampling: 1,
                y_sampling: 1,
            },
            source: ChannelData::UintSlice { data: ids },
        });
    }

    if let Some(ref normals) = frame.normals
        && normals.len() >= pixel_count
    {
        for (idx, cname) in ["N.X", "N.Y", "N.Z"].iter().enumerate() {
            channels.push(WriteChannel {
                desc: ExrChannelDesc {
                    name: (*cname).to_string(),
                    pixel_type: ExrPixelType::Float,
                    p_linear: 0,
                    x_sampling: 1,
                    y_sampling: 1,
                },
                source: ChannelData::NormalComponent { data: normals, comp_idx: idx },
            });
        }
    }

    for (name, data) in &frame.extra_channels {
        if data.len() >= pixel_count && !channels.iter().any(|c| c.desc.name == *name) {
            channels.push(WriteChannel {
                desc: ExrChannelDesc {
                    name: name.clone(),
                    pixel_type: ExrPixelType::Float,
                    p_linear: 0,
                    x_sampling: 1,
                    y_sampling: 1,
                },
                source: ChannelData::FloatSlice { data, pixel_type: ExrPixelType::Float },
            });
        }
    }

    write_exr_channels(w, h, channels, options)
}

fn write_exr_channels(
    w: u32,
    h: u32,
    mut channels: Vec<WriteChannel<'_>>,
    options: &ExrWriteOptions,
) -> Result<Vec<u8>, String> {
    // OpenEXR spec requires channels to be sorted alphabetically by ASCII name.
    channels.sort_by(|a, b| a.desc.name.as_bytes().cmp(b.desc.name.as_bytes()));

    let mut out = Vec::new();
    // 1. Magic + Version 2 (single-part scanline)
    out.extend_from_slice(&EXR_MAGIC);
    out.extend_from_slice(&2u32.to_le_bytes());

    // 2. Header attributes
    // channels
    let mut chlist = Vec::new();
    for ch in &channels {
        chlist.extend_from_slice(ch.desc.name.as_bytes());
        chlist.push(0);
        chlist.extend_from_slice(&(ch.desc.pixel_type as i32).to_le_bytes());
        chlist.push(ch.desc.p_linear);
        chlist.extend_from_slice(&[0u8; 3]);
        chlist.extend_from_slice(&ch.desc.x_sampling.to_le_bytes());
        chlist.extend_from_slice(&ch.desc.y_sampling.to_le_bytes());
    }
    chlist.push(0); // end of chlist
    write_attr(&mut out, "channels", "chlist", &chlist);

    // chromaticities
    let mut chrom = Vec::with_capacity(32);
    for v in [
        options.chromaticities.red[0],
        options.chromaticities.red[1],
        options.chromaticities.green[0],
        options.chromaticities.green[1],
        options.chromaticities.blue[0],
        options.chromaticities.blue[1],
        options.chromaticities.white[0],
        options.chromaticities.white[1],
    ] {
        chrom.extend_from_slice(&v.to_le_bytes());
    }
    write_attr(&mut out, "chromaticities", "chromaticities", &chrom);

    // compression
    write_attr(&mut out, "compression", "compression", &[options.compression as u8]);

    // dataWindow & displayWindow
    let mut box2i = Vec::with_capacity(16);
    box2i.extend_from_slice(&0i32.to_le_bytes());
    box2i.extend_from_slice(&0i32.to_le_bytes());
    box2i.extend_from_slice(&((w - 1) as i32).to_le_bytes());
    box2i.extend_from_slice(&((h - 1) as i32).to_le_bytes());
    write_attr(&mut out, "dataWindow", "box2i", &box2i);
    write_attr(&mut out, "displayWindow", "box2i", &box2i);

    // lineOrder (0 = INCREASING_Y)
    write_attr(&mut out, "lineOrder", "lineOrder", &[0u8]);

    // pixelAspectRatio
    write_attr(&mut out, "pixelAspectRatio", "float", &options.pixel_aspect_ratio.to_le_bytes());

    // screenWindowCenter
    let mut swc = [0u8; 8];
    swc[0..4].copy_from_slice(&0.0f32.to_le_bytes());
    swc[4..8].copy_from_slice(&0.0f32.to_le_bytes());
    write_attr(&mut out, "screenWindowCenter", "v2f", &swc);

    // screenWindowWidth
    write_attr(&mut out, "screenWindowWidth", "float", &1.0f32.to_le_bytes());

    // End of header
    out.push(0);

    // 3. Scanline blocks & offset table
    let block_lines = options.compression.lines_per_block();
    let num_blocks = (h as usize).div_ceil(block_lines);
    let offset_table_pos = out.len();
    out.resize(offset_table_pos + num_blocks * 8, 0);

    let bytes_per_scanline: usize = channels.iter().map(|c| (w as usize) * c.desc.pixel_type.byte_size()).sum();

    let encode_block = |block_idx: usize| -> Result<(usize, Vec<u8>), String> {
        let y_start = block_idx * block_lines;
        let y_end = (y_start + block_lines).min(h as usize);
        let lines = y_end - y_start;

        let mut raw = Vec::with_capacity(bytes_per_scanline * lines);
        for y in y_start..y_end {
            let row_base = y * (w as usize);
            for ch in &channels {
                match &ch.source {
                    ChannelData::RgbaChannel { image, comp_idx, pixel_type } => match pixel_type {
                        ExrPixelType::Half => {
                            for x in 0..(w as usize) {
                                let v = image.data[(row_base + x) * 4 + *comp_idx];
                                raw.extend_from_slice(&f32_to_f16(v).to_le_bytes());
                            }
                        }
                        ExrPixelType::Float | ExrPixelType::Uint => {
                            for x in 0..(w as usize) {
                                let v = image.data[(row_base + x) * 4 + *comp_idx];
                                raw.extend_from_slice(&v.to_le_bytes());
                            }
                        }
                    },
                    ChannelData::FloatSlice { data, pixel_type } => match pixel_type {
                        ExrPixelType::Half => {
                            for x in 0..(w as usize) {
                                raw.extend_from_slice(&f32_to_f16(data[row_base + x]).to_le_bytes());
                            }
                        }
                        ExrPixelType::Float | ExrPixelType::Uint => {
                            for x in 0..(w as usize) {
                                raw.extend_from_slice(&data[row_base + x].to_le_bytes());
                            }
                        }
                    },
                    ChannelData::UintSlice { data } => {
                        for x in 0..(w as usize) {
                            raw.extend_from_slice(&data[row_base + x].to_le_bytes());
                        }
                    }
                    ChannelData::NormalComponent { data, comp_idx } => {
                        for x in 0..(w as usize) {
                            raw.extend_from_slice(&data[row_base + x][*comp_idx].to_le_bytes());
                        }
                    }
                }
            }
        }

        let packed = compress_block(&raw, options.compression)?;
        Ok((y_start, packed))
    };

    let blocks: Vec<(usize, Vec<u8>)> = if num_blocks >= 4 && rayon::current_thread_index().is_none() {
        (0..num_blocks).into_par_iter().map(encode_block).collect::<Result<Vec<_>, String>>()?
    } else {
        (0..num_blocks).map(encode_block).collect::<Result<Vec<_>, String>>()?
    };

    let payload_total: usize = blocks.iter().map(|(_, p)| 8 + p.len()).sum();
    out.reserve(payload_total);
    for (block_idx, (y_start, packed)) in blocks.into_iter().enumerate() {
        let block_offset = out.len() as u64;
        let off_pos = offset_table_pos + block_idx * 8;
        out[off_pos..off_pos + 8].copy_from_slice(&block_offset.to_le_bytes());

        out.extend_from_slice(&(y_start as i32).to_le_bytes());
        out.extend_from_slice(&(packed.len() as i32).to_le_bytes());
        out.extend_from_slice(&packed);
    }

    Ok(out)
}

fn write_attr(out: &mut Vec<u8>, name: &str, attr_type: &str, value: &[u8]) {
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out.extend_from_slice(attr_type.as_bytes());
    out.push(0);
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    out.extend_from_slice(value);
}

// ---------------------------------------------------------------------------
// Reader
// ---------------------------------------------------------------------------

/// Reads an OpenEXR 2.0 byte buffer into a full `DecodedExr` (header + multi-channel `RenderFrame`).
pub fn read_exr_frame(bytes: &[u8]) -> Result<DecodedExr, String> {
    if bytes.len() < 8 {
        return Err("OpenEXR file too short".to_string());
    }
    if bytes[0..4] != EXR_MAGIC {
        return Err("Invalid OpenEXR magic header".to_string());
    }
    let version_field = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let version = version_field & 0xff;
    if version != 2 {
        return Err(format!("Unsupported OpenEXR version {version} (expected 2)"));
    }
    if (version_field & 0x200) != 0 {
        return Err("Tiled OpenEXR files are not yet supported (scanline required)".to_string());
    }

    let mut pos = 8usize;
    let mut channels: Vec<ExrChannelDesc> = Vec::new();
    let mut compression = ExrCompression::None;
    let mut data_window = [0i32; 4];
    let mut display_window = [0i32; 4];
    let mut line_order = 0u8;
    let mut pixel_aspect_ratio = 1.0f32;
    let mut screen_window_center = [0.0f32; 2];
    let mut screen_window_width = 1.0f32;
    let mut chromaticities: Option<ExrChromaticities> = None;
    let mut has_data_window = false;

    loop {
        if pos >= bytes.len() {
            return Err("Unexpected EOF while reading OpenEXR header".to_string());
        }
        if bytes[pos] == 0 {
            pos += 1;
            break;
        }
        let name = read_cstr(bytes, &mut pos)?;
        let attr_type = read_cstr(bytes, &mut pos)?;
        let size = read_u32_le(bytes, &mut pos)? as usize;
        if pos + size > bytes.len() {
            return Err(format!("OpenEXR attribute '{name}' truncated"));
        }
        let val = &bytes[pos..pos + size];
        pos += size;

        match (name.as_str(), attr_type.as_str()) {
            ("channels", "chlist") => {
                channels = parse_chlist(val)?;
            }
            ("compression", "compression") if !val.is_empty() => {
                compression = ExrCompression::from_u8(val[0])?;
            }
            ("dataWindow", "box2i") if val.len() == 16 => {
                data_window = read_box2i(val);
                has_data_window = true;
            }
            ("displayWindow", "box2i") if val.len() == 16 => {
                display_window = read_box2i(val);
            }
            ("lineOrder", "lineOrder") if !val.is_empty() => {
                line_order = val[0];
            }
            ("pixelAspectRatio", "float") if val.len() == 4 => {
                pixel_aspect_ratio = f32::from_le_bytes([val[0], val[1], val[2], val[3]]);
            }
            ("screenWindowCenter", "v2f") if val.len() == 8 => {
                screen_window_center = [
                    f32::from_le_bytes([val[0], val[1], val[2], val[3]]),
                    f32::from_le_bytes([val[4], val[5], val[6], val[7]]),
                ];
            }
            ("screenWindowWidth", "float") if val.len() == 4 => {
                screen_window_width = f32::from_le_bytes([val[0], val[1], val[2], val[3]]);
            }
            ("chromaticities", "chromaticities") if val.len() == 32 => {
                let f = |o: usize| f32::from_le_bytes([val[o], val[o + 1], val[o + 2], val[o + 3]]);
                chromaticities = Some(ExrChromaticities {
                    red: [f(0), f(4)],
                    green: [f(8), f(12)],
                    blue: [f(16), f(20)],
                    white: [f(24), f(28)],
                });
            }
            _ => {}
        }
    }

    if !has_data_window {
        return Err("OpenEXR missing dataWindow attribute".to_string());
    }
    if channels.is_empty() {
        return Err("OpenEXR missing channels attribute".to_string());
    }
    let w64 = (data_window[2] as i64) - (data_window[0] as i64) + 1;
    let h64 = (data_window[3] as i64) - (data_window[1] as i64) + 1;
    if w64 <= 0 || h64 <= 0 {
        return Err("OpenEXR has empty dataWindow".to_string());
    }
    if w64 > 16_384 || h64 > 16_384 || (w64 as u64).saturating_mul(h64 as u64) > 67_108_864 {
        return Err(format!("OpenEXR dimensions {w64}x{h64} exceed safe image limit"));
    }
    let width = w64 as u32;
    let height = h64 as u32;

    let block_lines = compression.lines_per_block();
    let num_blocks = (height as usize).div_ceil(block_lines);
    let table_bytes = num_blocks.checked_mul(8).ok_or("OpenEXR line offset table overflow")?;
    if pos.checked_add(table_bytes).is_none_or(|end| end > bytes.len()) {
        return Err("OpenEXR line offset table truncated".to_string());
    }
    let mut offsets = Vec::with_capacity(num_blocks);
    for _ in 0..num_blocks {
        let off = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
        pos += 8;
        offsets.push(off as usize);
    }

    let pixel_count = (width as usize) * (height as usize);
    let mut color = ImageF32::filled(width, height, [0.0, 0.0, 0.0, 1.0]);
    let mut depth: Option<Vec<f32>> = None;
    let mut object_ids: Option<Vec<u32>> = None;
    let mut normals: Option<Vec<[f32; 3]>> = None;
    let mut extra_channels: HashMap<String, Vec<f32>> = HashMap::new();

    for ch in &channels {
        match ch.name.as_str() {
            "R" | "G" | "B" | "A" => {}
            "Z" => depth = Some(vec![0.0; pixel_count]),
            "CryptoObject" => object_ids = Some(vec![0u32; pixel_count]),
            "N.X" | "N.Y" | "N.Z" => {
                if normals.is_none() {
                    normals = Some(vec![[0.0; 3]; pixel_count]);
                }
            }
            other => {
                extra_channels.insert(other.to_string(), vec![0.0; pixel_count]);
            }
        }
    }

    let bytes_per_scanline: usize = channels.iter().map(|c| (width as usize) * c.pixel_type.byte_size()).sum();

    for &off in &offsets {
        let hdr_end = off.checked_add(8).ok_or("OpenEXR scanline offset overflow")?;
        if hdr_end > bytes.len() {
            return Err("OpenEXR scanline block offset out of bounds".to_string());
        }
        let y_coord = i32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let packed_size = i32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap());
        if packed_size < 0 || hdr_end.checked_add(packed_size as usize).is_none_or(|end| end > bytes.len()) {
            return Err("OpenEXR scanline block truncated".to_string());
        }
        let rel_y = ((y_coord as i64) - (data_window[1] as i64)).max(0) as usize;
        let lines = block_lines.min((height as usize).saturating_sub(rel_y));
        let expected_len = bytes_per_scanline * lines;
        let packed = &bytes[off + 8..off + 8 + (packed_size as usize)];
        let raw = decompress_block(packed, expected_len, compression)?;

        let mut cursor = 0usize;
        for row_off in 0..lines {
            let y = rel_y + row_off;
            let row_base = y * (width as usize);
            for ch in &channels {
                let sample_bytes = ch.pixel_type.byte_size();
                for x in 0..(width as usize) {
                    let slice = &raw[cursor..cursor + sample_bytes];
                    cursor += sample_bytes;
                    let idx = row_base + x;
                    match ch.name.as_str() {
                        "R" => color.data[idx * 4] = decode_sample_f32(slice, ch.pixel_type),
                        "G" => color.data[idx * 4 + 1] = decode_sample_f32(slice, ch.pixel_type),
                        "B" => color.data[idx * 4 + 2] = decode_sample_f32(slice, ch.pixel_type),
                        "A" => color.data[idx * 4 + 3] = decode_sample_f32(slice, ch.pixel_type),
                        "Z" => {
                            if let Some(ref mut d) = depth {
                                d[idx] = decode_sample_f32(slice, ch.pixel_type);
                            }
                        }
                        "CryptoObject" => {
                            if let Some(ref mut ids) = object_ids {
                                ids[idx] = decode_sample_u32(slice, ch.pixel_type);
                            }
                        }
                        "N.X" => {
                            if let Some(ref mut n) = normals {
                                n[idx][0] = decode_sample_f32(slice, ch.pixel_type);
                            }
                        }
                        "N.Y" => {
                            if let Some(ref mut n) = normals {
                                n[idx][1] = decode_sample_f32(slice, ch.pixel_type);
                            }
                        }
                        "N.Z" => {
                            if let Some(ref mut n) = normals {
                                n[idx][2] = decode_sample_f32(slice, ch.pixel_type);
                            }
                        }
                        other => {
                            if let Some(buf) = extra_channels.get_mut(other) {
                                buf[idx] = decode_sample_f32(slice, ch.pixel_type);
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(DecodedExr {
        header: ExrHeader {
            width,
            height,
            data_window,
            display_window,
            compression,
            line_order,
            pixel_aspect_ratio,
            screen_window_center,
            screen_window_width,
            chromaticities,
            channels,
        },
        frame: RenderFrame { color, depth, object_ids, normals, extra_channels },
    })
}

/// Convenience reader returning just the RGBA `ImageF32`.
pub fn read_exr_image(bytes: &[u8]) -> Result<ImageF32, String> {
    read_exr_frame(bytes).map(|d| d.frame.color)
}

fn decode_sample_f32(slice: &[u8], pt: ExrPixelType) -> f32 {
    match pt {
        ExrPixelType::Half => f16_to_f32(u16::from_le_bytes([slice[0], slice[1]])),
        ExrPixelType::Float => f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        ExrPixelType::Uint => u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as f32,
    }
}

fn decode_sample_u32(slice: &[u8], pt: ExrPixelType) -> u32 {
    match pt {
        ExrPixelType::Uint => u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        ExrPixelType::Float => f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]).max(0.0) as u32,
        ExrPixelType::Half => f16_to_f32(u16::from_le_bytes([slice[0], slice[1]])).max(0.0) as u32,
    }
}

fn read_cstr(bytes: &[u8], pos: &mut usize) -> Result<String, String> {
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos] != 0 {
        *pos += 1;
    }
    if *pos >= bytes.len() {
        return Err("Unterminated OpenEXR string".to_string());
    }
    let s = String::from_utf8_lossy(&bytes[start..*pos]).into_owned();
    *pos += 1;
    Ok(s)
}

fn read_u32_le(bytes: &[u8], pos: &mut usize) -> Result<u32, String> {
    if *pos + 4 > bytes.len() {
        return Err("Unexpected EOF reading u32 in OpenEXR".to_string());
    }
    let v = u32::from_le_bytes([bytes[*pos], bytes[*pos + 1], bytes[*pos + 2], bytes[*pos + 3]]);
    *pos += 4;
    Ok(v)
}

fn read_box2i(val: &[u8]) -> [i32; 4] {
    [
        i32::from_le_bytes([val[0], val[1], val[2], val[3]]),
        i32::from_le_bytes([val[4], val[5], val[6], val[7]]),
        i32::from_le_bytes([val[8], val[9], val[10], val[11]]),
        i32::from_le_bytes([val[12], val[13], val[14], val[15]]),
    ]
}

fn parse_chlist(val: &[u8]) -> Result<Vec<ExrChannelDesc>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < val.len() {
        if val[pos] == 0 {
            break;
        }
        let name = read_cstr(val, &mut pos)?;
        if pos + 16 > val.len() {
            return Err(format!("Truncated OpenEXR channel descriptor for '{name}'"));
        }
        let pixel_type = ExrPixelType::from_i32(i32::from_le_bytes([val[pos], val[pos + 1], val[pos + 2], val[pos + 3]]))?;
        let p_linear = val[pos + 4];
        let x_sampling = i32::from_le_bytes([val[pos + 8], val[pos + 9], val[pos + 10], val[pos + 11]]);
        let y_sampling = i32::from_le_bytes([val[pos + 12], val[pos + 13], val[pos + 14], val[pos + 15]]);
        pos += 16;
        out.push(ExrChannelDesc { name, pixel_type, p_linear, x_sampling, y_sampling });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f16_roundtrip_special_and_hdr_values() {
        for &v in &[0.0f32, -0.0, 1.0, -1.0, 0.5, 4.25, 16.0, 1024.0, -512.0, 0.0001] {
            let h = f32_to_f16(v);
            let back = f16_to_f32(h);
            assert!((back - v).abs() <= v.abs() * 0.002 + 1e-5, "f16 mismatch for {v}: got {back}");
        }
        assert!(f16_to_f32(f32_to_f16(f32::INFINITY)).is_infinite());
        assert!(f16_to_f32(f32_to_f16(f32::NAN)).is_nan());
    }

    #[test]
    fn exr_roundtrip_all_compressions_and_hdr_aovs() {
        let mut frame = RenderFrame::new(19, 21);
        for y in 0..21 {
            for x in 0..19 {
                let r = (x as f32) * 0.25 - 0.5; // negative & HDR > 1.0
                let g = (y as f32) * 0.5;
                let b = 12.5;
                let a = (x + y) as f32 / 40.0;
                frame.color.set_pixel(x, y, [r, g, b, a]);
            }
        }
        let depth = frame.ensure_depth();
        for (i, d) in depth.iter_mut().enumerate() {
            *d = 1.0 + i as f32 * 0.1;
        }
        let ids = frame.ensure_object_ids();
        for (i, id) in ids.iter_mut().enumerate() {
            *id = (i as u32) * 7 + 42;
        }
        frame.extra_channels.insert("Diffuse.R".to_string(), vec![3.25; 19 * 21]);

        for comp in [ExrCompression::None, ExrCompression::Rle, ExrCompression::Zips, ExrCompression::Zip] {
            let opts = ExrWriteOptions {
                compression: comp,
                pixel_type: ExrPixelType::Float,
                chromaticities: ExrChromaticities::ACES_AP1,
                pixel_aspect_ratio: 1.0,
                include_alpha: true,
            };
            let bytes = write_exr_frame(&frame, &opts).unwrap();
            assert_eq!(&bytes[0..4], &EXR_MAGIC);
            let decoded = read_exr_frame(&bytes).unwrap();
            assert_eq!(decoded.header.width, 19);
            assert_eq!(decoded.header.height, 21);
            assert_eq!(decoded.header.compression, comp);
            assert!(decoded.header.chromaticities.unwrap().is_aces_ap1());
            assert_eq!(decoded.frame.color.data, frame.color.data);
            assert_eq!(decoded.frame.depth, frame.depth);
            assert_eq!(decoded.frame.object_ids, frame.object_ids);
            assert_eq!(decoded.frame.extra_channels.get("Diffuse.R"), frame.extra_channels.get("Diffuse.R"));
        }

        // Half-float roundtrip preserving HDR > 1.0
        let half_opts = ExrWriteOptions {
            compression: ExrCompression::Zip,
            pixel_type: ExrPixelType::Half,
            ..ExrWriteOptions::default()
        };
        let half_bytes = write_exr_image(&frame.color, &half_opts).unwrap();
        let half_img = read_exr_image(&half_bytes).unwrap();
        assert!((half_img.get_pixel(10, 10)[2] - 12.5).abs() < 0.02);
    }
}
