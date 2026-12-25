//! CSS `@font-face` registration (shared across RattleFX `FontLibrary` and `resvg`'s `FontResolver`)
//! and high-fidelity pure-Rust inline `<svg>` rasterization via `resvg`.

#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use rattlefx_engine::model::ImageF32;
use rattlefx_engine::text::global_font_library;
use resvg::tiny_skia;
use resvg::usvg::{self, FontData, FontFamily, FontKey, FontResolver, FontStyle, FontdbResolver};

use crate::css::color::{format_color, parse_color};
use crate::css::values::{UnitCtx, parse_filters};
use crate::css::FilterFn;

const MAX_SVG_PIXMAP_DIM: u32 = 4096;
const CUSTOM_KEY_BASE: u64 = 1u64 << 48;
const MAX_CUSTOM_FACES: usize = 256;
const MAX_DATA_FONT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone)]
struct AliasFace {
    alias_norm: String,
    weight: u16,
    italic: bool,
    bytes_hash: u64,
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes.hash(&mut h);
    h.finish()
}

struct AliasFontResolver {
    custom: Vec<AliasFace>,
    system: &'static FontdbResolver,
}

static SYSTEM_RESOLVER: OnceLock<FontdbResolver> = OnceLock::new();
static CUSTOM_FACES: OnceLock<RwLock<Vec<AliasFace>>> = OnceLock::new();

fn system_resolver() -> &'static FontdbResolver {
    SYSTEM_RESOLVER.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            FontdbResolver::system()
        }
        #[cfg(target_arch = "wasm32")]
        {
            FontdbResolver::default()
        }
    })
}

fn custom_faces() -> &'static RwLock<Vec<AliasFace>> {
    CUSTOM_FACES.get_or_init(|| RwLock::new(Vec::new()))
}

fn normalize_alias(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl FontResolver for AliasFontResolver {
    fn select_font(&self, font: &usvg::Font) -> Option<FontKey> {
        let want_italic = !matches!(font.style(), FontStyle::Normal);
        for fam in font.families() {
            if let FontFamily::Named(name) = fam {
                let norm = normalize_alias(name.as_str());
                if norm.is_empty() {
                    continue;
                }
                let mut best: Option<(usize, u32)> = None;
                for (idx, face) in self.custom.iter().enumerate() {
                    if face.alias_norm != norm {
                        continue;
                    }
                    let italic_pen = if face.italic == want_italic { 0 } else { 500 };
                    let weight_diff = (i32::from(face.weight) - i32::from(font.weight())).unsigned_abs();
                    let score = italic_pen + weight_diff;
                    if best.is_none_or(|(_, b)| score < b) {
                        best = Some((idx, score));
                    }
                }
                if let Some((idx, _)) = best {
                    return Some(FontKey(CUSTOM_KEY_BASE + idx as u64));
                }
            }
        }
        self.system.select_font(font)
    }

    fn select_fallback(&self, c: char, font: &usvg::Font, used: &[FontKey]) -> Option<FontKey> {
        let sys_used: Vec<FontKey> = used.iter().copied().filter(|k| k.0 < CUSTOM_KEY_BASE).collect();
        if let Some(k) = self.system.select_fallback(c, font, &sys_used) {
            return Some(k);
        }
        self.custom
            .iter()
            .enumerate()
            .find_map(|(idx, _)| {
                let k = FontKey(CUSTOM_KEY_BASE + idx as u64);
                (!used.contains(&k)).then_some(k)
            })
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        if key.0 >= CUSTOM_KEY_BASE {
            let idx = usize::try_from(key.0 - CUSTOM_KEY_BASE).ok()?;
            let face = self.custom.get(idx)?;
            return Some(FontData {
                data: Arc::clone(&face.data),
                index: 0,
            });
        }
        self.system.load(key)
    }
}

fn detect_face_style(bytes: &[u8]) -> (Option<u16>, Option<bool>) {
    let (w, it) = rattlefx_engine::text::font::extract_opentype_weight_italic(bytes);
    (w.map(|v| v.clamp(100, 900)), it)
}

/// Registers raw TrueType/OpenType font bytes under `alias` in both RattleFX's `FontLibrary`
/// and `resvg`'s custom `@font-face` `FontResolver`.
pub fn register_font_face_bytes(
    alias: &str,
    bytes: &[u8],
    weight: Option<u16>,
    italic: Option<bool>,
) -> bool {
    let ok_engine = global_font_library().register_font_alias(alias, bytes, weight, italic);
    let key = normalize_alias(alias);
    if key.is_empty() {
        return ok_engine;
    }
    let (ot_weight, ot_italic) = detect_face_style(bytes);
    if !ok_engine && ot_weight.is_none() {
        return false;
    }
    let w = weight.or(ot_weight).unwrap_or(400).clamp(100, 900);
    let it = italic.or(ot_italic).unwrap_or(false);
    let bhash = hash_bytes(bytes);
    if let Ok(guard) = custom_faces().read()
        && guard
            .iter()
            .any(|f| f.alias_norm == key && f.weight == w && f.italic == it && f.bytes_hash == bhash)
    {
        return ok_engine;
    }
    if let Ok(mut guard) = custom_faces().write() {
        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes.to_vec());
        if let Some(slot) = guard
            .iter_mut()
            .find(|f| f.alias_norm == key && f.weight == w && f.italic == it)
        {
            slot.bytes_hash = bhash;
            slot.data = data;
        } else {
            if guard.len() >= MAX_CUSTOM_FACES {
                guard.remove(0);
            }
            guard.push(AliasFace {
                alias_norm: key,
                weight: w,
                italic: it,
                bytes_hash: bhash,
                data,
            });
        }
    }
    ok_engine
}

