//! Point and Paragraph text layout, full Text Animator evaluation (all 6 RangeSelector shapes,
//! all 6 modes, all 4 `based_on` units, ease high/low, smoothness, randomize order, and all 15
//! per-character animator properties), morphological stroke + fill rendering, and `sourceRectAtTime`.

#![forbid(unsafe_code)]

use rayon::prelude::*;

use crate::model::{
    ImageF32, RangeSelector, RangeSelectorBasedOn, RangeSelectorMode, RangeSelectorShape,
    RangeSelectorUnits, TextAlign, TextAnimator, TextDocument,
};
use crate::text::font::{FontLibrary, global_font_library};

/// Axis-aligned bounding rectangle of a text layer in local text coordinates,
/// matching After Effects' `sourceRectAtTime(t, includeExtents)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SourceRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
struct LayoutChar {
    ch: char,
    px_size: f32,
    is_space: bool,
    line_idx: usize,
    char_idx: usize,
    char_no_space_idx: Option<usize>,
    word_idx: Option<usize>,
    base_x: f64,
    base_y: f64,
    advance: f64,
}

#[derive(Clone, Debug)]
struct EvaluatedGlyph {
    ch: char,
    px_size: f32,
    // Base position of pen origin before per-glyph transform
    pen_x: f64,
    baseline_y: f64,
    advance: f64,
    // Animator-driven transform & styling
    anchor_offset: [f64; 2],
    pos_offset: [f64; 2],
    scale: [f64; 2],
    skew_deg: f64,
    skew_axis_deg: f64,
    rotation_deg: f64,
    opacity: f64,
    fill_color: [f64; 4],
    fill_opacity: f64,
    stroke_color: [f64; 4],
    stroke_width: f64,
    blur: [f64; 2],
    // Local 2D affine matrix mapping glyph local pixel coords -> text local coords
    pivot: [f64; 2],
    linear: [f64; 4], // [m00, m01, m10, m11]
    translate: [f64; 2],
}

/// Prepared premultiplied-alpha local RGBA buffer for a single rasterized glyph.
struct PreparedGlyph {
    width: usize,
    height: usize,
    /// Premultiplied RGBA pixels (`width * height * 4`).
    premul_rgba: Vec<f32>,
    /// Local coordinate of buffer pixel `(0, 0)` relative to text local space (before glyph affine).
    local_origin: [f64; 2],
    /// Inverse supersample scale: 1 buffer pixel = `inv_ss` local text units.
    inv_ss: f64,
    pivot: [f64; 2],
    linear: [f64; 4],
    translate: [f64; 2],
    /// Tight local-space bounding box `[min_x, min_y, max_x, max_y]` after glyph affine transform.
    bounds_with_extents: [f64; 4],
    /// Fill/ink bounding box without stroke/blur extents.
    bounds_no_extents: [f64; 4],
}

/// Computes the local-space bounding box of `doc` at `time`.
///
/// When `include_extents` is `true`, stroke expansion, faux bold, and per-glyph blur extents
/// are included in addition to full transformed glyph ink bounds. When `false`, tight fill/ink
/// bounds are returned.
pub fn source_rect_at_time(doc: &TextDocument, time: f64, include_extents: bool) -> SourceRect {
    let lib = global_font_library();
    let glyphs = layout_and_evaluate(doc, time, lib);
    if glyphs.is_empty() {
        return SourceRect::default();
    }

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut found = false;

    for g in &glyphs {
        if g.opacity <= 1e-6 {
            continue;
        }
        let (b_ext, b_no_ext) = estimate_glyph_bounds(doc, g, lib);
        let b = if include_extents { b_ext } else { b_no_ext };
        if b[0] < b[2] && b[1] < b[3] {
            min_x = min_x.min(b[0]);
            min_y = min_y.min(b[1]);
            max_x = max_x.max(b[2]);
            max_y = max_y.max(b[3]);
            found = true;
        }
    }

    if !found || !min_x.is_finite() || !min_y.is_finite() {
        return SourceRect::default();
    }

    SourceRect {
        left: min_x,
        top: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    }
}

/// Renders `doc` at `time` into an `ImageF32` of size `width x height`, placing text local
/// `(0.0, 0.0)` at pixel coordinates `origin_offset`.
pub fn render_text_layer(
    doc: &TextDocument,
    width: u32,
    height: u32,
    time: f64,
    origin_offset: [f32; 2],
) -> ImageF32 {
    if width == 0 || height == 0 {
        return ImageF32::new(width, height);
    }

    let lib = global_font_library();
    let glyphs = layout_and_evaluate(doc, time, lib);
    if glyphs.is_empty() {
        return ImageF32::new(width, height);
    }

    // Accumulate in premultiplied RGBA for artifact-free compositing, then unpremultiply once.
    let w_usize = width as usize;
    let h_usize = height as usize;
    let mut accum = vec![0.0_f32; w_usize * h_usize * 4];
    let ox = origin_offset[0] as f64;
    let oy = origin_offset[1] as f64;
    let w_f64 = width as f64;
    let h_f64 = height as f64;

    // Cull glyphs whose transformed ink+effect bounds fall completely outside [0..width, 0..height],
    // and process visible glyphs in bounded chunks so large text layers never materialize hundreds
    // of high-resolution glyph RGBA buffers simultaneously.
    let visible: Vec<&EvaluatedGlyph> = glyphs
        .iter()
        .filter(|g| {
            if g.opacity <= 1e-6 || g.ch.is_whitespace() {
                return false;
            }
            let (b, _) = estimate_glyph_bounds(doc, g, lib);
            let x0 = b[0] + ox;
            let y0 = b[1] + oy;
            let x1 = b[2] + ox;
            let y1 = b[3] + oy;
            x1 >= 0.0 && y1 >= 0.0 && x0 < w_f64 && y0 < h_f64
        })
        .collect();

    const GLYPH_CHUNK: usize = 32;
    for chunk in visible.chunks(GLYPH_CHUNK) {
        let prepared: Vec<Option<PreparedGlyph>> = if chunk.len() >= 4 {
            chunk
                .par_iter()
                .map(|g| prepare_glyph(doc, g, lib))
                .collect()
        } else {
            chunk.iter().map(|g| prepare_glyph(doc, g, lib)).collect()
        };
        for pg in prepared.into_iter().flatten() {
            composite_prepared_glyph(&mut accum, w_usize, h_usize, &pg, ox, oy);
        }
    }

    let mut out = ImageF32 {
        width,
        height,
        data: accum,
    };
    out.unpremultiply();
    out
}

/// Renders `doc` at `time` into an appropriately padded tight bounding surface and returns
/// `(image, anchor_pixel_coords)` where `anchor_pixel_coords` is where text local `(0, 0)` sits
/// inside `image`.
pub fn render_text_layer_auto(doc: &TextDocument, time: f64) -> (ImageF32, [f32; 2]) {
    render_text_layer_auto_max_dim(doc, time, 16_384)
}

fn render_text_layer_auto_max_dim(doc: &TextDocument, time: f64, max_dim: u32) -> (ImageF32, [f32; 2]) {
    let rect = source_rect_at_time(doc, time, true);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return (ImageF32::new(1, 1), [0.0, 0.0]);
    }
    let pad = 4.0_f64;
    let origin_x = (-rect.left + pad).floor();
    let origin_y = (-rect.top + pad).floor();
    const MAX_TEXT_SURFACE_PIXELS: u64 = 36_000_000;
    let dim_cap = max_dim.clamp(64, 16_384) as f64;
    let mut width = (rect.width + pad * 2.0 + 2.0).ceil().clamp(1.0, dim_cap) as u32;
    let mut height = (rect.height + pad * 2.0 + 2.0).ceil().clamp(1.0, dim_cap) as u32;
    let pixels = (width as u64) * (height as u64);
    if pixels > MAX_TEXT_SURFACE_PIXELS {
        if width >= height {
            width = (MAX_TEXT_SURFACE_PIXELS / (height as u64).max(1)).max(1) as u32;
        } else {
            height = (MAX_TEXT_SURFACE_PIXELS / (width as u64).max(1)).max(1) as u32;
        }
    }
    let anchor = [origin_x as f32, origin_y as f32];
    let image = render_text_layer(doc, width, height, time, anchor);
    (image, anchor)
}

