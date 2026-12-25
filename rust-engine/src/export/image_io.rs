//! Still and image-sequence I/O (PNG, JPEG, TIFF, Targa 24/32-bit, Radiance `.hdr`, BMP, WebP,
//! Cineon/DPX `.dpx`/`.cin`), plus pure-Rust SVG shape importer and layered Photoshop `.psd` importer.

#![forbid(unsafe_code)]

use std::io::Cursor;
use std::path::PathBuf;

use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, DynamicImage, ImageEncoder, ImageFormat, RgbaImage};

use crate::export::exr::{ExrWriteOptions, read_exr_image, write_exr_image};
use crate::model::{
    BezierPath, BezierVertex, BlendMode, Comp, FillRule, FootageItem, FootageKind, FrameRate, ImageF32, Layer,
    LineCap, LineJoin, OutputFormat, PropValue, Property, ShapeItem, ShapeTransform,
};

/// Encodes an [`ImageF32`] to PNG bytes (8-bit RGBA, fast lossless compression).
pub fn encode_png(image: &ImageF32) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    if image.is_empty() {
        return Err("Cannot encode empty image to PNG".to_string());
    }
    let rgba = image.to_rgba8();
    let mut out = Vec::with_capacity((image.width as usize * image.height as usize).max(4096));
    let enc = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    enc.write_image(&rgba, image.width, image.height, ColorType::Rgba8.into())
        .map_err(|e| format!("PNG encode error: {e}"))?;
    Ok(out)
}

/// Encodes an [`ImageF32`] to JPEG bytes (8-bit RGB, quality `1..=100`).
pub fn encode_jpeg(image: &ImageF32, quality: u8) -> Result<Vec<u8>, String> {
    if image.is_empty() {
        return Err("Cannot encode empty image to JPEG".to_string());
    }
    let rgb = to_rgb8_bytes(image);
    let mut out = Vec::new();
    let enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    enc.write_image(&rgb, image.width, image.height, ColorType::Rgb8.into())
        .map_err(|e| format!("JPEG encode error: {e}"))?;
    Ok(out)
}

/// Encodes an [`ImageF32`] to TIFF bytes (8-bit RGBA).
pub fn encode_tiff(image: &ImageF32) -> Result<Vec<u8>, String> {
    let rgba = to_rgba_image(image)?;
    let mut out = Cursor::new(Vec::new());
    rgba.write_to(&mut out, ImageFormat::Tiff).map_err(|e| format!("TIFF encode error: {e}"))?;
    Ok(out.into_inner())
}

/// Encodes an [`ImageF32`] to BMP bytes (8-bit RGBA).
pub fn encode_bmp(image: &ImageF32) -> Result<Vec<u8>, String> {
    let rgba = to_rgba_image(image)?;
    let mut out = Cursor::new(Vec::new());
    rgba.write_to(&mut out, ImageFormat::Bmp).map_err(|e| format!("BMP encode error: {e}"))?;
    Ok(out.into_inner())
}

/// Encodes an [`ImageF32`] to uncompressed Targa (`.tga`) 24-bit RGB or 32-bit RGBA (top-left origin).
pub fn encode_tga(image: &ImageF32, include_alpha: bool) -> Result<Vec<u8>, String> {
    if image.is_empty() {
        return Err("Cannot encode empty image to TGA".to_string());
    }
    if image.width > u16::MAX as u32 || image.height > u16::MAX as u32 {
        return Err("TGA dimensions exceed 65535".to_string());
    }
    let bpp: u8 = if include_alpha { 32 } else { 24 };
    // Bit 5 = top-left origin (0x20); lower 4 bits = alpha channel depth (8 for 32-bit)
    let descriptor: u8 = 0x20 | if include_alpha { 8 } else { 0 };

    let pixels = image.pixel_count();
    let bytes_per_px = if include_alpha { 4 } else { 3 };
    let mut out = Vec::with_capacity(18 + pixels * bytes_per_px);

    // 18-byte TGA header
    out.push(0); // id_length
    out.push(0); // color_map_type
    out.push(2); // image_type: uncompressed true-color
    out.extend_from_slice(&[0u8; 5]); // color_map_spec
    out.extend_from_slice(&0u16.to_le_bytes()); // x_origin
    out.extend_from_slice(&0u16.to_le_bytes()); // y_origin
    out.extend_from_slice(&(image.width as u16).to_le_bytes());
    out.extend_from_slice(&(image.height as u16).to_le_bytes());
    out.push(bpp);
    out.push(descriptor);

    let rgba = image.to_rgba8();
    for px in rgba.chunks_exact(4) {
        out.push(px[2]); // B
        out.push(px[1]); // G
        out.push(px[0]); // R
        if include_alpha {
            out.push(px[3]); // A
        }
    }
    Ok(out)
}

/// Encodes an [`ImageF32`] as a Radiance RGBE `.hdr` linear float file (preserving HDR > 1.0).
pub fn encode_radiance_hdr(image: &ImageF32) -> Result<Vec<u8>, String> {
    if image.is_empty() {
        return Err("Cannot encode empty image to Radiance HDR".to_string());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n");
    out.extend_from_slice(format!("-Y {} +X {}\n", image.height, image.width).as_bytes());
    for px in image.data.chunks_exact(4) {
        let r = px[0].max(0.0);
        let g = px[1].max(0.0);
        let b = px[2].max(0.0);
        let max_c = r.max(g).max(b);
        if max_c < 1e-32 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let exp = max_c.log2().floor() as i32 + 1;
            let scale = 2.0f32.powi(-exp) * 256.0;
            out.push((r * scale).clamp(0.0, 255.0) as u8);
            out.push((g * scale).clamp(0.0, 255.0) as u8);
            out.push((b * scale).clamp(0.0, 255.0) as u8);
            out.push((exp + 128).clamp(0, 255) as u8);
        }
    }
    Ok(out)
}

/// Encodes a single frame for any image-sequence [`OutputFormat`].
pub fn encode_still_for_format(
    format: OutputFormat,
    image: &ImageF32,
    quality: u8,
    include_alpha: bool,
) -> Result<Vec<u8>, String> {
    match format {
        OutputFormat::PngSequence => encode_png(image),
        OutputFormat::JpegSequence => encode_jpeg(image, quality),
        OutputFormat::TiffSequence => encode_tiff(image),
        OutputFormat::TgaSequence => encode_tga(image, include_alpha),
        OutputFormat::ExrSequence => {
            let mut opts = ExrWriteOptions::default();
            opts.include_alpha = include_alpha;
            write_exr_image(image, &opts)
        }
        other => Err(format!("Output format {} is not a still/image-sequence format", other.name())),
    }
}

/// Decodes any supported still image format (EXR, DPX/Cineon, Radiance `.hdr`, PNG, JPEG, TIFF,
/// TGA, BMP, WebP, GIF) into an [`ImageF32`], preserving HDR float data for EXR and Radiance `.hdr`.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<ImageF32, String> {
    if bytes.len() >= 4 && bytes[0..4] == [0x76, 0x2f, 0x31, 0x01] {
        return read_exr_image(bytes);
    }
    if bytes.len() >= 4
        && (&bytes[0..4] == b"SDPX"
            || &bytes[0..4] == b"XPDS"
            || bytes[0..4] == [0x80, 0x2a, 0x5f, 0xd7]
            || bytes[0..4] == [0xd7, 0x5f, 0x2a, 0x80])
    {
        return read_dpx_or_cineon(bytes, false).map(|d| d.image);
    }
    if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
        let dyn_img = image::load_from_memory_with_format(bytes, ImageFormat::Hdr)
            .map_err(|e| format!("Radiance HDR decode error: {e}"))?;
        let rgba32f = dyn_img.into_rgba32f();
        return Ok(ImageF32 { width: rgba32f.width(), height: rgba32f.height(), data: rgba32f.into_raw() });
    }
    let dyn_img = match image::load_from_memory(bytes) {
        Ok(img) => img,
        Err(_) => {
            // TGA has no magic header; fall back to explicit TGA decode.
            image::load_from_memory_with_format(bytes, ImageFormat::Tga)
                .map_err(|e| format!("Failed to decode image bytes: {e}"))?
        }
    };
    Ok(dynamic_image_to_f32(dyn_img))
}