/// Loads a font file from disk and registers it under `alias`.
pub fn register_font_face_file(
    alias: &str,
    path: &Path,
    weight: Option<u16>,
    italic: Option<bool>,
) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    register_font_face_bytes(alias, &bytes, weight, italic)
}

fn resolve_contained_font_path(url: &str, canon_base: &Path) -> Option<std::path::PathBuf> {
    let trimmed = url.trim().trim_matches(['"', '\'']);
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return None;
    }
    if let Some((scheme, _)) = trimmed.split_once(':')
        && !scheme.is_empty()
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    let raw = trimmed.split(['?', '#']).next().unwrap_or_default();
    if raw.is_empty() {
        return None;
    }
    let decoded = String::from_utf8(crate::media::assets::percent_decode(raw)).ok()?;
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let rel = Path::new(&decoded);
    if rel.is_absolute() {
        return None;
    }
    let candidate = canon_base.join(rel);
    let resolved = std::fs::canonicalize(&candidate).ok()?;
    (resolved.starts_with(canon_base) && resolved.is_file()).then_some(resolved)
}

/// Resolves and registers all `(family, url)` entries parsed from `@font-face` rules.
///
/// Filesystem font URLs are strictly contained inside `base_dir` (canonicalized) and reject
/// absolute paths, URI schemes such as `file://`, and `..`/symlink escapes. Only `data:` URIs
/// are accepted when `base_dir` is `None`.
pub fn register_stylesheet_font_faces(font_faces: &[(String, String)], base_dir: Option<&Path>) {
    register_stylesheet_font_faces_with_io(
        font_faces,
        base_dir,
        &rattlefx_engine::io_policy::IoPolicy::unrestricted(),
    );
}

/// Like [`register_stylesheet_font_faces`] but also enforces `io` confinement before reading font files.
pub fn register_stylesheet_font_faces_with_io(
    font_faces: &[(String, String)],
    base_dir: Option<&Path>,
    io: &rattlefx_engine::io_policy::IoPolicy,
) {
    let canon_base = base_dir.and_then(|d| std::fs::canonicalize(d).ok());
    for (family, url) in font_faces {
        let trimmed = url.trim().trim_matches(['"', '\'']);
        if trimmed.is_empty() {
            continue;
        }
        if let Some((scheme, rest)) = trimmed.split_once(':')
            && scheme.eq_ignore_ascii_case("data")
        {
            if let Some((meta, payload)) = rest.split_once(',')
                && meta.to_ascii_lowercase().contains("base64")
                && payload.len() <= MAX_DATA_FONT_BYTES.saturating_mul(2)
                && let Some(bytes) = decode_base64_simple(payload)
                && bytes.len() <= MAX_DATA_FONT_BYTES
            {
                let _ = register_font_face_bytes(family, &bytes, None, None);
            }
            continue;
        }
        let Some(ref base) = canon_base else {
            continue;
        };
        if let Some(font_path) = resolve_contained_font_path(trimmed, base) {
            if io.is_confined() && io.check_read(&font_path).is_err() {
                continue;
            }
            let _ = register_font_face_file(family, &font_path, None, None);
        }
    }
}