/// Renders `doc` at `time` into a reduced-resolution surface scaled by `scale` (for Half/Quarter
/// preview evaluation), returning `(scaled_image, scaled_anchor)`.
pub fn render_text_layer_auto_scaled(doc: &TextDocument, time: f64, scale: f32) -> (ImageF32, [f32; 2]) {
    render_text_layer_auto_bounded(doc, time, scale, 16_384)
}

/// Like [`render_text_layer_auto_scaled`] but caps the offscreen text surface to `max_dim` on each
/// axis so pathological text strings on tiny compositions do not allocate giant unused surfaces.
pub fn render_text_layer_auto_bounded(doc: &TextDocument, time: f64, scale: f32, max_dim: u32) -> (ImageF32, [f32; 2]) {
    if (scale - 1.0).abs() <= 1e-4 {
        return render_text_layer_auto_max_dim(doc, time, max_dim);
    }
    if doc.animators.is_empty() {
        let mut scaled = doc.clone();
        let sf = scale as f64;
        scaled.font_size = (scaled.font_size * sf).max(1.0);
        scaled.stroke_width *= sf;
        scaled.baseline_shift *= sf;
        if let Some(l) = scaled.leading {
            scaled.leading = Some((l * sf).max(1.0));
        }
        if let Some([bw, bh]) = scaled.box_size {
            scaled.box_size = Some([(bw * sf).max(1.0), (bh * sf).max(1.0)]);
        }
        return render_text_layer_auto_max_dim(&scaled, time, max_dim);
    }
    let (img, anchor) = render_text_layer_auto_max_dim(doc, time, max_dim);
    let sw = ((img.width as f32) * scale).round().max(1.0) as u32;
    let sh = ((img.height as f32) * scale).round().max(1.0) as u32;
    (img.resize_bilinear(sw, sh), [anchor[0] * scale, anchor[1] * scale])
}

// ---------------------------------------------------------------------------
// Text Layout (Point + Paragraph + Word Wrap + All 7 Alignments)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct RawStyledChar {
    ch: char,
    px_size: f32,
    is_space: bool,
}

struct LineLayout {
    chars: Vec<RawStyledChar>,
    hard_break: bool,
}

