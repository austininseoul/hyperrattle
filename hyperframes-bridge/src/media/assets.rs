//! Local asset resolution and import into an engine [`Project`].
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rattlefx_engine::aep::import::{import_aep as read_aep, import_aepx};
use rattlefx_engine::compositor::shapes::render_shape_layer_scaled;
use rattlefx_engine::export::gif::decode_gif;
use rattlefx_engine::export::image_io::decode_image_with_ext;
#[cfg(test)]
use rattlefx_engine::export::image_io::encode_png;
use rattlefx_engine::lottie::import::{LottieImportReport, import_dotlottie, import_lottie_json};
use rattlefx_engine::model::{
    Comp, FootageItem, FootageKind, FrameRate, ImageF32, Layer, LineCap, LineJoin, Project, ProjectItem, PropValue, ShapeItem,
};
use serde_json::Value;

use crate::media::audio::decode_pcm;
use crate::media::svg::{flatten_scene, parse_svg};

/// Result of importing a time-based or nested asset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    /// Project item id: a footage item, or a comp for Lottie / AEP.
    pub item_id: u64,
    pub is_comp: bool,
    pub width: f64,
    pub height: f64,
    /// Seconds; `None` for stills.
    pub duration: Option<f64>,
    pub warnings: Vec<String>,
}

const MAX_SVG_RASTER: f64 = 4096.0;

/// Resolves a `src` (relative path, `file://`, `data:` URI, query/hash stripped) to a readable file.
/// `data:` payloads are materialised into a content-addressed temp file. `http(s)` is an error (no network).
pub fn resolve_src(src: &str, base_dir: Option<&Path>) -> Result<PathBuf, String> {
    let src = src.trim();
    let scheme = src.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    let scheme = scheme.as_deref();
    if scheme == Some("data") {
        return materialise_data_uri(src);
    }
    if matches!(scheme, Some("http" | "https" | "blob" | "ftp")) || src.starts_with("//") {
        return Err(format!("remote asset not supported (no network): {}", short(src)));
    }
    let mut raw = src;
    if scheme == Some("file") {
        raw = src.get(5..).unwrap_or_default();
        if let Some(authority) = raw.strip_prefix("//") {
            raw = authority.strip_prefix("localhost").unwrap_or(authority);
        }
    }
    let raw = raw.split(['?', '#']).next().unwrap_or_default();
    if raw.is_empty() {
        return Err(format!("empty asset src: {}", short(src)));
    }
    let decoded = String::from_utf8(percent_decode(raw)).map_err(|_| format!("asset src is not UTF-8: {}", short(src)))?;
    let path = Path::new(&decoded);
    let base = base_dir.unwrap_or(Path::new("."));
    let mut candidate = base.join(path);
    // A leading `/` in HTML is relative to the project root; real absolute paths still work.
    if path.is_absolute() && scheme != Some("file") {
        let rooted = base.join(decoded.trim_start_matches('/'));
        if rooted.is_file() {
            candidate = rooted;
        }
    }
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(format!("asset not found: {} (looked at {})", short(src), candidate.display()))
    }
}

fn short(src: &str) -> String {
    match src.char_indices().nth(120) {
        Some((end, _)) => format!("{}...", src.get(..end).unwrap_or_default()),
        None => src.to_string(),
    }
}

pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.as_bytes();
    while let Some((&b, rest)) = bytes.split_first() {
        let hex = |c: u8| char::from(c).to_digit(16);
        if b == b'%'
            && let Some((&[h, l], after)) = rest.split_first_chunk::<2>()
            && let (Some(h), Some(l)) = (hex(h), hex(l))
        {
            out.push((h * 16 + l) as u8);
            bytes = after;
        } else {
            out.push(b);
            bytes = rest;
        }
    }
    out
}

fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in input.iter().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = ((acc << 6) | u32::from(v)) & 0x00ff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn decode_data_uri(src: &str) -> Result<(Vec<u8>, &'static str), String> {
    let bad = |why: &str| format!("invalid data URI ({why}): {}", short(src));
    let (meta, payload) = src.get(5..).and_then(|s| s.split_once(',')).ok_or_else(|| bad("missing ','"))?;
    let meta = meta.to_ascii_lowercase();
    let mut bytes = percent_decode(payload);
    if meta.split(';').any(|p| p.trim() == "base64") {
        bytes = base64_decode(&bytes).ok_or_else(|| bad("bad base64"))?;
    }
    let ext = match meta.split(';').next().unwrap_or_default().trim() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/aiff" | "audio/x-aiff" => "aiff",
        "audio/mpeg" => "mp3",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        _ => sniff_extension(&bytes),
    };
    Ok((bytes, ext))
}

fn virtual_mem_path(bytes: &[u8], ext: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    PathBuf::from(format!("mem://hyperframes-bridge/{:016x}-{}.{ext}", hasher.finish(), bytes.len()))
}

fn materialise_data_uri(src: &str) -> Result<PathBuf, String> {
    let (bytes, ext) = decode_data_uri(src)?;
    write_temp(&bytes, ext)
}

fn sniff_extension(bytes: &[u8]) -> &'static str {
    let trimmed = bytes.trim_ascii_start();
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        "jpg"
    } else if bytes.starts_with(b"\x1a\x45\xdf\xa3") {
        "webm"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.starts_with(b"PK\x03\x04") {
        "lottie"
    } else if bytes.starts_with(b"RIFF") {
        if bytes.get(8..12) == Some(b"WEBP".as_slice()) { "webp" } else { "wav" }
    } else if trimmed.starts_with(b"{") {
        "json"
    } else if trimmed.starts_with(b"<") {
        "svg"
    } else {
        "bin"
    }
}

