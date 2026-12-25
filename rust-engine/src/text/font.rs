//! Real TrueType/OpenType font loading via `fontdue` with family/style resolution,
//! glyph caching, kerning, line metrics, and a crisp 8x12 procedural ASCII fallback.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use fontdue::{Font, FontSettings};

/// Rasterized glyph coverage bitmap and placement metrics.
///
/// Coordinate conventions match `fontdue::Metrics`:
/// - `xmin`: horizontal offset in pixels from the pen origin to the left edge of the bitmap.
/// - `ymin`: vertical offset in pixels from the baseline to the **bottom** edge of the bitmap (Y-up).
/// - `coverage`: row-major top-to-bottom coverage values in `[0.0, 1.0]` of length `width * height`.
#[derive(Clone, Debug)]
pub struct GlyphBitmap {
    pub width: usize,
    pub height: usize,
    pub xmin: i32,
    pub ymin: i32,
    pub advance_width: f32,
    pub coverage: Vec<f32>,
}

impl GlyphBitmap {
    /// Returns an empty glyph bitmap with the given horizontal advance width.
    pub fn empty(advance_width: f32) -> Self {
        Self {
            width: 0,
            height: 0,
            xmin: 0,
            ymin: 0,
            advance_width,
            coverage: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    face_idx: usize,
    ch: char,
    px_tenths: u32,
}

enum FontSource {
    #[cfg(feature = "embedded-fonts")]
    Embedded(&'static [u8]),
    File(PathBuf),
}

struct FontFace {
    family_norm: String,
    weight: u16,
    italic: bool,
    source: Option<FontSource>,
    font: OnceLock<Option<Font>>,
}

impl FontFace {
    fn from_loaded(family_norm: String, weight: u16, italic: bool, font: Font) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(Some(font));
        Self { family_norm, weight, italic, source: None, font: cell }
    }

    fn lazy(family_norm: String, weight: u16, italic: bool, source: FontSource) -> Self {
        Self { family_norm, weight, italic, source: Some(source), font: OnceLock::new() }
    }

    fn loaded_font(&self) -> Option<&Font> {
        self.font.get().and_then(|opt| opt.as_ref())
    }

    fn get_font(&self) -> Option<&Font> {
        self.font
            .get_or_init(|| {
                let settings = FontSettings {
                    collection_index: 0,
                    scale: 64.0,
                    ..FontSettings::default()
                };
                match self.source.as_ref()? {
                    #[cfg(feature = "embedded-fonts")]
                    FontSource::Embedded(bytes) => Font::from_bytes(*bytes, settings).ok(),
                    FontSource::File(path) => {
                        let bytes = std::fs::read(path).ok()?;
                        Font::from_bytes(bytes, settings).ok()
                    }
                }
            })
            .as_ref()
    }
}

/// Thread-safe library of loaded TrueType/OpenType font faces with cached glyph rasterization
/// and graceful fallback to built-in crisp 8x12 procedural ASCII glyphs.
pub struct FontLibrary {
    faces: Vec<FontFace>,
    allow_system_scan: bool,
    system_faces: OnceLock<Vec<FontFace>>,
    cache: RwLock<HashMap<GlyphCacheKey, GlyphBitmap>>,
}

const MAX_GLYPH_CACHE_ENTRIES: usize = 8192;
const MAX_FONT_DIR_DEPTH: usize = 8;

#[cfg(feature = "embedded-fonts")]
const EMBEDDED_FONTS: [(&str, &str, &[u8]); 4] = [
    ("Inter", "Regular", include_bytes!("../../../assets/fonts/Inter-Regular.ttf")),
    ("Inter", "Medium", include_bytes!("../../../assets/fonts/Inter-Medium.ttf")),
    ("Inter", "SemiBold", include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")),
    ("JetBrains Mono", "Regular", include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf")),
];

static GLOBAL_FONT_LIBRARY: OnceLock<FontLibrary> = OnceLock::new();

/// Returns the lazily-initialized global [`FontLibrary`] loaded from the project's font assets.
pub fn global_font_library() -> &'static FontLibrary {
    GLOBAL_FONT_LIBRARY.get_or_init(FontLibrary::load_default)
}

impl Default for FontLibrary {
    fn default() -> Self {
        Self::load_default()
    }
}

impl FontLibrary {
    /// Creates an empty font library that uses the built-in procedural 8x12 fallback glyphs.
    pub fn empty() -> Self {
        Self {
            faces: Vec::new(),
            allow_system_scan: false,
            system_faces: OnceLock::new(),
            cache: RwLock::new(HashMap::new()),
        }
    }

    /// Searches project, embedded OFL fallback, and system font directories, loading all `.ttf`/`.otf` fonts found.
    pub fn load_default() -> Self {
        let mut lib = Self::empty();
        let mut visited = HashSet::new();
        let mut candidate_dirs: Vec<PathBuf> = Vec::new();
        if let Ok(extra) = std::env::var("HYPERRATTLE_FONTS_DIR") {
            for part in extra.split(':') {
                if !part.trim().is_empty() {
                    candidate_dirs.push(PathBuf::from(part.trim()));
                }
            }
        }
        candidate_dirs.extend([
            PathBuf::from("Fonts"),
            PathBuf::from("fonts"),
            PathBuf::from("assets/fonts"),
            PathBuf::from("../Fonts"),
            PathBuf::from("../assets/fonts"),
            PathBuf::from("../../assets/fonts"),
        ]);
        if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
            let m = PathBuf::from(manifest_dir);
            candidate_dirs.push(m.join("assets/fonts"));
            candidate_dirs.push(m.join("../assets/fonts"));
        }

        for dir in candidate_dirs {
            if dir.is_dir() {
                let _ = lib.load_from_dir_recursive_inner(&dir, 0, &mut visited);
            }
        }

        #[cfg(feature = "embedded-fonts")]
        {
            lib.load_embedded_fonts();
        }

        lib.allow_system_scan = true;
        lib
    }

    /// Registers the embedded SIL OFL fallback faces (`Inter`, `JetBrains Mono`) lazily when not already loaded.
    #[cfg(feature = "embedded-fonts")]
    pub fn load_embedded_fonts(&mut self) -> usize {
        let mut count = 0usize;
        for (family, style, bytes) in EMBEDDED_FONTS {
            let family_norm = normalize_family(family);
            let (weight, italic) = parse_style(style);
            if self.has_face(&family_norm, weight, italic) {
                continue;
            }
            self.faces.push(FontFace::lazy(
                family_norm,
                weight,
                italic,
                FontSource::Embedded(bytes),
            ));
            count += 1;
        }
        count
    }

    /// Loads all `.ttf` and `.otf` font files from `dir`, returning the number of faces loaded.
    pub fn load_from_dir(&mut self, dir: &Path) -> usize {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };

        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| is_font_file(p))
            .collect();
        paths.sort();

        let mut count = 0usize;
        for path in paths {
            if self.load_font_file(&path) {
                count += 1;
            }
        }
        count
    }