fn layout_and_evaluate(doc: &TextDocument, time: f64, lib: &FontLibrary) -> Vec<EvaluatedGlyph> {
    let raw_text = doc.text_at(time);
    if raw_text.is_empty() {
        return Vec::new();
    }

    let base_px = (doc.font_size as f32).clamp(1.0, 4096.0);
    let h_scale = (doc.horizontal_scale / 100.0).max(0.01);
    let v_scale = (doc.vertical_scale / 100.0).max(0.01);
    let leading = doc.leading.unwrap_or(doc.font_size * 1.2).max(1.0);
    let doc_tracking_px = (doc.tracking / 1000.0) * doc.font_size * h_scale;
    let faux_bold_adv = if doc.faux_bold {
        doc.font_size * 0.03 * h_scale
    } else {
        0.0
    };

    let (ascent, _descent, _line_gap) = lib.line_metrics(&doc.font_family, &doc.font_style, base_px);

    // Normalize line endings and split into explicit paragraphs.
    let normalized = raw_text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<LineLayout> = Vec::new();
    let box_width = doc.box_size.map(|b| b[0].max(1.0));

    for para in normalized.split('\n') {
        let styled = expand_case_rules(para, base_px, doc.all_caps, doc.small_caps);
        if let Some(max_w) = box_width {
            wrap_paragraph(
                &styled,
                max_w,
                doc,
                lib,
                h_scale,
                doc_tracking_px,
                faux_bold_adv,
                &mut lines,
            );
        } else {
            lines.push(LineLayout {
                chars: styled,
                hard_break: true,
            });
        }
    }

    if lines.is_empty() {
        return Vec::new();
    }

    // Measure natural width of each line.
    let line_widths: Vec<f64> = lines
        .iter()
        .map(|line| {
            measure_slice_width(
                &line.chars,
                doc,
                lib,
                h_scale,
                doc_tracking_px,
                faux_bold_adv,
            )
        })
        .collect();

    let max_line_width = line_widths.iter().copied().fold(0.0_f64, f64::max);
    let ref_width = box_width.unwrap_or(max_line_width);
    let total_lines = lines.len();

    // Assign global indices for Characters, CharactersExcludingSpaces, Words, and Lines.
    let mut layout_chars: Vec<LayoutChar> = Vec::new();
    let mut total_chars = 0usize;
    let mut total_chars_no_space = 0usize;
    let mut total_words = 0usize;

    let first_baseline_y = if doc.box_size.is_some() {
        (ascent as f64) * v_scale - doc.baseline_shift
    } else {
        -doc.baseline_shift
    };

    for (line_idx, line) in lines.iter().enumerate() {
        let line_w = line_widths[line_idx];
        let is_last_of_para = line.hard_break;

        // Determine justification extra spacing & line start X.
        let space_count = line.chars.iter().filter(|c| c.is_space).count();
        let should_justify = match doc.align {
            TextAlign::JustifyAll => ref_width > line_w + 0.5 && line.chars.len() > 1,
            TextAlign::JustifyLeft | TextAlign::JustifyCenter | TextAlign::JustifyRight => {
                !is_last_of_para && ref_width > line_w + 0.5 && space_count > 0
            }
            _ => false,
        };

        let (extra_per_space, extra_per_char) = if should_justify {
            let deficit = (ref_width - line_w).max(0.0);
            if space_count > 0 {
                (deficit / space_count as f64, 0.0)
            } else if line.chars.len() > 1 {
                (0.0, deficit / (line.chars.len() - 1) as f64)
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };

        let effective_w = if should_justify { ref_width } else { line_w };
        let start_x = if let Some(bw) = box_width {
            match doc.align {
                TextAlign::Left | TextAlign::JustifyLeft | TextAlign::JustifyAll => 0.0,
                TextAlign::Center | TextAlign::JustifyCenter => (bw - effective_w) * 0.5,
                TextAlign::Right | TextAlign::JustifyRight => bw - effective_w,
            }
        } else {
            match doc.align {
                TextAlign::Left | TextAlign::JustifyLeft | TextAlign::JustifyAll => 0.0,
                TextAlign::Center | TextAlign::JustifyCenter => -effective_w * 0.5,
                TextAlign::Right | TextAlign::JustifyRight => -effective_w,
            }
        };

        let baseline_y = first_baseline_y + (line_idx as f64) * leading;
        let mut cursor_x = start_x;
        let mut in_word = false;

        for (ci, sc) in line.chars.iter().enumerate() {
            let kern = if ci > 0 {
                lib.kern(
                    &doc.font_family,
                    &doc.font_style,
                    line.chars[ci - 1].ch,
                    sc.ch,
                    sc.px_size,
                ) as f64
                    * h_scale
            } else {
                0.0
            };
            cursor_x += kern;

            let glyph_adv =
                lib.rasterize_glyph(&doc.font_family, &doc.font_style, sc.ch, sc.px_size)
                    .advance_width as f64
                    * h_scale
                    + faux_bold_adv;
            let trailing_extra = if ci + 1 < line.chars.len() {
                doc_tracking_px + extra_per_char
            } else {
                0.0
            };
            let space_extra = if sc.is_space { extra_per_space + doc.word_spacing } else { 0.0 };
            let step = glyph_adv + trailing_extra + space_extra;

            let char_idx = total_chars;
            total_chars += 1;

            let (char_no_space_idx, word_idx) = if sc.is_space {
                in_word = false;
                (None, None)
            } else {
                let nsi = total_chars_no_space;
                total_chars_no_space += 1;
                if !in_word {
                    in_word = true;
                    total_words += 1;
                }
                (Some(nsi), Some(total_words - 1))
            };

            layout_chars.push(LayoutChar {
                ch: sc.ch,
                px_size: sc.px_size,
                is_space: sc.is_space,
                line_idx,
                char_idx,
                char_no_space_idx,
                word_idx,
                base_x: cursor_x,
                base_y: baseline_y,
                advance: glyph_adv,
            });

            cursor_x += step;
        }
    }

    if layout_chars.is_empty() {
        return Vec::new();
    }

    // Evaluate all enabled TextAnimators for each character.
    let mut per_char_tracking: Vec<f64> = vec![0.0; layout_chars.len()];
    let mut evaluated: Vec<EvaluatedGlyph> = Vec::with_capacity(layout_chars.len());

    for (idx, lc) in layout_chars.iter().enumerate() {
        let mut anchor_offset = [0.0_f64; 2];
        let mut pos_offset = [0.0_f64; 2];
        let mut scale = [1.0_f64, 1.0_f64];
        let mut skew_deg = 0.0_f64;
        let mut skew_axis_deg = 0.0_f64;
        let mut rotation_deg = 0.0_f64;
        let mut opacity = 1.0_f64;
        let mut fill_color = doc.fill_color;
        let mut fill_opacity = 1.0_f64;
        let mut stroke_color = doc.stroke_color;
        let mut stroke_width = doc.stroke_width;
        let mut tracking_delta = 0.0_f64;
        let mut line_spacing_offset = [0.0_f64; 2];
        let mut char_offset_acc = 0.0_f64;
        let mut blur = [0.0_f64; 2];

        for anim in &doc.animators {
            if !anim.enabled {
                continue;
            }
            let w = eval_animator_weight(
                anim,
                lc,
                total_chars,
                total_chars_no_space,
                total_words,
                total_lines,
                time,
            );
            if w.abs() <= 1e-9 {
                continue;
            }

            if let Some(prop) = &anim.anchor_point
                && let Some(v) = prop.eval_at(time).as_vec2()
            {
                anchor_offset[0] += v[0] * w;
                anchor_offset[1] += v[1] * w;
            }
            if let Some(prop) = &anim.position
                && let Some(v) = prop.eval_at(time).as_vec2()
            {
                pos_offset[0] += v[0] * w;
                pos_offset[1] += v[1] * w;
            }
            if let Some(prop) = &anim.scale {
                let val = prop.eval_at(time);
                let (sx, sy) = if let Some(v) = val.as_vec2() {
                    (v[0], v[1])
                } else if let Some(s) = val.as_f64() {
                    (s, s)
                } else {
                    (100.0, 100.0)
                };
                scale[0] *= 1.0 + (sx / 100.0 - 1.0) * w;
                scale[1] *= 1.0 + (sy / 100.0 - 1.0) * w;
            }
            if let Some(prop) = &anim.skew
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                skew_deg += v * w;
            }
            if let Some(prop) = &anim.skew_axis
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                skew_axis_deg += v * w;
            }
            if let Some(prop) = &anim.rotation
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                rotation_deg += v * w;
            }
            if let Some(prop) = &anim.opacity
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                opacity *= (1.0 + (v / 100.0 - 1.0) * w).clamp(0.0, 1.0);
            }
            if let Some(prop) = &anim.fill_color
                && let Some(target) = prop.eval_at(time).as_color()
            {
                let t = w.clamp(0.0, 1.0);
                for c in 0..4 {
                    fill_color[c] += (target[c] - fill_color[c]) * t;
                }
            }
            if let Some(prop) = &anim.fill_opacity
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                fill_opacity *= (1.0 + (v / 100.0 - 1.0) * w).clamp(0.0, 1.0);
            }
            if let Some(prop) = &anim.stroke_color
                && let Some(target) = prop.eval_at(time).as_color()
            {
                let t = w.clamp(0.0, 1.0);
                for c in 0..4 {
                    stroke_color[c] += (target[c] - stroke_color[c]) * t;
                }
            }
            if let Some(prop) = &anim.stroke_width
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                stroke_width = (stroke_width + v * w).max(0.0);
            }
            if let Some(prop) = &anim.tracking
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                tracking_delta += v * w * h_scale;
            }
            if let Some(prop) = &anim.line_spacing {
                let val = prop.eval_at(time);
                let (lx, ly) = if let Some(v) = val.as_vec2() {
                    (v[0], v[1])
                } else if let Some(s) = val.as_f64() {
                    (0.0, s)
                } else {
                    (0.0, 0.0)
                };
                let line_f = lc.line_idx as f64;
                line_spacing_offset[0] += lx * line_f * w;
                line_spacing_offset[1] += ly * line_f * w;
            }
            if let Some(prop) = &anim.character_offset
                && let Some(v) = prop.eval_at(time).as_f64()
            {
                char_offset_acc += v * w;
            }
            if let Some(prop) = &anim.blur {
                let val = prop.eval_at(time);
                let (bx, by) = if let Some(v) = val.as_vec2() {
                    (v[0].abs(), v[1].abs())
                } else if let Some(s) = val.as_f64() {
                    (s.abs(), s.abs())
                } else {
                    (0.0, 0.0)
                };
                blur[0] += bx * w.abs();
                blur[1] += by * w.abs();
            }
        }

        per_char_tracking[idx] = tracking_delta;
        let shifted_ch = if !lc.is_space && char_offset_acc.abs() >= 0.5 {
            apply_character_offset(lc.ch, char_offset_acc.round() as i32)
        } else {
            lc.ch
        };

        pos_offset[0] += line_spacing_offset[0];
        pos_offset[1] += line_spacing_offset[1];

        evaluated.push(EvaluatedGlyph {
            ch: shifted_ch,
            px_size: lc.px_size,
            pen_x: lc.base_x,
            baseline_y: lc.base_y,
            advance: lc.advance,
            anchor_offset,
            pos_offset,
            scale: [scale[0] * h_scale, scale[1] * v_scale],
            skew_deg,
            skew_axis_deg,
            rotation_deg,
            opacity,
            fill_color,
            fill_opacity,
            stroke_color,
            stroke_width,
            blur,
            pivot: [0.0, 0.0],
            linear: [1.0, 0.0, 0.0, 1.0],
            translate: [0.0, 0.0],
        });
    }

    // Apply cumulative per-line animator tracking respecting alignment.
    let mut line_start = 0usize;
    while line_start < layout_chars.len() {
        let line_id = layout_chars[line_start].line_idx;
        let mut line_end = line_start + 1;
        while line_end < layout_chars.len() && layout_chars[line_end].line_idx == line_id {
            line_end += 1;
        }
        let line_len = line_end - line_start;
        if line_len > 1 {
            let mut cum = vec![0.0_f64; line_len];
            let mut running = 0.0_f64;
            for i in 0..line_len {
                cum[i] = running;
                if i + 1 < line_len {
                    running += per_char_tracking[line_start + i];
                }
            }
            let total_extra = running;
            let shift_anchor = match doc.align {
                TextAlign::Left | TextAlign::JustifyLeft | TextAlign::JustifyAll => 0.0,
                TextAlign::Center | TextAlign::JustifyCenter => -total_extra * 0.5,
                TextAlign::Right | TextAlign::JustifyRight => -total_extra,
            };
            for i in 0..line_len {
                evaluated[line_start + i].pen_x += cum[i] + shift_anchor;
            }
        }
        line_start = line_end;
    }

    // Finalize 2D affine matrices for every glyph.
    for g in &mut evaluated {
        let pivot = [
            g.pen_x + g.advance * 0.5 + g.anchor_offset[0],
            g.baseline_y + g.anchor_offset[1],
        ];
        let linear = build_glyph_linear_matrix(
            g.scale[0],
            g.scale[1],
            doc.faux_italic,
            g.skew_deg,
            g.skew_axis_deg,
            g.rotation_deg,
        );
        g.pivot = pivot;
        g.linear = linear;
        g.translate = [pivot[0] + g.pos_offset[0], pivot[1] + g.pos_offset[1]];
    }

    evaluated
}

