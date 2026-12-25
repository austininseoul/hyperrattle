//! Text runs: one point-text layer per laid-out line.
use rattlefx_engine::model::{
    BlendMode, GradientKind, Layer, LayerStyle, PropValue, TextAlign, TextAnimator, TextDocument,
};
use rattlefx_engine::text::render_text_layer_auto;
use serde_json::Value;

use super::{PaintCx, boxes, color_value, fill, finish, group, keys, number, prop, rect, scalar, shape_layer, timeline, uids, vec2};
use crate::anim::apply_track;
use crate::api::{HfElement, HfTextLine};
use crate::css::color::parse_color;
use crate::css::text::{engine_font_family, engine_font_style, embolden, fit_run, measure_text, transform_text};
use crate::css::{BgImage, ComputedStyle, TextAlignCss, WhiteSpace};
use crate::vfx::styles::shadow_to_layer_style;

/// The engine's disk dilation grows an edge by half a pixel less than its radius.
const DILATION_LOSS: f64 = 1.0;
/// Fixed growth and advance of the engine's own faux bold, in em.
const FAUX_GROW: f64 = 0.032;
const FAUX_ADVANCE: f64 = 0.03;

/// Text document with the CSS font mapped onto the engine's; tracking is in thousandths of an em.
/// A weight no face covers is synthesised as an under-stroke, which `layer` turns into the only coat of paint.
pub(super) fn document(text: &str, style: &ComputedStyle) -> (TextDocument, bool) {
    let mut doc = TextDocument::new(text);
    doc.font_family = engine_font_family(&style.font_family);
    doc.font_style = engine_font_style(style.font_weight, style.italic);
    doc.faux_italic = style.italic;
    doc.word_spacing = style.word_spacing;
    doc.font_size = style.font_size.max(0.01);
    doc.leading = Some(style.line_height.max(1.0));
    doc.fill_color = style.color;
    let mut emboldened = false;
    if let Some(bold) = embolden(style) {
        doc.font_size *= bold.scale;
        doc.apply_stroke = true;
        doc.stroke_over_fill = false;
        doc.stroke_width = 2.0 * bold.grow * style.font_size + DILATION_LOSS;
        emboldened = true;
    }
    set_tracking(&mut doc, text, style);
    (doc, emboldened)
}

/// Tracks the run to its CSS width; returns the offset of a left-aligned run.
fn set_tracking(doc: &mut TextDocument, text: &str, style: &ComputedStyle) -> f64 {
    let faux = if doc.faux_bold { doc.font_size * FAUX_ADVANCE } else { 0.0 };
    let fit = fit_run(text, style, doc.font_size / style.font_size.max(0.01), faux);
    doc.tracking = fit.tracking / doc.font_size * 1000.0;
    fit.shift
}

/// Point-text layer whose first baseline starts at stage `at`. Baselines snap to whole pixels, as browsers do;
/// a fractional origin would be resampled by the compositor.
pub(super) fn layer(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    name: &str,
    mut doc: TextDocument,
    at: [f64; 2],
    emboldened: bool,
) -> Layer {
    let uid = cx.project.alloc_uid();
    let mut l = Layer::new_text(uid, name, "", cx.doc.width, cx.doc.height, timeline(cx));
    let mut y = at[1];
    if emboldened {
        // The dilated stroke already covers the glyph: a second coat would double translucent colours.
        doc.stroke_color = doc.fill_color;
        doc.fill_color[3] = 0.0;
        y -= (doc.stroke_width - DILATION_LOSS) / 2.0;
    }
    l.text = Some(doc);
    l.transform.position.value = PropValue::Vec3([at[0].round(), y.round(), 0.0]);
    finish(&mut l, el);
    l
}

fn animator(l: &mut Layer, uid: &mut u64, name: &str, set: impl FnOnce(&mut TextAnimator, &mut u64)) {
    let mut a = TextAnimator::new(super::next(uid), name);
    *uid += 32;
    set(&mut a, uid);
    if let Some(doc) = &mut l.text {
        doc.animators.push(a);
    }
}

