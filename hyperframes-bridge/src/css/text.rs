//! Text measurement on the engine's own font library, so layout matches rasterisation exactly.
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rattlefx_engine::text::global_font_library;

use super::{ComputedStyle, TextTransform};

const SANS: &str = "Inter";
const MONO: &str = "JetBrains Mono";
const MAX_CACHED_ADVANCES: usize = 32_768;

/// Engine `font_style` string for a CSS weight/italic pair (`"SemiBold"`, `"Medium Italic"`, ...).
pub fn engine_font_style(weight: u32, italic: bool) -> String {
    let name = match weight {
        0..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    };
    if italic { format!("{name} Italic") } else { name.to_string() }
}

/// First usable family of a CSS `font-family` list, mapped onto fonts the engine ships
/// (`Inter`, `JetBrains Mono`): monospace stacks -> `JetBrains Mono`, everything else -> `Inter`
/// unless the engine really has the family.
pub fn engine_font_family(css_family: &str) -> String {
    for name in css_family.split(',') {
        let name = name.trim().trim_matches(['"', '\'']).trim();
        let norm = normalize(name);
        if norm.is_empty() {
            continue;
        }
        if norm == "inter" {
            return SANS.to_string();
        }
        if norm == "jetbrainsmono" {
            return MONO.to_string();
        }
        if installed_faces().iter().any(|(family, _)| *family == norm) {
            return name.to_string();
        }
        if is_monospace(&norm) {
            return MONO.to_string();
        }
    }
    SANS.to_string()
}

/// How a weight heavier than every loaded face is synthesised: glyphs are set at `scale` times the font size and
/// grown by `grow` em per side, which reproduces the stem of the real weight while keeping the cap height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Embolden {
    pub scale: f64,
    pub grow: f64,
}

/// Engine settings that make a run as wide as [`measure_text`] says it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunFit {
    /// Px between characters, `letter-spacing` included.
    pub tracking: f64,
    /// Px by which a left-aligned run moves right so that its extra side bearing is split evenly.
    pub shift: f64,
}

/// `None` when a loaded face covers the weight.
pub fn embolden(style: &ComputedStyle) -> Option<Embolden> {
    // Inter's `I` stem is 0.0928em / 0.1113em / 0.1304em at 400 / 500 / 600: +0.0188em per 100 units.
    const SANS_STEP: f64 = 0.0188;
    const MONO_STEP: f64 = 0.012;
    // Cap height minus stem width of the heaviest shipped faces.
    const SANS_SPAN: f64 = 0.597;
    const MONO_SPAN: f64 = 0.655;
    const CAP: f64 = 0.73;
    let family = normalize(&engine_font_family(&style.font_family));
    let missing = style.font_weight.min(900).checked_sub(heaviest_face(&family)).filter(|w| *w >= 50)?;
    let mono = is_monospace(&family);
    let stem = f64::from(missing) / 100.0 * if mono { MONO_STEP } else { SANS_STEP };
    let shrink = stem / if mono { MONO_SPAN } else { SANS_SPAN };
    Some(Embolden { scale: 1.0 - shrink, grow: CAP * shrink / 2.0 })
}

fn heaviest_face(family: &str) -> u32 {
    installed_faces().iter().filter(|(f, _)| f == family).map(|(_, w)| *w).max().unwrap_or(400)
}

/// Advance width in px, incl. kerning and letter-spacing. Weights without a loaded face continue the per-glyph
/// advance trend from Regular to the heaviest face. Like the engine, letter-spacing is applied between characters
/// only; CSS line boxes additionally reserve one trailing `letter_spacing`.
pub fn measure_text(text: &str, style: &ComputedStyle) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let px = style.font_size.clamp(1.0, 4096.0);
    let run = ADVANCES.with(|cache| cache.borrow_mut().measure(text, style));
    run.css * px + style.letter_spacing * run.count.saturating_sub(1) as f64
}

/// Tracking and offset for a run set at `scale` times the CSS font size, `char_extra` px of which the engine adds
/// to every glyph by itself.
pub fn fit_run(text: &str, style: &ComputedStyle, scale: f64, char_extra: f64) -> RunFit {
    let px = style.font_size.clamp(1.0, 4096.0);
    let run = ADVANCES.with(|cache| cache.borrow_mut().measure(text, style));
    let extra = if run.count == 0 { 0.0 } else { (run.css - run.face * scale) * px / run.count as f64 - char_extra };
    RunFit { tracking: style.letter_spacing + extra, shift: extra / 2.0 }
}

/// `(ascent, descent)` in px, both positive.
pub fn font_metrics(style: &ComputedStyle) -> (f64, f64) {
    let px = style.font_size.clamp(1.0, 4096.0);
    let (ascent, descent) = ADVANCES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let face = cache.face(style);
        (face.ascent, face.descent)
    });
    (ascent * px, descent * px)
}