fn expand_case_rules(
    text: &str,
    base_px: f32,
    all_caps: bool,
    small_caps: bool,
) -> Vec<RawStyledChar> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        if all_caps {
            for up in ch.to_uppercase() {
                out.push(RawStyledChar {
                    ch: up,
                    px_size: base_px,
                    is_space: up.is_whitespace(),
                });
            }
        } else if small_caps && ch.is_lowercase() {
            let small_px = (base_px * 0.72).max(1.0);
            for up in ch.to_uppercase() {
                out.push(RawStyledChar {
                    ch: up,
                    px_size: small_px,
                    is_space: up.is_whitespace(),
                });
            }
        } else {
            out.push(RawStyledChar {
                ch,
                px_size: base_px,
                is_space: ch.is_whitespace(),
            });
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn wrap_paragraph(
    chars: &[RawStyledChar],
    max_w: f64,
    doc: &TextDocument,
    lib: &FontLibrary,
    h_scale: f64,
    doc_tracking_px: f64,
    faux_bold_adv: f64,
    out_lines: &mut Vec<LineLayout>,
) {
    if chars.is_empty() {
        out_lines.push(LineLayout {
            chars: Vec::new(),
            hard_break: true,
        });
        return;
    }

    // Split paragraph into alternating whitespace and non-whitespace tokens.
    let mut tokens: Vec<&[RawStyledChar]> = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let is_sp = chars[start].is_space;
        let mut end = start + 1;
        while end < chars.len() && chars[end].is_space == is_sp {
            end += 1;
        }
        tokens.push(&chars[start..end]);
        start = end;
    }

    let mut current: Vec<RawStyledChar> = Vec::new();

    for token in tokens {
        let token_is_space = token[0].is_space;
        if current.is_empty() && token_is_space {
            // Skip leading whitespace on wrapped continuation lines only if already wrapped.
            if !out_lines.is_empty() {
                continue;
            }
        }

        let mut candidate = current.clone();
        candidate.extend(token.iter().map(|c| RawStyledChar {
            ch: c.ch,
            px_size: c.px_size,
            is_space: c.is_space,
        }));
        let cand_w = measure_slice_width(
            &candidate,
            doc,
            lib,
            h_scale,
            doc_tracking_px,
            faux_bold_adv,
        );

        if cand_w <= max_w || token_is_space {
            current = candidate;
            continue;
        }

        // Flush existing line before placing the overflowing word.
        if !current.is_empty() {
            trim_trailing_spaces(&mut current);
            out_lines.push(LineLayout {
                chars: std::mem::take(&mut current),
                hard_break: false,
            });
        }

        // Check if the single word itself exceeds max_w; if so, break mid-word.
        let word_w = measure_slice_width(
            token,
            doc,
            lib,
            h_scale,
            doc_tracking_px,
            faux_bold_adv,
        );
        if word_w <= max_w {
            current.extend(token.iter().map(|c| RawStyledChar {
                ch: c.ch,
                px_size: c.px_size,
                is_space: c.is_space,
            }));
        } else {
            for ch in token {
                let mut next = current.clone();
                next.push(RawStyledChar {
                    ch: ch.ch,
                    px_size: ch.px_size,
                    is_space: ch.is_space,
                });
                let next_w = measure_slice_width(
                    &next,
                    doc,
                    lib,
                    h_scale,
                    doc_tracking_px,
                    faux_bold_adv,
                );
                if next_w > max_w && !current.is_empty() {
                    out_lines.push(LineLayout {
                        chars: std::mem::take(&mut current),
                        hard_break: false,
                    });
                }
                current.push(RawStyledChar {
                    ch: ch.ch,
                    px_size: ch.px_size,
                    is_space: ch.is_space,
                });
            }
        }
    }

    trim_trailing_spaces(&mut current);
    out_lines.push(LineLayout {
        chars: current,
        hard_break: true,
    });
}

fn trim_trailing_spaces(chars: &mut Vec<RawStyledChar>) {
    while chars.last().is_some_and(|c| c.is_space) {
        chars.pop();
    }
}

fn measure_slice_width(
    chars: &[RawStyledChar],
    doc: &TextDocument,
    lib: &FontLibrary,
    h_scale: f64,
    doc_tracking_px: f64,
    faux_bold_adv: f64,
) -> f64 {
    let mut w = 0.0_f64;
    for (i, sc) in chars.iter().enumerate() {
        if i > 0 {
            w += lib.kern(
                &doc.font_family,
                &doc.font_style,
                chars[i - 1].ch,
                sc.ch,
                sc.px_size,
            ) as f64
                * h_scale;
        }
        let adv = lib
            .rasterize_glyph(&doc.font_family, &doc.font_style, sc.ch, sc.px_size)
            .advance_width as f64
            * h_scale
            + faux_bold_adv;
        w += adv;
        if sc.is_space {
            w += doc.word_spacing;
        }
        if i + 1 < chars.len() {
            w += doc_tracking_px;
        }
    }
    w
}

// ---------------------------------------------------------------------------
// Text Animator RangeSelector Evaluation
// ---------------------------------------------------------------------------

fn eval_animator_weight(
    anim: &TextAnimator,
    lc: &LayoutChar,
    total_chars: usize,
    total_chars_no_space: usize,
    total_words: usize,
    total_lines: usize,
    time: f64,
) -> f64 {
    if anim.selectors.is_empty() {
        return 1.0;
    }

    let mut acc = 0.0_f64;
    for (i, sel) in anim.selectors.iter().enumerate() {
        let w = eval_single_selector(
            sel,
            lc,
            total_chars,
            total_chars_no_space,
            total_words,
            total_lines,
            time,
        );
        if i == 0 {
            acc = match sel.mode {
                RangeSelectorMode::Subtract => (-w).clamp(-1.0, 1.0),
                _ => w.clamp(-1.0, 1.0),
            };
        } else {
            acc = match sel.mode {
                RangeSelectorMode::Add => (acc + w).clamp(-1.0, 1.0),
                RangeSelectorMode::Subtract => (acc - w).clamp(-1.0, 1.0),
                RangeSelectorMode::Intersect => (acc * w).clamp(-1.0, 1.0),
                RangeSelectorMode::Min => acc.min(w),
                RangeSelectorMode::Max => acc.max(w),
                RangeSelectorMode::Difference => (acc - w).abs().clamp(0.0, 1.0),
            };
        }
    }
    acc
}