/// Writes `bytes` to a content-addressed temp file, atomically.
fn write_temp(bytes: &[u8], ext: &str) -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    let dir = std::env::temp_dir().join("hyperframes-bridge");
    let path = dir.join(format!("{:016x}-{}.{ext}", hasher.finish(), bytes.len()));
    if std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64) {
        return Ok(path);
    }
    let temp = dir.join(format!(".{}-{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&temp, bytes))
        .and_then(|()| std::fs::rename(&temp, &path))
        .map_err(|e| format!("cannot write temp asset {}: {e}", path.display()))?;
    Ok(path)
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn load(src: &str, base: Option<&Path>) -> Result<(PathBuf, Vec<u8>), String> {
    let trimmed = src.trim();
    if trimmed.split_once(':').is_some_and(|(s, _)| s.eq_ignore_ascii_case("data")) {
        let (bytes, ext) = decode_data_uri(trimmed)?;
        let path = virtual_mem_path(&bytes, ext);
        return Ok((path, bytes));
    }
    let path = resolve_src(src, base)?;
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", short(src)))?;
    Ok((path, bytes))
}

/// Reads only the MP4/MOV `moov` box by seeking past `mdat` payloads, avoiding multi-MB reads.
fn mp4_info_file(path: &Path) -> Option<MediaInfo> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    let mut head = [0u8; 8];
    while pos + 8 <= file_len {
        f.read_exact(&mut head).ok()?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let mut header_len = 8u64;
        if size == 1 {
            let mut ext = [0u8; 8];
            f.read_exact(&mut ext).ok()?;
            size = u64::from_be_bytes(ext);
            header_len = 16;
        } else if size == 0 {
            size = file_len.saturating_sub(pos);
        }
        if size < header_len || pos.saturating_add(size) > file_len {
            break;
        }
        let payload_len = size - header_len;
        if &head[4..8] == b"moov" {
            if payload_len > 32 * 1024 * 1024 {
                return None;
            }
            let p_usize = usize::try_from(payload_len).ok()?;
            let mut buf = Vec::with_capacity(8 + p_usize);
            let box_sz = u32::try_from(8 + payload_len).ok()?;
            buf.extend_from_slice(&box_sz.to_be_bytes());
            buf.extend_from_slice(b"moov");
            buf.resize(8 + p_usize, 0);
            f.read_exact(&mut buf[8..]).ok()?;
            return Some(mp4_info(&buf));
        }
        pos = pos.saturating_add(size);
        f.seek(SeekFrom::Start(pos)).ok()?;
    }
    None
}

/// Fast header-only dimension probe for PNG, JPEG, GIF, and WebP without decoding image pixels.
fn probe_image_header_size(path: &Path) -> Option<(f64, f64)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 65_536];
    let n = f.read(&mut buf).ok()?;
    let b = &buf[..n];
    // PNG: 8-byte signature + IHDR chunk (width @ 16..20, height @ 20..24)
    if b.len() >= 24 && b.starts_with(b"\x89PNG\r\n\x1a\n") && &b[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
        let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
        return (w > 0 && h > 0).then_some((f64::from(w), f64::from(h)));
    }
    // GIF: GIF87a / GIF89a + little-endian u16 width @ 6..8, height @ 8..10
    if b.len() >= 10 && (b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([b[6], b[7]]);
        let h = u16::from_le_bytes([b[8], b[9]]);
        return (w > 0 && h > 0).then_some((f64::from(w), f64::from(h)));
    }
    // WebP: RIFF....WEBP + VP8X / VP8L / VP8
    if b.len() >= 30 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        if &b[12..16] == b"VP8X" {
            let w = 1 + (u32::from(b[24]) | (u32::from(b[25]) << 8) | (u32::from(b[26]) << 16));
            let h = 1 + (u32::from(b[27]) | (u32::from(b[28]) << 8) | (u32::from(b[29]) << 16));
            return Some((f64::from(w), f64::from(h)));
        }
        if &b[12..16] == b"VP8L" && b[20] == 0x2f {
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
            let w = (bits & 0x3fff) + 1;
            let h = ((bits >> 14) & 0x3fff) + 1;
            return Some((f64::from(w), f64::from(h)));
        }
        if &b[12..16] == b"VP8 " && b[23] == 0x9d && b[24] == 0x01 && b[25] == 0x2a {
            let w = u16::from_le_bytes([b[26], b[27]]) & 0x3fff;
            let h = u16::from_le_bytes([b[28], b[29]]) & 0x3fff;
            return (w > 0 && h > 0).then_some((f64::from(w), f64::from(h)));
        }
    }
    // JPEG: SOI (FF D8) followed by marker segments until SOF0..SOF15
    if b.len() >= 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2usize;
        while i + 3 < b.len() {
            if b[i] != 0xFF {
                break;
            }
            while i < b.len() && b[i] == 0xFF {
                i += 1;
            }
            if i >= b.len() {
                break;
            }
            let marker = b[i];
            i += 1;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
                continue;
            }
            if i + 2 > b.len() {
                break;
            }
            let seg_len = usize::from(u16::from_be_bytes([b[i], b[i + 1]]));
            if seg_len < 2 {
                break;
            }
            let is_sof = matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF);
            if is_sof {
                if i + 7 <= b.len() {
                    let h = u16::from_be_bytes([b[i + 3], b[i + 4]]);
                    let w = u16::from_be_bytes([b[i + 5], b[i + 6]]);
                    return (w > 0 && h > 0).then_some((f64::from(w), f64::from(h)));
                }
                break;
            }
            i = i.saturating_add(seg_len);
        }
    }
    None
}