/// Applies `text-transform`.
pub fn transform_text(text: &str, style: &ComputedStyle) -> String {
    match style.text_transform {
        TextTransform::None => text.to_string(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut in_word = false;
            for c in text.chars() {
                if c.is_alphanumeric() && !in_word {
                    out.extend(c.to_uppercase());
                    in_word = true;
                } else {
                    in_word = c.is_alphanumeric() || (in_word && matches!(c, '\'' | '\u{2019}'));
                    out.push(c);
                }
            }
            out
        }
    }
}

/// Metrics of one resolved face in em units. Font advances scale linearly with the size, so each
/// glyph is looked up in the engine once.
struct FaceCache {
    /// Requested weight beyond the heaviest face, in units of that face's distance from Regular.
    extrapolate: f64,
    css_family: String,
    weight: u32,
    italic: bool,
    family: String,
    style: String,
    ascent: f64,
    descent: f64,
    /// `(advance of the loaded face, advance of the CSS weight)`.
    advances: HashMap<char, (f64, f64)>,
    kerns: HashMap<(char, char), f64>,
}

/// Em widths of a run including kerning.
struct RunWidth {
    face: f64,
    css: f64,
    count: usize,
}

#[derive(Default)]
struct AdvanceCache {
    faces: Vec<FaceCache>,
}

thread_local! {
    static ADVANCES: RefCell<AdvanceCache> = RefCell::default();
}

impl AdvanceCache {
    fn face(&mut self, style: &ComputedStyle) -> &mut FaceCache {
        let found = self.faces.iter().position(|f| {
            f.weight == style.font_weight && f.italic == style.italic && f.css_family == style.font_family
        });
        let index = found.unwrap_or_else(|| {
            let family = engine_font_family(&style.font_family);
            let face_style = engine_font_style(style.font_weight, style.italic);
            let (ascent, descent, _) = global_font_library().line_metrics(&family, &face_style, 1.0);
            let heaviest = heaviest_face(&normalize(&family));
            let missing = style.font_weight.min(900).saturating_sub(heaviest);
            let extrapolate =
                if heaviest > 400 { f64::from(missing) / f64::from(heaviest - 400) } else { 0.0 };
            self.faces.push(FaceCache {
                extrapolate,
                css_family: style.font_family.clone(),
                weight: style.font_weight,
                italic: style.italic,
                family,
                style: face_style,
                ascent: f64::from(ascent),
                descent: f64::from(-descent),
                advances: HashMap::new(),
                kerns: HashMap::new(),
            });
            self.faces.len() - 1
        });
        &mut self.faces[index]
    }

    fn measure(&mut self, text: &str, style: &ComputedStyle) -> RunWidth {
        let library = global_font_library();
        let face = self.face(style);
        if face.advances.len() + face.kerns.len() > MAX_CACHED_ADVANCES {
            face.advances.clear();
            face.kerns.clear();
        }
        let FaceCache { family, style: face_style, advances, kerns, extrapolate, .. } = face;
        let mut run = RunWidth { face: 0.0, css: 0.0, count: 0 };
        let mut previous = None;
        for c in text.chars() {
            if let Some(p) = previous {
                let kern = *kerns
                    .entry((p, c))
                    .or_insert_with(|| f64::from(library.kern(family, face_style, p, c, 1.0)));
                run.face += kern;
                run.css += kern;
            }
            let (loaded, css) = *advances.entry(c).or_insert_with(|| {
                let advance = |s: &str| f64::from(library.rasterize_glyph(family, s, c, 1.0).advance_width);
                let loaded = advance(face_style);
                if *extrapolate > 0.0 {
                    (loaded, loaded + (loaded - advance("Regular")) * *extrapolate)
                } else {
                    (loaded, loaded)
                }
            });
            run.face += loaded;
            run.css += css;
            previous = Some(c);
            run.count += 1;
        }
        run
    }
}

fn normalize(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn is_monospace(norm: &str) -> bool {
    norm.contains("mono")
        || norm.contains("courier")
        || norm.contains("consol")
        || matches!(
            norm,
            "menlo" | "monaco" | "firacode" | "sourcecodepro" | "inconsolata" | "cascadiacode" | "hack"
        )
}

/// `(normalised family, weight)` of the files the engine's `FontLibrary::load_default` picks up;
/// the library itself exposes no enumeration.
fn installed_faces() -> &'static [(String, u32)] {
    static FACES: OnceLock<Vec<(String, u32)>> = OnceLock::new();
    FACES.get_or_init(|| {
        let mut dirs = vec![
            PathBuf::from("/home/antigravity/codejunkie99/rattlefx/assets/fonts"),
            PathBuf::from("assets/fonts"),
            PathBuf::from("../assets/fonts"),
            PathBuf::from("../../assets/fonts"),
        ];
        if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
            let manifest = PathBuf::from(manifest);
            dirs.push(manifest.join("assets/fonts"));
            dirs.push(manifest.join("../assets/fonts"));
        }
        dirs.iter().map(|dir| scan_fonts(dir)).find(|faces| !faces.is_empty()).unwrap_or_default()
    })
}