/// Decodes a still image using an explicit filename extension hint (useful for headerless TGA).
pub fn decode_image_with_ext(bytes: &[u8], ext: &str) -> Result<ImageF32, String> {
    let lower = ext.trim_start_matches('.').to_ascii_lowercase();
    match lower.as_str() {
        "exr" => read_exr_image(bytes),
        "dpx" | "cin" => read_dpx_or_cineon(bytes, false).map(|d| d.image),
        "hdr" => {
            let dyn_img = image::load_from_memory_with_format(bytes, ImageFormat::Hdr)
                .map_err(|e| format!("Radiance HDR decode error: {e}"))?;
            let rgba32f = dyn_img.into_rgba32f();
            Ok(ImageF32 { width: rgba32f.width(), height: rgba32f.height(), data: rgba32f.into_raw() })
        }
        "tga" => {
            let dyn_img = image::load_from_memory_with_format(bytes, ImageFormat::Tga)
                .map_err(|e| format!("TGA decode error: {e}"))?;
            Ok(dynamic_image_to_f32(dyn_img))
        }
        _ => decode_image_bytes(bytes),
    }
}

fn dynamic_image_to_f32(dyn_img: DynamicImage) -> ImageF32 {
    let rgba = dyn_img.into_rgba8();
    ImageF32::from_rgba8(rgba.width(), rgba.height(), rgba.as_raw())
}

fn to_rgba_image(image: &ImageF32) -> Result<RgbaImage, String> {
    if image.is_empty() {
        return Err("Image has zero width or height".to_string());
    }
    RgbaImage::from_raw(image.width, image.height, image.to_rgba8())
        .ok_or_else(|| "ImageF32 buffer length does not match width * height * 4".to_string())
}

fn to_rgb8_bytes(image: &ImageF32) -> Vec<u8> {
    let rgba = image.to_rgba8();
    let mut rgb = Vec::with_capacity(image.pixel_count() * 3);
    for px in rgba.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    rgb
}

// ---------------------------------------------------------------------------
// Cineon / DPX (.dpx / .cin) Header + Pixel Reader
// ---------------------------------------------------------------------------

/// Metadata and decoded image returned by [`read_dpx_or_cineon`].
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedDpx {
    pub is_cineon: bool,
    pub big_endian: bool,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub descriptor: u8,
    pub image: ImageF32,
}

/// Standard Kodak Cineon logarithmic-to-linear conversion (reference white=685, black=95, gamma=0.6).
pub fn cineon_log_to_linear(code_0_1: f32) -> f32 {
    let code = code_0_1 * 1023.0;
    let lin_white = 10.0f32.powf((685.0 - 685.0) * 0.002 / 0.6);
    let lin_black = 10.0f32.powf((95.0 - 685.0) * 0.002 / 0.6);
    let val = 10.0f32.powf((code - 685.0) * 0.002 / 0.6);
    ((val - lin_black) / (lin_white - lin_black)).max(0.0)
}

/// Pure-Rust DPX (SMPTE 268M) and Kodak Cineon (`.cin`) header + pixel reader.
///
/// Supports both big-endian (`SDPX` / `0x802A5FD7`) and little-endian (`XPDS` / `0xD75F2A80`),
/// 8/10/12/16-bit luma, RGB, and RGBA (including 10-bit Method-A packed 32-bit words).
pub fn read_dpx_or_cineon(bytes: &[u8], apply_log_to_lin: bool) -> Result<DecodedDpx, String> {
    if bytes.len() < 808 {
        return Err("DPX/Cineon file shorter than minimum header size".to_string());
    }
    let (is_cineon, be) = match &bytes[0..4] {
        b"SDPX" => (false, true),
        b"XPDS" => (false, false),
        [0x80, 0x2a, 0x5f, 0xd7] => (true, true),
        [0xd7, 0x5f, 0x2a, 0x80] => (true, false),
        _ => return Err("Unrecognized DPX/Cineon magic bytes".to_string()),
    };

    let read_u32 = |off: usize| -> u32 {
        let s = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
        if be { u32::from_be_bytes(s) } else { u32::from_le_bytes(s) }
    };
    let read_u16 = |off: usize| -> u16 {
        let s = [bytes[off], bytes[off + 1]];
        if be { u16::from_be_bytes(s) } else { u16::from_le_bytes(s) }
    };

    let (data_offset, width, height, descriptor, bit_depth, packing) = if is_cineon {
        // Cineon header offsets: data_offset=4, channel 0 bits=213, width=216, height=220
        let off = read_u32(4) as usize;
        let num_channels = bytes[193].max(1);
        let bpp = bytes[213];
        let w = read_u32(216);
        let h = read_u32(220);
        let desc = match num_channels {
            1 => 6,
            4 => 51,
            _ => 50,
        };
        (off, w, h, desc, if bpp == 0 { 10 } else { bpp }, 1u16)
    } else {
        // DPX SMPTE 268M offsets:
        // 4: image data offset, 772: pixels/line (width), 776: lines/element (height)
        // Image element 0 starts at byte 780: +20 = descriptor (800), +23 = bit_depth (803), +24 = packing (804)
        let off = read_u32(4) as usize;
        let w = read_u32(772);
        let h = read_u32(776);
        let desc = bytes[800];
        let bpp = bytes[803];
        let pack = read_u16(804);
        (off, w, h, desc, bpp, pack)
    };

    if width == 0 || height == 0 {
        return Err("DPX/Cineon has zero dimensions".to_string());
    }
    if width > 16_384 || height > 16_384 || (width as u64).saturating_mul(height as u64) > 67_108_864 {
        return Err(format!("DPX/Cineon dimensions {width}x{height} exceed safe image limit"));
    }
    if data_offset >= bytes.len() {
        return Err("DPX/Cineon pixel data offset out of bounds".to_string());
    }
    let channels: usize = match descriptor {
        6 => 1,  // Luma
        50 => 3, // RGB
        51 => 4, // RGBA
        52 => 4, // ABGR
        _ => 3,
    };
    let pixel_data = &bytes[data_offset..];
    let pixel_count = (width as usize).checked_mul(height as usize).ok_or("DPX/Cineon pixel count overflow")?;
    let min_bytes = match bit_depth {
        8 => pixel_count.checked_mul(channels),
        10 => pixel_count.checked_mul(4),
        12 | 16 => pixel_count.checked_mul(channels).and_then(|v| v.checked_mul(2)),
        _ => return Err(format!("Unsupported DPX/Cineon bit depth {bit_depth}")),
    }.ok_or("DPX/Cineon byte size overflow")?;
    if pixel_data.len() < min_bytes {
        return Err(format!("Truncated {bit_depth}-bit DPX/Cineon pixel payload"));
    }
    let mut img = ImageF32::filled(width, height, [0.0, 0.0, 0.0, 1.0]);

    let convert = |v: f32| if apply_log_to_lin { cineon_log_to_linear(v) } else { v };

    match bit_depth {
        8 => {
            if pixel_data.len() < pixel_count * channels {
                return Err("Truncated 8-bit DPX/Cineon pixel payload".to_string());
            }
            for i in 0..pixel_count {
                let base = i * channels;
                let (r, g, b, a) = match channels {
                    1 => {
                        let y = convert(pixel_data[base] as f32 / 255.0);
                        (y, y, y, 1.0)
                    }
                    3 => (
                        convert(pixel_data[base] as f32 / 255.0),
                        convert(pixel_data[base + 1] as f32 / 255.0),
                        convert(pixel_data[base + 2] as f32 / 255.0),
                        1.0,
                    ),
                    _ => (
                        convert(pixel_data[base] as f32 / 255.0),
                        convert(pixel_data[base + 1] as f32 / 255.0),
                        convert(pixel_data[base + 2] as f32 / 255.0),
                        pixel_data[base + 3] as f32 / 255.0,
                    ),
                };
                img.data[i * 4] = r;
                img.data[i * 4 + 1] = g;
                img.data[i * 4 + 2] = b;
                img.data[i * 4 + 3] = a;
            }
        }
        10 => {
            // 10-bit packed in 32-bit words (Method A: bits 31..22 = R, 21..12 = G, 11..2 = B; Method B: 29..20, 19..10, 9..0)
            let needed = pixel_count * 4;
            if pixel_data.len() < needed {
                return Err("Truncated 10-bit DPX/Cineon pixel payload".to_string());
            }
            for i in 0..pixel_count {
                let b = &pixel_data[i * 4..i * 4 + 4];
                let word = if be {
                    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
                } else {
                    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                };
                let (c0, c1, c2) = if packing == 2 {
                    ((word >> 20) & 0x3ff, (word >> 10) & 0x3ff, word & 0x3ff)
                } else {
                    ((word >> 22) & 0x3ff, (word >> 12) & 0x3ff, (word >> 2) & 0x3ff)
                };
                img.data[i * 4] = convert(c0 as f32 / 1023.0);
                img.data[i * 4 + 1] = convert(c1 as f32 / 1023.0);
                img.data[i * 4 + 2] = convert(c2 as f32 / 1023.0);
                img.data[i * 4 + 3] = 1.0;
            }
        }
        12 | 16 => {
            let max_val = if bit_depth == 12 { 4095.0f32 } else { 65535.0f32 };
            let needed = pixel_count * channels * 2;
            if pixel_data.len() < needed {
                return Err("Truncated 12/16-bit DPX/Cineon pixel payload".to_string());
            }
            let read_s = |idx: usize| -> f32 {
                let s = [pixel_data[idx * 2], pixel_data[idx * 2 + 1]];
                let mut v = if be { u16::from_be_bytes(s) } else { u16::from_le_bytes(s) };
                if bit_depth == 12 && packing == 1 {
                    v >>= 4;
                }
                (v as f32 / max_val).clamp(0.0, 1.0)
            };
            for i in 0..pixel_count {
                let base = i * channels;
                let (r, g, b, a) = match channels {
                    1 => {
                        let y = convert(read_s(base));
                        (y, y, y, 1.0)
                    }
                    3 => (convert(read_s(base)), convert(read_s(base + 1)), convert(read_s(base + 2)), 1.0),
                    _ => (
                        convert(read_s(base)),
                        convert(read_s(base + 1)),
                        convert(read_s(base + 2)),
                        read_s(base + 3),
                    ),
                };
                img.data[i * 4] = r;
                img.data[i * 4 + 1] = g;
                img.data[i * 4 + 2] = b;
                img.data[i * 4 + 3] = a;
            }
        }
        other => return Err(format!("Unsupported DPX/Cineon bit depth: {other}")),
    }

    Ok(DecodedDpx { is_cineon, big_endian: be, width, height, bit_depth, descriptor, image: img })
}