fn eval_single_selector(
    sel: &RangeSelector,
    lc: &LayoutChar,
    total_chars: usize,
    total_chars_no_space: usize,
    total_words: usize,
    total_lines: usize,
    time: f64,
) -> f64 {
    let (index, total) = match sel.based_on {
        RangeSelectorBasedOn::Characters => (lc.char_idx, total_chars),
        RangeSelectorBasedOn::CharactersExcludingSpaces => match lc.char_no_space_idx {
            Some(i) => (i, total_chars_no_space),
            None => return 0.0,
        },
        RangeSelectorBasedOn::Words => match lc.word_idx {
            Some(i) => (i, total_words),
            None => return 0.0,
        },
        RangeSelectorBasedOn::Lines => (lc.line_idx, total_lines),
    };

    if total == 0 {
        return 0.0;
    }

    let eff_idx = if sel.randomize_order {
        let seed = sel.random_seed.eval_at(time).as_f64().unwrap_or(0.0) as u64;
        let mut h = (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ seed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 30;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 27;
        (h as usize) % total
    } else {
        index
    };

    let mut start = sel.start.eval_at(time).as_f64().unwrap_or(0.0);
    let mut end = sel.end.eval_at(time).as_f64().unwrap_or(100.0);
    let offset = sel.offset.eval_at(time).as_f64().unwrap_or(0.0);
    if sel.units == RangeSelectorUnits::Percentage {
        start = (start + offset) * 0.01;
        end = (end + offset) * 0.01;
    } else {
        let inv = 1.0 / total as f64;
        start = (start + offset) * inv;
        end = (end + offset) * inv;
    }
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }

    let span = end - start;
    if span <= 1e-9 {
        return 0.0;
    }

    let inv_total = 1.0 / total as f64;
    let elem_a = eff_idx as f64 * inv_total;
    let elem_b = (eff_idx + 1) as f64 * inv_total;
    let pos = (eff_idx as f64 + 0.5) * inv_total;
    let smooth = (sel.smoothness.eval_at(time).as_f64().unwrap_or(100.0) * 0.01).clamp(0.0, 1.0);

    let raw = match sel.shape {
        RangeSelectorShape::Square => {
            let hard = if pos >= start && pos <= end { 1.0 } else { 0.0 };
            let overlap = ((elem_b.min(end) - elem_a.max(start)).max(0.0) * total as f64)
                .clamp(0.0, 1.0);
            hard + (overlap - hard) * smooth
        }
        other => {
            let shape_val = if pos < start || pos > end {
                0.0
            } else {
                let u = ((pos - start) / span).clamp(0.0, 1.0);
                match other {
                    RangeSelectorShape::Square => 1.0,
                    RangeSelectorShape::RampUp => u,
                    RangeSelectorShape::RampDown => 1.0 - u,
                    RangeSelectorShape::Triangle => 1.0 - (2.0 * u - 1.0).abs(),
                    RangeSelectorShape::Round => (1.0 - (2.0 * u - 1.0).powi(2)).max(0.0).sqrt(),
                    RangeSelectorShape::Smooth => 0.5 * (1.0 - (std::f64::consts::TAU * u).cos()),
                }
            };
            let hard = if shape_val >= 0.5 { 1.0 } else { 0.0 };
            hard + (shape_val - hard) * smooth
        }
    };

    let eh = (sel.ease_high.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(-1.0, 1.0);
    let el = (sel.ease_low.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(-1.0, 1.0);
    let eased = if (eh.abs() > 1e-6 || el.abs() > 1e-6) && raw > 0.0 && raw < 1.0 {
        let p_low = (1.0 + el).max(0.1);
        let p_high = (1.0 - eh).max(0.1);
        raw.powf(p_low / p_high).clamp(0.0, 1.0)
    } else {
        raw
    };

    let amount = sel.amount.eval_at(time).as_f64().unwrap_or(100.0) * 0.01;
    eased * amount
}

fn apply_character_offset(ch: char, offset: i32) -> char {
    let code = ch as u32;
    // Keep printable ASCII inside 0x21..=0x7E so animated character offset stays visible and crisp.
    if (0x21..=0x7E).contains(&code) {
        let range = 0x7E - 0x21 + 1;
        let shifted = ((code as i32 - 0x21) + offset).rem_euclid(range) + 0x21;
        return char::from_u32(shifted as u32).unwrap_or(ch);
    }
    let next = (code as i64 + offset as i64).clamp(0x21, 0x10_FFFF) as u32;
    char::from_u32(next).unwrap_or(ch)
}

// ---------------------------------------------------------------------------
// 2D Glyph Transform, Stroke/Fill/Blur Preparation, and Compositing
// ---------------------------------------------------------------------------

/// Builds the 2x2 linear matrix `R(rot) * R(axis) * Shear(skew) * R(-axis) * FauxItalic * Scale`.
fn build_glyph_linear_matrix(
    scale_x: f64,
    scale_y: f64,
    faux_italic: bool,
    skew_deg: f64,
    skew_axis_deg: f64,
    rotation_deg: f64,
) -> [f64; 4] {
    // Start with scale.
    let mut m = [scale_x, 0.0, 0.0, scale_y];

    // Faux italic: ~12 degrees top-right slant in Y-down space (`x' = x - y * tan(12 deg)`).
    if faux_italic {
        let tan_it = 12.0_f64.to_radians().tan();
        m = mat2_mul([1.0, -tan_it, 0.0, 1.0], m);
    }

    // Animator skew around skew_axis.
    if skew_deg.abs() > 1e-6 {
        let clamped_skew = skew_deg.clamp(-85.0, 85.0).to_radians().tan();
        let shear = [1.0, -clamped_skew, 0.0, 1.0];
        if skew_axis_deg.abs() > 1e-6 {
            let a = skew_axis_deg.to_radians();
            let (sa, ca) = a.sin_cos();
            let rot_pos = [ca, -sa, sa, ca];
            let rot_neg = [ca, sa, -sa, ca];
            let skew_m = mat2_mul(rot_pos, mat2_mul(shear, rot_neg));
            m = mat2_mul(skew_m, m);
        } else {
            m = mat2_mul(shear, m);
        }
    }

    // Animator rotation (clockwise in Y-down screen coordinates).
    if rotation_deg.abs() > 1e-6 {
        let r = rotation_deg.to_radians();
        let (sr, cr) = r.sin_cos();
        m = mat2_mul([cr, -sr, sr, cr], m);
    }

    m
}

#[inline]
fn mat2_mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
    ]
}

#[inline]
fn apply_glyph_affine(p: [f64; 2], pivot: [f64; 2], linear: [f64; 4], translate: [f64; 2]) -> [f64; 2] {
    let qx = p[0] - pivot[0];
    let qy = p[1] - pivot[1];
    [
        linear[0] * qx + linear[1] * qy + translate[0],
        linear[2] * qx + linear[3] * qy + translate[1],
    ]
}

fn transform_aabb(
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    pivot: [f64; 2],
    linear: [f64; 4],
    translate: [f64; 2],
) -> [f64; 4] {
    let corners = [
        apply_glyph_affine([min_x, min_y], pivot, linear, translate),
        apply_glyph_affine([max_x, min_y], pivot, linear, translate),
        apply_glyph_affine([min_x, max_y], pivot, linear, translate),
        apply_glyph_affine([max_x, max_y], pivot, linear, translate),
    ];
    let mut b_min_x = f64::INFINITY;
    let mut b_min_y = f64::INFINITY;
    let mut b_max_x = f64::NEG_INFINITY;
    let mut b_max_y = f64::NEG_INFINITY;
    for c in corners {
        b_min_x = b_min_x.min(c[0]);
        b_min_y = b_min_y.min(c[1]);
        b_max_x = b_max_x.max(c[0]);
        b_max_y = b_max_y.max(c[1]);
    }
    [b_min_x, b_min_y, b_max_x, b_max_y]
}

fn estimate_glyph_bounds(
    doc: &TextDocument,
    g: &EvaluatedGlyph,
    lib: &FontLibrary,
) -> ([f64; 4], [f64; 4]) {
    if (!doc.apply_fill && !doc.apply_stroke) || g.ch.is_whitespace() {
        return ([0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]);
    }
    let det = g.linear[0] * g.linear[3] - g.linear[1] * g.linear[2];
    if det.abs() < 1e-6 {
        return ([0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]);
    }
    let bmp = lib.rasterize_glyph(&doc.font_family, &doc.font_style, g.ch, g.px_size);
    if bmp.width == 0 || bmp.height == 0 {
        return ([0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]);
    }

    let base_min_x = g.pen_x + bmp.xmin as f64;
    let base_max_x = base_min_x + bmp.width as f64;
    // fontdue ymin is bottom offset above baseline (Y-up); convert to Y-down screen coords.
    let base_top_y = g.baseline_y - bmp.ymin as f64 - bmp.height as f64;
    let base_bot_y = g.baseline_y - bmp.ymin as f64;

    let bold_pad = if doc.faux_bold {
        (g.px_size as f64 * 0.032).clamp(0.6, 4.0)
    } else {
        0.0
    };
    let stroke_pad = if doc.apply_stroke && g.stroke_width > 0.0 {
        (g.stroke_width * 0.5).max(0.5)
    } else {
        0.0
    };
    let blur_pad_x = if g.blur[0] > 0.01 { (g.blur[0] * 3.0).ceil() } else { 0.0 };
    let blur_pad_y = if g.blur[1] > 0.01 { (g.blur[1] * 3.0).ceil() } else { 0.0 };

    let no_ext = transform_aabb(
        base_min_x - bold_pad,
        base_top_y - bold_pad,
        base_max_x + bold_pad,
        base_bot_y + bold_pad,
        g.pivot,
        g.linear,
        g.translate,
    );
    let with_ext = transform_aabb(
        base_min_x - bold_pad - stroke_pad - blur_pad_x,
        base_top_y - bold_pad - stroke_pad - blur_pad_y,
        base_max_x + bold_pad + stroke_pad + blur_pad_x,
        base_bot_y + bold_pad + stroke_pad + blur_pad_y,
        g.pivot,
        g.linear,
        g.translate,
    );
    (with_ext, no_ext)
}