/// Natural pixel size of an image / svg / lottie / video source.
pub fn natural_size(src: &str, base_dir: Option<&Path>) -> Option<(f64, f64)> {
    let trimmed = src.trim();
    if trimmed.split_once(':').is_some_and(|(s, _)| s.eq_ignore_ascii_case("data")) {
        let (bytes, ext) = decode_data_uri(trimmed).ok()?;
        return match ext {
            "mp4" | "m4v" | "mov" => mp4_info(&bytes).size,
            "svg" => svg_size(&String::from_utf8_lossy(&bytes)),
            "json" => {
                let root: Value = serde_json::from_slice(&bytes).ok()?;
                Some((root.get("w")?.as_f64()?, root.get("h")?.as_f64()?))
            }
            "lottie" => {
                let report = import_dotlottie(&bytes, 1).ok()?;
                Some((f64::from(report.comp.width), f64::from(report.comp.height)))
            }
            "webm" | "mkv" => webm_info(&bytes).size,
            ext => {
                let image = decode_image_with_ext(&bytes, ext).ok()?;
                Some((f64::from(image.width), f64::from(image.height)))
            }
        };
    }
    let path = resolve_src(src, base_dir).ok()?;
    match extension(&path).as_str() {
        "mp4" | "m4v" | "mov" => {
            if let Some(info) = mp4_info_file(&path) {
                return info.size;
            }
            let bytes = std::fs::read(&path).ok()?;
            mp4_info(&bytes).size
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" => {
            if let Some(sz) = probe_image_header_size(&path) {
                return Some(sz);
            }
            let bytes = std::fs::read(&path).ok()?;
            let image = decode_image_with_ext(&bytes, &extension(&path)).ok()?;
            Some((f64::from(image.width), f64::from(image.height)))
        }
        "svg" => {
            let bytes = std::fs::read(&path).ok()?;
            svg_size(&String::from_utf8_lossy(&bytes))
        }
        "json" => {
            let bytes = std::fs::read(&path).ok()?;
            let root: Value = serde_json::from_slice(&bytes).ok()?;
            Some((root.get("w")?.as_f64()?, root.get("h")?.as_f64()?))
        }
        "lottie" => {
            let bytes = std::fs::read(&path).ok()?;
            let report = import_dotlottie(&bytes, 1).ok()?;
            Some((f64::from(report.comp.width), f64::from(report.comp.height)))
        }
        "webm" | "mkv" => {
            let bytes = std::fs::read(&path).ok()?;
            webm_info(&bytes).size
        }
        ext => {
            if let Some(sz) = probe_image_header_size(&path) {
                return Some(sz);
            }
            let bytes = std::fs::read(&path).ok()?;
            let image = decode_image_with_ext(&bytes, ext).ok()?;
            Some((f64::from(image.width), f64::from(image.height)))
        }
    }
}

/// Natural duration in seconds of audio / video / lottie / gif.
pub fn natural_duration(src: &str, base_dir: Option<&Path>) -> Option<f64> {
    let trimmed = src.trim();
    if trimmed.split_once(':').is_some_and(|(s, _)| s.eq_ignore_ascii_case("data")) {
        let (bytes, ext) = decode_data_uri(trimmed).ok()?;
        return match ext {
            "mp4" | "m4v" | "mov" | "m4a" => mp4_info(&bytes).duration,
            "gif" => gif_duration(&decode_gif(&bytes).ok()?.1),
            "json" => {
                let root: Value = serde_json::from_slice(&bytes).ok()?;
                let rate = root.get("fr")?.as_f64().filter(|r| *r > 0.0)?;
                let start = root.get("ip").and_then(Value::as_f64).unwrap_or(0.0);
                Some((root.get("op")?.as_f64()? - start) / rate)
            }
            "lottie" => Some(import_dotlottie(&bytes, 1).ok()?.comp.duration),
            "webm" | "mkv" => webm_info(&bytes).duration,
            _ => decode_pcm(&bytes).ok().map(|c| c.duration_secs()),
        };
    }
    let path = resolve_src(src, base_dir).ok()?;
    match extension(&path).as_str() {
        "mp4" | "m4v" | "mov" | "m4a" => {
            if let Some(info) = mp4_info_file(&path) {
                return info.duration;
            }
            let bytes = std::fs::read(&path).ok()?;
            mp4_info(&bytes).duration
        }
        "gif" => {
            let bytes = std::fs::read(&path).ok()?;
            gif_duration(&decode_gif(&bytes).ok()?.1)
        }
        "json" => {
            let bytes = std::fs::read(&path).ok()?;
            let root: Value = serde_json::from_slice(&bytes).ok()?;
            let rate = root.get("fr")?.as_f64().filter(|r| *r > 0.0)?;
            let start = root.get("ip").and_then(Value::as_f64).unwrap_or(0.0);
            Some((root.get("op")?.as_f64()? - start) / rate)
        }
        "lottie" => {
            let bytes = std::fs::read(&path).ok()?;
            Some(import_dotlottie(&bytes, 1).ok()?.comp.duration)
        }
        "webm" | "mkv" => {
            let bytes = std::fs::read(&path).ok()?;
            webm_info(&bytes).duration
        }
        _ => {
            let bytes = std::fs::read(&path).ok()?;
            decode_pcm(&bytes).ok().map(|c| c.duration_secs())
        }
    }
}

fn gif_duration(delays_ms: &[u32]) -> Option<f64> {
    (delays_ms.len() > 1).then(|| delays_ms.iter().map(|&d| f64::from(gif_delay(d))).sum::<f64>() / 1000.0)
}

/// Size from the root `<svg>` element's `width`/`height`, falling back to its `viewBox`.
fn svg_size(markup: &str) -> Option<(f64, f64)> {
    let start = markup.find("<svg")?;
    let mut rest = markup.get(start + 4..)?;
    let (mut width, mut height, mut view) = (None, None, None);
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('>') || rest.starts_with("/>") {
            break;
        }
        let Some((name, after)) = rest.split_once('=') else { break };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
        let Some((value, tail)) = after.get(1..)?.split_once(quote) else { break };
        match name.trim() {
            "width" => width = svg_length(value),
            "height" => height = svg_length(value),
            "viewBox" => {
                let mut n = value.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).skip(2);
                view = n.next().and_then(svg_length).zip(n.next().and_then(svg_length));
            }
            _ => {}
        }
        rest = tail;
    }
    match (width, height, view) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(w), None, Some((vw, vh))) => Some((w, w * vh / vw)),
        (None, Some(h), Some((vw, vh))) => Some((h * vw / vh, h)),
        (None, None, view) => view,
        _ => None,
    }
}

fn svg_length(value: &str) -> Option<f64> {
    let value = value.trim();
    let (number, scale) = [("px", 1.0), ("pt", 4.0 / 3.0), ("pc", 16.0), ("in", 96.0), ("cm", 96.0 / 2.54), ("mm", 96.0 / 25.4)]
        .iter()
        .find_map(|(unit, scale)| value.strip_suffix(unit).map(|n| (n, *scale)))
        .unwrap_or((value, 1.0));
    number.trim().parse::<f64>().ok().map(|n| n * scale).filter(|n| n.is_finite() && *n > 0.0)
}