pub(super) fn paint(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
    let text_keys = keys(el, "text");
    let mut lines = el.lines.clone();
    let wrapped = !text_keys.is_empty()
        && lines.len() > 1
        && !matches!(style.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre);
    if !text_keys.is_empty() {
        // The rest text may be empty (typed in later) or wrapped; one layer carries every value.
        let first = lines.first().cloned().unwrap_or_else(|| HfTextLine {
            x: match style.text_align {
                TextAlignCss::Center => el.rect.x + el.rect.width / 2.0,
                TextAlignCss::Right => el.rect.x + el.rect.width,
                _ => el.rect.x,
            },
            baseline: el.rect.y + style.line_height / 2.0 + style.font_size * 0.36,
            ..HfTextLine::default()
        });
        lines = vec![first];
    }
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.text.trim().is_empty() && text_keys.is_empty() {
            continue;
        }
        let name = if i == 0 { format!("{}/text", el.id) } else { format!("{}/text{}", el.id, i + 1) };
        paint_line(cx, el, style, line, wrapped, &name, &mut out);
    }
    out
}

fn paint_line(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    style: &ComputedStyle,
    line: &HfTextLine,
    wrapped: bool,
    name: &str,
    out: &mut Vec<Layer>,
) {
    let (text_keys, size_keys) = (keys(el, "text"), keys(el, "fontSize"));
    let (mut doc, mut emboldened) = document(&line.text, style);
    if let Some(c) = style.raw.get("-webkit-text-fill-color").and_then(|c| parse_color(c)) {
        doc.fill_color = c;
    }
    let has_explicit_stroke = if let Some((width, color)) = style.text_stroke.filter(|s| s.0 > 0.0) {
        if emboldened {
            // The document has a single stroke; the engine's fixed faux bold stands in for the synthesis.
            let grow = (doc.stroke_width - DILATION_LOSS) / 2.0;
            doc.faux_bold = grow > 0.5 * FAUX_GROW * doc.font_size;
            emboldened = false;
            set_tracking(&mut doc, &line.text, style);
        }
        doc.apply_stroke = true;
        doc.stroke_width = width + DILATION_LOSS;
        doc.stroke_color = color;
        let stroke_first = style
            .raw
            .get("paint-order")
            .is_some_and(|v| v.trim().to_ascii_lowercase().starts_with("stroke"));
        doc.stroke_over_fill = !stroke_first;
        true
    } else {
        false
    };
    let width = if line.width > 0.0 { line.width } else { measure_text(&line.text, style) };
    // Content that changes size stays attached to the edge `text-align` pins.
    let mut at = [line.x, line.baseline];
    if wrapped {
        let pad_l = style.padding[3].resolve(el.rect.width) + style.border_width[3];
        let pad_r = style.padding[1].resolve(el.rect.width) + style.border_width[1];
        let content_w = (el.rect.width - pad_l - pad_r).max(1.0);
        let (ascent, _, _) = rattlefx_engine::text::global_font_library()
            .line_metrics(&doc.font_family, &doc.font_style, (doc.font_size as f32).clamp(1.0, 4096.0));
        doc.box_size = Some([content_w, el.rect.height.max(style.line_height)]);
        doc.align = match style.text_align {
            TextAlignCss::Center => TextAlign::Center,
            TextAlignCss::Right => TextAlign::Right,
            TextAlignCss::Justify => TextAlign::JustifyLeft,
            TextAlignCss::Left => TextAlign::Left,
        };
        at = [el.rect.x + pad_l, line.baseline - f64::from(ascent)];
    } else if !text_keys.is_empty() || !size_keys.is_empty() || !keys(el, "letterSpacing").is_empty() {
        match style.text_align {
            TextAlignCss::Center => {
                doc.align = TextAlign::Center;
                at[0] += width / 2.0;
            }
            TextAlignCss::Right => {
                doc.align = TextAlign::Right;
                at[0] += width;
            }
            _ => {}
        }
    }
    if !text_keys.is_empty() {
        apply_track(&mut doc.source_text, &text_keys, &|v| {
            let s = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            Some(PropValue::Text(transform_text(&s, style)))
        });
        // `text` wins over an un-keyed `source_text`, so a constant track must land there too.
        if let Some(s) = doc.source_text.value.as_str() {
            doc.text = s.to_string();
        }
    }
    let longest = text_keys
        .iter()
        .filter_map(|k| k.value.as_str())
        .max_by_key(|s| s.len())
        .map_or_else(|| line.text.clone(), |s| transform_text(s, style));
    let shift = set_tracking(&mut doc, &longest, style);
    match doc.align {
        TextAlign::Center => {}
        TextAlign::Right => at[0] -= shift,
        _ => at[0] += shift,
    }
    let gradient = style.background_clip_text.then(|| gradient_overlay(cx, el, style, &doc, at)).flatten();
    if gradient.is_some() {
        doc.fill_color = [1.0; 4];
    } else if style.background_clip_text && doc.fill_color[3] == 0.0 {
        doc.fill_color = style.background_color;
    }
    let visible = doc.fill_color[3] > 0.0 || has_explicit_stroke || !keys(el, "color").is_empty();
    if !visible && style.text_shadow.is_empty() {
        return;
    }
    let mut l = layer(cx, el, name, doc, at, emboldened);
    l.layer_styles.extend(gradient);
    let color_keys = keys(el, "color");
    let spacing = keys(el, "letterSpacing");
    uids(cx.project, |uid| {
        l.layer_styles.extend(style.text_shadow.iter().filter(|s| s.color[3] > 0.0).map(|s| shadow_to_layer_style(s, uid)));
        if !color_keys.is_empty() {
            animator(&mut l, uid, "Color", |a, uid| {
                let mut p = prop(uid, "Fill Color", PropValue::Color(style.color));
                apply_track(&mut p, &color_keys, &color_value);
                if emboldened {
                    a.stroke_color = Some(p);
                } else {
                    a.fill_color = Some(p);
                }
            });
        }
        if !spacing.is_empty() {
            animator(&mut l, uid, "Letter Spacing", |a, uid| {
                let mut p = scalar(uid, "Tracking", 0.0);
                apply_track(&mut p, &spacing, &|v| Some(PropValue::Scalar(number(v)? - style.letter_spacing)));
                a.tracking = Some(p);
            });
        }
    });
    if !size_keys.is_empty() {
        apply_track(&mut l.transform.scale, &size_keys, &|v: &Value| {
            let s = number(v)? / style.font_size.max(0.01) * 100.0;
            Some(PropValue::Vec3([s, s, 100.0]))
        });
    }
    let decorations = decorations(cx, el, style, line, width);
    out.push(l);
    if let Some(d) = decorations {
        out.push(d);
    }
}