fn prepare_glyph(
    doc: &TextDocument,
    g: &EvaluatedGlyph,
    lib: &FontLibrary,
) -> Option<PreparedGlyph> {
    if (!doc.apply_fill && !doc.apply_stroke) || g.opacity <= 1e-6 || g.ch.is_whitespace() {
        return None;
    }
    let det = g.linear[0] * g.linear[3] - g.linear[1] * g.linear[2];
    if det.abs() < 1e-6 {
        return None;
    }

    // Supersample scaled-up or thin-stroked glyphs so outlines do not cancel at subpixel radii.
    let max_scale = g.scale[0].abs().max(g.scale[1].abs());
    let stroke_ss = if doc.apply_stroke && g.stroke_width > 0.0 {
        (3.0 / g.stroke_width).clamp(2.0, 3.0)
    } else {
        1.0
    };
    let ss = max_scale.max(stroke_ss).clamp(1.0, 3.0);
    let inv_ss = 1.0 / ss;
    let raster_px = ((g.px_size as f64) * ss).clamp(1.0, 2048.0) as f32;

    let bmp = lib.rasterize_glyph(&doc.font_family, &doc.font_style, g.ch, raster_px);
    if bmp.width == 0 || bmp.height == 0 {
        return None;
    }

    let bold_r = if doc.faux_bold {
        (raster_px * 0.032).clamp(0.6, 8.0)
    } else {
        0.0
    };
    let stroke_r = if doc.apply_stroke && g.stroke_width.is_finite() && g.stroke_width > 0.0 {
        ((g.stroke_width * 0.5) * ss).clamp(0.5, 256.0) as f32
    } else {
        0.0
    };
    let blur_sx = if g.blur[0].is_finite() { (g.blur[0] * ss).clamp(0.0, 256.0) as f32 } else { 0.0 };
    let blur_sy = if g.blur[1].is_finite() { (g.blur[1] * ss).clamp(0.0, 256.0) as f32 } else { 0.0 };

    let pad_x = (bold_r.ceil() as usize)
        + (stroke_r.ceil() as usize)
        + (blur_sx * 3.0).ceil() as usize
        + 2;
    let pad_y = (bold_r.ceil() as usize)
        + (stroke_r.ceil() as usize)
        + (blur_sy * 3.0).ceil() as usize
        + 2;

    let bw = bmp.width + pad_x * 2;
    let bh = bmp.height + pad_y * 2;
    let mut base_cov = vec![0.0_f32; bw * bh];
    for y in 0..bmp.height {
        let src_off = y * bmp.width;
        let dst_off = (y + pad_y) * bw + pad_x;
        base_cov[dst_off..dst_off + bmp.width]
            .copy_from_slice(&bmp.coverage[src_off..src_off + bmp.width]);
    }

    // Faux bold dilation.
    let fill_cov = if doc.faux_bold && bold_r > 0.0 {
        dilate_disk(&base_cov, bw, bh, bold_r)
    } else {
        base_cov
    };

    // Morphological stroke outline.
    let stroke_cov = if doc.apply_stroke && stroke_r > 0.0 {
        let dilated = dilate_disk(&fill_cov, bw, bh, stroke_r);
        if doc.stroke_over_fill || !doc.apply_fill {
            let eroded = erode_disk(&fill_cov, bw, bh, stroke_r);
            dilated
                .iter()
                .zip(eroded.iter())
                .map(|(&d, &e)| (d - e).clamp(0.0, 1.0))
                .collect()
        } else {
            dilated
        }
    } else {
        Vec::new()
    };

    // Combine fill + stroke into premultiplied RGBA.
    let mut premul = vec![0.0_f32; bw * bh * 4];
    let g_op = g.opacity.clamp(0.0, 1.0) as f32;
    let fill_rgba = [
        g.fill_color[0] as f32,
        g.fill_color[1] as f32,
        g.fill_color[2] as f32,
        (g.fill_color[3].clamp(0.0, 1.0) * g.fill_opacity.clamp(0.0, 1.0)) as f32 * g_op,
    ];
    let stroke_rgba = [
        g.stroke_color[0] as f32,
        g.stroke_color[1] as f32,
        g.stroke_color[2] as f32,
        g.stroke_color[3].clamp(0.0, 1.0) as f32 * g_op,
    ];

    let has_fill = doc.apply_fill && fill_rgba[3] > 1e-6;
    let has_stroke = doc.apply_stroke && !stroke_cov.is_empty() && stroke_rgba[3] > 1e-6;

    if !has_fill && !has_stroke {
        return None;
    }

    for i in 0..(bw * bh) {
        let mut px = [0.0_f32; 4];
        if doc.stroke_over_fill {
            if has_fill {
                let a = (fill_cov[i] * fill_rgba[3]).clamp(0.0, 1.0);
                px = [fill_rgba[0] * a, fill_rgba[1] * a, fill_rgba[2] * a, a];
            }
            if has_stroke {
                let sa = (stroke_cov[i] * stroke_rgba[3]).clamp(0.0, 1.0);
                if sa > 0.0 {
                    let s = [
                        stroke_rgba[0] * sa,
                        stroke_rgba[1] * sa,
                        stroke_rgba[2] * sa,
                        sa,
                    ];
                    px = premul_over(s, px);
                }
            }
        } else {
            if has_stroke {
                let sa = (stroke_cov[i] * stroke_rgba[3]).clamp(0.0, 1.0);
                px = [
                    stroke_rgba[0] * sa,
                    stroke_rgba[1] * sa,
                    stroke_rgba[2] * sa,
                    sa,
                ];
            }
            if has_fill {
                let fa = (fill_cov[i] * fill_rgba[3]).clamp(0.0, 1.0);
                if fa > 0.0 {
                    let f = [
                        fill_rgba[0] * fa,
                        fill_rgba[1] * fa,
                        fill_rgba[2] * fa,
                        fa,
                    ];
                    px = premul_over(f, px);
                }
            }
        }
        let off = i * 4;
        premul[off] = px[0];
        premul[off + 1] = px[1];
        premul[off + 2] = px[2];
        premul[off + 3] = px[3];
    }

    // Per-glyph separable Gaussian blur on premultiplied RGBA.
    if blur_sx > 0.05 || blur_sy > 0.05 {
        gaussian_blur_premul_rgba(&mut premul, bw, bh, blur_sx, blur_sy);
    }

    let local_min_x = g.pen_x + (bmp.xmin as f64 - pad_x as f64) * inv_ss;
    let local_top_y = g.baseline_y - (bmp.ymin as f64 + bmp.height as f64 + pad_y as f64) * inv_ss;
    let local_max_x = local_min_x + (bw as f64) * inv_ss;
    let local_bot_y = local_top_y + (bh as f64) * inv_ss;

    let bounds_with_extents = transform_aabb(
        local_min_x,
        local_top_y,
        local_max_x,
        local_bot_y,
        g.pivot,
        g.linear,
        g.translate,
    );
    let bounds_no_extents = transform_aabb(
        g.pen_x + (bmp.xmin as f64) * inv_ss,
        g.baseline_y - (bmp.ymin as f64 + bmp.height as f64) * inv_ss,
        g.pen_x + (bmp.xmin as f64 + bmp.width as f64) * inv_ss,
        g.baseline_y - (bmp.ymin as f64) * inv_ss,
        g.pivot,
        g.linear,
        g.translate,
    );

    Some(PreparedGlyph {
        width: bw,
        height: bh,
        premul_rgba: premul,
        local_origin: [local_min_x, local_top_y],
        inv_ss,
        pivot: g.pivot,
        linear: g.linear,
        translate: g.translate,
        bounds_with_extents,
        bounds_no_extents,
    })
}

fn composite_prepared_glyph(
    dst: &mut [f32],
    dst_w: usize,
    dst_h: usize,
    pg: &PreparedGlyph,
    origin_x: f64,
    origin_y: f64,
) {
    let det = pg.linear[0] * pg.linear[3] - pg.linear[1] * pg.linear[2];
    if det.abs() < 1e-6 {
        return;
    }
    let inv_det = 1.0 / det;
    let inv = [
        pg.linear[3] * inv_det,
        -pg.linear[1] * inv_det,
        -pg.linear[2] * inv_det,
        pg.linear[0] * inv_det,
    ];
    let ss = 1.0 / pg.inv_ss;

    let min_px = (pg.bounds_with_extents[0] + origin_x).floor().max(0.0) as usize;
    let min_py = (pg.bounds_with_extents[1] + origin_y).floor().max(0.0) as usize;
    let max_px = ((pg.bounds_with_extents[2] + origin_x).ceil() as isize)
        .clamp(0, dst_w as isize) as usize;
    let max_py = ((pg.bounds_with_extents[3] + origin_y).ceil() as isize)
        .clamp(0, dst_h as isize) as usize;

    if min_px >= max_px || min_py >= max_py {
        return;
    }

    let _ = pg.bounds_no_extents; // retained for introspection / symmetry with bounds_with_extents

    for py in min_py..max_py {
        let world_y = (py as f64 + 0.5) - origin_y;
        let dy = world_y - pg.translate[1];
        for px in min_px..max_px {
            let world_x = (px as f64 + 0.5) - origin_x;
            let dx = world_x - pg.translate[0];

            // Inverse affine back to glyph local space.
            let local_x = inv[0] * dx + inv[1] * dy + pg.pivot[0];
            let local_y = inv[2] * dx + inv[3] * dy + pg.pivot[1];

            let bx = (local_x - pg.local_origin[0]) * ss - 0.5;
            let by = (local_y - pg.local_origin[1]) * ss - 0.5;

            if bx < -1.0 || by < -1.0 || bx > pg.width as f64 || by > pg.height as f64 {
                continue;
            }

            let sample = sample_premul_bilinear(&pg.premul_rgba, pg.width, pg.height, bx as f32, by as f32);
            if sample[3] <= 1e-6 {
                continue;
            }

            let off = (py * dst_w + px) * 4;
            let d = [dst[off], dst[off + 1], dst[off + 2], dst[off + 3]];
            let out = premul_over(sample, d);
            dst[off] = out[0];
            dst[off + 1] = out[1];
            dst[off + 2] = out[2];
            dst[off + 3] = out[3];
        }
    }
}