fn existing_footage(p: &Project, path: &Path) -> Option<Imported> {
    p.items.iter().find_map(|item| match item {
        ProjectItem::Footage(f) if f.path == path => Some(Imported {
            item_id: f.id,
            is_comp: false,
            width: f64::from(f.width),
            height: f64::from(f.height),
            duration: (f.kind != FootageKind::Still).then_some(f.duration),
            warnings: Vec::new(),
        }),
        _ => None,
    })
}

fn still_item(id: u64, path: PathBuf, image: ImageF32) -> FootageItem {
    let mut item = FootageItem::new(id, file_name(&path), path, FootageKind::Still);
    item.width = image.width;
    item.height = image.height;
    item.duration = 0.0;
    item.cached_image = Some(image);
    item
}

fn rasterise_svg(p: &mut Project, markup: &str, warnings: &mut Vec<String>) -> Result<ImageF32, String> {
    let (w, h) = svg_size(markup).unwrap_or((300.0, 150.0));
    let scale = 2.0_f64.min(MAX_SVG_RASTER / w.max(h));
    if let Ok((img, _)) = crate::media::resvg_render::rasterize_svg_resvg(
        markup,
        w,
        h,
        scale,
        false,
        [0.0, 0.0, 0.0, 1.0],
    ) {
        return Ok(img);
    }
    let (rw, rh) = ((w * scale).round().max(1.0), (h * scale).round().max(1.0));
    let mut uid = p.next_uid.max(1);
    let black = Default::default();
    let scene = parse_svg(markup, w, h, black, &mut uid)?;
    let items = flatten_scene(&scene, &mut uid);
    warnings.extend(scene.warnings.iter().cloned());
    p.next_uid = uid;
    Ok(render_shape_layer_scaled(&items, rw as u32, rh as u32, 0.0, [0.0, 0.0], scale as f32))
}

pub fn import_image(p: &mut Project, src: &str, base: Option<&Path>) -> Result<Imported, String> {
    let (source, bytes) = load(src, base)?;
    let ext = extension(&source);
    let mut warnings = Vec::new();
    if ext == "gif"
        && let Ok((frames, delays)) = decode_gif(&bytes)
        && frames.len() > 1
    {
        return import_animated_gif(p, &source, frames, &delays);
    }
    let svg = ext == "svg" || (ext == "bin" && bytes.trim_ascii_start().starts_with(b"<"));
    if !svg && let Some(found) = existing_footage(p, &source) {
        return Ok(found);
    }
    let (path, image) = if svg {
        let path = virtual_mem_path(&bytes, "svg.png");
        if let Some(found) = existing_footage(p, &path) {
            return Ok(Imported { warnings, ..found });
        }
        let image = rasterise_svg(p, &String::from_utf8_lossy(&bytes), &mut warnings)?;
        (path, image)
    } else {
        let image = decode_image_with_ext(&bytes, &ext).map_err(|e| format!("cannot decode image {}: {e}", short(src)))?;
        (source, image)
    };
    let (width, height) = (f64::from(image.width), f64::from(image.height));
    let id = p.alloc_uid();
    p.add_item(ProjectItem::Footage(still_item(id, path, image)));
    Ok(Imported { item_id: id, is_comp: false, width, height, duration: None, warnings })
}

/// One loop of an animated GIF as a comp of back-to-back stills.
fn import_animated_gif(
    p: &mut Project,
    source: &Path,
    frames: Vec<ImageF32>,
    delays_ms: &[u32],
) -> Result<Imported, String> {
    let seconds = |i: usize| f64::from(gif_delay(delays_ms.get(i).copied().unwrap_or(0))) / 1000.0;
    let total: f64 = (0..frames.len()).map(seconds).sum();
    let (width, height) = frames.first().map_or((1, 1), |f| (f.width, f.height));
    let mut layers = Vec::with_capacity(frames.len());
    let mut start = 0.0;
    for (i, frame) in frames.into_iter().enumerate() {
        let name = format!("{} {}", file_name(source), i + 1);
        let mut h = DefaultHasher::new();
        source.hash(&mut h);
        i.hash(&mut h);
        let path = PathBuf::from(format!("mem://hyperframes-bridge/gif-{:016x}-{i}.png", h.finish()));
        let item = match existing_footage(p, &path) {
            Some(found) => found.item_id,
            None => {
                let id = p.alloc_uid();
                p.add_item(ProjectItem::Footage(still_item(id, path, frame)));
                id
            }
        };
        let mut layer = Layer::new_footage(p.alloc_uid(), name, item, width, height, total);
        let center = PropValue::Vec3([f64::from(width) * 0.5, f64::from(height) * 0.5, 0.0]);
        layer.transform.anchor_point.value = center.clone();
        layer.transform.position.value = center;
        // The engine counts the out point itself as active.
        (layer.in_point, layer.out_point) = (start, start + seconds(i) - 1e-6);
        start += seconds(i);
        layers.push(layer);
    }
    let id = p.alloc_uid();
    let mut comp = Comp::new(id, file_name(source), width, height, FrameRate::from_f64(50.0), total);
    comp.bg_color = [0.0; 4];
    comp.layers = layers;
    p.add_item(ProjectItem::Comp(comp));
    Ok(Imported {
        item_id: id,
        is_comp: true,
        width: f64::from(width),
        height: f64::from(height),
        duration: Some(total),
        warnings: Vec::new(),
    })
}

/// Browsers play frames of 10 ms or less at 100 ms.
fn gif_delay(ms: u32) -> u32 {
    if ms <= 10 { 100 } else { ms }
}