fn scan_fonts(dir: &Path) -> Vec<(String, u32)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            if ext != "ttf" && ext != "otf" {
                return None;
            }
            let stem = path.file_stem()?.to_str()?;
            let (family, style) = stem.split_once('-').or_else(|| stem.split_once('_')).unwrap_or((stem, ""));
            Some((normalize(family), style_weight(&normalize(style))))
        })
        .collect()
}

fn style_weight(norm: &str) -> u32 {
    const NAMES: [(&str, u32); 8] = [
        ("thin", 100),
        ("extralight", 200),
        ("light", 300),
        ("semibold", 600),
        ("extrabold", 800),
        ("black", 900),
        ("bold", 700),
        ("medium", 500),
    ];
    NAMES.iter().find(|(name, _)| norm.contains(name)).map_or(400, |(_, weight)| *weight)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::model::layer::{TextAlign, TextDocument};
    use rattlefx_engine::text::source_rect_at_time;

    fn style(family: &str, size: f64, weight: u32, spacing: f64) -> ComputedStyle {
        ComputedStyle {
            font_family: family.into(),
            font_size: size,
            font_weight: weight,
            letter_spacing: spacing,
            ..ComputedStyle::default()
        }
    }

    /// Right-aligned minus left-aligned ink position is exactly the engine's layout width.
    fn engine_width(text: &str, s: &ComputedStyle) -> f64 {
        let mut doc = TextDocument::new(text);
        doc.font_family = engine_font_family(&s.font_family);
        doc.font_style = engine_font_style(s.font_weight, s.italic);
        let scale = embolden(s).map_or(1.0, |e| e.scale);
        let fit = fit_run(text, s, scale, 0.0);
        doc.font_size = s.font_size * scale;
        doc.tracking = fit.tracking / doc.font_size * 1000.0;
        doc.align = TextAlign::Left;
        let left = source_rect_at_time(&doc, 0.0, false).left;
        doc.align = TextAlign::Right;
        left - source_rect_at_time(&doc, 0.0, false).left + 2.0 * fit.shift
    }

    #[test]
    fn measurement_matches_engine_layout() {
        for (text, s) in [
            ("Hello World", style("Inter", 72.0, 400, 0.0)),
            ("AVATAR To. We", style("Inter", 120.0, 700, -2.4)),
            ("Ship faster — 100%", style("sans-serif", 33.5, 600, 1.5)),
            ("let x = 42;", style("'Fira Code', monospace", 28.0, 500, 0.0)),
            ("HEAVY", style("Inter", 200.0, 900, 8.0)),
        ] {
            let (ours, engine) = (measure_text(text, &s), engine_width(text, &s));
            assert!(ours > 10.0);
            assert!((ours - engine).abs() < 0.5, "{text}: {ours} vs {engine}");
        }
    }

    #[test]
    fn families_map_to_shipped_fonts() {
        assert_eq!(engine_font_family("\"Inter\", sans-serif"), "Inter");
        assert_eq!(engine_font_family("'SF Mono', Menlo, monospace"), "JetBrains Mono");
        assert_eq!(engine_font_family("Georgia, serif"), "Inter");
        assert_eq!(engine_font_family(""), "Inter");
    }

    #[test]
    fn style_names_and_faux_bold() {
        assert_eq!(engine_font_style(600, false), "SemiBold");
        assert_eq!(engine_font_style(500, true), "Medium Italic");
        assert_eq!(embolden(&style("Inter", 10.0, 600, 0.0)), None);
        let grow = |w| embolden(&style("Inter", 10.0, w, 0.0)).map_or(0.0, |e| e.grow);
        assert!(grow(700) > 0.005 && grow(900) < 0.04 && grow(700) < grow(800) && grow(800) < grow(900));
    }

    #[test]
    fn empty_text_and_metrics() {
        let s = style("Inter", 100.0, 400, 5.0);
        assert_eq!(measure_text("", &s), 0.0);
        let (a, d) = font_metrics(&s);
        assert!((a - 96.875).abs() < 1.0 && (d - 24.1).abs() < 1.0, "{a} {d}");
    }

    #[test]
    fn transforms() {
        let mut s = ComputedStyle { text_transform: TextTransform::Capitalize, ..ComputedStyle::default() };
        assert_eq!(transform_text("don't stop-me now", &s), "Don't Stop-Me Now");
        s.text_transform = TextTransform::Uppercase;
        assert_eq!(transform_text("straße", &s), "STRASSE");
    }
}