#[inline]
fn premul_over(src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
    let inv_sa = (1.0 - src[3]).clamp(0.0, 1.0);
    [
        src[0] + dst[0] * inv_sa,
        src[1] + dst[1] * inv_sa,
        src[2] + dst[2] * inv_sa,
        (src[3] + dst[3] * inv_sa).clamp(0.0, 1.0),
    ]
}

#[inline]
fn get_premul(buf: &[f32], w: usize, h: usize, x: i32, y: i32) -> [f32; 4] {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return [0.0; 4];
    }
    let off = ((y as usize) * w + (x as usize)) * 4;
    [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
}

fn sample_premul_bilinear(buf: &[f32], w: usize, h: usize, x: f32, y: f32) -> [f32; 4] {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let p00 = get_premul(buf, w, h, x0, y0);
    let p10 = get_premul(buf, w, h, x0 + 1, y0);
    let p01 = get_premul(buf, w, h, x0, y0 + 1);
    let p11 = get_premul(buf, w, h, x0 + 1, y0 + 1);

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    [
        p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
        p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
        p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
        p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11,
    ]
}

// ---------------------------------------------------------------------------
// Morphological Disk Dilation / Erosion (Crisp Anti-Aliased Stroke & Faux Bold)
// ---------------------------------------------------------------------------

fn build_disk_offsets(radius: f32) -> Vec<(i32, i32, f32)> {
    let ir = radius.ceil() as i32;
    let mut offsets = Vec::new();
    for dy in -ir..=ir {
        for dx in -ir..=ir {
            let dist = ((dx * dx + dy * dy) as f32).sqrt();
            let weight = ((radius + 0.5) - dist).clamp(0.0, 1.0);
            if weight > 0.0 {
                offsets.push((dx, dy, weight));
            }
        }
    }
    offsets
}

fn dilate_disk(src: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    if radius <= 0.0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let offsets = build_disk_offsets(radius);
    let mut out = vec![0.0_f32; w * h];
    let wi = w as i32;
    let hi = h as i32;

    for y in 0..hi {
        for x in 0..wi {
            let mut m = 0.0_f32;
            for &(dx, dy, weight) in &offsets {
                let sx = x + dx;
                let sy = y + dy;
                if sx >= 0 && sy >= 0 && sx < wi && sy < hi {
                    let v = src[(sy as usize) * w + (sx as usize)] * weight;
                    if v > m {
                        m = v;
                        if m >= 1.0 {
                            break;
                        }
                    }
                }
            }
            out[(y as usize) * w + (x as usize)] = m.clamp(0.0, 1.0);
        }
    }
    out
}