fn decorations(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle, line: &HfTextLine, width: f64) -> Option<Layer> {
    let thick = (style.font_size / 14.0).max(1.0).round();
    let offsets: Vec<f64> = [("underline", 0.12), ("line-through", -0.3), ("overline", -0.95)]
        .iter()
        .filter(|(k, _)| style.text_decoration.contains(k))
        .map(|(_, em)| (line.baseline + em * style.font_size).round())
        .collect();
    if offsets.is_empty() {
        return None;
    }
    let color = style.text_decoration.split_whitespace().find_map(parse_color).unwrap_or(style.color);
    let color_keys = keys(el, "color");
    let items = uids(cx.project, |uid| {
        let mut items: Vec<_> = offsets.iter().map(|y| rect(uid, [line.x, *y, width, thick], 0.0)).collect();
        let mut f = fill(uid, color);
        if let rattlefx_engine::model::ShapeItem::Fill { color, .. } = &mut f
            && !color_keys.is_empty()
        {
            apply_track(color, &color_keys, &color_value);
        }
        items.push(f);
        vec![group(uid, "Decoration", items)]
    });
    Some(shape_layer(cx, el, &format!("{}/decoration", el.id), items, None))
}

/// `background-clip: text`. The style's gradient box is the rendered ink; CSS's is the element box, so scale and
/// offset map one onto the other.
fn gradient_overlay(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    style: &ComputedStyle,
    doc: &TextDocument,
    at: [f64; 2],
) -> Option<LayerStyle> {
    let image = style.background_layers.iter().map(|l| &l.image).find(|i| !matches!(i, BgImage::Url(_)))?;
    let r = &el.rect;
    let ink = ink_bounds(doc, el.start).unwrap_or([0.0, -style.font_size, r.width, 0.0]);
    let (iw, ih) = ((ink[2] - ink[0]).max(1.0), (ink[3] - ink[1]).max(1.0));
    let ink_centre = [at[0].round() + (ink[0] + ink[2]) / 2.0, at[1].round() + (ink[1] + ink[3]) / 2.0];
    let (kind, angle, scale, centre, stops) = match image {
        BgImage::Linear { angle_deg, corner, stops, repeating } => {
            let (dir, len) = boxes::gradient_line(*angle_deg, *corner, r.width, r.height);
            let stops = boxes::resolve_stops(stops, len, *repeating);
            let span = iw * dir[0].abs() + ih * dir[1].abs();
            let mid = [r.x + r.width / 2.0, r.y + r.height / 2.0];
            (GradientKind::Linear, (-dir[1]).atan2(dir[0]).to_degrees(), len / span.max(1.0), mid, (stops, len))
        }
        BgImage::Radial { center, stops, repeating, .. } => {
            let mid = [center[0].resolve(r.width), center[1].resolve(r.height)];
            let radius = boxes::radial_size(image, r.width, r.height)[0].max(1.0);
            let stops = boxes::resolve_stops(stops, radius, *repeating);
            let scale = radius / (0.5 * iw.hypot(ih));
            (GradientKind::Radial, 0.0, scale, [r.x + mid[0], r.y + mid[1]], (stops, radius))
        }
        BgImage::Conic { stops, .. } => {
            let stops = boxes::resolve_stops(stops, iw, false);
            (GradientKind::Linear, 0.0, 1.0, ink_centre, (stops, iw))
        }
        BgImage::Url(_) => return None,
    };
    let stops = boxes::engine_stops(&stops.0, 0.0, stops.1);
    Some(uids(cx.project, |uid| LayerStyle::GradientOverlay {
        enabled: true,
        blend_mode: BlendMode::Normal,
        opacity: scalar(uid, "Opacity", 100.0),
        kind,
        stops,
        angle: scalar(uid, "Angle", angle),
        scale: scalar(uid, "Scale", scale * 100.0),
        offset: vec2(uid, "Offset", [centre[0] - ink_centre[0], centre[1] - ink_centre[1]]),
        reverse: false,
        align_with_layer: true,
    }))
}