pub fn import_audio(p: &mut Project, src: &str, base: Option<&Path>) -> Result<Imported, String> {
    let (path, bytes) = load(src, base)?;
    if let Some(found) = existing_footage(p, &path) {
        return Ok(found);
    }
    let clip = decode_pcm(&bytes)
        .or_else(|pcm_err| {
            rattlefx_engine::export::craft_codecs::decode_mp4_audio_native(&bytes).map_err(|e| {
                format!("audio-codec-unavailable: PCM ({pcm_err}) and MP4/AAC ({e}) failed: {}", short(src))
            })
        })?;
    let duration = clip.duration_secs();
    let id = p.alloc_uid();
    let mut item = FootageItem::new(id, file_name(&path), path, FootageKind::Audio);
    item.width = 0;
    item.height = 0;
    item.duration = duration;
    item.has_audio = true;
    item.cached_audio = Some(clip);
    p.add_item(ProjectItem::Footage(item));
    Ok(Imported { item_id: id, duration: Some(duration), ..Imported::default() })
}

/// Engine-decodable video -> footage (pure-Rust MP4 H.264 + AAC decode); otherwise `Err` for poster/slate fallback.
pub fn import_video(p: &mut Project, src: &str, base: Option<&Path>) -> Result<Imported, String> {
    let (path, bytes) = load(src, base)?;
    if let Some(found) = existing_footage(p, &path) {
        return Ok(found);
    }
    let is_webm = matches!(extension(&path).as_str(), "webm" | "mkv")
        || bytes.starts_with(b"\x1a\x45\xdf\xa3");
    let (video, has_audio, cached_audio) = if is_webm {
        let (v, a) = rattlefx_engine::export::decode_webm_media_native(&bytes)
            .map_err(|e| format!("video-codec-unavailable: {e}: {}", short(src)))?;
        let ha = a.is_some();
        (v, ha, a)
    } else {
        let (v, ha) = rattlefx_engine::export::craft_codecs::open_mp4_media_lazy_native(Arc::new(bytes))
            .map_err(|e| format!("video-codec-unavailable: {e}: {}", short(src)))?;
        (v, ha, None)
    };
    let width = video.width;
    let height = video.height;
    let duration = video.duration;
    let fps = video.fps;
    let id = p.alloc_uid();
    let mut item = FootageItem::new(id, file_name(&path), path, FootageKind::Video);
    item.width = width;
    item.height = height;
    item.duration = duration;
    item.frame_rate = FrameRate::from_f64(fps);
    item.has_audio = has_audio;
    item.cached_audio = cached_audio;
    item.cached_video = Some(Arc::new(video));
    p.add_item(ProjectItem::Footage(item));
    Ok(Imported {
        item_id: id,
        is_comp: false,
        width: f64::from(width),
        height: f64::from(height),
        duration: Some(duration),
        warnings: Vec::new(),
    })
}

/// `.json` / `.lottie`; all comps are remapped to fresh project ids.
pub fn import_lottie(p: &mut Project, src: &str, base: Option<&Path>) -> Result<Imported, String> {
    let (path, bytes) = load(src, base)?;
    let first_uid = p.next_uid.max(1);
    let zipped = bytes.starts_with(b"PK");
    let report: LottieImportReport = if zipped {
        import_dotlottie(&bytes, first_uid)
    } else {
        std::str::from_utf8(&bytes).map_err(|e| e.to_string()).and_then(|s| import_lottie_json(s, first_uid))
    }
    .map_err(|e| format!("cannot import Lottie {}: {e}", short(src)))?;

    let LottieImportReport { mut comp, mut precomps, mut warnings } = report;
    let mut last_uid = first_uid;
    for c in std::iter::once(&mut comp).chain(&mut precomps) {
        c.bg_color = [0.0; 4];
        c.layers.iter_mut().for_each(|l| flatten_round_strokes(&mut l.shapes));
        let tree = serde_json::to_value(&*c).map_err(|e| format!("cannot index Lottie ids: {e}"))?;
        last_uid = last_uid.max(max_uid(&tree));
    }
    p.next_uid = last_uid.saturating_add(1);

    let item_id = comp.id;
    let (width, height, duration) = (f64::from(comp.width), f64::from(comp.height), comp.duration);
    for c in std::iter::once(comp).chain(precomps) {
        p.add_item(ProjectItem::Comp(c));
    }

    let entries = if zipped { stored_zip_entries(&bytes) } else { Vec::new() };
    let json = if zipped {
        entries.iter().find(|(n, _)| n.starts_with("animations/") && n.ends_with(".json")).map(|(_, b)| *b)
    } else {
        Some(bytes.as_slice())
    };
    match json.and_then(|j| serde_json::from_slice::<Value>(j).ok()) {
        Some(root) => add_lottie_images(p, &root, first_uid, &entries, path.parent(), &mut warnings),
        None => warnings.push("image assets of a compressed .lottie are not loaded".to_string()),
    }
    Ok(Imported { item_id, is_comp: true, width, height, duration: Some(duration), warnings })
}

/// The engine winds round joins and caps against their segments, which punches holes into every flattened curve.
fn flatten_round_strokes(items: &mut [ShapeItem]) {
    for item in items {
        match item {
            ShapeItem::Group { items, .. } => flatten_round_strokes(items),
            ShapeItem::Stroke { line_join, line_cap, .. } | ShapeItem::GradientStroke { line_join, line_cap, .. } => {
                if *line_join == LineJoin::Round {
                    *line_join = LineJoin::Bevel;
                }
                if *line_cap == LineCap::Round {
                    *line_cap = LineCap::Butt;
                }
            }
            _ => {}
        }
    }
}

/// Largest `id` / `uid` anywhere in a serialised comp (depth is bounded by serde's model).
fn max_uid(value: &Value) -> u64 {
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| if k == "id" || k == "uid" { v.as_u64().unwrap_or(0) } else { max_uid(v) })
            .max()
            .unwrap_or(0),
        Value::Array(list) => list.iter().map(max_uid).max().unwrap_or(0),
        _ => 0,
    }
}