fn erode_disk(src: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    if radius <= 0.0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let offsets = build_disk_offsets(radius);
    let mut out = vec![0.0_f32; w * h];
    let wi = w as i32;
    let hi = h as i32;

    for y in 0..hi {
        for x in 0..wi {
            let mut m = 1.0_f32;
            for &(dx, dy, weight) in &offsets {
                if weight < 0.25 {
                    continue;
                }
                let sx = x + dx;
                let sy = y + dy;
                let sample = if sx >= 0 && sy >= 0 && sx < wi && sy < hi {
                    src[(sy as usize) * w + (sx as usize)]
                } else {
                    0.0
                };
                // Blend partial boundary weights smoothly for fractional radii.
                let eff = 1.0 - (1.0 - sample) * weight;
                if eff < m {
                    m = eff;
                    if m <= 0.0 {
                        break;
                    }
                }
            }
            out[(y as usize) * w + (x as usize)] = m.clamp(0.0, 1.0);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Per-Glyph Separable Gaussian Blur
// ---------------------------------------------------------------------------

fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil().max(1.0) as i32;
    let mut k = Vec::with_capacity((2 * r + 1) as usize);
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0_f32;
    for i in -r..=r {
        let v = (-(i * i) as f32 * inv_2s2).exp();
        k.push(v);
        sum += v;
    }
    if sum > 0.0 {
        for v in &mut k {
            *v /= sum;
        }
    }
    k
}

fn gaussian_blur_premul_rgba(buf: &mut [f32], w: usize, h: usize, sigma_x: f32, sigma_y: f32) {
    if w == 0 || h == 0 {
        return;
    }
    let kx = (sigma_x > 0.05).then(|| gaussian_kernel(sigma_x));
    let ky = (sigma_y > 0.05).then(|| gaussian_kernel(sigma_y));
    if kx.is_none() && ky.is_none() {
        return;
    }
    let out = crate::model::kernels::convolve_separable(
        buf,
        w,
        h,
        4,
        kx.as_deref(),
        ky.as_deref(),
        crate::model::kernels::Edge::Zero,
    );
    buf[..out.len()].copy_from_slice(&out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PropValue, Property};

    fn non_empty_alpha_count(img: &ImageF32) -> usize {
        img.data.chunks_exact(4).filter(|px| px[3] > 0.05).count()
    }

    #[test]
    fn point_and_paragraph_layout_and_source_rect() {
        let mut doc = TextDocument::new("Hello World");
        doc.font_family = "Inter".to_string();
        doc.font_size = 48.0;

        let rect_tight = source_rect_at_time(&doc, 0.0, false);
        assert!(rect_tight.width > 100.0);
        assert!(rect_tight.height > 20.0);

        // Stroke expands `include_extents == true` bounds compared to `false`.
        doc.apply_stroke = true;
        doc.stroke_width = 8.0;
        let rect_ext = source_rect_at_time(&doc, 0.0, true);
        let rect_no_ext = source_rect_at_time(&doc, 0.0, false);
        assert!(rect_ext.width > rect_no_ext.width + 4.0);
        assert!(rect_ext.height > rect_no_ext.height + 4.0);

        // Paragraph wrapping splits long text onto multiple lines, increasing height.
        let mut para = TextDocument::new("The quick brown fox jumps over the lazy dog");
        para.font_size = 32.0;
        let single_line = source_rect_at_time(&para, 0.0, false);
        para.box_size = Some([220.0, 300.0]);
        para.align = TextAlign::JustifyLeft;
        let wrapped = source_rect_at_time(&para, 0.0, false);
        assert!(wrapped.height > single_line.height * 2.0);
        assert!(wrapped.width <= 240.0);

        let (img, anchor) = render_text_layer_auto(&doc, 0.0);
        assert!(img.width > 50 && img.height > 20);
        assert!(non_empty_alpha_count(&img) > 500);
        assert!(anchor[0].is_finite() && anchor[1].is_finite());
    }

    #[test]
    fn alignment_center_and_right_shift_origin() {
        let mut left_doc = TextDocument::new("ALIGN");
        left_doc.font_size = 40.0;
        left_doc.align = TextAlign::Left;
        let r_left = source_rect_at_time(&left_doc, 0.0, false);

        let mut center_doc = left_doc.clone();
        center_doc.align = TextAlign::Center;
        let r_center = source_rect_at_time(&center_doc, 0.0, false);

        let mut right_doc = left_doc.clone();
        right_doc.align = TextAlign::Right;
        let r_right = source_rect_at_time(&right_doc, 0.0, false);

        assert!(r_left.left >= -5.0);
        assert!(r_center.left < -20.0 && (r_center.left + r_center.width) > 20.0);
        assert!(r_right.left + r_right.width <= 5.0);
    }

    #[test]
    fn text_animators_modify_position_opacity_color_blur_and_selector_modes() {
        let mut doc = TextDocument::new("RATTLE");
        doc.font_size = 48.0;
        doc.fill_color = [1.0, 1.0, 1.0, 1.0];

        let base_rect = source_rect_at_time(&doc, 0.0, true);

        // Animator 1: Shift second half down + turn red + blur with RampUp shape.
        let mut anim = TextAnimator::new(100, "Wave");
        anim.selectors[0].start = Property::new(101, "Start", "", PropValue::Scalar(50.0));
        anim.selectors[0].end = Property::new(102, "End", "", PropValue::Scalar(100.0));
        anim.selectors[0].shape = RangeSelectorShape::RampUp;
        anim.selectors[0].based_on = RangeSelectorBasedOn::Characters;
        anim.position = Some(Property::new(103, "Position", "", PropValue::Vec2([0.0, 60.0])));
        anim.rotation = Some(Property::new(104, "Rotation", "", PropValue::Scalar(25.0)));
        anim.fill_color = Some(Property::new(
            105,
            "Fill Color",
            "",
            PropValue::Color([1.0, 0.0, 0.0, 1.0]),
        ));
        anim.blur = Some(Property::new(106, "Blur", "", PropValue::Scalar(4.0)));
        anim.tracking = Some(Property::new(107, "Tracking", "", PropValue::Scalar(12.0)));
        doc.animators.push(anim);

        let anim_rect = source_rect_at_time(&doc, 0.0, true);
        assert!(anim_rect.height > base_rect.height + 25.0);
        assert!(anim_rect.width > base_rect.width + 10.0);

        let (img, _anchor) = render_text_layer_auto(&doc, 0.0);
        // Verify we have both near-white pixels (unselected chars) and red-tinted pixels (selected chars).
        let mut has_white = false;
        let mut has_reddish = false;
        for px in img.data.chunks_exact(4) {
            if px[3] > 0.5 {
                if px[0] > 0.8 && px[1] > 0.8 && px[2] > 0.8 {
                    has_white = true;
                }
                if px[0] > 0.8 && px[1] < 0.35 && px[2] < 0.35 {
                    has_reddish = true;
                }
            }
        }
        assert!(has_white, "expected unselected characters to stay white");
        assert!(has_reddish, "expected animated characters to shift red");

        // Animator 2: Subtract selector cancels out opacity drop on the first half.
        let mut op_doc = TextDocument::new("ABCD");
        op_doc.font_size = 40.0;
        let mut op_anim = TextAnimator::new(200, "Fade");
        op_anim.selectors[0].start = Property::new(201, "Start", "", PropValue::Scalar(0.0));
        op_anim.selectors[0].end = Property::new(202, "End", "", PropValue::Scalar(100.0));
        let mut sub_sel = RangeSelector::new(210, "Sub");
        sub_sel.mode = RangeSelectorMode::Subtract;
        sub_sel.start = Property::new(211, "Start", "", PropValue::Scalar(0.0));
        sub_sel.end = Property::new(212, "End", "", PropValue::Scalar(50.0));
        op_anim.selectors.push(sub_sel);
        op_anim.opacity = Some(Property::new(220, "Opacity", "", PropValue::Scalar(0.0)));
        op_doc.animators.push(op_anim);

        let (op_img, _) = render_text_layer_auto(&op_doc, 0.0);
        let (full_img, _) = render_text_layer_auto(&TextDocument::new("ABCD"), 0.0);
        // Half the characters remain visible; full width is noticeably smaller.
        assert!(non_empty_alpha_count(&op_img) > 100);
        assert!(op_img.width < full_img.width);
    }

    #[test]
    fn stroke_over_fill_and_all_caps_small_caps() {
        let mut doc = TextDocument::new("Abc");
        doc.font_size = 56.0;
        doc.fill_color = [0.0, 1.0, 0.0, 1.0];
        doc.stroke_color = [0.0, 0.0, 1.0, 1.0];
        doc.apply_fill = true;
        doc.apply_stroke = true;
        doc.stroke_width = 4.0;
        doc.stroke_over_fill = true;
        doc.small_caps = true;
        doc.faux_bold = true;
        doc.faux_italic = true;

        let (img, _) = render_text_layer_auto(&doc, 0.0);
        let mut has_green = false;
        let mut has_blue = false;
        for px in img.data.chunks_exact(4) {
            if px[3] > 0.4 {
                if px[1] > 0.6 && px[2] < 0.4 {
                    has_green = true;
                }
                if px[2] > 0.6 && px[1] < 0.4 {
                    has_blue = true;
                }
            }
        }
        assert!(has_green, "expected visible green fill inside stroke-over-fill glyph");
        assert!(has_blue, "expected visible blue stroke outline around glyph");
    }

    #[test]
    fn all_selector_shapes_modes_units_and_extra_animator_properties() {
        let mut doc = TextDocument::new("One Two\nThree Four");
        doc.font_size = 36.0;
        doc.align = TextAlign::JustifyAll;
        doc.box_size = Some([320.0, 200.0]);

        let shapes = [
            RangeSelectorShape::Square,
            RangeSelectorShape::RampUp,
            RangeSelectorShape::RampDown,
            RangeSelectorShape::Triangle,
            RangeSelectorShape::Round,
            RangeSelectorShape::Smooth,
        ];
        let modes = [
            RangeSelectorMode::Add,
            RangeSelectorMode::Subtract,
            RangeSelectorMode::Intersect,
            RangeSelectorMode::Min,
            RangeSelectorMode::Max,
            RangeSelectorMode::Difference,
        ];
        let based_ons = [
            RangeSelectorBasedOn::Characters,
            RangeSelectorBasedOn::CharactersExcludingSpaces,
            RangeSelectorBasedOn::Words,
            RangeSelectorBasedOn::Lines,
        ];

        let mut anim = TextAnimator::new(300, "Full");
        anim.selectors.clear();
        for (i, &shape) in shapes.iter().enumerate() {
            let mut sel = RangeSelector::new(310 + i as u64 * 10, format!("Sel {i}"));
            sel.shape = shape;
            sel.mode = modes[i];
            sel.based_on = based_ons[i % based_ons.len()];
            sel.units = if i % 2 == 0 {
                RangeSelectorUnits::Percentage
            } else {
                RangeSelectorUnits::Index
            };
            sel.end = Property::new(
                400 + i as u64,
                "End",
                "",
                PropValue::Scalar(if sel.units == RangeSelectorUnits::Percentage {
                    100.0
                } else {
                    4.0
                }),
            );
            sel.ease_high = Property::new(410 + i as u64, "EaseHigh", "", PropValue::Scalar(20.0));
            sel.ease_low = Property::new(420 + i as u64, "EaseLow", "", PropValue::Scalar(-10.0));
            sel.smoothness = Property::new(430 + i as u64, "Smooth", "", PropValue::Scalar(75.0));
            sel.randomize_order = i == 5;
            sel.random_seed = Property::new(440 + i as u64, "Seed", "", PropValue::Scalar(42.0));
            anim.selectors.push(sel);
        }

        anim.anchor_point = Some(Property::new(501, "Anchor", "", PropValue::Vec2([2.0, -4.0])));
        anim.scale = Some(Property::new(502, "Scale", "", PropValue::Vec2([115.0, 95.0])));
        anim.skew = Some(Property::new(503, "Skew", "", PropValue::Scalar(15.0)));
        anim.skew_axis = Some(Property::new(504, "SkewAxis", "", PropValue::Scalar(30.0)));
        anim.fill_opacity = Some(Property::new(505, "FillOp", "", PropValue::Scalar(80.0)));
        anim.stroke_color = Some(Property::new(506, "StrokeCol", "", PropValue::Color([1.0, 1.0, 0.0, 1.0])));
        anim.stroke_width = Some(Property::new(507, "StrokeW", "", PropValue::Scalar(2.0)));
        anim.line_spacing = Some(Property::new(508, "LineSpace", "", PropValue::Vec2([4.0, 16.0])));
        anim.character_offset = Some(Property::new(509, "CharOff", "", PropValue::Scalar(1.0)));
        doc.apply_stroke = true;
        doc.animators.push(anim);

        let (img, anchor) = render_text_layer_auto(&doc, 0.0);
        assert!(img.width > 50 && img.height > 40);
        assert!(non_empty_alpha_count(&img) > 200);
        assert!(anchor[0].is_finite() && anchor[1].is_finite());

        // Verify character_offset deterministically shifts 'A' -> 'B'.
        assert_eq!(apply_character_offset('A', 1), 'B');
        assert_eq!(apply_character_offset('~', 1), '!');
    }
}