// ---------------------------------------------------------------------------
// Pure-Rust SVG Path & Primitive Importer -> Shape Layer
// ---------------------------------------------------------------------------

/// Parses SVG markup (supporting `<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<polygon>`,
/// `<polyline>`, fills, strokes, and `viewBox`) into an editable vector `Layer` (`LayerKind::Shape`).
pub fn import_svg_as_shape_layer(svg_text: &str, layer_uid: u64, name: &str, duration: f64) -> Result<Layer, String> {
    let mut next_uid = layer_uid.wrapping_mul(1000).max(10_000);
    let mut alloc = || {
        let id = next_uid;
        next_uid += 1;
        id
    };

    let mut comp_w = 512u32;
    let mut comp_h = 512u32;
    let mut shape_groups: Vec<ShapeItem> = Vec::new();

    for (tag, attrs) in scan_xml_tags(svg_text) {
        let t = tag.to_ascii_lowercase();
        if t == "svg" {
            if let Some(vb) = attr_get(&attrs, "viewBox") {
                let nums: Vec<f64> = vb
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse::<f64>().ok())
                    .collect();
                if nums.len() >= 4 {
                    comp_w = nums[2].round().max(1.0) as u32;
                    comp_h = nums[3].round().max(1.0) as u32;
                }
            } else {
                if let Some(w) = attr_get(&attrs, "width").and_then(parse_svg_number) {
                    comp_w = w.round().max(1.0) as u32;
                }
                if let Some(h) = attr_get(&attrs, "height").and_then(parse_svg_number) {
                    comp_h = h.round().max(1.0) as u32;
                }
            }
            continue;
        }

        let mut items: Vec<ShapeItem> = Vec::new();
        let elem_name = attr_get(&attrs, "id").unwrap_or(&t).to_string();

        match t.as_str() {
            "path" => {
                if let Some(d) = attr_get(&attrs, "d") {
                    for (idx, subpath) in parse_svg_path_d(d).into_iter().enumerate() {
                        if !subpath.is_empty() {
                            let uid = alloc();
                            items.push(ShapeItem::Path {
                                uid,
                                name: format!("{elem_name}_path_{idx}"),
                                enabled: true,
                                path: Property::new(alloc(), "Path", "ADBE Vector Shape", PropValue::Path(subpath)),
                                reversed: false,
                            });
                        }
                    }
                }
            }
            "rect" => {
                let x = attr_get(&attrs, "x").and_then(parse_svg_number).unwrap_or(0.0);
                let y = attr_get(&attrs, "y").and_then(parse_svg_number).unwrap_or(0.0);
                let w = attr_get(&attrs, "width").and_then(parse_svg_number).unwrap_or(0.0);
                let h = attr_get(&attrs, "height").and_then(parse_svg_number).unwrap_or(0.0);
                let rx = attr_get(&attrs, "rx")
                    .or_else(|| attr_get(&attrs, "ry"))
                    .and_then(parse_svg_number)
                    .unwrap_or(0.0);
                if w > 0.0 && h > 0.0 {
                    items.push(ShapeItem::Rect {
                        uid: alloc(),
                        name: elem_name.clone(),
                        enabled: true,
                        size: Property::new(alloc(), "Size", "ADBE Vector Rect Size", PropValue::Vec2([w, h])),
                        position: Property::new(
                            alloc(),
                            "Position",
                            "ADBE Vector Rect Position",
                            PropValue::Vec2([x + w * 0.5, y + h * 0.5]),
                        ),
                        roundness: Property::new(alloc(), "Roundness", "ADBE Vector Rect Roundness", PropValue::Scalar(rx)),
                        reversed: false,
                    });
                }
            }
            "circle" => {
                let cx = attr_get(&attrs, "cx").and_then(parse_svg_number).unwrap_or(0.0);
                let cy = attr_get(&attrs, "cy").and_then(parse_svg_number).unwrap_or(0.0);
                let r = attr_get(&attrs, "r").and_then(parse_svg_number).unwrap_or(0.0);
                if r > 0.0 {
                    items.push(ShapeItem::Ellipse {
                        uid: alloc(),
                        name: elem_name.clone(),
                        enabled: true,
                        size: Property::new(alloc(), "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([r * 2.0, r * 2.0])),
                        position: Property::new(alloc(), "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([cx, cy])),
                        reversed: false,
                    });
                }
            }
            "ellipse" => {
                let cx = attr_get(&attrs, "cx").and_then(parse_svg_number).unwrap_or(0.0);
                let cy = attr_get(&attrs, "cy").and_then(parse_svg_number).unwrap_or(0.0);
                let rx = attr_get(&attrs, "rx").and_then(parse_svg_number).unwrap_or(0.0);
                let ry = attr_get(&attrs, "ry").and_then(parse_svg_number).unwrap_or(0.0);
                if rx > 0.0 && ry > 0.0 {
                    items.push(ShapeItem::Ellipse {
                        uid: alloc(),
                        name: elem_name.clone(),
                        enabled: true,
                        size: Property::new(alloc(), "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([rx * 2.0, ry * 2.0])),
                        position: Property::new(alloc(), "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([cx, cy])),
                        reversed: false,
                    });
                }
            }
            "polygon" | "polyline" => {
                if let Some(pts) = attr_get(&attrs, "points") {
                    let nums: Vec<f64> = pts
                        .split(|c: char| c.is_ascii_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f64>().ok())
                        .collect();
                    let vertices: Vec<BezierVertex> =
                        nums.chunks_exact(2).map(|c| BezierVertex::corner(c[0], c[1])).collect();
                    if !vertices.is_empty() {
                        items.push(ShapeItem::Path {
                            uid: alloc(),
                            name: elem_name.clone(),
                            enabled: true,
                            path: Property::new(
                                alloc(),
                                "Path",
                                "ADBE Vector Shape",
                                PropValue::Path(BezierPath { vertices, closed: t == "polygon" }),
                            ),
                            reversed: false,
                        });
                    }
                }
            }
            _ => continue,
        }

        if items.is_empty() {
            continue;
        }

        // Attach Fill / Stroke from SVG attributes or inline style="..."
        let opacity = style_or_attr(&attrs, "opacity").and_then(parse_svg_number).unwrap_or(1.0);
        let fill_str = style_or_attr(&attrs, "fill").unwrap_or("#000000");
        if !fill_str.eq_ignore_ascii_case("none")
            && let Some(color) = parse_svg_color(fill_str)
        {
            let fill_op = style_or_attr(&attrs, "fill-opacity").and_then(parse_svg_number).unwrap_or(1.0);
            let fill_rule = match style_or_attr(&attrs, "fill-rule") {
                Some("evenodd") => FillRule::EvenOdd,
                _ => FillRule::NonZero,
            };
            items.push(ShapeItem::Fill {
                uid: alloc(),
                name: "Fill".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(alloc(), "Color", "ADBE Vector Fill Color", PropValue::Color(color)),
                opacity: Property::new(
                    alloc(),
                    "Opacity",
                    "ADBE Vector Fill Opacity",
                    PropValue::Scalar((fill_op * opacity * 100.0).clamp(0.0, 100.0)),
                ),
                fill_rule,
            });
        }
        if let Some(stroke_str) = style_or_attr(&attrs, "stroke")
            && !stroke_str.eq_ignore_ascii_case("none")
            && let Some(color) = parse_svg_color(stroke_str)
        {
            let sw = style_or_attr(&attrs, "stroke-width").and_then(parse_svg_number).unwrap_or(1.0);
            let sop = style_or_attr(&attrs, "stroke-opacity").and_then(parse_svg_number).unwrap_or(1.0);
            let line_cap = match style_or_attr(&attrs, "stroke-linecap") {
                Some("round") => LineCap::Round,
                Some("square") => LineCap::Projecting,
                _ => LineCap::Butt,
            };
            let line_join = match style_or_attr(&attrs, "stroke-linejoin") {
                Some("round") => LineJoin::Round,
                Some("bevel") => LineJoin::Bevel,
                _ => LineJoin::Miter,
            };
            items.push(ShapeItem::Stroke {
                uid: alloc(),
                name: "Stroke".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(alloc(), "Color", "ADBE Vector Stroke Color", PropValue::Color(color)),
                opacity: Property::new(
                    alloc(),
                    "Opacity",
                    "ADBE Vector Stroke Opacity",
                    PropValue::Scalar((sop * opacity * 100.0).clamp(0.0, 100.0)),
                ),
                width: Property::new(alloc(), "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(sw)),
                line_cap,
                line_join,
                miter_limit: Property::new(alloc(), "Miter Limit", "ADBE Vector Stroke Miter Limit", PropValue::Scalar(4.0)),
                dashes: Vec::new(),
                dash_offset: Property::new(alloc(), "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
            });
        }

        shape_groups.push(ShapeItem::Group {
            uid: alloc(),
            name: elem_name,
            enabled: true,
            blend_mode: BlendMode::Normal,
            items,
            transform: ShapeTransform::default(),
        });
    }

    if shape_groups.is_empty() {
        return Err("SVG contained no recognizable vector shapes or paths".to_string());
    }

    let mut layer = Layer::new_shape(layer_uid, name, comp_w, comp_h, duration);
    layer.transform.position.value = PropValue::Vec3([0.0, 0.0, 0.0]);
    layer.shapes = shape_groups;
    Ok(layer)
}

/// Parses an SVG path `d` attribute string into one or more [`BezierPath`] contours.
pub fn parse_svg_path_d(d: &str) -> Vec<BezierPath> {
    let tokens = tokenize_svg_path(d);
    let mut paths: Vec<BezierPath> = Vec::new();
    let mut cur_verts: Vec<BezierVertex> = Vec::new();
    let mut cur = [0.0f64; 2];
    let mut start = [0.0f64; 2];
    let mut last_ctrl: Option<[f64; 2]> = None;
    let mut last_cmd = '\0';
    let mut i = 0usize;

    let mut flush = |verts: &mut Vec<BezierVertex>, closed: bool| {
        if !verts.is_empty() {
            paths.push(BezierPath { vertices: std::mem::take(verts), closed });
        }
    };

    let read_num = |toks: &[SvgTok], idx: &mut usize| -> Option<f64> {
        if let Some(SvgTok::Num(v)) = toks.get(*idx) {
            *idx += 1;
            Some(*v)
        } else {
            None
        }
    };

    while i < tokens.len() {
        let cmd = match tokens[i] {
            SvgTok::Cmd(c) => {
                i += 1;
                c
            }
            SvgTok::Num(_) => match last_cmd {
                'M' => 'L',
                'm' => 'l',
                other if other != '\0' => other,
                _ => {
                    i += 1;
                    continue;
                }
            },
        };

        match cmd {
            'M' | 'm' => {
                if let (Some(x), Some(y)) = (read_num(&tokens, &mut i), read_num(&tokens, &mut i)) {
                    flush(&mut cur_verts, false);
                    cur = if cmd == 'm' { [cur[0] + x, cur[1] + y] } else { [x, y] };
                    start = cur;
                    cur_verts.push(BezierVertex::corner(cur[0], cur[1]));
                    last_ctrl = None;
                }
            }
            'L' | 'l' => {
                if let (Some(x), Some(y)) = (read_num(&tokens, &mut i), read_num(&tokens, &mut i)) {
                    cur = if cmd == 'l' { [cur[0] + x, cur[1] + y] } else { [x, y] };
                    cur_verts.push(BezierVertex::corner(cur[0], cur[1]));
                    last_ctrl = None;
                }
            }
            'H' | 'h' => {
                if let Some(x) = read_num(&tokens, &mut i) {
                    cur[0] = if cmd == 'h' { cur[0] + x } else { x };
                    cur_verts.push(BezierVertex::corner(cur[0], cur[1]));
                    last_ctrl = None;
                }
            }
            'V' | 'v' => {
                if let Some(y) = read_num(&tokens, &mut i) {
                    cur[1] = if cmd == 'v' { cur[1] + y } else { y };
                    cur_verts.push(BezierVertex::corner(cur[0], cur[1]));
                    last_ctrl = None;
                }
            }
            'C' | 'c' => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                ) {
                    let (c1, c2, end) = if cmd == 'c' {
                        ([cur[0] + x1, cur[1] + y1], [cur[0] + x2, cur[1] + y2], [cur[0] + x, cur[1] + y])
                    } else {
                        ([x1, y1], [x2, y2], [x, y])
                    };
                    if let Some(prev) = cur_verts.last_mut() {
                        prev.out_tangent = [c1[0] - prev.pos[0], c1[1] - prev.pos[1]];
                    }
                    cur_verts.push(BezierVertex::new(end, [c2[0] - end[0], c2[1] - end[1]], [0.0, 0.0]));
                    last_ctrl = Some(c2);
                    cur = end;
                }
            }
            'S' | 's' => {
                if let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                ) {
                    let c1 = match last_ctrl {
                        Some(lc) if matches!(last_cmd, 'C' | 'c' | 'S' | 's') => {
                            [2.0 * cur[0] - lc[0], 2.0 * cur[1] - lc[1]]
                        }
                        _ => cur,
                    };
                    let (c2, end) = if cmd == 's' {
                        ([cur[0] + x2, cur[1] + y2], [cur[0] + x, cur[1] + y])
                    } else {
                        ([x2, y2], [x, y])
                    };
                    if let Some(prev) = cur_verts.last_mut() {
                        prev.out_tangent = [c1[0] - prev.pos[0], c1[1] - prev.pos[1]];
                    }
                    cur_verts.push(BezierVertex::new(end, [c2[0] - end[0], c2[1] - end[1]], [0.0, 0.0]));
                    last_ctrl = Some(c2);
                    cur = end;
                }
            }
            'Q' | 'q' => {
                if let (Some(qx), Some(qy), Some(x), Some(y)) = (
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                ) {
                    let (q, end) = if cmd == 'q' {
                        ([cur[0] + qx, cur[1] + qy], [cur[0] + x, cur[1] + y])
                    } else {
                        ([qx, qy], [x, y])
                    };
                    // Exact degree elevation from quadratic to cubic Bezier
                    let c1 = [cur[0] + (2.0 / 3.0) * (q[0] - cur[0]), cur[1] + (2.0 / 3.0) * (q[1] - cur[1])];
                    let c2 = [end[0] + (2.0 / 3.0) * (q[0] - end[0]), end[1] + (2.0 / 3.0) * (q[1] - end[1])];
                    if let Some(prev) = cur_verts.last_mut() {
                        prev.out_tangent = [c1[0] - prev.pos[0], c1[1] - prev.pos[1]];
                    }
                    cur_verts.push(BezierVertex::new(end, [c2[0] - end[0], c2[1] - end[1]], [0.0, 0.0]));
                    last_ctrl = Some(q);
                    cur = end;
                }
            }
            'T' | 't' => {
                if let (Some(x), Some(y)) = (read_num(&tokens, &mut i), read_num(&tokens, &mut i)) {
                    let q = match last_ctrl {
                        Some(lc) if matches!(last_cmd, 'Q' | 'q' | 'T' | 't') => {
                            [2.0 * cur[0] - lc[0], 2.0 * cur[1] - lc[1]]
                        }
                        _ => cur,
                    };
                    let end = if cmd == 't' { [cur[0] + x, cur[1] + y] } else { [x, y] };
                    let c1 = [cur[0] + (2.0 / 3.0) * (q[0] - cur[0]), cur[1] + (2.0 / 3.0) * (q[1] - cur[1])];
                    let c2 = [end[0] + (2.0 / 3.0) * (q[0] - end[0]), end[1] + (2.0 / 3.0) * (q[1] - end[1])];
                    if let Some(prev) = cur_verts.last_mut() {
                        prev.out_tangent = [c1[0] - prev.pos[0], c1[1] - prev.pos[1]];
                    }
                    cur_verts.push(BezierVertex::new(end, [c2[0] - end[0], c2[1] - end[1]], [0.0, 0.0]));
                    last_ctrl = Some(q);
                    cur = end;
                }
            }
            'A' | 'a' => {
                if let (Some(_rx), Some(_ry), Some(_rot), Some(_la), Some(_sw), Some(x), Some(y)) = (
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                    read_num(&tokens, &mut i),
                ) {
                    cur = if cmd == 'a' { [cur[0] + x, cur[1] + y] } else { [x, y] };
                    cur_verts.push(BezierVertex::corner(cur[0], cur[1]));
                    last_ctrl = None;
                }
            }
            'Z' | 'z' => {
                // If last vertex duplicates start, merge its in_tangent onto vertex 0
                if cur_verts.len() > 1 {
                    let last = cur_verts.last().unwrap().pos;
                    if (last[0] - start[0]).abs() < 1e-6 && (last[1] - start[1]).abs() < 1e-6 {
                        let popped = cur_verts.pop().unwrap();
                        cur_verts[0].in_tangent = popped.in_tangent;
                    }
                }
                flush(&mut cur_verts, true);
                cur = start;
                last_ctrl = None;
            }
            _ => {}
        }
        last_cmd = cmd;
    }
    flush(&mut cur_verts, false);
    paths
}

enum SvgTok {
    Cmd(char),
    Num(f64),
}

fn tokenize_svg_path(d: &str) -> Vec<SvgTok> {
    let mut out = Vec::new();
    let bytes = d.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_whitespace() || c == ',' {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() {
            out.push(SvgTok::Cmd(c));
            i += 1;
            continue;
        }
        let start = i;
        if c == '+' || c == '-' {
            i += 1;
        }
        let mut seen_dot = false;
        let mut seen_exp = false;
        while i < bytes.len() {
            let ch = bytes[i] as char;
            if ch.is_ascii_digit() {
                i += 1;
            } else if ch == '.' && !seen_dot && !seen_exp {
                seen_dot = true;
                i += 1;
            } else if (ch == 'e' || ch == 'E') && !seen_exp {
                seen_exp = true;
                i += 1;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if i > start {
            if let Ok(v) = d[start..i].parse::<f64>() {
                out.push(SvgTok::Num(v));
            }
        } else {
            i += 1;
        }
    }
    out
}

fn scan_xml_tags(xml: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let inside = rest[..gt].trim();
        rest = &rest[gt + 1..];
        if inside.is_empty() || inside.starts_with('/') || inside.starts_with('!') || inside.starts_with('?') {
            continue;
        }
        let inside = inside.trim_end_matches('/').trim();
        let mut split = inside.splitn(2, |c: char| c.is_ascii_whitespace());
        let tag = split.next().unwrap_or("").to_string();
        let attr_str = split.next().unwrap_or("");
        out.push((tag, parse_xml_attrs(attr_str)));
    }
    out
}

fn parse_xml_attrs(s: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let k_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = s[k_start..i].trim().to_string();
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'=') {
            i += 1;
        }
        if i >= bytes.len() || key.is_empty() {
            break;
        }
        let quote = bytes[i];
        let val = if quote == b'"' || quote == b'\'' {
            i += 1;
            let v_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v = s[v_start..i].to_string();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let v_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            s[v_start..i].to_string()
        };
        attrs.push((key, val));
    }
    attrs
}

fn attr_get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

fn style_or_attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    if let Some(style) = attr_get(attrs, "style") {
        for decl in style.split(';') {
            if let Some((k, v)) = decl.split_once(':')
                && k.trim().eq_ignore_ascii_case(key)
            {
                return Some(v.trim());
            }
        }
    }
    attr_get(attrs, key)
}