/// The engine importer reserves ids for image assets (sequentially, in asset order, from `first_uid`)
/// but creates no footage for them.
fn add_lottie_images(
    p: &mut Project,
    root: &Value,
    first_uid: u64,
    entries: &[(String, &[u8])],
    dir: Option<&Path>,
    warnings: &mut Vec<String>,
) {
    let assets = root.get("assets").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let with_id = assets.iter().filter(|a| a.get("id").is_some_and(Value::is_string));
    for (id, asset) in (first_uid..).zip(with_id) {
        if asset.get("layers").is_some() {
            continue;
        }
        let Some(name) = asset.get("p").and_then(Value::as_str) else { continue };
        let folder = asset.get("u").and_then(Value::as_str).unwrap_or_default();
        let relative = if name.starts_with("data:") { name.to_string() } else { format!("{folder}{name}") };
        let member = format!("images/{name}");
        let loaded = match entries.iter().find(|(n, _)| n.ends_with(&member)) {
            Some((_, b)) => write_temp(b, sniff_extension(b)).map(|f| (f, b.to_vec())),
            None => load(&relative, dir),
        };
        let image = loaded.and_then(|(path, b)| Ok((decode_image_with_ext(&b, &extension(&path))?, path)));
        match image {
            Ok((image, path)) => {
                p.add_item(ProjectItem::Footage(still_item(id, path, image)));
            }
            Err(e) => warnings.push(format!("Lottie image asset unavailable: {e}")),
        }
    }
}

/// Uncompressed members of a ZIP archive (compressed ones are skipped).
fn stored_zip_entries(mut bytes: &[u8]) -> Vec<(String, &[u8])> {
    let mut out = Vec::new();
    while let Some((head, rest)) = bytes.split_first_chunk::<30>() {
        if !head.starts_with(b"PK\x03\x04") || head[6] & 8 != 0 {
            break;
        }
        let size = u32::from_le_bytes([head[18], head[19], head[20], head[21]]) as usize;
        let name_len = usize::from(u16::from_le_bytes([head[26], head[27]]));
        let extra_len = usize::from(u16::from_le_bytes([head[28], head[29]]));
        let Some((name, rest)) = rest.split_at_checked(name_len) else { break };
        let Some((data, next)) = rest.get(extra_len..).and_then(|r| r.split_at_checked(size)) else { break };
        if head[8] == 0 && head[9] == 0 {
            out.push((String::from_utf8_lossy(name).into_owned(), data));
        }
        bytes = next;
    }
    out
}

/// `.aep` / `.aepx`; merges every project item with remapped ids and returns the main comp.
pub fn import_aep(p: &mut Project, src: &str, base: Option<&Path>) -> Result<Imported, String> {
    let (path, bytes) = load(src, base)?;
    let report = if bytes.trim_ascii_start().starts_with(b"<") {
        import_aepx(&String::from_utf8_lossy(&bytes))
    } else {
        read_aep(&bytes)
    }
    .map_err(|e| format!("cannot import After Effects project {}: {e}", short(src)))?;
    let mut warnings = report.warnings;
    let source = report.project;
    let comps = || {
        source.items.iter().filter_map(|i| match i {
            ProjectItem::Comp(c) => Some(c),
            _ => None,
        })
    };
    let nested = |c: &Comp| comps().any(|o| o.layers.iter().any(|l| l.source_id == Some(c.id)));
    let main = source
        .active_comp_id
        .and_then(|id| source.comp_by_id(id))
        .filter(|c| !nested(c))
        .or_else(|| comps().find(|c| !nested(c)))
        .or_else(|| comps().next())
        .ok_or_else(|| format!("After Effects project has no composition: {}", short(src)))?;

    let offset = p.next_uid.max(1);
    let shift = |id: &mut u64| *id = id.saturating_add(offset);
    let item_id = main.id.saturating_add(offset);
    let (width, height, duration) = (f64::from(main.width), f64::from(main.height), main.duration);
    let next_uid = offset.saturating_add(source.next_uid).saturating_add(1);
    for mut item in source.items {
        match &mut item {
            ProjectItem::Comp(c) => {
                shift(&mut c.id);
                for layer in &mut c.layers {
                    shift(&mut layer.uid);
                    for id in [&mut layer.parent_id, &mut layer.track_matte_layer_id, &mut layer.source_id] {
                        id.iter_mut().for_each(shift);
                    }
                }
            }
            ProjectItem::Footage(f) => {
                shift(&mut f.id);
                if !f.path.is_file()
                    && let Some(dir) = path.parent()
                {
                    let candidates = [dir.join(&f.path), dir.join(file_name(&f.path))];
                    match candidates.into_iter().find(|c| c.is_file()) {
                        Some(found) => f.path = found,
                        None => warnings.push(format!("missing After Effects footage: {}", f.path.display())),
                    }
                }
            }
            ProjectItem::Folder(f) => {
                shift(&mut f.id);
                f.children.iter_mut().for_each(shift);
            }
            ProjectItem::Solid(s) => shift(&mut s.id),
        }
        p.add_item(item);
    }
    p.next_uid = p.next_uid.max(next_uid);
    Ok(Imported { item_id, is_comp: true, width, height, duration: Some(duration), warnings })
}

#[derive(Default)]
struct MediaInfo {
    size: Option<(f64, f64)>,
    duration: Option<f64>,
}

fn be_uint(bytes: &[u8]) -> u64 {
    bytes.iter().take(8).fold(0, |v, &b| (v << 8) | u64::from(b))
}

/// Reads `mvhd` duration and the first non-empty `tkhd` size of an ISO BMFF file.
fn mp4_info(bytes: &[u8]) -> MediaInfo {
    fn walk(mut bytes: &[u8], depth: u32, info: &mut MediaInfo) {
        while let Some((head, rest)) = bytes.split_first_chunk::<8>() {
            let mut size = be_uint(&head[..4]);
            let (mut header, mut body) = (8, rest);
            if size == 1 {
                let Some((large, rest)) = body.split_first_chunk::<8>() else { return };
                size = u64::from_be_bytes(*large);
                (header, body) = (16, rest);
            }
            let length = match size {
                0 => body.len(),
                s => usize::try_from(s.saturating_sub(header)).unwrap_or(usize::MAX).min(body.len()),
            };
            let Some((payload, next)) = body.split_at_checked(length) else { return };
            match &head[4..] {
                b"moov" | b"trak" if depth < 4 => walk(payload, depth + 1, info),
                b"mvhd" => {
                    let (at, width) = if payload.first() == Some(&1) { (20, 8) } else { (12, 4) };
                    let scale = payload.get(at..at + 4).map(be_uint).filter(|s| *s > 0);
                    let ticks = payload.get(at + 4..at + 4 + width).map(be_uint);
                    info.duration = scale.zip(ticks).map(|(s, t)| t as f64 / s as f64);
                }
                b"tkhd" if info.size.is_none() => {
                    if let Some(tail) = payload.last_chunk::<8>() {
                        let (w, h) = (be_uint(&tail[..4]) as f64 / 65536.0, be_uint(&tail[4..]) as f64 / 65536.0);
                        info.size = (w > 0.0 && h > 0.0).then_some((w, h));
                    }
                }
                _ => {}
            }
            bytes = next;
        }
    }
    let mut info = MediaInfo::default();
    walk(bytes, 0, &mut info);
    info
}