/// Pixel bounds of the rasterised text relative to its origin.
fn ink_bounds(doc: &TextDocument, time: f64) -> Option<[f64; 4]> {
    let mut opaque = doc.clone();
    opaque.fill_color = [1.0; 4];
    opaque.stroke_color = [1.0; 4];
    let (img, anchor) = render_text_layer_auto(&opaque, time);
    let w = (img.width as usize).max(1);
    let mut b: Option<[usize; 4]> = None;
    for (i, px) in img.data.as_chunks::<4>().0.iter().enumerate() {
        if px[3] > 0.01 {
            let (x, y) = (i % w, i / w);
            let c = b.get_or_insert([x, y, x + 1, y + 1]);
            *c = [c[0].min(x), c[1].min(y), c[2].max(x + 1), c[3].max(y + 1)];
        }
    }
    let [ax, ay] = anchor.map(f64::from);
    b.map(|[x0, y0, x1, y1]| [x0 as f64 - ax, y0 as f64 - ay, x1 as f64 - ax, y1 as f64 - ay])
}

#[cfg(test)]
mod tests {
    use crate::compiler::paint::tests::{near, px, render};
    use rattlefx_engine::model::ImageF32;

    /// Horizontal ink runs `(start, end)` on row `y`.
    fn runs(img: &ImageF32, y: i32, size: i32) -> Vec<(i32, i32)> {
        let mut out: Vec<(i32, i32)> = Vec::new();
        for x in (0..size).filter(|&x| px(img, x, y).iter().take(3).any(|c| *c > 128)) {
            match out.last_mut() {
                Some(r) if r.1 == x => r.1 = x + 1,
                _ => out.push((x, x + 1)),
            }
        }
        out
    }