fn parse_svg_number(s: &str) -> Option<f64> {
    let trimmed = s.trim().trim_end_matches("px").trim_end_matches("pt").trim_end_matches('%');
    trimmed.parse::<f64>().ok()
}

fn parse_svg_color(s: &str) -> Option<[f64; 4]> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0]);
        }
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0]);
        }
    }
    if let Some(inner) = t.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')) {
        let parts: Vec<f64> = inner.split(',').filter_map(|p| p.trim().parse::<f64>().ok()).collect();
        if parts.len() == 3 {
            return Some([parts[0] / 255.0, parts[1] / 255.0, parts[2] / 255.0, 1.0]);
        }
    }
    match t.to_ascii_lowercase().as_str() {
        "black" => Some([0.0, 0.0, 0.0, 1.0]),
        "white" => Some([1.0, 1.0, 1.0, 1.0]),
        "red" => Some([1.0, 0.0, 0.0, 1.0]),
        "green" => Some([0.0, 0.5, 0.0, 1.0]),
        "lime" => Some([0.0, 1.0, 0.0, 1.0]),
        "blue" => Some([0.0, 0.0, 1.0, 1.0]),
        "yellow" => Some([1.0, 1.0, 0.0, 1.0]),
        "cyan" => Some([0.0, 1.0, 1.0, 1.0]),
        "magenta" => Some([1.0, 0.0, 1.0, 1.0]),
        "gray" | "grey" => Some([0.5, 0.5, 0.5, 1.0]),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust Layered Photoshop PSD (`8BPS`) Importer -> Comp + FootageItems
// ---------------------------------------------------------------------------

/// Result of importing a layered Photoshop `.psd` document.
#[derive(Clone, Debug)]
pub struct PsdImportResult {
    pub comp: Comp,
    pub footage_items: Vec<FootageItem>,
    pub warnings: Vec<String>,
}

/// Imports an Adobe Photoshop `.psd` (`8BPS` v1) byte buffer into a [`Comp`] with one
/// [`LayerKind::Footage`] layer per PSD layer (preserving bounds, opacity, visibility, blend mode,
/// and raw/PackBits-compressed 8-bit RGB/RGBA pixels).
pub fn import_psd_as_comp(
    bytes: &[u8],
    comp_id: u64,
    name: &str,
    base_uid: u64,
    duration: f64,
) -> Result<PsdImportResult, String> {
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return Err("Invalid PSD signature (expected 8BPS)".to_string());
    }
    let version = u16::from_be_bytes([bytes[4], bytes[5]]);
    if version != 1 {
        return Err(format!("Unsupported PSD version {version} (expected 1)"));
    }
    let num_channels = u16::from_be_bytes([bytes[12], bytes[13]]);
    let height = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let width = u32::from_be_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    let depth = u16::from_be_bytes([bytes[22], bytes[23]]);
    let color_mode = u16::from_be_bytes([bytes[24], bytes[25]]);

    if width == 0 || height == 0 {
        return Err("PSD has zero dimensions".to_string());
    }
    if width > 16_384 || height > 16_384 || (width as u64).saturating_mul(height as u64) > 67_108_864 {
        return Err(format!("PSD dimensions {width}x{height} exceed safety limit"));
    }
    if depth != 8 {
        return Err(format!("PSD importer currently supports 8-bit channels (got {depth}-bit)"));
    }
    if color_mode != 3 && color_mode != 1 {
        return Err(format!("Unsupported PSD color mode {color_mode} (expected RGB=3 or Grayscale=1)"));
    }

    let mut pos = 26usize;
    let mut warnings = Vec::new();
    let mut comp = Comp::new(comp_id, name, width, height, FrameRate::FPS_30, duration);
    let mut footage_items = Vec::new();
    let mut next_uid = base_uid.max(1);
    let mut alloc = || {
        let id = next_uid;
        next_uid += 1;
        id
    };

    // 1. Color Mode Data
    let color_len = read_be_u32(bytes, &mut pos)? as usize;
    pos = pos.checked_add(color_len).filter(|&p| p <= bytes.len()).ok_or("Truncated PSD color mode section")?;

    // 2. Image Resources
    let res_len = read_be_u32(bytes, &mut pos)? as usize;
    pos = pos.checked_add(res_len).filter(|&p| p <= bytes.len()).ok_or("Truncated PSD image resources")?;

    // 3. Layer and Mask Information
    let lm_len = read_be_u32(bytes, &mut pos)? as usize;
    let lm_end = pos.checked_add(lm_len).filter(|&p| p <= bytes.len()).ok_or("Truncated PSD layer/mask section")?;

    if lm_len > 4 {
        let layer_info_len = read_be_u32(bytes, &mut pos)? as usize;
        if layer_info_len > 2 && pos + 2 <= lm_end {
            let raw_count = read_be_i16(bytes, &mut pos)?;
            let layer_count = raw_count.unsigned_abs() as usize;

            struct PsdLayerMeta {
                top: i32,
                left: i32,
                bottom: i32,
                right: i32,
                channels: Vec<(i16, usize)>,
                blend_mode: BlendMode,
                opacity: u8,
                visible: bool,
                name: String,
            }

            let mut metas = Vec::with_capacity(layer_count);
            for li in 0..layer_count {
                let top = read_be_i32(bytes, &mut pos)?;
                let left = read_be_i32(bytes, &mut pos)?;
                let bottom = read_be_i32(bytes, &mut pos)?;
                let right = read_be_i32(bytes, &mut pos)?;
                let ch_count = read_be_u16(bytes, &mut pos)? as usize;
                let mut chs = Vec::with_capacity(ch_count);
                for _ in 0..ch_count {
                    let cid = read_be_i16(bytes, &mut pos)?;
                    let clen = read_be_u32(bytes, &mut pos)? as usize;
                    chs.push((cid, clen));
                }
                if pos + 16 > lm_end {
                    return Err("Truncated PSD layer record".to_string());
                }
                let _sig = &bytes[pos..pos + 4]; // "8BIM"
                let bm_key = &bytes[pos + 4..pos + 8];
                let opacity = bytes[pos + 8];
                let _clipping = bytes[pos + 9];
                let flags = bytes[pos + 10];
                pos += 12;
                let extra_len = read_be_u32(bytes, &mut pos)? as usize;
                let extra_end = pos.checked_add(extra_len).filter(|&p| p <= lm_end).ok_or("Truncated PSD layer extra")?;

                // Extra: layer mask data, blending ranges, Pascal layer name
                let mut lname = format!("Layer {}", li + 1);
                let mut ep = pos;
                if ep + 4 <= extra_end {
                    let mask_len = read_be_u32(bytes, &mut ep)? as usize;
                    ep = (ep + mask_len).min(extra_end);
                }
                if ep + 4 <= extra_end {
                    let range_len = read_be_u32(bytes, &mut ep)? as usize;
                    ep = (ep + range_len).min(extra_end);
                }
                if ep < extra_end {
                    let nlen = bytes[ep] as usize;
                    ep += 1;
                    if ep + nlen <= extra_end && nlen > 0 {
                        lname = String::from_utf8_lossy(&bytes[ep..ep + nlen]).into_owned();
                    }
                }
                pos = extra_end;

                metas.push(PsdLayerMeta {
                    top,
                    left,
                    bottom,
                    right,
                    channels: chs,
                    blend_mode: psd_blend_mode(bm_key),
                    opacity,
                    visible: (flags & 0x02) == 0,
                    name: lname,
                });
            }

            // Decode each layer's channel image data (PSD stores bottom-to-top; comp layers are top-to-bottom)
            const MAX_PSD_TOTAL_PIXELS: u64 = 67_108_864;
            let mut total_psd_pixels: u64 = 0;
            let mut decoded_layers: Vec<(Layer, FootageItem)> = Vec::new();
            for meta in metas {
                let lw64 = ((meta.right as i64) - (meta.left as i64)).max(0);
                let lh64 = ((meta.bottom as i64) - (meta.top as i64)).max(0);
                let layer_px = (lw64 as u64).saturating_mul(lh64 as u64);
                total_psd_pixels = total_psd_pixels.saturating_add(layer_px);
                if lw64 > 16_384
                    || lh64 > 16_384
                    || layer_px > MAX_PSD_TOTAL_PIXELS
                    || total_psd_pixels > MAX_PSD_TOTAL_PIXELS
                {
                    return Err(format!(
                        "PSD layer dimensions {lw64}x{lh64} (cumulative {total_psd_pixels} px) exceed safe image limit"
                    ));
                }
                let lw = lw64 as u32;
                let lh = lh64 as u32;
                let pixel_count = (lw as usize) * (lh as usize);
                let mut img = ImageF32::filled(lw.max(1), lh.max(1), [0.0, 0.0, 0.0, 1.0]);

                for (cid, clen) in &meta.channels {
                    let ch_end = pos.checked_add(*clen).filter(|&p| p <= lm_end).ok_or("Truncated PSD channel data")?;
                    if *clen >= 2 && lw > 0 && lh > 0 {
                        let comp_type = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]);
                        let payload = &bytes[pos + 2..ch_end];
                        let plane = decode_psd_plane(payload, comp_type, lw as usize, lh as usize);
                        if let Ok(plane) = plane {
                            let target_ch = match *cid {
                                0 => Some(0usize),  // R (or Gray)
                                1 => Some(1usize),  // G
                                2 => Some(2usize),  // B
                                -1 => Some(3usize), // Alpha
                                _ => None,
                            };
                            if let Some(cidx) = target_ch {
                                for p in 0..pixel_count.min(plane.len()) {
                                    let v = plane[p] as f32 / 255.0;
                                    if color_mode == 1 && cidx == 0 {
                                        img.data[p * 4] = v;
                                        img.data[p * 4 + 1] = v;
                                        img.data[p * 4 + 2] = v;
                                    } else {
                                        img.data[p * 4 + cidx] = v;
                                    }
                                }
                            }
                        } else {
                            warnings.push(format!("Skipped unsupported compression in PSD layer '{}'", meta.name));
                        }
                    }
                    pos = ch_end;
                }

                let footage_id = alloc();
                let mut fitem = FootageItem::new(
                    footage_id,
                    format!("{name}/{}", meta.name),
                    PathBuf::from(format!("{name}.psd#{}", meta.name)),
                    FootageKind::Still,
                );
                fitem.width = img.width;
                fitem.height = img.height;
                fitem.cached_image = Some(img);

                let layer_uid = alloc();
                let mut layer = Layer::new_footage(layer_uid, &meta.name, footage_id, width, height, duration);
                layer.enabled = meta.visible;
                layer.blend_mode = meta.blend_mode;
                layer.transform.opacity.value = PropValue::Scalar(meta.opacity as f64 * 100.0 / 255.0);
                layer.transform.anchor_point.value = PropValue::Vec3([lw as f64 * 0.5, lh as f64 * 0.5, 0.0]);
                layer.transform.position.value =
                    PropValue::Vec3([meta.left as f64 + lw as f64 * 0.5, meta.top as f64 + lh as f64 * 0.5, 0.0]);
                decoded_layers.push((layer, fitem));
            }
            // Reverse so top-most PSD layer is index 0 in Comp
            for (layer, fitem) in decoded_layers.into_iter().rev() {
                comp.layers.push(layer);
                footage_items.push(fitem);
            }
        }
    }

    pos = lm_end;

    // 4. Merged Image Data fallback if PSD had no separate layers
    if comp.layers.is_empty() && pos + 2 <= bytes.len() {
        let comp_type = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]);
        let payload = &bytes[pos + 2..];
        let chs = (num_channels as usize).min(4);
        if let Ok(planes) = decode_psd_merged(payload, comp_type, width as usize, height as usize, chs) {
            let mut img = ImageF32::filled(width, height, [0.0, 0.0, 0.0, 1.0]);
            let pc = (width as usize) * (height as usize);
            for (c, plane) in planes.iter().enumerate() {
                for p in 0..pc.min(plane.len()) {
                    let v = plane[p] as f32 / 255.0;
                    if color_mode == 1 && c == 0 {
                        img.data[p * 4] = v;
                        img.data[p * 4 + 1] = v;
                        img.data[p * 4 + 2] = v;
                    } else if c < 4 {
                        img.data[p * 4 + c] = v;
                    }
                }
            }
            let fid = alloc();
            let mut fitem = FootageItem::new(fid, format!("{name} (Merged)"), PathBuf::from(format!("{name}.psd")), FootageKind::Still);
            fitem.width = width;
            fitem.height = height;
            fitem.cached_image = Some(img);
            let mut layer = Layer::new_footage(alloc(), "Background", fid, width, height, duration);
            layer.transform.anchor_point.value = PropValue::Vec3([width as f64 * 0.5, height as f64 * 0.5, 0.0]);
            comp.layers.push(layer);
            footage_items.push(fitem);
        }
    }

    Ok(PsdImportResult { comp, footage_items, warnings })
}