/// An EBML variable-length integer and its encoded length.
fn vint(bytes: &[u8], keep_marker: bool) -> Option<(u64, usize)> {
    let first = *bytes.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 8 {
        return None;
    }
    let value = be_uint(bytes.get(..length)?);
    Some((if keep_marker { value } else { value & !(1u64 << (7 * length)) }, length))
}

#[derive(Default)]
struct Ebml {
    scale: Option<u64>,
    ticks: Option<f64>,
    width: Option<u64>,
    height: Option<u64>,
}

fn walk_ebml(mut bytes: &[u8], depth: u32, found: &mut Ebml) {
    while let Some((id, id_len)) = vint(bytes, true) {
        let Some((size, size_len)) = bytes.get(id_len..).and_then(|b| vint(b, false)) else { return };
        let Some(body) = bytes.get(id_len + size_len..) else { return };
        // Unknown or oversized lengths run to the end of the parent.
        let length = usize::try_from(size).unwrap_or(usize::MAX).min(body.len());
        let Some((payload, next)) = body.split_at_checked(length) else { return };
        match id {
            0x1853_8067 | 0x1549_A966 | 0x1654_AE6B | 0xAE | 0xE0 if depth < 6 => walk_ebml(payload, depth + 1, found),
            0x1F43_B675 => return,
            0x002A_D7B1 => found.scale = Some(be_uint(payload)),
            0x4489 => {
                found.ticks = match payload.len() {
                    4 => payload.first_chunk::<4>().map(|b| f64::from(f32::from_be_bytes(*b))),
                    8 => payload.first_chunk::<8>().map(|b| f64::from_be_bytes(*b)),
                    _ => None,
                }
            }
            0xB0 => found.width = Some(be_uint(payload)),
            0xBA => found.height = Some(be_uint(payload)),
            _ => {}
        }
        bytes = next;
    }
}

