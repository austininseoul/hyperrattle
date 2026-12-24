//! Line breaking, alignment and glyph outlines for one text document, in text-local px.

use rattlefx_engine::model::{BezierPath, BezierVertex, TextAlign, TextDocument};
use ttf_parser::{GlyphId, OutlineBuilder};

use super::font::Font;

/// Same reduction the engine's text rasteriser uses for small caps.
const SMALL_CAPS_SCALE: f64 = 0.72;
/// Overflow tolerated before a line wraps, so boxes measured by a browser don't reflow.
const WRAP_SLACK: f64 = 0.5;

struct Glyph {
    id: GlyphId,
    is_space: bool,
    /// Size relative to the document's font size.
    scale: f64,
    /// Kerning against the previous glyph, px; dropped at the start of a line.
    kern: f64,
    /// Advance including tracking, px.
    advance: f64,
}

struct Metrics {
    size: f64,
    tracking: f64,
    horizontal: f64,
    all_caps: bool,
    small_caps: bool,
}

fn shape(font: &Font, text: &str, m: &Metrics) -> Vec<Glyph> {
    let em = m.size * m.horizontal / font.units_per_em();
    let tracking = m.tracking / 1000.0 * m.size * m.horizontal;
    let mut glyphs: Vec<Glyph> = Vec::with_capacity(text.len());
    let mut push = |ch: char, scale: f64| {
        let ch = if ch == '\t' { ' ' } else { ch };
        // Controls, joiners, direction marks, BOM and variation selectors have no ink or width.
        if ch.is_control() || matches!(ch, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}') {
            return;
        }
        let id = font.glyph(ch);
        let kern = glyphs.last().map_or(0.0, |prev| font.kern(prev.id, id) * em * scale.min(prev.scale));
        glyphs.push(Glyph { id, is_space: ch == ' ', scale, kern, advance: font.advance(id) * em * scale + tracking });
    };
    for ch in text.chars() {
        if m.all_caps {
            ch.to_uppercase().for_each(|upper| push(upper, 1.0));
        } else if m.small_caps && ch.is_lowercase() {
            ch.to_uppercase().for_each(|upper| push(upper, SMALL_CAPS_SCALE));
        } else {
            push(ch, 1.0);
        }
    }
    glyphs
}

fn width(line: &[Glyph]) -> f64 {
    line.iter().enumerate().map(|(i, g)| g.advance + if i == 0 { 0.0 } else { g.kern }).sum()
}

/// Greedy wrap at spaces only; the spaces at a break hang and are dropped.
fn wrap(glyphs: &[Glyph], max_width: f64) -> Vec<&[Glyph]> {
    let mut lines = Vec::new();
    let (mut start, mut pen, mut i) = (0, 0.0, 0);
    let mut line_break: Option<(usize, usize)> = None;
    while let Some(glyph) = glyphs.get(i) {
        pen += glyph.advance + if i == start { 0.0 } else { glyph.kern };
        if !glyph.is_space {
            if i > start && glyphs[i - 1].is_space {
                let word_end = glyphs[start..i].iter().rposition(|g| !g.is_space);
                line_break = word_end.map(|end| (start + end + 1, i)).or(line_break);
            }
            if pen > max_width + WRAP_SLACK
                && let Some((end, next)) = line_break.take()
            {
                lines.push(&glyphs[start..end]);
                (start, pen, i) = (next, 0.0, next);
                continue;
            }
        }
        i += 1;
    }
    let end = glyphs.iter().rposition(|g| !g.is_space).map_or(start, |last| last + 1);
    lines.push(&glyphs[start..end.max(start)]);
    lines
}

fn paragraphs(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line))
}

pub(super) fn text_width(font: &Font, size: f64, tracking: f64, text: &str) -> f64 {
    let metrics = Metrics { size, tracking, horizontal: 1.0, all_caps: false, small_caps: false };
    paragraphs(text).map(|line| width(&shape(font, line, &metrics))).fold(0.0, f64::max)
}

