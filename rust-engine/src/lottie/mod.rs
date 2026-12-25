//! Bidirectional Lottie JSON (`.json`) and dotLottie (`.lottie` ZIP) Engine.

#![forbid(unsafe_code)]

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use crate::model::{BlendMode, MaskMode, TrackMatteType};

pub mod export;
pub mod import;

pub use export::{LottieExportReport, export_comp_to_dotlottie, export_comp_to_lottie};
pub use import::{LottieImportReport, import_dotlottie, import_lottie_json};

/// Maps RattleFX [`BlendMode`] to standard Bodymovin/Lottie `bm` integer (`0..=15`).
/// Returns `(bm_code, exact_match)`.
pub fn blend_mode_to_lottie(mode: BlendMode) -> (u8, bool) {
    match mode {
        BlendMode::Normal => (0, true),
        BlendMode::Multiply => (1, true),
        BlendMode::Screen => (2, true),
        BlendMode::Overlay => (3, true),
        BlendMode::Darken => (4, true),
        BlendMode::Lighten => (5, true),
        BlendMode::ColorDodge | BlendMode::ClassicColorDodge => (6, true),
        BlendMode::ColorBurn | BlendMode::ClassicColorBurn => (7, true),
        BlendMode::HardLight => (8, true),
        BlendMode::SoftLight => (9, true),
        BlendMode::Difference | BlendMode::ClassicDifference => (10, true),
        BlendMode::Exclusion => (11, true),
        BlendMode::Hue => (12, true),
        BlendMode::Saturation => (13, true),
        BlendMode::Color => (14, true),
        BlendMode::Luminosity => (15, true),
        BlendMode::Add | BlendMode::LinearDodge => (2, false),
        _ => (0, false),
    }
}