fn decode_psd_plane(payload: &[u8], comp_type: u16, w: usize, h: usize) -> Result<Vec<u8>, String> {
    match comp_type {
        0 => {
            let n = w * h;
            if payload.len() < n {
                return Err("Truncated raw PSD plane".to_string());
            }
            Ok(payload[..n].to_vec())
        }
        1 => {
            // PackBits RLE: h x u16 BE scanline byte counts followed by RLE scanlines
            let table_bytes = h * 2;
            if payload.len() < table_bytes {
                return Err("Truncated PSD PackBits table".to_string());
            }
            let mut cursor = table_bytes;
            let mut out = Vec::with_capacity(w * h);
            for row in 0..h {
                let row_len = u16::from_be_bytes([payload[row * 2], payload[row * 2 + 1]]) as usize;
                let row_end = (cursor + row_len).min(payload.len());
                decode_packbits(&payload[cursor..row_end], w, &mut out);
                cursor = row_end;
            }
            Ok(out)
        }
        other => Err(format!("Unsupported PSD compression {other}")),
    }
}

fn decode_psd_merged(payload: &[u8], comp_type: u16, w: usize, h: usize, channels: usize) -> Result<Vec<Vec<u8>>, String> {
    let mut planes = Vec::with_capacity(channels);
    match comp_type {
        0 => {
            let plane_len = w * h;
            for c in 0..channels {
                let start = c * plane_len;
                let end = start + plane_len;
                if end > payload.len() {
                    return Err("Truncated raw merged PSD".to_string());
                }
                planes.push(payload[start..end].to_vec());
            }
        }
        1 => {
            let total_rows = channels * h;
            let table_bytes = total_rows * 2;
            if payload.len() < table_bytes {
                return Err("Truncated merged PSD PackBits table".to_string());
            }
            let mut cursor = table_bytes;
            for c in 0..channels {
                let mut plane = Vec::with_capacity(w * h);
                for row in 0..h {
                    let t_idx = (c * h + row) * 2;
                    let row_len = u16::from_be_bytes([payload[t_idx], payload[t_idx + 1]]) as usize;
                    let row_end = (cursor + row_len).min(payload.len());
                    decode_packbits(&payload[cursor..row_end], w, &mut plane);
                    cursor = row_end;
                }
                planes.push(plane);
            }
        }
        other => return Err(format!("Unsupported merged PSD compression {other}")),
    }
    Ok(planes)
}