    fn extent(img: &ImageF32, size: i32) -> Option<(i32, i32)> {
        let rows: Vec<_> = (0..size).flat_map(|y| runs(img, y, size)).collect();
        Some((rows.iter().map(|r| r.0).min()?, rows.iter().map(|r| r.1).max()?))
    }

    #[test]
    fn heavy_stems_match_inter_and_gaps_stay_open() {
        for (weight, stem) in [(700, 0.149), (800, 0.168), (900, 0.187)] {
            let html = format!(
                r#"<div style="position:absolute;left:20px;top:40px;font:{weight} 200px/200px Inter;letter-spacing:-6px;color:#fff">Il</div>"#
            );
            let r = runs(&render(300, "", &html, 0.0), 140, 300);
            assert_eq!(r.len(), 2, "{weight}: {r:?}");
            assert!((f64::from(r[0].1 - r[0].0) - stem * 200.0).abs() <= 2.0, "{weight}: {r:?}");
            assert!(r[1].0 - r[0].1 >= 8, "{weight}: {r:?}");
        }
    }

    #[test]
    fn translucent_heavy_text_is_one_coat() {
        let img = render(200, "", r#"<div style="position:absolute;left:20px;top:0;font:900 200px/200px Inter;color:rgba(255,0,0,.5)">I</div>"#, 0.0);
        let row: Vec<i32> = (0..200).map(|x| px(&img, x, 100)[0].max(0) * px(&img, x, 100)[3] / 255).collect();
        let peak = row.iter().copied().max().unwrap_or(0);
        assert!((100..160).contains(&peak), "{peak}");
    }

    #[test]
    fn shadow_is_offset() {
        let img = render(200, "", r#"<div style="position:absolute;left:20px;top:0;font:600 200px/200px Inter;color:#f00;text-shadow:50px 0 0 #00f">I</div>"#, 0.0);
        let find = |c: usize| (0..200).find(|&x| px(&img, x, 100)[c] > 128 && px(&img, x, 100)[3] > 128);
        let (red, blue) = (find(0), find(2));
        assert!(red.zip(blue).is_some_and(|(r, b)| (b - r - 50).abs() <= 1), "{red:?} {blue:?}");
    }

    #[test]
    fn gradient_text_spans_the_box() {
        for weight in [500, 800] {
            let html = format!(
                r#"<div style="position:absolute;left:0;top:0;width:300px;font:{weight} 100px/100px Inter;color:transparent;background:linear-gradient(90deg,#f00,#00f);-webkit-background-clip:text;background-clip:text">HHHH</div>"#
            );
            let img = render(300, "", &html, 0.0);
            let r = runs(&img, 30, 300);
            let (first, last) = (r[0], r[r.len() - 1]);
            for x in [first.0 + 4, last.1 - 5] {
                let blue = (f64::from(x) / 300.0 * 255.0) as i32;
                assert!(near(px(&img, x, 30), [255 - blue, 0, blue, 255], 12), "{weight} {x}: {:?}", px(&img, x, 30));
            }
        }
    }

    #[test]
    fn counter_stays_centred() {
        let html = r#"<div id="n" style="position:absolute;left:50px;top:50px;width:200px;text-align:center;font:800 60px/60px Inter;color:#fff">0</div>
<script>const tl=gsap.timeline({paused:true});const o={v:0};tl.to(o,{v:8888,duration:2,ease:"none",onUpdate(){document.getElementById("n").textContent=Math.round(o.v)}});window.__timelines={t:tl};</script>"#;
        for t in [0.0, 1.0, 3.0] {
            let (a, b) = extent(&render(300, "", html, t), 300).unwrap_or_default();
            assert!(((a + b) / 2 - 150).abs() <= 3, "{t}: {a} {b}");
        }
    }

    #[test]
    fn sheet_of_text_features() {
        let html = r##"<style>p{position:absolute;margin:0;left:20px;font:800 44px/50px Inter;color:#fff}</style>
<p style="top:10px;font-style:italic">Italic HIl</p><p style="top:70px;text-decoration:underline">Under</p>
<p style="top:70px;left:300px;text-decoration:line-through">Strike</p><p style="top:130px;-webkit-text-stroke:2px #f00">Stroke</p>
<p style="top:130px;left:300px;color:transparent;-webkit-text-stroke:2px #0f0">Outline</p>
<p style="top:190px;text-transform:uppercase;letter-spacing:-3px">upper tight</p>
<p style="top:250px;width:300px">Wraps over two lines</p><p style="top:370px;font-family:Georgia,serif">Serif</p>
<p style="top:370px;left:300px;font-family:Menlo,monospace">Mono 700</p>
<p id="c" style="top:430px">Colour</p><p id="s" style="top:430px;left:300px">Spacing</p>
<script>const tl=gsap.timeline({paused:true});tl.to("#c",{color:"#ff0000",duration:1},0).to("#s",{letterSpacing:"8px",duration:1},0);window.__timelines={t:tl};</script>"##;
        let img = render(600, "", html, 2.0);
        if let Ok(dir) = std::env::var("SHOWCASE_OUT") {
            let mut ppm = b"P6 600 600 255\n".to_vec();
            ppm.extend((0..600).flat_map(|y| (0..600).map(move |x| (x, y))).flat_map(|(x, y)| {
                let p = px(&img, x, y);
                [p[0], p[1], p[2]].map(|v| (v * p[3] / 255).clamp(0, 255) as u8)
            }));
            std::fs::write(format!("{dir}/sheet.ppm"), ppm).expect("writes");
        }
        let any = |x0: i32, y0: i32, f: &dyn Fn([i32; 4]) -> bool| {
            (y0..y0 + 55).any(|y| (x0..x0 + 270).any(|x| px(&img, x, y)[3] > 200 && f(px(&img, x, y))))
        };
        let red = |p: [i32; 4]| near(p, [255, 0, 0, 255], 10);
        let white = |p: [i32; 4]| near(p, [255, 255, 255, 255], 10);
        assert!(any(20, 130, &red) && any(20, 130, &white), "stroke keeps its fill");
        assert!(any(300, 130, &|p| near(p, [0, 255, 0, 255], 10)) && !any(300, 130, &white), "outline is hollow");
        assert!(any(20, 430, &red) && !any(20, 430, &white), "colour track reaches heavy text");
    }

    #[test]
    fn paint_order_stroke_fill_keeps_distinct_stroke_and_fill() {
        let html = r##"<div style="position:absolute;left:20px;top:40px;font:700 64px/1 Inter;color:#fff27a;-webkit-text-stroke:8px #17150f;paint-order:stroke fill">Hi</div>"##;
        let img = render(240, "", html, 0.0);
        let mut has_yellow = false;
        let mut has_dark_stroke = false;
        for y in 20..140 {
            for x in 10..200 {
                let p = px(&img, x, y);
                if p[3] > 200 {
                    if p[0] > 230 && p[1] > 220 && p[2] < 150 {
                        has_yellow = true;
                    }
                    if p[0] < 50 && p[1] < 50 && p[2] < 50 {
                        has_dark_stroke = true;
                    }
                }
            }
        }
        assert!(has_yellow, "paint-order: stroke fill must keep fill colour");
        assert!(has_dark_stroke, "paint-order: stroke fill must paint dark outline underneath");
    }

    #[test]
    fn css_primitives_outline_mask_stacking_nowrap_and_fit() {
        // 1. outline renders outside overflow:hidden box
        let html_outline = r##"<div style="position:absolute;left:40px;top:40px;width:60px;height:60px;background:#00f;overflow:hidden;outline:8px solid #f00"></div>"##;
        let img = render(160, "", html_outline, 0.0);
        assert!(near(px(&img, 70, 70), [0, 0, 255, 255], 10), "box fill");
        assert!(near(px(&img, 36, 70), [255, 0, 0, 255], 10), "outline outside left edge");

        // 2. mask-image linear-gradient fades alpha top -> bottom
        let html_mask = r##"<div style="position:absolute;left:0;top:0;width:120px;height:120px;background:#fff;mask-image:linear-gradient(to bottom, #000 0%, transparent 100%)"></div>"##;
        let img = render(120, "", html_mask, 0.0);
        assert!(px(&img, 60, 10)[0] > 200, "top of masked box stays bright: {:?}", px(&img, 60, 10));
        assert!(px(&img, 60, 110)[0] < 40, "bottom of masked box fades out: {:?}", px(&img, 60, 110));

        // 3. static transparent wrapper paints its positioned child above earlier absolute sibling
        let html_stack = r##"<div style="position:absolute;left:0;top:0;width:120px;height:120px;background:#00f"></div><div style="opacity:1"><div style="position:absolute;left:20px;top:20px;width:80px;height:80px;background:#f00"></div></div>"##;
        let img = render(120, "", html_stack, 0.0);
        assert!(near(px(&img, 60, 60), [255, 0, 0, 255], 10), "later wrapper child must paint over earlier absolute box");

        // 4. white-space: nowrap keeps inline-block spans on a single line
        let html_nowrap = r##"<div style="position:absolute;left:10px;top:20px;white-space:nowrap;font:700 24px/28px Inter;color:#fff"><span style="display:inline-block">one</span> <span style="display:inline-block">two</span> <span style="display:inline-block">three</span></div>"##;
        let doc = crate::parser::document::parse_document(html_nowrap, None).expect("parses");
        let lines: Vec<_> = doc.elements.iter().flat_map(|e| e.lines.iter()).collect();
        let ys: Vec<i32> = lines.iter().map(|l| l.baseline.round() as i32).collect();
        assert!(!ys.is_empty() && ys.iter().all(|&y| (y - ys[0]).abs() <= 2), "inline-block nowrap lines must share baseline: {ys:?}");

        // 5. data-fit scales wide text down to <= max width
        let html_fit = r##"<div id="stage" style="position:relative;width:400px;height:200px"><div style="position:absolute;left:10px;top:20px;white-space:nowrap;font:700 60px/1 Inter;color:#fff"><div data-fit="120" data-align="left">SUPERWIDEHEADLINE</div></div></div>"##;
        let doc = crate::parser::document::parse_document(html_fit, None).expect("parses");
        let fit_el = doc.elements.iter().find(|e| e.lines.iter().any(|l| l.text.contains("SUPERWIDE"))).expect("fit el");
        assert!(fit_el.rect.width <= 125.0, "data-fit must shrink box width <= 120px, got {}", fit_el.rect.width);
    }
}
