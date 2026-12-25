//! Paints one element's own content (not its children) as engine layers in untransformed stage coordinates.
use std::path::Path;

use rattlefx_engine::model::{
    BlendMode, FillRule, Layer, Project, PropValue, Property, ShapeItem, ShapeTransform,
};
use serde_json::Value;

use crate::api::{CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfElement, HfElementKind, HfKeyframeSpec};
use crate::css::ComputedStyle;
use crate::css::color::parse_color;

#[path = "paint_box.rs"]
mod boxes;
#[path = "paint_media.rs"]
mod media;
#[path = "paint_svg.rs"]
mod svg;
#[path = "paint_text.rs"]
mod text;

pub struct PaintCx<'a> {
    pub doc: &'a CompositionDocument,
    pub project: &'a mut Project,
    pub base_dir: Option<&'a Path>,
    pub diagnostics: &'a mut Vec<HfDiagnostic>,
    pub svg_scale: f64,
    pub media_cache: Option<&'a crate::frame_stream::MediaCache>,
}

/// Layers bottom-to-top. Contract:
/// - Each layer, with no parent and no further transform, shows the element exactly where CSS puts it on a
///   `doc.width x doc.height` stage, ignoring the element's own `transform` / `opacity` / `filter` /
///   `clip-path` / blend mode / VFX / masks / layer styles, all of which the caller applies.
/// - Handled here: background colour / gradients / images, border, radius, `box-shadow`, text (with shadow, stroke,
///   gradient text), `<svg>`, `<img>`, `<video>` fallback, `<audio>`, Lottie / AEP; including keyframes of
///   `width`, `height`, `borderRadius`, `backgroundColor`, `borderColor`, `boxShadow`, `color`, `fontSize`,
///   `letterSpacing`, `text`, `fill`, `stroke`, `strokeDashoffset`, `attr:*`, `volume`, and keyframes of the svg-internal child
///   elements (`parent == el.id`, matched through `SvgNode::key`).
/// - `in_point`/`out_point` are `el.start .. el.start + el.duration`; key times are absolute composition seconds.
/// - Layer names start with `el.id` (`"card"`, `"card/text"`, ...). Uids come from `Project::alloc_uid`.
pub(crate) fn paint_gradient_mask(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle, img: &crate::css::BgImage) -> Option<Layer> {
    boxes::paint_gradient_mask_layer(cx, el, style, img)
}

pub fn paint_element(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
    let mut out = Vec::new();
    if el.kind != HfElementKind::Audio {
        out.extend(boxes::paint(cx, el, style));
    }
    match el.kind {
        HfElementKind::Svg => out.extend(svg::paint(cx, el, style)),
        _ => out.extend(media::paint(cx, el, style)),
    }
    if !style.background_clip_text || !el.lines.is_empty() || !keys(el, "text").is_empty() {
        out.extend(text::paint(cx, el, style));
    }
    out
}

fn warn(cx: &mut PaintCx<'_>, el: &HfElement, code: &str, message: impl Into<String>) {
    cx.diagnostics.push(HfDiagnostic {
        severity: DiagnosticSeverity::Warning,
        code: code.into(),
        message: message.into(),
        element_id: Some(el.id.clone()),
        attribute: None,
        span: Some(el.html_span),
    });
}

fn next(uid: &mut u64) -> u64 {
    *uid += 1;
    *uid
}

/// Runs `f` with a uid counter backed by the project's allocator.
fn uids<T>(p: &mut Project, f: impl FnOnce(&mut u64) -> T) -> T {
    let mut uid = p.alloc_uid();
    let r = f(&mut uid);
    p.next_uid = p.next_uid.max(uid + 1);
    r
}

fn prop(uid: &mut u64, name: &str, value: PropValue) -> Property {
    Property::new(next(uid), name, name, value)
}

fn scalar(uid: &mut u64, name: &str, v: f64) -> Property {
    prop(uid, name, PropValue::Scalar(v))
}

fn vec2(uid: &mut u64, name: &str, v: [f64; 2]) -> Property {
    prop(uid, name, PropValue::Vec2(v))
}

/// Track of one canonical property, sorted by time.
fn keys(el: &HfElement, property: &str) -> Vec<HfKeyframeSpec> {
    el.keyframes.iter().filter(|k| k.property == property).cloned().collect()
}

/// Number, or numeric string with an optional unit.
fn number(v: &Value) -> Option<f64> {
    let n = v.as_f64().or_else(|| {
        v.as_str()?.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').parse().ok()
    })?;
    n.is_finite().then_some(n)
}

fn color_value(v: &Value) -> Option<PropValue> {
    parse_color(v.as_str()?).map(PropValue::Color)
}

/// Every layer spans the whole composition so that source time equals composition time.
fn timeline(cx: &PaintCx<'_>) -> f64 {
    cx.doc.duration.max(1.0 / 240.0)
}

/// Trims a layer to the element's clip.
fn finish(l: &mut Layer, el: &HfElement) {
    l.in_point = el.start.max(0.0);
    l.out_point = (el.start + el.duration).max(l.in_point);
}