/// Reads the EBML `Info` duration and video track pixel size of a WebM file.
fn webm_info(bytes: &[u8]) -> MediaInfo {
    let mut found = Ebml::default();
    walk_ebml(bytes, 0, &mut found);
    MediaInfo {
        size: found.width.zip(found.height).map(|(w, h)| (w as f64, h as f64)),
        duration: found.ticks.map(|t| t * found.scale.unwrap_or(1_000_000) as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::compositor::pipeline::RenderOptions;
    use rattlefx_engine::export::video::encode_mp4_h264;
    use rattlefx_engine::model::LayerKind;
    use rattlefx_engine::session::StudioSession;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hfb-assets-{}-{name}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).expect("dir");
        d
    }

    fn red_png() -> Vec<u8> {
        encode_png(&ImageF32::filled(4, 2, [1.0, 0.0, 0.0, 1.0])).expect("png")
    }

    fn base64(bytes: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in bytes.chunks(3) {
            let v = (0..3).fold(0u32, |v, i| (v << 8) | u32::from(*c.get(i).unwrap_or(&0)));
            for i in 0..4 {
                out.push(if i <= c.len() { char::from(T[(v >> (18 - 6 * i) & 63) as usize]) } else { '=' });
            }
        }
        out
    }

    fn pixel(p: Project, comp: u64, x: i32, y: i32) -> [f32; 4] {
        let mut session = StudioSession::new();
        session.project = p;
        session.render_frame_at(comp, 0.5, &RenderOptions::default()).expect("frame").color.get_pixel(x, y)
    }

    fn lottie_json() -> String {
        let ks = r#""ks":{},"ip":0,"op":60,"st":0"#;
        format!(
            r##"{{"v":"5.7","fr":30,"ip":0,"op":60,"w":32,"h":32,"assets":[
            {{"id":"img","w":4,"h":2,"u":"","p":"data:image/png;base64,{}","e":1}},
            {{"id":"pre","layers":[{{"ty":1,"ind":1,"sw":32,"sh":32,"sc":"#00ff00",{ks}}}]}}],
            "layers":[{{"ty":2,"ind":1,"refId":"img",{ks}}},{{"ty":0,"ind":2,"refId":"pre","w":32,"h":32,{ks}}}]}}"##,
            base64(&red_png())
        )
    }

    #[test]
    fn resolves_relative_encoded_and_query_paths() {
        let d = dir("resolve");
        std::fs::write(d.join("a b.png"), red_png()).expect("write");
        let found = resolve_src("../a%20b.png?v=2#x", Some(&d.join("sub"))).expect("found");
        assert_eq!(std::fs::read(found).expect("read"), red_png());
        assert!(resolve_src("/a%20b.png", Some(&d)).is_ok());
        assert!(resolve_src("nope.png", Some(&d)).is_err_and(|e| e.contains("nope.png")));
        assert!(resolve_src("https://x.test/a.png", None).is_err_and(|e| e.contains("x.test")));
    }

    #[test]
    fn data_uris_are_content_addressed() {
        let uri = format!("data:image/png;base64,{}", base64(&red_png()));
        let first = resolve_src(&uri, None).expect("b64");
        assert_eq!(first, resolve_src(&uri, None).expect("b64"));
        assert_eq!(std::fs::read(&first).expect("read"), red_png());
        let svg = resolve_src("data:image/svg+xml,%3Csvg%20viewBox='0%200%2010%2020'/%3E", None).expect("svg");
        assert_eq!(std::fs::read_to_string(svg).expect("read"), "<svg viewBox='0 0 10 20'/>");
        assert!(resolve_src("data:image/png;base64,@@", None).is_err());
    }

    #[test]
    fn image_import_caches_pixels_and_reuses_the_item() {
        let d = dir("image");
        std::fs::write(d.join("r.png"), red_png()).expect("write");
        let mut p = Project::new("t");
        let first = import_image(&mut p, "r.png", Some(&d)).expect("import");
        let second = import_image(&mut p, "r.png?again", Some(&d)).expect("import");
        assert_eq!((first.width, first.height, first.duration), (4.0, 2.0, None));
        assert_eq!(first.item_id, second.item_id);
        assert_eq!(p.items.len(), 1);
        let cached = p.footage_by_id(first.item_id).and_then(|f| f.cached_image.as_ref()).expect("cached");
        assert_eq!(cached.get_pixel(3, 1), [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn svg_natural_size() {
        assert_eq!(svg_size(r#"<?xml?><svg width="20px" viewBox="0 0 10 5">"#), Some((20.0, 10.0)));
        assert_eq!(svg_size(r#"<svg width="100%" viewBox="0,0,8,6"/>"#), Some((8.0, 6.0)));
        assert_eq!(svg_size("<svg>"), None);
    }

    #[test]
    fn audio_and_video() {
        let d = dir("av");
        let clip = rattlefx_engine::model::AudioClip::silence(8_000, 1, 1.5);
        let wav = rattlefx_engine::export::audio_io::write_wav(&clip, Default::default()).expect("wav");
        std::fs::write(d.join("a.wav"), wav).expect("write");
        let mp4 = encode_mp4_h264(&vec![ImageF32::new(32, 16); 15], None, 10.0).expect("mp4");
        std::fs::write(d.join("v.mp4"), mp4).expect("write");
        let mut p = Project::new("t");
        assert_eq!(import_audio(&mut p, "a.wav", Some(&d)).expect("audio").duration, Some(1.5));
        assert_eq!(natural_size("v.mp4", Some(&d)), Some((32.0, 16.0)));
        assert_eq!(natural_duration("v.mp4", Some(&d)), Some(1.5));
        let vid = import_video(&mut p, "v.mp4", Some(&d)).expect("native MP4 H.264 decode");
        assert_eq!((vid.width, vid.height), (32.0, 16.0));
        assert!(vid.duration.is_some_and(|dur| (dur - 1.5).abs() < 0.15));
    }

    #[test]
    fn lottie_nested_references_resolve_and_render() {
        let d = dir("lottie");
        std::fs::write(d.join("a.json"), lottie_json()).expect("write");
        let mut p = Project::new("t");
        p.next_uid = 500;
        let out = import_lottie(&mut p, "a.json", Some(&d)).expect("lottie");
        assert_eq!((out.width, out.duration, out.warnings.len()), (32.0, Some(2.0), 0));
        assert_eq!(natural_duration("a.json", Some(&d)), Some(2.0));
        let comp = p.comp_by_id(out.item_id).expect("main");
        for layer in &comp.layers {
            let id = layer.source_id.expect("source");
            assert!(id >= 500 && p.item_by_id(id).is_some(), "{:?}", layer.kind);
        }
        assert!(comp.layers.iter().any(|l| l.kind == LayerKind::Precomp));
        assert!(p.items.iter().all(|i| i.id() < p.next_uid));
        let second = import_lottie(&mut p, "a.json", Some(&d)).expect("again");
        assert_ne!(second.item_id, out.item_id);
        assert!(pixel(p, out.item_id, 28, 28)[3] > 0.9);
    }

    #[test]
    fn dotlottie_and_aep_round_trips_render() {
        let d = dir("aep");
        let mut source = Project::new("s");
        let child_id = source.alloc_uid();
        let mut child = Comp::new(child_id, "child", 32, 32, FrameRate::from_f64(30.0), 2.0);
        child.layers.push(Layer::new_solid(source.alloc_uid(), "s", 32, 32, [1.0, 0.0, 0.0, 1.0], 2.0));
        let main_id = source.alloc_uid();
        let mut main = Comp::new(main_id, "main", 32, 32, FrameRate::from_f64(30.0), 2.0);
        main.layers.push(Layer::new_precomp(source.alloc_uid(), "p", child_id, 32, 32, 2.0));
        source.add_item(ProjectItem::Comp(main.clone()));
        source.add_item(ProjectItem::Comp(child));
        let aep = rattlefx_engine::aep::export::export_aep(&source);
        std::fs::write(d.join("p.aep"), aep.bytes).expect("write");
        let (lottie, _) =
            rattlefx_engine::lottie::export::export_comp_to_dotlottie(&main, Some(&source)).expect("export");
        std::fs::write(d.join("p.lottie"), lottie).expect("write");

        let mut p = Project::new("t");
        p.next_uid = 100;
        let out = import_aep(&mut p, "p.aep", Some(&d)).expect("aep");
        let comp = p.comp_by_id(out.item_id).expect("main");
        assert_eq!(comp.name, "main");
        assert!(comp.layers[0].source_id.and_then(|id| p.comp_by_id(id)).is_some());
        let dot = import_lottie(&mut p, "p.lottie", Some(&d)).expect("dotlottie");
        assert!(dot.is_comp);
        assert!(pixel(p.clone(), out.item_id, 16, 16)[0] > 0.9);
        assert!(pixel(p, dot.item_id, 16, 16)[3] > 0.9);
    }

    #[test]
    fn svg_import_rasterises_at_twice_the_size() {
        let mut p = Project::new("t");
        let src = "data:image/svg+xml,<svg width='10' height='10'><rect width='10' height='10' fill='%2300f'/></svg>";
        let out = import_image(&mut p, src, None).expect("svg");
        assert_eq!((out.width, out.height), (20.0, 20.0));
        let cached = p.footage_by_id(out.item_id).and_then(|f| f.cached_image.as_ref()).expect("cached");
        assert!(cached.get_pixel(17, 17)[2] > 0.9);
    }
}