/// Maps Bodymovin/Lottie `bm` integer (`0..=15`) to RattleFX [`BlendMode`].
pub fn lottie_to_blend_mode(bm: i64) -> BlendMode {
    match bm {
        1 => BlendMode::Multiply,
        2 => BlendMode::Screen,
        3 => BlendMode::Overlay,
        4 => BlendMode::Darken,
        5 => BlendMode::Lighten,
        6 => BlendMode::ColorDodge,
        7 => BlendMode::ColorBurn,
        8 => BlendMode::HardLight,
        9 => BlendMode::SoftLight,
        10 => BlendMode::Difference,
        11 => BlendMode::Exclusion,
        12 => BlendMode::Hue,
        13 => BlendMode::Saturation,
        14 => BlendMode::Color,
        15 => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

/// Maps RattleFX [`MaskMode`] to Lottie mask mode string.
pub fn mask_mode_to_lottie(mode: MaskMode) -> &'static str {
    match mode {
        MaskMode::None => "n",
        MaskMode::Add => "a",
        MaskMode::Subtract => "s",
        MaskMode::Intersect => "i",
        MaskMode::Lighten => "l",
        MaskMode::Darken => "d",
        MaskMode::Difference => "f",
    }
}

/// Maps Lottie mask mode string to RattleFX [`MaskMode`].
pub fn lottie_to_mask_mode(mode: &str) -> MaskMode {
    match mode {
        "n" => MaskMode::None,
        "s" => MaskMode::Subtract,
        "i" => MaskMode::Intersect,
        "l" => MaskMode::Lighten,
        "d" => MaskMode::Darken,
        "f" => MaskMode::Difference,
        _ => MaskMode::Add,
    }
}

/// Maps RattleFX [`TrackMatteType`] to Lottie `tt` integer (`1..=4`), or `None`.
pub fn track_matte_to_lottie(tt: TrackMatteType) -> Option<u8> {
    match tt {
        TrackMatteType::None => None,
        TrackMatteType::Alpha => Some(1),
        TrackMatteType::AlphaInverted => Some(2),
        TrackMatteType::Luma => Some(3),
        TrackMatteType::LumaInverted => Some(4),
    }
}

/// Maps Lottie `tt` integer (`1..=4`) to RattleFX [`TrackMatteType`].
pub fn lottie_to_track_matte(tt: i64) -> TrackMatteType {
    match tt {
        1 => TrackMatteType::Alpha,
        2 => TrackMatteType::AlphaInverted,
        3 => TrackMatteType::Luma,
        4 => TrackMatteType::LumaInverted,
        _ => TrackMatteType::None,
    }
}

// ---------------------------------------------------------------------------
// Minimal Pure-Rust ZIP Writer & Reader (using flate2 Deflate) for `.lottie`
// ---------------------------------------------------------------------------

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Writes a valid ZIP archive containing `(path, data)` entries compressed with Deflate (method 8).
pub(crate) fn write_zip_entries(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    struct CentralDirEntry {
        name: Vec<u8>,
        crc: u32,
        comp_size: u32,
        uncomp_size: u32,
        method: u16,
        local_offset: u32,
    }
    let mut central = Vec::with_capacity(entries.len());

    for &(name, data) in entries {
        let crc = crc32_ieee(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).map_err(|e| format!("ZIP deflate error: {e}"))?;
        let deflated = enc.finish().map_err(|e| format!("ZIP deflate finish error: {e}"))?;
        let (method, payload) = if deflated.len() < data.len() { (8u16, deflated) } else { (0u16, data.to_vec()) };
        let name_bytes = name.as_bytes().to_vec();
        let local_offset = out.len() as u32;

        // Local File Header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&name_bytes);
        out.extend_from_slice(&payload);

        central.push(CentralDirEntry {
            name: name_bytes,
            crc,
            comp_size: payload.len() as u32,
            uncomp_size: data.len() as u32,
            method,
            local_offset,
        });
    }

    let cd_offset = out.len() as u32;
    for c in &central {
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&c.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&c.crc.to_le_bytes());
        out.extend_from_slice(&c.comp_size.to_le_bytes());
        out.extend_from_slice(&c.uncomp_size.to_le_bytes());
        out.extend_from_slice(&(c.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&c.local_offset.to_le_bytes());
        out.extend_from_slice(&c.name);
    }
    let cd_size = (out.len() as u32) - cd_offset;

    // End of Central Directory Record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk num
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&(central.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    Ok(out)
}

/// Reads all `(path, uncompressed_bytes)` entries from a ZIP archive (Store method 0 or Deflate method 8).
pub(crate) fn read_zip_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    // Locate End of Central Directory (0x06054b50) scanning backwards from end
    if bytes.len() < 22 {
        return Err("Invalid ZIP archive (too short)".to_string());
    }
    let search_start = bytes.len().saturating_sub(65_557);
    let eocd_pos = (search_start..=bytes.len() - 22)
        .rev()
        .find(|&p| &bytes[p..p + 4] == b"PK\x05\x06")
        .ok_or("Invalid dotLottie ZIP: EOCD signature not found")?;

    let entries_count = u16::from_le_bytes([bytes[eocd_pos + 10], bytes[eocd_pos + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        bytes[eocd_pos + 16],
        bytes[eocd_pos + 17],
        bytes[eocd_pos + 18],
        bytes[eocd_pos + 19],
    ]) as usize;

    const MAX_ZIP_ENTRY_BYTES: usize = 32 * 1024 * 1024;
    const MAX_ZIP_TOTAL_BYTES: usize = 64 * 1024 * 1024;
    let mut out = Vec::with_capacity(entries_count.min(1024));
    let mut total_uncompressed: usize = 0;
    let mut pos = cd_offset;
    for _ in 0..entries_count {
        let Some(hdr_end) = pos.checked_add(46) else {
            return Err("Corrupt dotLottie ZIP central directory offset".to_string());
        };
        if hdr_end > bytes.len() || &bytes[pos..pos + 4] != b"PK\x01\x02" {
            return Err("Corrupt dotLottie ZIP central directory entry".to_string());
        }
        let method = u16::from_le_bytes([bytes[pos + 10], bytes[pos + 11]]);
        let comp_size = u32::from_le_bytes([bytes[pos + 20], bytes[pos + 21], bytes[pos + 22], bytes[pos + 23]]) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 30], bytes[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([bytes[pos + 32], bytes[pos + 33]]) as usize;
        let local_off = u32::from_le_bytes([bytes[pos + 42], bytes[pos + 43], bytes[pos + 44], bytes[pos + 45]]) as usize;
        let Some(name_end) = hdr_end.checked_add(name_len) else {
            return Err("Corrupt dotLottie ZIP entry name length".to_string());
        };
        if name_end > bytes.len() {
            return Err("Truncated dotLottie ZIP entry name".to_string());
        }
        let name = String::from_utf8_lossy(&bytes[hdr_end..name_end]).into_owned();
        let Some(next_pos) = name_end.checked_add(extra_len).and_then(|v| v.checked_add(comment_len)) else {
            return Err("Corrupt dotLottie ZIP central directory stride".to_string());
        };
        pos = next_pos;

        let Some(lh_end) = local_off.checked_add(30) else {
            return Err(format!("Corrupt ZIP local header offset for '{name}'"));
        };
        if lh_end > bytes.len() || &bytes[local_off..local_off + 4] != b"PK\x03\x04" {
            return Err(format!("Corrupt ZIP local header for '{name}'"));
        }
        let l_name_len = u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
        let l_extra_len = u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
        let Some(data_start) = lh_end.checked_add(l_name_len).and_then(|v| v.checked_add(l_extra_len)) else {
            return Err(format!("Corrupt ZIP payload offset for '{name}'"));
        };
        let Some(data_end) = data_start.checked_add(comp_size) else {
            return Err(format!("Corrupt ZIP payload size for '{name}'"));
        };
        if data_end > bytes.len() {
            return Err(format!("Truncated ZIP payload for '{name}'"));
        }
        let comp = &bytes[data_start..data_end];
        let data = match method {
            0 => {
                if comp.len() > MAX_ZIP_ENTRY_BYTES {
                    return Err(format!("dotLottie ZIP entry '{name}' exceeds 32 MiB limit"));
                }
                comp.to_vec()
            }
            8 => {
                let mut dec = DeflateDecoder::new(comp).take((MAX_ZIP_ENTRY_BYTES + 1) as u64);
                let mut buf = Vec::new();
                dec.read_to_end(&mut buf).map_err(|e| format!("ZIP inflate error for '{name}': {e}"))?;
                if buf.len() > MAX_ZIP_ENTRY_BYTES {
                    return Err(format!("dotLottie ZIP entry '{name}' exceeds 32 MiB inflate limit"));
                }
                buf
            }
            other => return Err(format!("Unsupported ZIP compression method {other} for '{name}'")),
        };
        total_uncompressed = total_uncompressed.saturating_add(data.len());
        if total_uncompressed > MAX_ZIP_TOTAL_BYTES {
            return Err("dotLottie ZIP total uncompressed payload exceeds 64 MiB limit".to_string());
        }
        out.push((name, data));
    }
    Ok(out)
}