/// Closed contours of the laid-out text. Box text starts at the box's top-left corner; point
/// text has its first baseline at y = 0 and is aligned around x = 0, as in the engine.
pub(super) fn contours(font: &Font, doc: &TextDocument, text: &str) -> Vec<BezierPath> {
    let horizontal = (doc.horizontal_scale / 100.0).max(0.01);
    let vertical = (doc.vertical_scale / 100.0).max(0.01);
    let metrics = Metrics {
        size: doc.font_size,
        tracking: doc.tracking,
        horizontal,
        all_caps: doc.all_caps,
        small_caps: doc.small_caps,
    };
    let line_height = doc.leading.unwrap_or(doc.font_size * 1.2);
    let (ascent, descent) = font.vertical_metrics();
    let em_height = doc.font_size * vertical;
    let first_baseline = match doc.box_size {
        Some(_) => (line_height - (ascent + descent) * em_height) / 2.0 + ascent * em_height,
        None => 0.0,
    } - doc.baseline_shift;

    let mut pen = Pen::default();
    let mut row = 0.0;
    for paragraph in paragraphs(text) {
        let glyphs = shape(font, paragraph, &metrics);
        let lines = match doc.box_size {
            Some([max_width, _]) => wrap(&glyphs, max_width),
            None => vec![glyphs.as_slice()],
        };
        for line in lines {
            let slack = doc.box_size.map_or(0.0, |size| size[0]) - width(line);
            pen.x = match doc.align {
                TextAlign::Center | TextAlign::JustifyCenter => slack / 2.0,
                TextAlign::Right | TextAlign::JustifyRight => slack,
                TextAlign::Left | TextAlign::JustifyLeft | TextAlign::JustifyAll => 0.0,
            };
            pen.y = first_baseline + row * line_height;
            for (i, glyph) in line.iter().enumerate() {
                if i > 0 {
                    pen.x += glyph.kern;
                }
                let unit = doc.font_size * glyph.scale / font.units_per_em();
                pen.scale = [unit * horizontal, unit * vertical];
                font.face.outline_glyph(glyph.id, &mut pen);
                pen.x += glyph.advance;
            }
            row += 1.0;
        }
    }
    pen.contours
}

#[derive(Default)]
struct Pen {
    x: f64,
    y: f64,
    scale: [f64; 2],
    current: Vec<BezierVertex>,
    contours: Vec<BezierPath>,
}

impl Pen {
    /// Font units (y up) to text-local px (y down).
    fn point(&self, x: f32, y: f32) -> [f64; 2] {
        [self.x + f64::from(x) * self.scale[0], self.y - f64::from(y) * self.scale[1]]
    }

    fn cubic(&mut self, c1: [f64; 2], c2: [f64; 2], to: [f64; 2]) {
        if let Some(from) = self.current.last_mut() {
            from.out_tangent = [c1[0] - from.pos[0], c1[1] - from.pos[1]];
        }
        self.current.push(BezierVertex::new(to, [c2[0] - to[0], c2[1] - to[1]], [0.0; 2]));
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let [x, y] = self.point(x, y);
        self.current = vec![BezierVertex::corner(x, y)];
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let [x, y] = self.point(x, y);
        self.current.push(BezierVertex::corner(x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (control, to) = (self.point(x1, y1), self.point(x, y));
        let from = self.current.last().map_or(control, |v| v.pos);
        let toward = |p: [f64; 2]| [p[0] + (control[0] - p[0]) * 2.0 / 3.0, p[1] + (control[1] - p[1]) * 2.0 / 3.0];
        self.cubic(toward(from), toward(to), to);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, to) = (self.point(x1, y1), self.point(x2, y2), self.point(x, y));
        self.cubic(c1, c2, to);
    }

    fn close(&mut self) {
        let mut vertices = std::mem::take(&mut self.current);
        // The font repeats the start point; a closed BezierPath must not.
        if let [first, .., last] = vertices.as_mut_slice()
            && (first.pos[0] - last.pos[0]).abs() < 1e-9
            && (first.pos[1] - last.pos[1]).abs() < 1e-9
        {
            first.in_tangent = last.in_tangent;
            vertices.pop();
        }
        if vertices.len() > 1 {
            self.contours.push(BezierPath { vertices, closed: true });
        }
    }
}