fn decode_base64_simple(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// Replaces `color-mix(...)` occurrences with concrete `#rrggbb[aa]` hex strings so `usvg` parses them.
fn rewrite_color_mix(svg: &str) -> String {
    if !svg.contains("color-mix(") {
        return svg.to_string();
    }
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(pos) = rest.find("color-mix(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let mut depth = 0i32;
        let mut end = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end_idx) = end {
            let expr = &after[..end_idx];
            if let Some(rgba) = parse_color(expr) {
                out.push_str(&format_color(rgba));
            } else {
                out.push_str(expr);
            }
            rest = &after[end_idx..];
        } else {
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Converts inline CSS `style="...filter:drop-shadow(...)..."` on SVG elements into standard
/// SVG `<defs><filter><feDropShadow .../></filter></defs>` so `resvg` renders inner SVG glows.
fn rewrite_inline_drop_shadows(svg: &str) -> String {
    if !svg.contains("drop-shadow(") {
        return svg.to_string();
    }
    let Some(svg_open_end) = svg.find("<svg").and_then(|s| svg[s..].find('>').map(|e| s + e + 1)) else {
        return svg.to_string();
    };
    let mut defs = String::new();
    let mut counter = 0usize;
    let body = &svg[svg_open_end..];
    let mut out_body = String::with_capacity(body.len());
    let mut pos = 0usize;

    while let Some(rel) = body[pos..].find("drop-shadow(") {
        let ds_pos = pos + rel;
        let before = &body[pos..ds_pos];
        let Some(style_rel) = before.rfind("style=") else {
            out_body.push_str(&body[pos..ds_pos + 12]);
            pos = ds_pos + 12;
            continue;
        };
        let style_start = pos + style_rel;
        let quote_pos = style_start + 6;
        let Some(q) = body.as_bytes().get(quote_pos).copied().filter(|&b| b == b'"' || b == b'\'') else {
            out_body.push_str(&body[pos..ds_pos + 12]);
            pos = ds_pos + 12;
            continue;
        };
        let Some(end_rel) = body[quote_pos + 1..].find(q as char) else {
            break;
        };
        let style_end = quote_pos + 1 + end_rel;
        let style_val = &body[quote_pos + 1..style_end];
        let mut kept = Vec::new();
        let mut filter_id = None;
        for decl in style_val.split(';') {
            let trimmed = decl.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once(':')
                && k.trim().eq_ignore_ascii_case("filter")
                && v.contains("drop-shadow(")
            {
                let fns = parse_filters(v, &UnitCtx::default());
                let mut fe_chain = String::new();
                for f in fns {
                    if let FilterFn::DropShadow(sh) = f {
                        let c = sh.color;
                        let hex = format!(
                            "#{:02x}{:02x}{:02x}",
                            (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                            (c[2].clamp(0.0, 1.0) * 255.0).round() as u8
                        );
                        let op = c[3].clamp(0.0, 1.0);
                        let std_dev = (sh.blur / 2.0).max(0.0);
                        fe_chain.push_str(&format!(
                            "<feDropShadow dx=\"{:.2}\" dy=\"{:.2}\" stdDeviation=\"{:.2}\" flood-color=\"{hex}\" flood-opacity=\"{op:.3}\"/>",
                            sh.dx, sh.dy, std_dev
                        ));
                    }
                }
                if !fe_chain.is_empty() {
                    counter += 1;
                    let id = format!("__hf_ds_{counter}");
                    defs.push_str(&format!(
                        "<filter id=\"{id}\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\">{fe_chain}</filter>"
                    ));
                    filter_id = Some(id);
                    continue;
                }
            }
            kept.push(trimmed);
        }
        out_body.push_str(&body[pos..style_start]);
        if !kept.is_empty() {
            out_body.push_str("style=");
            out_body.push(q as char);
            out_body.push_str(&kept.join(";"));
            out_body.push(q as char);
        }
        if let Some(id) = filter_id {
            out_body.push_str(&format!(" filter=\"url(#{id})\""));
        }
        pos = style_end + 1;
    }
    out_body.push_str(&body[pos..]);
    if defs.is_empty() {
        return svg.to_string();
    }
    let mut full = String::with_capacity(svg.len() + defs.len() + 16);
    full.push_str(&svg[..svg_open_end]);
    full.push_str("<defs>");
    full.push_str(&defs);
    full.push_str("</defs>");
    full.push_str(&out_body);
    full
}

fn ensure_svg_root(svg: &str, css_w: f64, css_h: f64, current_color: [f64; 4]) -> String {
    let Some(start) = svg.find("<svg") else {
        return svg.to_string();
    };
    let Some(end_rel) = svg[start..].find('>') else {
        return svg.to_string();
    };
    let tag_end = start + end_rel;
    let self_closing = svg[..tag_end].ends_with('/');
    let insert_at = if self_closing { tag_end - 1 } else { tag_end };
    let open_tag = &svg[start..insert_at];

    let mut inject = String::new();
    if !open_tag.contains("xmlns=") {
        inject.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
    }
    if !open_tag.contains("width=") && css_w > 0.0 {
        inject.push_str(&format!(" width=\"{css_w:.2}\""));
    }
    if !open_tag.contains("height=") && css_h > 0.0 {
        inject.push_str(&format!(" height=\"{css_h:.2}\""));
    }
    if !open_tag.contains("color=") && !open_tag.contains("color:") {
        let hex = format_color([current_color[0], current_color[1], current_color[2], 1.0]);
        inject.push_str(&format!(" color=\"{hex}\""));
    }
    if inject.is_empty() {
        return svg.to_string();
    }
    let mut out = String::with_capacity(svg.len() + inject.len());
    out.push_str(&svg[..insert_at]);
    out.push_str(&inject);
    out.push_str(&svg[insert_at..]);
    out
}

fn strip_root_container_css(svg: &str) -> String {
    let Some(start) = svg.find("<svg") else { return svg.to_string() };
    let Some(end_rel) = svg[start..].find('>') else { return svg.to_string() };
    let open = &svg[start..start + end_rel];
    let Some(s_rel) = open.find("style=") else { return svg.to_string() };
    let q_pos = start + s_rel + 6;
    let Some(q) = svg.as_bytes().get(q_pos).copied().filter(|&b| b == b'"' || b == b'\'') else {
        return svg.to_string();
    };
    let Some(close_rel) = svg[q_pos + 1..start + end_rel].find(q as char) else {
        return svg.to_string();
    };
    let style_val = &svg[q_pos + 1..q_pos + 1 + close_rel];
    let mut kept = Vec::new();
    for decl in style_val.split(';') {
        let trimmed = decl.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, _)) = trimmed.split_once(':') else { continue };
        let key = k.trim().to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "position"
                | "left"
                | "top"
                | "right"
                | "bottom"
                | "inset"
                | "width"
                | "height"
                | "margin"
                | "margin-left"
                | "margin-top"
                | "margin-right"
                | "margin-bottom"
                | "opacity"
                | "filter"
                | "transform"
                | "transform-origin"
                | "mix-blend-mode"
                | "z-index"
                | "display"
                | "overflow"
                | "overflow-x"
                | "overflow-y"
                | "clip-path"
                | "mask"
                | "mask-image"
                | "-webkit-mask"
                | "-webkit-mask-image"
        ) {
            continue;
        }
        kept.push(trimmed);
    }
    let mut out = String::with_capacity(svg.len());
    out.push_str(&svg[..q_pos + 1]);
    out.push_str(&kept.join(";"));
    out.push_str(&svg[q_pos + 1 + close_rel..]);
    out
}

/// Extracts an XML attribute value (ASCII case-insensitive name match) from an opening tag body.
fn find_xml_attr(tag: &str, name: &str) -> Option<(usize, usize, String)> {
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    while i + name.len() < bytes.len() {
        let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if prev_ok
            && tag.is_char_boundary(i)
            && tag.is_char_boundary(i + name.len())
            && tag[i..i + name.len()].eq_ignore_ascii_case(name)
        {
            let mut cur = i + name.len();
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes.get(cur) == Some(&b'=') {
                cur += 1;
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if let Some(&q) = bytes.get(cur).filter(|&&b| b == b'"' || b == b'\'') {
                    let val_start = cur + 1;
                    if let Some(end_rel) = tag[val_start..].find(q as char) {
                        let attr_end = val_start + end_rel + 1;
                        return Some((i, attr_end, tag[val_start..val_start + end_rel].to_string()));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn remove_xml_attr(tag: &str, name: &str) -> String {
    if let Some((start, end, _)) = find_xml_attr(tag, name) {
        let mut out = String::with_capacity(tag.len());
        out.push_str(tag[..start].trim_end());
        out.push_str(&tag[end..]);
        out
    } else {
        tag.to_string()
    }
}

/// Converts `<tspan ... opacity="v" ...>` (attribute or inline CSS `opacity`) into `fill-opacity`
/// and `stroke-opacity` so `usvg` honors per-span opacity just like browsers.
fn rewrite_tspan_opacity(svg: &str) -> String {
    if !svg.contains("<tspan") || !svg.contains("opacity") {
        return svg.to_string();
    }
    let mut out = String::with_capacity(svg.len() + 64);
    let mut pos = 0usize;
    while let Some(rel) = svg[pos..].find("<tspan") {
        let tag_start = pos + rel;
        let next = svg.as_bytes().get(tag_start + 6).copied().unwrap_or(0);
        if !matches!(next, b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
            out.push_str(&svg[pos..tag_start + 6]);
            pos = tag_start + 6;
            continue;
        }
        let Some(end_rel) = svg[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + end_rel;
        let self_closing = svg.as_bytes().get(tag_end.saturating_sub(1)) == Some(&b'/');
        let body_end = if self_closing { tag_end - 1 } else { tag_end };
        let body = &svg[tag_start + 6..body_end];

        let mut opacity_val: Option<f64> = None;
        let mut cleaned = body.to_string();
        if let Some((_, _, v)) = find_xml_attr(&cleaned, "opacity")
            && let Ok(op) = v.trim().parse::<f64>()
            && op.is_finite()
        {
            opacity_val = Some(op.clamp(0.0, 1.0));
            cleaned = remove_xml_attr(&cleaned, "opacity");
        }

        let mut style_decls: Vec<(String, String)> = Vec::new();
        if let Some((_, _, sv)) = find_xml_attr(&cleaned, "style") {
            for decl in sv.split(';') {
                let trimmed = decl.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim().to_string();
                    if key == "opacity" {
                        if let Ok(op) = val.parse::<f64>()
                            && op.is_finite()
                        {
                            opacity_val = Some(op.clamp(0.0, 1.0));
                        }
                        continue;
                    }
                    style_decls.push((key, val));
                }
            }
            cleaned = remove_xml_attr(&cleaned, "style");
        }

        out.push_str(&svg[pos..tag_start]);
        if let Some(op) = opacity_val {
            let mut fill_op = find_xml_attr(&cleaned, "fill-opacity")
                .and_then(|(_, _, v)| v.trim().parse::<f64>().ok())
                .unwrap_or(1.0);
            let mut stroke_op = find_xml_attr(&cleaned, "stroke-opacity")
                .and_then(|(_, _, v)| v.trim().parse::<f64>().ok())
                .unwrap_or(1.0);
            for (k, v) in &style_decls {
                if k == "fill-opacity"
                    && let Ok(parsed) = v.parse::<f64>()
                {
                    fill_op = parsed;
                } else if k == "stroke-opacity"
                    && let Ok(parsed) = v.parse::<f64>()
                {
                    stroke_op = parsed;
                }
            }
            style_decls.retain(|(k, _)| k != "fill-opacity" && k != "stroke-opacity");
            style_decls.push(("fill-opacity".to_string(), format!("{:.6}", (fill_op * op).clamp(0.0, 1.0))));
            style_decls.push(("stroke-opacity".to_string(), format!("{:.6}", (stroke_op * op).clamp(0.0, 1.0))));
            cleaned = remove_xml_attr(&cleaned, "fill-opacity");
            cleaned = remove_xml_attr(&cleaned, "stroke-opacity");
            let style_str: String = style_decls
                .iter()
                .map(|(k, v)| format!("{k}:{v}"))
                .collect::<Vec<_>>()
                .join(";");
            out.push_str("<tspan");
            out.push_str(&cleaned);
            out.push_str(" style=\"");
            out.push_str(&style_str);
            out.push('"');
            if self_closing {
                out.push('/');
            }
            out.push('>');
        } else {
            out.push_str(&svg[tag_start..=tag_end]);
        }
        pos = tag_end + 1;
    }
    out.push_str(&svg[pos..]);
    out
}

/// Applies parent `<text textLength="..." lengthAdjust="spacingAndGlyphs">` across child `<tspan>`s,
/// which `usvg` ignores because it only checks `textLength` on leaf `<tspan>` elements.
fn rewrite_text_length_with_tspans(
    svg: &str,
    opt: &usvg::Options,
    resolvers: &usvg::Resolvers,
) -> String {
    if !svg.contains("textLength=") || !svg.contains("<tspan") {
        return svg.to_string();
    }
    let Some(svg_open_end) = svg.find("<svg").and_then(|s| svg[s..].find('>').map(|e| s + e + 1)) else {
        return svg.to_string();
    };
    let svg_open = &svg[..svg_open_end];
    let mut out = String::with_capacity(svg.len() + 64);
    let mut pos = 0usize;
    while let Some(rel) = svg[pos..].find("<text") {
        let start = pos + rel;
        let next = svg.as_bytes().get(start + 5).copied().unwrap_or(0);
        if !matches!(next, b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
            out.push_str(&svg[pos..start + 5]);
            pos = start + 5;
            continue;
        }
        let Some(open_end_rel) = svg[start..].find('>') else { break };
        let open_end = start + open_end_rel;
        if svg[start..open_end].trim_end().ends_with('/') {
            out.push_str(&svg[pos..=open_end]);
            pos = open_end + 1;
            continue;
        }
        let Some(close_rel) = svg[open_end + 1..].find("</text>") else { break };
        let close_end = open_end + 1 + close_rel + 7;
        let open_tag = &svg[start..=open_end];
        let inner = &svg[open_end + 1..open_end + 1 + close_rel];

        let target_len = find_xml_attr(open_tag, "textLength")
            .and_then(|(_, _, v)| v.trim().trim_end_matches("px").parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.5);
        let is_spacing_and_glyphs = find_xml_attr(open_tag, "lengthAdjust")
            .is_some_and(|(_, _, v)| v.trim().eq_ignore_ascii_case("spacingAndGlyphs"));

        if let Some(target) = target_len
            && is_spacing_and_glyphs
            && inner.contains("<tspan")
        {
            let x = find_xml_attr(open_tag, "x")
                .and_then(|(_, _, v)| v.split_whitespace().next()?.trim_end_matches("px").parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let stripped_open = remove_xml_attr(&remove_xml_attr(open_tag, "textLength"), "lengthAdjust");
            let probe_svg = format!("{svg_open}{stripped_open}{inner}</text></svg>");
            if let Ok(probe_tree) = usvg::Tree::from_str(&probe_svg, opt, resolvers)
                && let Some(bbox) = probe_tree.root().abs_layer_bounding_box()
            {
                let natural_w = f64::from(bbox.width());
                if natural_w > 1.0 {
                    let sx = (target / natural_w).clamp(0.05, 20.0);
                    let scale_tx = format!("translate({x:.3} 0) scale({sx:.6} 1) translate({:.3} 0)", -x);
                    let new_open = if let Some((_, _, existing)) = find_xml_attr(&stripped_open, "transform") {
                        let without_tx = remove_xml_attr(&stripped_open, "transform");
                        let base = &without_tx[..without_tx.len() - 1];
                        format!("{base} transform=\"{existing} {scale_tx}\">")
                    } else {
                        let base = &stripped_open[..stripped_open.len() - 1];
                        format!("{base} transform=\"{scale_tx}\">")
                    };
                    out.push_str(&svg[pos..start]);
                    out.push_str(&new_open);
                    out.push_str(inner);
                    out.push_str("</text>");
                    pos = close_end;
                    continue;
                }
            }
        }
        out.push_str(&svg[pos..close_end]);
        pos = close_end;
    }
    out.push_str(&svg[pos..]);
    out
}

/// Rasterizes inline SVG markup via `resvg` into a straight-alpha [`ImageF32`] plus its top-left offset
/// in CSS pixels relative to the `<svg>` box.
pub fn rasterize_svg_resvg(
    markup: &str,
    css_w: f64,
    css_h: f64,
    scale: f64,
    overflow_visible: bool,
    current_color: [f64; 4],
) -> Result<(ImageF32, [f64; 2]), String> {
    let custom = custom_faces()
        .read()
        .map_err(|_| "resvg font registry lock poisoned".to_string())?
        .clone();
    let resolver = AliasFontResolver {
        custom,
        system: system_resolver(),
    };

    let default_size = usvg::Size::from_wh((css_w as f32).max(1.0), (css_h as f32).max(1.0))
        .unwrap_or_else(|| usvg::Options::default().default_size);
    let opt = usvg::Options {
        font_family: "Inter".to_string(),
        default_size,
        ..usvg::Options::default()
    };

    let resolvers = usvg::Resolvers {
        font: &resolver,
        ..usvg::Resolvers::default()
    };

    let s1 = strip_root_container_css(markup);
    let s2 = ensure_svg_root(&s1, css_w, css_h, current_color);
    let s3 = rewrite_color_mix(&s2);
    let s4 = rewrite_inline_drop_shadows(&s3);
    let s5 = rewrite_text_length_with_tspans(&s4, &opt, &resolvers);
    let prepared = rewrite_tspan_opacity(&s5);

    let tree = usvg::Tree::from_str(&prepared, &opt, &resolvers)
        .map_err(|e| format!("resvg parse failed: {e}"))?;
    let tree_size = tree.size();
    let tw = f64::from(tree_size.width()).max(1.0);
    let th = f64::from(tree_size.height()).max(1.0);

    let box_w = if css_w > 0.0 { css_w } else { tw };
    let box_h = if css_h > 0.0 { css_h } else { th };
    let sx = box_w / tw;
    let sy = box_h / th;

    let (min_x, min_y, max_x, max_y) = if overflow_visible
        && let Some(bbox) = tree.root().abs_layer_bounding_box()
    {
        let x0 = (f64::from(bbox.left()) * sx - 4.0).min(0.0).max(-box_w);
        let y0 = (f64::from(bbox.top()) * sy - 4.0).min(0.0).max(-box_h);
        let x1 = (f64::from(bbox.right()) * sx + 4.0).max(box_w).min(box_w * 2.0);
        let y1 = (f64::from(bbox.bottom()) * sy + 4.0).max(box_h).min(box_h * 2.0);
        (x0, y0, x1, y1)
    } else {
        (0.0, 0.0, box_w, box_h)
    };

    let span_w = (max_x - min_x).max(1.0);
    let span_h = (max_y - min_y).max(1.0);
    let max_scale = f64::from(MAX_SVG_PIXMAP_DIM) / span_w.max(span_h);
    let eff_scale = scale.clamp(0.25, 4.0).min(max_scale);
    let pw = (span_w * eff_scale).ceil().clamp(1.0, f64::from(MAX_SVG_PIXMAP_DIM)) as u32;
    let ph = (span_h * eff_scale).ceil().clamp(1.0, f64::from(MAX_SVG_PIXMAP_DIM)) as u32;

    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)
        .ok_or_else(|| format!("resvg pixmap allocation failed ({pw}x{ph})"))?;

    let transform = tiny_skia::Transform::from_scale((sx * eff_scale) as f32, (sy * eff_scale) as f32)
        .post_translate((-min_x * eff_scale) as f32, (-min_y * eff_scale) as f32);

    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut img = ImageF32::new(pw, ph);
    let src = pixmap.data();
    let dst = &mut img.data;
    for (s, d) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
        let a = f32::from(s[3]) / 255.0;
        if a > 1e-6 {
            let inv = 1.0 / (255.0 * a);
            d[0] = (f32::from(s[0]) * inv).clamp(0.0, 1.0);
            d[1] = (f32::from(s[1]) * inv).clamp(0.0, 1.0);
            d[2] = (f32::from(s[2]) * inv).clamp(0.0, 1.0);
            d[3] = a;
        }
    }

    Ok((img, [min_x, min_y]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_tspan_opacity_to_fill_and_stroke_opacity() {
        let svg = r##"<svg width="200" height="80"><text x="10" y="50" fill="#fff" stroke="#fff" stroke-width="2"><tspan opacity="1" style="opacity:1;">Hi </tspan><tspan opacity="0" style="opacity:0;">Hidden</tspan></text></svg>"##;
        let out = rewrite_tspan_opacity(svg);
        assert!(!out.contains("opacity=\"0\""), "{out}");
        assert!(!out.contains("style=\"opacity:0"), "{out}");
        assert!(out.contains("fill-opacity:0.000000;stroke-opacity:0.000000"), "{out}");
        assert!(out.contains("fill-opacity:1.000000;stroke-opacity:1.000000"), "{out}");
    }

    #[test]
    fn tspan_zero_opacity_is_invisible_when_rasterized() {
        let svg = r##"<svg width="200" height="80"><text x="10" y="60" font-size="48" fill="#ffffff" stroke="#ffffff" stroke-width="2"><tspan opacity="0" style="opacity:0;">OOOOO</tspan></text></svg>"##;
        let (img, _) = rasterize_svg_resvg(svg, 200.0, 80.0, 1.0, false, [1.0; 4]).expect("rasterize");
        let max_a = img.data.chunks_exact(4).map(|p| p[3]).fold(0.0f32, f32::max);
        assert!(max_a < 1e-4, "expected fully transparent image, got max alpha {max_a}");
    }

    #[test]
    fn blocks_font_face_traversal_and_absolute_paths_outside_base_dir() {
        let root = std::env::temp_dir().join(format!("hf-font-contain-{}", std::process::id()));
        let sandbox = root.join("project");
        let assets_dir = sandbox.join("assets");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&assets_dir).expect("mkdir");

        let font_src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../assets/fonts/Inter-Regular.ttf");
        let outside_font = root.join("secret.ttf");
        let inside_font = assets_dir.join("inside.ttf");
        std::fs::copy(&font_src, &outside_font).expect("copy outside");
        std::fs::copy(&font_src, &inside_font).expect("copy inside");

        let abs_outside = outside_font.to_string_lossy().into_owned();
        let file_uri_outside = format!("file://{abs_outside}");
        let entries = vec![
            ("EscapePasswdRel".to_string(), "../../etc/passwd".to_string()),
            ("EscapePasswdAbs".to_string(), "/etc/passwd".to_string()),
            ("EscapeRelFont".to_string(), "../secret.ttf".to_string()),
            ("EscapePctFont".to_string(), "%2e%2e/secret.ttf".to_string()),
            ("EscapeAbsFont".to_string(), abs_outside.clone()),
            ("EscapeFileUri".to_string(), file_uri_outside),
            ("AllowedContainedFont".to_string(), "assets/inside.ttf".to_string()),
        ];

        register_stylesheet_font_faces(&entries, None);
        assert!(!global_font_library().has_custom_family("AllowedContainedFont"));
        assert!(!global_font_library().has_custom_family("EscapeAbsFont"));

        register_stylesheet_font_faces(&entries, Some(&sandbox));
        for blocked in [
            "EscapePasswdRel",
            "EscapePasswdAbs",
            "EscapeRelFont",
            "EscapePctFont",
            "EscapeAbsFont",
            "EscapeFileUri",
        ] {
            assert!(
                !global_font_library().has_custom_family(blocked),
                "{blocked} should have been blocked by base_dir containment"
            );
        }
        assert!(
            global_font_library().has_custom_family("AllowedContainedFont"),
            "contained relative font inside base_dir should load"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn preserves_distinct_opentype_weights_for_same_font_family() {
        let fonts_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts");
        let reg_bytes = std::fs::read(fonts_dir.join("Inter-Regular.ttf")).expect("regular");
        let bold_bytes = std::fs::read(fonts_dir.join("Inter-SemiBold.ttf")).expect("semibold");

        let alias = "HfMultiWeightProbe";
        assert!(register_font_face_bytes(alias, &reg_bytes, None, None));
        assert!(register_font_face_bytes(alias, &bold_bytes, None, None));

        let svg_reg = format!(
            r##"<svg width="260" height="90"><text x="12" y="68" font-family="{alias}" font-weight="400" font-size="64" fill="#ffffff">HHH</text></svg>"##
        );
        let svg_bold = format!(
            r##"<svg width="260" height="90"><text x="12" y="68" font-family="{alias}" font-weight="600" font-size="64" fill="#ffffff">HHH</text></svg>"##
        );
        let (img_reg, _) = rasterize_svg_resvg(&svg_reg, 260.0, 90.0, 1.0, false, [1.0; 4]).expect("reg");
        let (img_bold, _) = rasterize_svg_resvg(&svg_bold, 260.0, 90.0, 1.0, false, [1.0; 4]).expect("bold");

        let ink_reg: f64 = img_reg.data.chunks_exact(4).map(|p| f64::from(p[3])).sum();
        let ink_bold: f64 = img_bold.data.chunks_exact(4).map(|p| f64::from(p[3])).sum();
        assert!(
            ink_bold > ink_reg * 1.10,
            "expected weight 600 ({ink_bold:.1}) to be noticeably heavier than weight 400 ({ink_reg:.1})"
        );
    }

    #[test]
    fn rewrite_text_length_skips_self_closing_text_tags() {
        let fonts_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts");
        let reg_bytes = std::fs::read(fonts_dir.join("Inter-Regular.ttf")).expect("regular");
        let alias = "HfSelfCloseTestFont";
        assert!(register_font_face_bytes(alias, &reg_bytes, None, None));

        let svg = format!(
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100">"##,
                r##"<text x="0" y="20" textLength="100" lengthAdjust="spacingAndGlyphs"/>"##,
                r##"<text x="10" y="70" font-family="{alias}" font-size="40" fill="#ffffff" textLength="240" lengthAdjust="spacingAndGlyphs"><tspan>Hi</tspan></text>"##,
                r##"</svg>"##,
            ),
            alias = alias
        );
        let resolver = AliasFontResolver {
            custom: custom_faces().read().map(|g| g.clone()).unwrap_or_default(),
            system: system_resolver(),
        };
        let opt = usvg::Options {
            font_family: alias.to_string(),
            ..usvg::Options::default()
        };
        let resolvers = usvg::Resolvers { font: &resolver, ..usvg::Resolvers::default() };
        let rewritten = rewrite_text_length_with_tspans(&svg, &opt, &resolvers);
        assert!(
            rewritten.contains(r##"<text x="0" y="20" textLength="100" lengthAdjust="spacingAndGlyphs"/>"##),
            "self-closing text tag must stay untouched: {rewritten}"
        );
        assert!(
            rewritten.contains(r##"transform="translate(10.000 0) scale("##),
            "following <text> with <tspan> must still be rewritten: {rewritten}"
        );
    }

    #[test]
    fn custom_faces_registry_is_bounded() {
        let fonts_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts");
        let reg_bytes = std::fs::read(fonts_dir.join("Inter-Regular.ttf")).expect("regular");
        for i in 0..(MAX_CUSTOM_FACES + 20) {
            let _ = register_font_face_bytes(&format!("CapProbeFont{i}"), &reg_bytes, Some(400), Some(false));
        }
        let len = custom_faces().read().map(|g| g.len()).unwrap_or(usize::MAX);
        assert!(len <= MAX_CUSTOM_FACES, "expected CUSTOM_FACES <= {MAX_CUSTOM_FACES}, got {len}");
    }
}