/// `[x, y, width, height]` with a uniform corner radius.
fn rect(uid: &mut u64, r: [f64; 4], radius: f64) -> ShapeItem {
    ShapeItem::Rect {
        uid: next(uid),
        name: "Rect".into(),
        enabled: true,
        size: vec2(uid, "Size", [r[2], r[3]]),
        position: vec2(uid, "Position", [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]),
        roundness: scalar(uid, "Roundness", radius),
        reversed: false,
    }
}

fn fill(uid: &mut u64, color: [f64; 4]) -> ShapeItem {
    ShapeItem::Fill {
        uid: next(uid),
        name: "Fill".into(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        color: prop(uid, "Color", PropValue::Color(color)),
        opacity: scalar(uid, "Opacity", 100.0),
        fill_rule: FillRule::NonZero,
    }
}

/// Paints inside a group cover only the group's own paths; earlier siblings end up on top.
fn group(uid: &mut u64, name: &str, items: Vec<ShapeItem>) -> ShapeItem {
    ShapeItem::Group {
        uid: next(uid),
        name: name.into(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items,
        transform: ShapeTransform::default(),
    }
}

/// Shape layer for items in stage coordinates. The engine rasterises a composition-sized canvas centred on the
/// layer origin, so the origin is put at the centre of `bounds` (default: the element box) and geometry larger
/// than the canvas is stored reduced and scaled back up by the layer.
fn shape_layer(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    name: &str,
    items: Vec<ShapeItem>,
    bounds: Option<[f64; 4]>,
) -> Layer {
    let [x, y, w, h] = bounds.unwrap_or([el.rect.x, el.rect.y, el.rect.width, el.rect.height]);
    let (cw, ch) = (f64::from(cx.doc.width.max(1)), f64::from(cx.doc.height.max(1)));
    // Whole-pixel canvas placement keeps edges crisp.
    let snap = |c: f64, size: f64| (c - (size / 2.0).fract()).round() + (size / 2.0).fract();
    let centre = [snap(x + w / 2.0, cw), snap(y + h / 2.0, ch)];
    let reduce = (w / cw).max(h / ch);
    let k = if reduce > 1.001 { 1.0 / reduce } else { 1.0 };
    let uid = cx.project.alloc_uid();
    let mut l = Layer::new_shape(uid, name, cx.doc.width, cx.doc.height, timeline(cx));
    let mut root = uids(cx.project, |uid| group(uid, name, items));
    if let ShapeItem::Group { transform, .. } = &mut root {
        transform.position.value = PropValue::Vec2([-centre[0] * k, -centre[1] * k]);
        transform.scale.value = PropValue::Vec2([k * 100.0, k * 100.0]);
    }
    l.shapes = vec![root];
    l.transform.position.value = PropValue::Vec3([centre[0], centre[1], 0.0]);
    l.transform.scale.value = PropValue::Vec3([100.0 / k, 100.0 / k, 100.0]);
    finish(&mut l, el);
    l
}

#[cfg(test)]
pub(super) mod tests {
    use rattlefx_engine::compositor::RenderOptions;
    use rattlefx_engine::model::ImageF32;
    use rattlefx_engine::session::StudioSession;

    /// Renders `<body>` HTML through the whole pipeline; colours are read back sRGB-encoded in `0..=255`.
    pub(crate) fn render(size: u32, css: &str, body: &str, time: f64) -> ImageF32 {
        let html = format!(
            r#"<html><head><style>body{{margin:0}}{css}</style></head><body><div data-composition-id="t" data-width="{size}" data-height="{size}" data-duration="4" style="position:relative;width:{size}px;height:{size}px">{body}</div></body></html>"#
        );
        let (_, project) = crate::api::compile_html_to_project(&html, None).expect("compiles");
        let mut s = StudioSession::new();
        s.project = project;
        let id = s.active_comp().expect("comp").id;
        s.render_frame_at(id, time, &RenderOptions::default()).expect("renders").color
    }

    pub(crate) fn px(img: &ImageF32, x: i32, y: i32) -> [i32; 4] {
        img.get_pixel(x, y).map(|v| (v * 255.0).round() as i32)
    }

    pub(crate) fn near(a: [i32; 4], b: [i32; 4], tol: i32) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tol)
    }

    #[test]
    fn text_sits_on_its_line() {
        let img = render(200, "", r#"<div style="position:absolute;left:20px;top:60px;font:600 40px/40px Inter;color:#f00">HHH</div>"#, 0.0);
        let red: Vec<(i32, i32)> =
            (0..200).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&(x, y)| px(&img, x, y)[0] > 128).collect();
        let (x0, y0, y1) = (red.iter().map(|p| p.0).min(), red.iter().map(|p| p.1).min(), red.iter().map(|p| p.1).max());
        assert!(x0.is_some_and(|x| (20..27).contains(&x)), "{x0:?}");
        assert!(y0.is_some_and(|y| (62..70).contains(&y)) && y1.is_some_and(|y| (90..97).contains(&y)), "{y0:?} {y1:?}");
    }
}