    /// Recursively loads all `.ttf` and `.otf` font files under `dir`, returning the number of faces loaded.
    pub fn load_from_dir_recursive(&mut self, dir: &Path) -> usize {
        let mut visited = HashSet::new();
        self.load_from_dir_recursive_inner(dir, 0, &mut visited)
    }

    fn load_from_dir_recursive_inner(
        &mut self,
        dir: &Path,
        depth: usize,
        visited: &mut HashSet<PathBuf>,
    ) -> usize {
        if depth > MAX_FONT_DIR_DEPTH {
            return 0;
        }
        let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !visited.insert(canonical) {
            return 0;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };

        let mut files = Vec::new();
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                subdirs.push(path);
            } else if is_font_file(&path) {
                files.push(path);
            }
        }
        files.sort();
        subdirs.sort();

        let mut count = 0usize;
        for path in files {
            if self.load_font_file(&path) {
                count += 1;
            }
        }
        for sub in subdirs {
            count += self.load_from_dir_recursive_inner(&sub, depth + 1, visited);
        }
        count
    }

    fn load_font_file(&mut self, path: &Path) -> bool {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown");
        let (family, style) = split_filename_family_style(stem);
        let family_norm = normalize_family(&family);
        let (weight, italic) = parse_style(&style);
        if self.has_face(&family_norm, weight, italic) {
            return false;
        }
        self.faces.push(FontFace::lazy(
            family_norm,
            weight,
            italic,
            FontSource::File(path.to_path_buf()),
        ));
        if !stem.eq_ignore_ascii_case(&family) {
            let stem_norm = normalize_family(stem);
            if !self.has_face(&stem_norm, weight, italic) {
                self.faces.push(FontFace::lazy(
                    stem_norm,
                    weight,
                    italic,
                    FontSource::File(path.to_path_buf()),
                ));
            }
        }
        true
    }

    fn has_face(&self, family_norm: &str, weight: u16, italic: bool) -> bool {
        self.faces
            .iter()
            .any(|f| f.family_norm == family_norm && f.weight == weight && f.italic == italic)
    }

    /// Parses and registers raw TrueType/OpenType font bytes under `(family, style)`.
    pub fn register_font_bytes(&mut self, family: &str, style: &str, bytes: &[u8]) -> bool {
        let settings = FontSettings {
            collection_index: 0,
            scale: 64.0,
            ..FontSettings::default()
        };
        let Ok(font) = Font::from_bytes(bytes, settings) else {
            return false;
        };
        let family_norm = normalize_family(family);
        let (weight, italic) = parse_style(style);
        self.faces.push(FontFace::from_loaded(family_norm, weight, italic, font));
        true
    }

    /// Returns the number of loaded TrueType/OpenType font faces.
    pub fn loaded_font_count(&self) -> usize {
        self.faces.len()
    }

    /// Returns true if at least one TrueType/OpenType font face is loaded.
    pub fn has_loaded_fonts(&self) -> bool {
        !self.faces.is_empty()
    }

    /// Iterates over loaded `(normalized_family, weight)` pairs.
    pub fn loaded_faces(&self) -> impl Iterator<Item = (&str, u16)> + '_ {
        self.faces.iter().map(|f| (f.family_norm.as_str(), f.weight))
    }

    /// Rasterizes `ch` at `px_size` pixels using the closest loaded font face or procedural fallback.
    pub fn rasterize_glyph(
        &self,
        family: &str,
        style: &str,
        ch: char,
        px_size: f32,
    ) -> GlyphBitmap {
        let px = px_size.max(1.0);
        if let Some(face_idx) = self.resolve_face_index(family, style) {
            let key = GlyphCacheKey {
                face_idx,
                ch,
                px_tenths: (px * 10.0).round() as u32,
            };
            if let Ok(guard) = self.cache.read()
                && let Some(cached) = guard.get(&key)
            {
                return cached.clone();
            }

            let primary = self.face_at(face_idx).and_then(|f| f.get_font());
            // If glyph is missing in the primary face, try already-loaded faces first, then lazy faces, then procedural.
            let bitmap = if let Some(font) = primary
                && (font.lookup_glyph_index(ch) != 0 || ch.is_whitespace())
            {
                let (metrics, raw) = font.rasterize(ch, px);
                let coverage = raw.into_iter().map(|b| b as f32 / 255.0).collect();
                GlyphBitmap {
                    width: metrics.width,
                    height: metrics.height,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    advance_width: metrics.advance_width,
                    coverage,
                }
            } else if let Some(alt_font) = self
                .faces
                .iter()
                .filter_map(|f| f.loaded_font())
                .find(|font| font.lookup_glyph_index(ch) != 0)
                .or_else(|| {
                    self.faces
                        .iter()
                        .filter_map(|f| f.get_font())
                        .find(|font| font.lookup_glyph_index(ch) != 0)
                })
            {
                let (metrics, raw) = alt_font.rasterize(ch, px);
                let coverage = raw.into_iter().map(|b| b as f32 / 255.0).collect();
                GlyphBitmap {
                    width: metrics.width,
                    height: metrics.height,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    advance_width: metrics.advance_width,
                    coverage,
                }
            } else {
                rasterize_procedural_glyph(ch, px)
            };

            if let Ok(mut guard) = self.cache.write() {
                if guard.len() >= MAX_GLYPH_CACHE_ENTRIES {
                    guard.clear();
                }
                guard.insert(key, bitmap.clone());
            }
            bitmap
        } else {
            rasterize_procedural_glyph(ch, px)
        }
    }

    /// Returns `(ascent, descent, line_gap)` in pixels at `px_size`.
    ///
    /// `ascent` is positive above the baseline, `descent` is negative below the baseline,
    /// and `line_gap` is non-negative.
    /// Returns horizontal advance width in pixels for `ch` at `px_size` without rasterizing a bitmap.
    pub fn advance_width(&self, family: &str, style: &str, ch: char, px_size: f32) -> f32 {
        let px = px_size.max(1.0);
        if let Some(face_idx) = self.resolve_face_index(family, style) {
            if let Some(font) = self.face_at(face_idx).and_then(|f| f.get_font())
                && (font.lookup_glyph_index(ch) != 0 || ch.is_whitespace())
            {
                return font.metrics(ch, px).advance_width;
            }
            if let Some(alt_font) = self
                .faces
                .iter()
                .filter_map(|f| f.loaded_font())
                .find(|font| font.lookup_glyph_index(ch) != 0)
                .or_else(|| {
                    self.faces
                        .iter()
                        .filter_map(|f| f.get_font())
                        .find(|font| font.lookup_glyph_index(ch) != 0)
                })
            {
                return alt_font.metrics(ch, px).advance_width;
            }
        }
        if ch == ' ' {
            px * 0.42
        } else if ch == '\t' {
            px * 1.68
        } else {
            px * 0.62
        }
    }

    pub fn line_metrics(&self, family: &str, style: &str, px_size: f32) -> (f32, f32, f32) {
        let px = px_size.max(1.0);
        if let Some(face_idx) = self.resolve_face_index(family, style)
            && let Some(font) = self.face_at(face_idx).and_then(|f| f.get_font())
            && let Some(m) = font.horizontal_line_metrics(px)
        {
            return (m.ascent, m.descent, m.line_gap);
        }
        (px * 0.80, -px * 0.20, px * 0.12)
    }

    /// Returns horizontal kerning adjustment in pixels between characters `a` and `b` at `px_size`.
    pub fn kern(&self, family: &str, style: &str, a: char, b: char, px_size: f32) -> f32 {
        let px = px_size.max(1.0);
        if let Some(face_idx) = self.resolve_face_index(family, style)
            && let Some(font) = self.face_at(face_idx).and_then(|f| f.get_font())
        {
            return font.horizontal_kern(a, b, px).unwrap_or(0.0);
        }
        0.0
    }

    fn system_faces(&self) -> &[FontFace] {
        if !self.allow_system_scan {
            return &[];
        }
        self.system_faces
            .get_or_init(|| {
                let mut tmp = FontLibrary::empty();
                let mut visited = HashSet::new();
                for sys_dir in [Path::new("/usr/local/share/fonts"), Path::new("/usr/share/fonts")] {
                    if sys_dir.is_dir() {
                        let _ = tmp.load_from_dir_recursive_inner(sys_dir, 0, &mut visited);
                    }
                }
                tmp.faces
            })
            .as_slice()
    }

    fn face_at(&self, idx: usize) -> Option<&FontFace> {
        if idx < self.faces.len() {
            self.faces.get(idx)
        } else {
            self.system_faces().get(idx - self.faces.len())
        }
    }

    /// Returns true if `family_norm` exists in project/embedded faces or (for explicit custom names) system fonts.
    pub fn has_family(&self, family_norm: &str) -> bool {
        if self.faces.iter().any(|f| f.family_norm == family_norm) {
            return true;
        }
        if matches!(
            family_norm,
            "" | "sansserif"
                | "sans"
                | "serif"
                | "monospace"
                | "mono"
                | "systemui"
                | "uisansserif"
                | "uimonospace"
                | "applesystem"
                | "blinkmacsystemfont"
                | "segoeui"
                | "roboto"
                | "helveticaneue"
                | "helvetica"
                | "arial"
        ) {
            return false;
        }
        self.system_faces().iter().any(|f| f.family_norm == family_norm)
    }

    fn best_in_slice<F>(faces: &[FontFace], predicate: F, target_weight: u16, target_italic: bool) -> Option<usize>
    where
        F: Fn(&FontFace) -> bool,
    {
        let mut best: Option<(usize, u32)> = None;
        for (idx, face) in faces.iter().enumerate() {
            if !predicate(face) {
                continue;
            }
            let italic_pen = if face.italic == target_italic { 0 } else { 500 };
            let weight_diff = (face.weight as i32 - target_weight as i32).unsigned_abs();
            let score = italic_pen + weight_diff;
            if best.is_none_or(|(_, b)| score < b) {
                best = Some((idx, score));
            }
        }
        best.map(|(idx, _)| idx)
    }

    fn resolve_face_index(&self, family: &str, style: &str) -> Option<usize> {
        let raw_family = normalize_family(family);
        let target_family = canonical_family_alias(family);
        let (target_weight, target_italic) = parse_style(style);

        // 1. Exact match on project / embedded faces first (zero /usr/share/fonts walk for Inter / JetBrains Mono).
        if !raw_family.is_empty()
            && raw_family != target_family
            && let Some(idx) = Self::best_in_slice(
                &self.faces,
                |f| f.family_norm == raw_family,
                target_weight,
                target_italic,
            )
        {
            return Some(idx);
        }

        let is_generic_or_embedded = matches!(
            raw_family.as_str(),
            "" | "inter"
                | "jetbrainsmono"
                | "sansserif"
                | "sans"
                | "monospace"
                | "mono"
                | "systemui"
                | "uisansserif"
                | "uimonospace"
                | "applesystem"
                | "blinkmacsystemfont"
                | "segoeui"
                | "roboto"
                | "helveticaneue"
                | "helvetica"
                | "arial"
        );

        if !is_generic_or_embedded && !raw_family.is_empty() {
            let sys = self.system_faces();
            if let Some(si) = Self::best_in_slice(sys, |f| f.family_norm == raw_family, target_weight, target_italic) {
                return Some(self.faces.len() + si);
            }
        }

        // 2. Exact canonical alias match in project / embedded faces.
        if let Some(idx) = Self::best_in_slice(
            &self.faces,
            |f| f.family_norm == target_family,
            target_weight,
            target_italic,
        ) {
            return Some(idx);
        }

        if self.allow_system_scan {
            let sys = self.system_faces();
            if let Some(si) = Self::best_in_slice(sys, |f| f.family_norm == target_family, target_weight, target_italic) {
                return Some(self.faces.len() + si);
            }
        }
        if self.faces.is_empty() {
            let sys = self.system_faces();
            if !sys.is_empty() {
                return Self::best_in_slice(sys, |_| true, target_weight, target_italic)
                    .map(|si| self.faces.len() + si);
            }
            return None;
        }

        // 2. Partial substring match on normalized family name.
        if !target_family.is_empty()
            && let Some(idx) = self.best_face_matching(
                |f| f.family_norm.contains(&target_family) || target_family.contains(&f.family_norm),
                target_weight,
                target_italic,
            )
        {
            return Some(idx);
        }

        // 3. Fallback to Inter if available, else any loaded face with closest style.
        if let Some(idx) =
            self.best_face_matching(|f| f.family_norm == "inter", target_weight, target_italic)
        {
            return Some(idx);
        }

        self.best_face_matching(|_| true, target_weight, target_italic)
    }

    fn best_face_matching<F>(
        &self,
        predicate: F,
        target_weight: u16,
        target_italic: bool,
    ) -> Option<usize>
    where
        F: Fn(&FontFace) -> bool,
    {
        let mut best: Option<(usize, u32)> = None;
        for (idx, face) in self.faces.iter().enumerate() {
            if !predicate(face) {
                continue;
            }
            let italic_pen = if face.italic == target_italic { 0 } else { 500 };
            let weight_diff = (face.weight as i32 - target_weight as i32).unsigned_abs();
            let score = italic_pen + weight_diff;
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((idx, score));
            }
        }
        best.map(|(idx, _)| idx)
    }
}

