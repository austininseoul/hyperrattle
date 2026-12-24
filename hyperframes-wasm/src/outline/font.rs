//! Embedded faces: selection by family/style, glyph lookup and pair kerning.

use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::opentype_layout::LayoutTable;
use ttf_parser::{Face, GlyphId, Tag};

const INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");

fn weight_of(style: &str) -> u32 {
    let style = style.to_ascii_lowercase();
    let digits: String = style.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    if let Ok(weight) = digits.parse() {
        return weight;
    }
    if ["bold", "demi", "black", "heavy"].iter().any(|name| style.contains(name)) {
        600
    } else if style.contains("medium") {
        500
    } else {
        400
    }
}

fn font_bytes(family: &str, style: &str, faux_bold: bool) -> &'static [u8] {
    let family = family.to_ascii_lowercase();
    if ["mono", "code", "courier", "menlo", "consolas"].iter().any(|name| family.contains(name)) {
        return JETBRAINS_MONO;
    }
    match weight_of(style) {
        _ if faux_bold => INTER_SEMIBOLD,
        0..=449 => INTER_REGULAR,
        450..=549 => INTER_MEDIUM,
        _ => INTER_SEMIBOLD,
    }
}

pub(super) struct Font {
    pub face: Face<'static>,
    /// Indices of the lookups behind the `kern` feature, in lookup-list order.
    kern_lookups: Vec<u16>,
}

impl Font {
    /// `None` only if an embedded file were corrupt.
    pub fn select(family: &str, style: &str, faux_bold: bool) -> Option<Self> {
        let face = Face::parse(font_bytes(family, style, faux_bold), 0).ok()?;
        let kern_lookups = face.tables().gpos.map(|gpos| kern_lookups(&gpos)).unwrap_or_default();
        Some(Self { face, kern_lookups })
    }

    pub fn units_per_em(&self) -> f64 {
        f64::from(self.face.units_per_em())
    }

    /// hhea ascent and (positive) descent in em.
    pub fn vertical_metrics(&self) -> (f64, f64) {
        let hhea = self.face.tables().hhea;
        (f64::from(hhea.ascender) / self.units_per_em(), -f64::from(hhea.descender) / self.units_per_em())
    }

    /// Glyph 0 (`.notdef`) for characters the face lacks.
    pub fn glyph(&self, ch: char) -> GlyphId {
        self.face.glyph_index(ch).unwrap_or(GlyphId(0))
    }

    pub fn advance(&self, glyph: GlyphId) -> f64 {
        f64::from(self.face.glyph_hor_advance(glyph).unwrap_or(0))
    }

    /// Horizontal adjustment between two adjacent glyphs, in font units.
    pub fn kern(&self, left: GlyphId, right: GlyphId) -> f64 {
        if let (Some(gpos), false) = (self.face.tables().gpos, self.kern_lookups.is_empty()) {
            return self
                .kern_lookups
                .iter()
                .filter_map(|&index| gpos.lookups.get(index))
                .filter_map(|lookup| {
                    // Extension lookups are unwrapped by ttf-parser. The first subtable that
                    // matches the pair ends the lookup, even when its adjustment is zero.
                    lookup.subtables.into_iter::<PositioningSubtable>().find_map(|subtable| match subtable {
                        PositioningSubtable::Pair(pair) => pair_advance(&pair, left, right),
                        _ => None,
                    })
                })
                .map(f64::from)
                .sum();
        }
        let Some(kern) = self.face.tables().kern else {
            return 0.0;
        };
        kern.subtables
            .into_iter()
            .filter(|table| table.horizontal && !table.variable)
            .filter_map(|table| table.glyphs_kerning(left, right))
            .map(f64::from)
            .sum()
    }
}

fn kern_lookups(gpos: &LayoutTable<'_>) -> Vec<u16> {
    let script = [b"latn", b"DFLT"].iter().find_map(|tag| gpos.scripts.find(Tag::from_bytes(tag)));
    let Some(language) = script.or_else(|| gpos.scripts.get(0)).and_then(|s| s.default_language.or_else(|| s.languages.get(0))) else {
        return Vec::new();
    };
    let mut lookups: Vec<u16> = language
        .feature_indices
        .into_iter()
        .filter_map(|index| gpos.features.get(index))
        .filter(|feature| feature.tag == Tag::from_bytes(b"kern"))
        .flat_map(|feature| feature.lookup_indices)
        .collect();
    lookups.sort_unstable();
    lookups.dedup();
    lookups
}

fn pair_advance(pair: &PairAdjustment<'_>, left: GlyphId, right: GlyphId) -> Option<i16> {
    let index = pair.coverage().get(left)?;
    let (first, _) = match pair {
        PairAdjustment::Format1 { sets, .. } => sets.get(index)?.get(right)?,
        PairAdjustment::Format2 { classes, matrix, .. } => matrix.get((classes.0.get(left), classes.1.get(right)))?,
    };
    Some(first.x_advance)
}