fn decode_packbits(src: &[u8], expected_row: usize, out: &mut Vec<u8>) {
    let start_len = out.len();
    let mut i = 0usize;
    while i < src.len() && out.len() - start_len < expected_row {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = (n as usize) + 1;
            let take = count.min(src.len().saturating_sub(i));
            out.extend_from_slice(&src[i..i + take]);
            i += take;
        } else if n != -128 {
            let count = (1 - (n as i32)) as usize;
            if i < src.len() {
                let v = src[i];
                i += 1;
                out.resize(out.len() + count, v);
            }
        }
    }
    while out.len() - start_len < expected_row {
        out.push(0);
    }
    out.truncate(start_len + expected_row);
}

fn psd_blend_mode(key: &[u8]) -> BlendMode {
    match key {
        b"norm" => BlendMode::Normal,
        b"diss" => BlendMode::Dissolve,
        b"dark" => BlendMode::Darken,
        b"mul " => BlendMode::Multiply,
        b"idiv" => BlendMode::ColorBurn,
        b"lbrn" => BlendMode::LinearBurn,
        b"dkCl" => BlendMode::DarkerColor,
        b"lite" => BlendMode::Lighten,
        b"scrn" => BlendMode::Screen,
        b"div " => BlendMode::ColorDodge,
        b"lddg" => BlendMode::LinearDodge,
        b"lgCl" => BlendMode::LighterColor,
        b"over" => BlendMode::Overlay,
        b"sLit" => BlendMode::SoftLight,
        b"hLit" => BlendMode::HardLight,
        b"vLit" => BlendMode::VividLight,
        b"lLit" => BlendMode::LinearLight,
        b"pLit" => BlendMode::PinLight,
        b"hMix" => BlendMode::HardMix,
        b"diff" => BlendMode::Difference,
        b"smud" => BlendMode::Exclusion,
        b"fsub" => BlendMode::Subtract,
        b"fdiv" => BlendMode::Divide,
        b"hue " => BlendMode::Hue,
        b"sat " => BlendMode::Saturation,
        b"colr" => BlendMode::Color,
        b"lum " => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

fn read_be_u16(b: &[u8], pos: &mut usize) -> Result<u16, String> {
    if *pos + 2 > b.len() {
        return Err("Unexpected EOF reading u16".to_string());
    }
    let v = u16::from_be_bytes([b[*pos], b[*pos + 1]]);
    *pos += 2;
    Ok(v)
}

fn read_be_i16(b: &[u8], pos: &mut usize) -> Result<i16, String> {
    read_be_u16(b, pos).map(|v| v as i16)
}

fn read_be_u32(b: &[u8], pos: &mut usize) -> Result<u32, String> {
    if *pos + 4 > b.len() {
        return Err("Unexpected EOF reading u32".to_string());
    }
    let v = u32::from_be_bytes([b[*pos], b[*pos + 1], b[*pos + 2], b[*pos + 3]]);
    *pos += 4;
    Ok(v)
}

fn read_be_i32(b: &[u8], pos: &mut usize) -> Result<i32, String> {
    read_be_u32(b, pos).map(|v| v as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_formats_roundtrip_png_jpeg_tiff_tga_bmp_hdr() {
        let mut img = ImageF32::filled(8, 6, [0.25, 0.5, 0.75, 1.0]);
        img.set_pixel(2, 2, [1.0, 0.0, 0.0, 0.5]);

        let png = encode_png(&img).unwrap();
        assert_eq!(decode_image_bytes(&png).unwrap().width, 8);

        let jpg = encode_jpeg(&img, 95).unwrap();
        assert_eq!(decode_image_bytes(&jpg).unwrap().height, 6);

        let tiff = encode_tiff(&img).unwrap();
        assert_eq!(decode_image_bytes(&tiff).unwrap().width, 8);

        let tga32 = encode_tga(&img, true).unwrap();
        let dec_tga = decode_image_with_ext(&tga32, "tga").unwrap();
        assert!((dec_tga.get_pixel(2, 2)[0] - 1.0).abs() < 0.01);
        assert!((dec_tga.get_pixel(2, 2)[3] - 0.5).abs() < 0.02);

        let bmp = encode_bmp(&img).unwrap();
        assert_eq!(decode_image_bytes(&bmp).unwrap().width, 8);

        let hdr_src = ImageF32::filled(4, 4, [4.0, 2.0, 0.5, 1.0]);
        let hdr = encode_radiance_hdr(&hdr_src).unwrap();
        let dec_hdr = decode_image_bytes(&hdr).unwrap();
        assert!(dec_hdr.get_pixel(0, 0)[0] > 3.5);
    }

    #[test]
    fn dpx_10bit_reader_decodes_pixels() {
        let mut dpx = vec![0u8; 808 + 4 * 4];
        dpx[0..4].copy_from_slice(b"SDPX");
        dpx[4..8].copy_from_slice(&808u32.to_be_bytes());
        dpx[772..776].copy_from_slice(&2u32.to_be_bytes()); // width
        dpx[776..780].copy_from_slice(&2u32.to_be_bytes()); // height
        dpx[800] = 50; // RGB
        dpx[803] = 10; // 10-bit
        dpx[804..806].copy_from_slice(&1u16.to_be_bytes()); // Method A
        let word: u32 = (1023 << 22) | (512 << 12) | (0 << 2);
        for p in 0..4 {
            dpx[808 + p * 4..808 + p * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        let decoded = read_dpx_or_cineon(&dpx, false).unwrap();
        assert_eq!(decoded.width, 2);
        assert_eq!(decoded.bit_depth, 10);
        let px = decoded.image.get_pixel(0, 0);
        assert!((px[0] - 1.0).abs() < 0.01);
        assert!((px[1] - 0.5).abs() < 0.01);
    }

    #[test]
    fn svg_imports_paths_and_primitives_as_shape_layer() {
        let svg = r##"<svg viewBox="0 0 200 100">
            <rect id="BG" x="10" y="10" width="80" height="40" rx="5" fill="#ff0000" stroke="#00ff00" stroke-width="2" />
            <path id="Curve" d="M 10 10 C 20 0, 40 0, 50 10 L 50 50 Z" fill="#0000ff" />
            <circle id="Dot" cx="150" cy="50" r="20" fill="white" />
        </svg>"##;
        let layer = import_svg_as_shape_layer(svg, 7, "Logo", 5.0).unwrap();
        assert_eq!(layer.shapes.len(), 3);
    }

    #[test]
    fn psd_layered_importer_reads_layers_and_pixels() {
        // Construct a minimal valid 2x2 8-bit RGB PSD with 1 layer ("RedBox", Multiply, opacity 128)
        let mut psd = Vec::new();
        psd.extend_from_slice(b"8BPS");
        psd.extend_from_slice(&1u16.to_be_bytes());
        psd.extend_from_slice(&[0u8; 6]);
        psd.extend_from_slice(&3u16.to_be_bytes()); // channels
        psd.extend_from_slice(&2u32.to_be_bytes()); // height
        psd.extend_from_slice(&2u32.to_be_bytes()); // width
        psd.extend_from_slice(&8u16.to_be_bytes()); // depth
        psd.extend_from_slice(&3u16.to_be_bytes()); // RGB
        psd.extend_from_slice(&0u32.to_be_bytes()); // color mode len
        psd.extend_from_slice(&0u32.to_be_bytes()); // image resources len

        let mut layer_info = Vec::new();
        layer_info.extend_from_slice(&1i16.to_be_bytes()); // 1 layer
        layer_info.extend_from_slice(&0i32.to_be_bytes()); // top
        layer_info.extend_from_slice(&0i32.to_be_bytes()); // left
        layer_info.extend_from_slice(&2i32.to_be_bytes()); // bottom
        layer_info.extend_from_slice(&2i32.to_be_bytes()); // right
        layer_info.extend_from_slice(&3u16.to_be_bytes()); // 3 channels (R,G,B)
        for cid in 0i16..3 {
            layer_info.extend_from_slice(&cid.to_be_bytes());
            layer_info.extend_from_slice(&6u32.to_be_bytes()); // 2 bytes comp + 4 bytes pixels
        }
        layer_info.extend_from_slice(b"8BIMmul ");
        layer_info.push(128); // opacity ~50%
        layer_info.push(0); // clipping
        layer_info.push(0); // flags (visible)
        layer_info.push(0); // filler
        let mut extra = Vec::new();
        extra.extend_from_slice(&0u32.to_be_bytes()); // mask len
        extra.extend_from_slice(&0u32.to_be_bytes()); // blending ranges len
        extra.push(6); // pascal string len
        extra.extend_from_slice(b"RedBox");
        extra.push(0); // pad to 4
        layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        layer_info.extend_from_slice(&extra);
        // Channel image data (comp=0 raw): R=255, G=0, B=0
        layer_info.extend_from_slice(&0u16.to_be_bytes());
        layer_info.extend_from_slice(&[255, 255, 255, 255]);
        layer_info.extend_from_slice(&0u16.to_be_bytes());
        layer_info.extend_from_slice(&[0, 0, 0, 0]);
        layer_info.extend_from_slice(&0u16.to_be_bytes());
        layer_info.extend_from_slice(&[0, 0, 0, 0]);

        let lm_len = 4 + layer_info.len();
        psd.extend_from_slice(&(lm_len as u32).to_be_bytes());
        psd.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
        psd.extend_from_slice(&layer_info);
        // Merged image (raw)
        psd.extend_from_slice(&0u16.to_be_bytes());
        psd.extend_from_slice(&[0u8; 12]);

        let res = import_psd_as_comp(&psd, 1, "Poster", 100, 5.0).unwrap();
        assert_eq!(res.comp.layers.len(), 1);
        assert_eq!(res.comp.layers[0].name, "RedBox");
        assert_eq!(res.comp.layers[0].blend_mode, BlendMode::Multiply);
        let cached = res.footage_items[0].cached_image.as_ref().unwrap();
        assert!((cached.get_pixel(0, 0)[0] - 1.0).abs() < 1e-4);
    }
}