fn normalize_family(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn is_font_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf"))
}

fn canonical_family_alias(family: &str) -> String {
    let norm = normalize_family(family);
    match norm.as_str() {
        "" | "inter" | "sans" | "sansserif" | "arial" | "helvetica" | "helveticaneue"
        | "applesystem" | "blinkmacsystemfont" | "sfpro" | "sfprodisplay" | "sfprotext"
        | "uisansserif" | "roboto" | "segoeui" | "system" | "systemui" | "default"
        | "opensans" | "lato" => "inter".to_string(),
        "jetbrainsmono" | "mono" | "monospace" | "uimonospace" | "sfmono" | "courier"
        | "couriernew" | "consolas" | "menlo" | "monaco" | "firacode" | "sourcecodepro"
        | "ubuntumono" | "inconsolata" => "jetbrainsmono".to_string(),
        _ => norm,
    }
}

fn split_filename_family_style(stem: &str) -> (String, String) {
    if let Some((fam, sty)) = stem.split_once('-') {
        (fam.to_string(), sty.to_string())
    } else if let Some((fam, sty)) = stem.split_once('_') {
        (fam.to_string(), sty.to_string())
    } else {
        (stem.to_string(), "Regular".to_string())
    }
}

fn parse_style(style: &str) -> (u16, bool) {
    let norm = normalize_family(style);
    let italic = norm.contains("italic") || norm.contains("oblique");
    let weight = if norm.contains("thin") || norm.contains("hairline") {
        100
    } else if norm.contains("extralight") || norm.contains("ultralight") {
        200
    } else if norm.contains("light") {
        300
    } else if norm.contains("semibold") || norm.contains("demibold") {
        600
    } else if norm.contains("extrabold") || norm.contains("ultrabold") {
        800
    } else if norm.contains("black") || norm.contains("heavy") {
        900
    } else if norm.contains("bold") {
        700
    } else if norm.contains("medium") {
        500
    } else {
        400
    };
    (weight, italic)
}

// ---------------------------------------------------------------------------
// Built-in crisp 8x12 procedural bitmap fallback font for ASCII 0x20..=0x7E
// ---------------------------------------------------------------------------

/// Rasterizes a character using the built-in 8x12 procedural bitmap font with smooth
/// bilinear + contrast-sharpened upscaling.
fn rasterize_procedural_glyph(ch: char, px_size: f32) -> GlyphBitmap {
    let px = px_size.max(1.0);
    let advance = if ch == ' ' {
        px * 0.42
    } else if ch == '\t' {
        px * 1.68
    } else {
        px * 0.62
    };

    if ch.is_whitespace() {
        return GlyphBitmap::empty(advance);
    }

    let rows = procedural_glyph_8x12(ch);
    // Find tight non-empty bounds inside the 8x12 cell.
    let mut min_cx = 8usize;
    let mut max_cx = 0usize;
    let mut min_cy = 12usize;
    let mut max_cy = 0usize;
    for (y, &bits) in rows.iter().enumerate() {
        if bits == 0 {
            continue;
        }
        min_cy = min_cy.min(y);
        max_cy = max_cy.max(y);
        for x in 0..8usize {
            if (bits & (0x80 >> x)) != 0 {
                min_cx = min_cx.min(x);
                max_cx = max_cx.max(x);
            }
        }
    }
    if min_cx > max_cx || min_cy > max_cy {
        return GlyphBitmap::empty(advance);
    }

    // Scale 8x12 cell to target pixel height (baseline is at row 9.5 in cell space).
    let scale = px / 12.0;
    let cell_w = (8.0 * scale).ceil().max(1.0) as usize;
    let cell_h = (12.0 * scale).ceil().max(1.0) as usize;

    let mut full = vec![0.0_f32; cell_w * cell_h];
    let mut b_min_x = cell_w;
    let mut b_max_x = 0usize;
    let mut b_min_y = cell_h;
    let mut b_max_y = 0usize;

    for py in 0..cell_h {
        let sy = (py as f32 + 0.5) / scale - 0.5;
        for px_i in 0..cell_w {
            let sx = (px_i as f32 + 0.5) / scale - 0.5;
            let raw = sample_8x12_bilinear(&rows, sx, sy);
            // Smoothstep sharpen for crisp edges when upscaling.
            let cov = smoothstep(0.28, 0.72, raw);
            if cov > 0.002 {
                full[py * cell_w + px_i] = cov;
                b_min_x = b_min_x.min(px_i);
                b_max_x = b_max_x.max(px_i);
                b_min_y = b_min_y.min(py);
                b_max_y = b_max_y.max(py);
            }
        }
    }

    if b_min_x > b_max_x || b_min_y > b_max_y {
        return GlyphBitmap::empty(advance);
    }

    let out_w = b_max_x - b_min_x + 1;
    let out_h = b_max_y - b_min_y + 1;
    let mut coverage = vec![0.0_f32; out_w * out_h];
    for y in 0..out_h {
        let src_off = (b_min_y + y) * cell_w + b_min_x;
        let dst_off = y * out_w;
        coverage[dst_off..dst_off + out_w].copy_from_slice(&full[src_off..src_off + out_w]);
    }

    // Baseline sits at row 9.5 in the 12-row cell (rows 0..9 above baseline, 10..11 descenders).
    let baseline_px = (9.5 * scale).round() as i32;
    let bottom_px = (b_max_y + 1) as i32;
    let ymin = baseline_px - bottom_px;
    let xmin = b_min_x as i32;

    GlyphBitmap {
        width: out_w,
        height: out_h,
        xmin,
        ymin,
        advance_width: advance,
        coverage,
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn bit_8x12(rows: &[u8; 12], x: i32, y: i32) -> f32 {
    if !(0..8).contains(&x) || !(0..12).contains(&y) {
        return 0.0;
    }
    if (rows[y as usize] & (0x80 >> x)) != 0 {
        1.0
    } else {
        0.0
    }
}

#[inline]
fn sample_8x12_bilinear(rows: &[u8; 12], sx: f32, sy: f32) -> f32 {
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;

    let v00 = bit_8x12(rows, x0, y0);
    let v10 = bit_8x12(rows, x0 + 1, y0);
    let v01 = bit_8x12(rows, x0, y0 + 1);
    let v11 = bit_8x12(rows, x0 + 1, y0 + 1);

    let top = v00 + (v10 - v00) * fx;
    let bot = v01 + (v11 - v01) * fx;
    top + (bot - top) * fy
}

/// Returns an 8x12 monochrome bitmap (MSB = leftmost column, row 9 = baseline)
/// covering all printable ASCII characters `0x20..=0x7E` plus a `.notdef` box.
fn procedural_glyph_8x12(ch: char) -> [u8; 12] {
    match ch {
        ' ' => [0x00; 12],
        '!' => [0x00, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        '"' => [0x00, 0x66, 0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x00, 0x00, 0x36, 0x36, 0x7F, 0x36, 0x36, 0x7F, 0x36, 0x36, 0x00, 0x00],
        '$' => [0x18, 0x3E, 0x60, 0x60, 0x3C, 0x06, 0x06, 0x7C, 0x18, 0x18, 0x00, 0x00],
        '%' => [0x00, 0x62, 0x64, 0x08, 0x10, 0x10, 0x20, 0x4C, 0x8C, 0x00, 0x00, 0x00],
        '&' => [0x00, 0x38, 0x6C, 0x6C, 0x38, 0x76, 0xDC, 0xCC, 0xCC, 0x76, 0x00, 0x00],
        '\'' => [0x00, 0x18, 0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x00, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00, 0x00],
        ')' => [0x00, 0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00, 0x00],
        '*' => [0x00, 0x00, 0x00, 0x66, 0x3C, 0xFF, 0x3C, 0x66, 0x00, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x00, 0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00, 0x00, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x18, 0x30, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00],
        '/' => [0x00, 0x02, 0x04, 0x08, 0x10, 0x10, 0x20, 0x40, 0x80, 0x00, 0x00, 0x00],
        '0' => [0x00, 0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00],
        '1' => [0x00, 0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00, 0x00],
        '2' => [0x00, 0x3C, 0x66, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x66, 0x7E, 0x00, 0x00],
        '3' => [0x00, 0x3C, 0x66, 0x06, 0x06, 0x1C, 0x06, 0x06, 0x66, 0x3C, 0x00, 0x00],
        '4' => [0x00, 0x0C, 0x1C, 0x3C, 0x6C, 0xCC, 0xFE, 0x0C, 0x0C, 0x0C, 0x00, 0x00],
        '5' => [0x00, 0x7E, 0x60, 0x60, 0x7C, 0x06, 0x06, 0x06, 0x66, 0x3C, 0x00, 0x00],
        '6' => [0x00, 0x3C, 0x66, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00],
        '7' => [0x00, 0x7E, 0x66, 0x06, 0x0C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00],
        '8' => [0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00],
        '9' => [0x00, 0x3C, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x66, 0x3C, 0x00, 0x00],
        ':' => [0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00],
        ';' => [0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x18, 0x18, 0x18, 0x30, 0x00],
        '<' => [0x00, 0x00, 0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x00, 0x00, 0x00],
        '=' => [0x00, 0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        '>' => [0x00, 0x00, 0x60, 0x30, 0x18, 0x0C, 0x18, 0x30, 0x60, 0x00, 0x00, 0x00],
        '?' => [0x00, 0x3C, 0x66, 0x06, 0x0C, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        '@' => [0x00, 0x3C, 0x66, 0x6E, 0x6A, 0x6E, 0x6C, 0x60, 0x66, 0x3C, 0x00, 0x00],
        'A' => [0x00, 0x18, 0x3C, 0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00, 0x00],
        'B' => [0x00, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x00, 0x00],
        'C' => [0x00, 0x3C, 0x66, 0x60, 0x60, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00, 0x00],
        'D' => [0x00, 0x78, 0x6C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00, 0x00],
        'E' => [0x00, 0x7E, 0x60, 0x60, 0x60, 0x7C, 0x60, 0x60, 0x60, 0x7E, 0x00, 0x00],
        'F' => [0x00, 0x7E, 0x60, 0x60, 0x60, 0x7C, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00],
        'G' => [0x00, 0x3C, 0x66, 0x60, 0x60, 0x6E, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00],
        'H' => [0x00, 0x66, 0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00],
        'I' => [0x00, 0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00, 0x00],
        'J' => [0x00, 0x1E, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38, 0x00, 0x00],
        'K' => [0x00, 0x66, 0x6C, 0x78, 0x70, 0x70, 0x78, 0x6C, 0x66, 0x66, 0x00, 0x00],
        'L' => [0x00, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00, 0x00],
        'M' => [0x00, 0xC6, 0xEE, 0xFE, 0xD6, 0xC6, 0xC6, 0xC6, 0xC6, 0xC6, 0x00, 0x00],
        'N' => [0x00, 0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00],
        'O' => [0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00],
        'P' => [0x00, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00],
        'Q' => [0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x36, 0x00, 0x00],
        'R' => [0x00, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x66, 0x00, 0x00],
        'S' => [0x00, 0x3C, 0x66, 0x60, 0x30, 0x1C, 0x06, 0x06, 0x66, 0x3C, 0x00, 0x00],
        'T' => [0x00, 0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00],
        'U' => [0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00],
        'V' => [0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x3C, 0x18, 0x00, 0x00],
        'W' => [0x00, 0xC6, 0xC6, 0xC6, 0xC6, 0xD6, 0xFE, 0xEE, 0xC6, 0xC6, 0x00, 0x00],
        'X' => [0x00, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x3C, 0x66, 0x66, 0x66, 0x00, 0x00],
        'Y' => [0x00, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00],
        'Z' => [0x00, 0x7E, 0x06, 0x0C, 0x18, 0x18, 0x30, 0x60, 0x60, 0x7E, 0x00, 0x00],
        '[' => [0x00, 0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00, 0x00],
        '\\' => [0x00, 0x80, 0x40, 0x20, 0x10, 0x10, 0x08, 0x04, 0x02, 0x00, 0x00, 0x00],
        ']' => [0x00, 0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00, 0x00],
        '^' => [0x00, 0x18, 0x3C, 0x66, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '`' => [0x00, 0x30, 0x18, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        'a' => [0x00, 0x00, 0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x66, 0x3E, 0x00, 0x00],
        'b' => [0x00, 0x60, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x7C, 0x00, 0x00],
        'c' => [0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x60, 0x60, 0x66, 0x3C, 0x00, 0x00],
        'd' => [0x00, 0x06, 0x06, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00],
        'e' => [0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x66, 0x3C, 0x00, 0x00],
        'f' => [0x00, 0x1C, 0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x00, 0x00],
        'g' => [0x00, 0x00, 0x00, 0x00, 0x3E, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x66, 0x3C],
        'h' => [0x00, 0x60, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00],
        'i' => [0x00, 0x18, 0x00, 0x00, 0x38, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00, 0x00],
        'j' => [0x00, 0x0C, 0x00, 0x00, 0x1C, 0x0C, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38],
        'k' => [0x00, 0x60, 0x60, 0x60, 0x66, 0x6C, 0x78, 0x6C, 0x66, 0x66, 0x00, 0x00],
        'l' => [0x00, 0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00, 0x00],
        'm' => [0x00, 0x00, 0x00, 0x00, 0xEC, 0xFE, 0xD6, 0xC6, 0xC6, 0xC6, 0x00, 0x00],
        'n' => [0x00, 0x00, 0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00],
        'o' => [0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00],
        'p' => [0x00, 0x00, 0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60],
        'q' => [0x00, 0x00, 0x00, 0x00, 0x3E, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x06],
        'r' => [0x00, 0x00, 0x00, 0x00, 0x76, 0x6C, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00],
        's' => [0x00, 0x00, 0x00, 0x00, 0x3C, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00, 0x00],
        't' => [0x00, 0x00, 0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x36, 0x1C, 0x00, 0x00],
        'u' => [0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00],
        'v' => [0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x3C, 0x3C, 0x18, 0x00, 0x00],
        'w' => [0x00, 0x00, 0x00, 0x00, 0xC6, 0xC6, 0xD6, 0xFE, 0xEE, 0xC6, 0x00, 0x00],
        'x' => [0x00, 0x00, 0x00, 0x00, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00, 0x00],
        'y' => [0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x66, 0x3C],
        'z' => [0x00, 0x00, 0x00, 0x00, 0x7E, 0x0C, 0x18, 0x30, 0x60, 0x7E, 0x00, 0x00],
        '{' => [0x00, 0x0E, 0x18, 0x18, 0x18, 0x70, 0x18, 0x18, 0x18, 0x0E, 0x00, 0x00],
        '|' => [0x00, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00],
        '}' => [0x00, 0x70, 0x18, 0x18, 0x18, 0x0E, 0x18, 0x18, 0x18, 0x70, 0x00, 0x00],
        '~' => [0x00, 0x00, 0x00, 0x36, 0x6C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        // `.notdef` fallback rectangle for non-ASCII characters when no TTF face covers them.
        _ => [0x00, 0x7E, 0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x7E, 0x00, 0x00],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_project_ttf_fonts_and_resolves_aliases() {
        let lib = global_font_library();
        assert!(lib.has_loaded_fonts(), "expected bundled TTF fonts to load from assets/fonts");
        assert!(lib.loaded_font_count() >= 4);

        let inter_a = lib.rasterize_glyph("Inter", "Regular", 'A', 48.0);
        let sans_a = lib.rasterize_glyph("Sans", "Regular", 'A', 48.0);
        let arial_a = lib.rasterize_glyph("Arial", "Regular", 'A', 48.0);
        let helv_a = lib.rasterize_glyph("Helvetica", "Regular", 'A', 48.0);
        assert!(inter_a.width > 10 && inter_a.height > 10);
        assert_eq!(inter_a.width, sans_a.width);
        assert_eq!(inter_a.width, arial_a.width);
        assert_eq!(inter_a.width, helv_a.width);

        let mono_i = lib.rasterize_glyph("JetBrains Mono", "Regular", 'i', 36.0);
        let mono_w = lib.rasterize_glyph("Courier", "Regular", 'W', 36.0);
        assert!((mono_i.advance_width - mono_w.advance_width).abs() < 0.5);

        let (ascent, descent, _gap) = lib.line_metrics("Inter", "SemiBold", 60.0);
        assert!(ascent > 30.0);
        assert!(descent < 0.0);
    }

    #[test]
    fn procedural_fallback_covers_printable_ascii() {
        let empty = FontLibrary::empty();
        assert!(!empty.has_loaded_fonts());
        for code in 0x20u8..=0x7Eu8 {
            let ch = code as char;
            let glyph = empty.rasterize_glyph("MissingFont", "Regular", ch, 32.0);
            assert!(glyph.advance_width > 0.0, "char {ch:?} advance must be positive");
            if ch != ' ' {
                assert!(
                    glyph.width > 0 && glyph.height > 0,
                    "printable ASCII {ch:?} must produce non-empty fallback bitmap"
                );
                assert!(glyph.coverage.iter().any(|&c| c > 0.5));
            }
        }
    }

    #[test]
    fn recursive_dir_discovery_and_system_stack_aliases() {
        let base = std::env::temp_dir().join(format!("hyperrattle-font-test-{}", std::process::id()));
        let nested = base.join("truetype").join("custom");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&nested).unwrap();

        let src_font = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts/Inter-Regular.ttf");
        std::fs::copy(&src_font, nested.join("NestedSans-Regular.ttf")).unwrap();

        let mut lib = FontLibrary::empty();
        assert_eq!(lib.load_from_dir_recursive(&base), 1);
        assert!(lib.loaded_faces().any(|(f, w)| f == "nestedsans" && w == 400));
        let glyph = lib.rasterize_glyph("NestedSans", "Regular", 'A', 48.0);
        assert!(glyph.width > 10 && glyph.height > 10);

        let _ = std::fs::remove_dir_all(&base);

        #[cfg(feature = "embedded-fonts")]
        {
            let mut embedded = FontLibrary::empty();
            assert_eq!(embedded.load_embedded_fonts(), 4);
            let inter_a = embedded.rasterize_glyph("Inter", "Regular", 'A', 48.0);
            for fam in ["-apple-system", "BlinkMacSystemFont", "Helvetica Neue", "Arial", "sans-serif", "system-ui"] {
                let g = embedded.rasterize_glyph(fam, "Regular", 'A', 48.0);
                assert_eq!(g.width, inter_a.width, "family {fam} should resolve to embedded Inter");
            }
            let lsaquo = embedded.rasterize_glyph("-apple-system", "SemiBold", '\u{2039}', 34.0);
            assert!(lsaquo.width > 0 && lsaquo.height > 0);
        }
    }
}
