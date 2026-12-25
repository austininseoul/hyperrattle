//! Inline `<svg>` scenes: shapes as one layer of nested groups, `<text>` as text layers above it.
use std::collections::{BTreeMap, HashMap};

use rattlefx_engine::model::{BezierPath, Layer, PropValue, Property, ShapeItem, TextAlign, TextAnimator};
use serde_json::Value;

use super::{PaintCx, color_value, finish, keys, number, prop, scalar, shape_layer, text, timeline, uids, warn};
use crate::anim::{apply_combined, apply_track};
use crate::api::{HfElement, HfKeyframeSpec};
use crate::css::ComputedStyle;
use crate::css::cascade::{cascade, collect_stylesheets};
use crate::css::text::measure_text;
use crate::dom::Dom;
use crate::media::svg::{
    Affine, SvgNode, SvgText, affine_decompose, apply, attr_property_mut, ellipse_path, group, mul, numbers, parse_svg,
    path_to_beziers,
};

const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const TRANSFORMS: [&str; 8] = ["x", "y", "xPercent", "yPercent", "scaleX", "scaleY", "rotation", "skewX"];

type Track = Vec<HfKeyframeSpec>;
type Inner<'a> = HashMap<&'a str, &'a HfElement>;

fn has_animated_svg_descendants(doc: &crate::api::CompositionDocument, root_id: &str) -> bool {
    let mut stack = vec![root_id];
    let mut visited = 0usize;
    while let Some(pid) = stack.pop() {
        visited += 1;
        if visited > 512 {
            break;
        }
        for e in &doc.elements {
            if e.parent.as_deref() == Some(pid) {
                if !e.keyframes.is_empty() || !e.expressions.is_empty() {
                    return true;
                }
                stack.push(e.id.as_str());
            }
        }
    }
    false
}

pub(super) fn paint(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
    let Some(markup) = &el.svg_markup else { return Vec::new() };
    let markup = styled_markup(cx, el, markup).unwrap_or_else(|| markup.clone());
    if !has_animated_svg_descendants(cx.doc, &el.id) {
        let overflow_visible = style
            .raw
            .get("overflow")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("visible"));
        let scale = cx.svg_scale.max(1.5);
        if let Ok((img, offset)) = crate::media::resvg_render::rasterize_svg_resvg(
            &markup,
            el.rect.width,
            el.rect.height,
            scale,
            overflow_visible,
            style.color,
        ) {
            let (pw, ph) = (img.width, img.height);
            let foot_id = cx.project.alloc_uid();
            let mut item = rattlefx_engine::model::FootageItem::new(
                foot_id,
                format!("{}/svg", el.id),
                std::path::PathBuf::new(),
                rattlefx_engine::model::FootageKind::Still,
            );
            item.width = pw;
            item.height = ph;
            item.cached_image = Some(img);
            cx.project.add_item(rattlefx_engine::model::ProjectItem::Footage(item));
            let layer_uid = cx.project.alloc_uid();
            let mut l = Layer::new_footage(layer_uid, format!("{}/svg", el.id), foot_id, pw, ph, timeline(cx));
            l.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);
            l.transform.position.value = PropValue::Vec3([el.rect.x + offset[0], el.rect.y + offset[1], 0.0]);
            let inv_pct = 100.0 / scale;
            l.transform.scale.value = PropValue::Vec3([inv_pct, inv_pct, 100.0]);
            finish(&mut l, el);
            return vec![l];
        }
    }
    let parsed = uids(cx.project, |uid| parse_svg(&markup, el.rect.width, el.rect.height, style.color, uid));
    let scene = match parsed {
        Ok(s) => s,
        Err(e) => {
            warn(cx, el, "svg-invalid", e);
            return Vec::new();
        }
    };
    for w in &scene.warnings {
        warn(cx, el, "svg-unsupported", w.clone());
    }
    let doc = cx.doc;
    let inner: Inner<'_> = doc.elements.iter().filter(|e| e.id != el.id).map(|e| (e.id.as_str(), e)).collect();
    let place = mul([1.0, 0.0, 0.0, 1.0, el.rect.x, el.rect.y], scene.root_transform);
    let items = uids(cx.project, |uid| {
        let root = shapes(&scene.root, &inner, uid)?;
        Some(vec![group(uid, "viewBox", &place, 1.0, vec![root])])
    });
    let mut out = Vec::new();
    if let Some(items) = items {
        out.push(shape_layer(cx, el, &format!("{}/svg", el.id), items, None));
    }
    let mut texts = Texts { cx, el, inner: &inner, out };
    texts.walk(&scene.root, None, place, &[]);
    texts.out
}

/// The markup with each node's cascaded presentation properties written inline, since its selectors may depend on
/// ancestors outside the svg.
fn styled_markup(cx: &PaintCx<'_>, el: &HfElement, markup: &str) -> Option<String> {
    const INHERITED: [&str; 17] = [
        "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray",
        "stroke-dashoffset", "fill-opacity", "stroke-opacity", "fill-rule", "letter-spacing", "text-anchor",
        "dominant-baseline", "visibility", "color", "font-style",
    ];
    const OWN: [&str; 18] = [
        "opacity", "transform", "transform-origin", "transform-box", "display", "stop-color", "stop-opacity", "d", "r",
        "cx", "cy", "rx", "ry", "x", "y", "clip-path", "filter", "mask",
    ];
    let mut dom = Dom::parse(&cx.doc.raw_html);
    let viewport = (f64::from(cx.doc.width), f64::from(cx.doc.height));
    let sheets = collect_stylesheets(&dom, viewport);
    let found = dom.find_by_key(&el.id).filter(|&n| dom.tag(n) == "svg");
    let host = found
        .and_then(|n| dom.parent(n))
        .or_else(|| el.parent.as_deref().and_then(|p| dom.find_by_key(p)))
        .or_else(|| dom.body())?;
    if let Some(n) = found {
        dom.detach(n);
    }
    let svg = dom.append_fragment(host, markup).into_iter().find(|&n| dom.tag(n) == "svg")?;
    let vars: BTreeMap<String, String> = cx
        .doc
        .frame_tokens
        .iter()
        .chain(&cx.doc.variables)
        .map(|(k, v)| (if k.starts_with("--") { k.clone() } else { format!("--{k}") }, v.clone()))
        .collect();
    let styles = cascade(&dom, &sheets, &vars, viewport);
    let nodes: Vec<usize> = std::iter::once(svg).chain(dom.descendants(svg)).filter(|&n| dom.is_element(n)).collect();
    let mut inline = Vec::new();
    for n in nodes {
        let Some(s) = styles.get(n) else { continue };
        let above = dom.parent(n).filter(|_| n != svg).and_then(|p| styles.get(p));
        let mut css = String::new();
        let mut put = |k: &str, v: &str| css.extend([k, ":", v, ";"]);
        for k in INHERITED {
            if let Some(v) = s.raw.get(k)
                && above.is_none_or(|a| a.raw.get(k) != Some(v))
                && !(n == svg && dom.has_attr(n, k))
            {
                put(k, v);
            }
        }
        for k in OWN {
            if let Some(v) = s.raw.get(k) {
                put(k, v);
            }
        }
        let fonts = [
            ("font-size", format!("{}px", s.font_size), above.map(|a| format!("{}px", a.font_size))),
            ("font-family", s.font_family.clone(), above.map(|a| a.font_family.clone())),
            ("font-weight", s.font_weight.to_string(), above.map(|a| a.font_weight.to_string())),
        ];
        for (k, v, up) in fonts {
            if !v.is_empty() && up.as_ref() != Some(&v) && !(n == svg && dom.has_attr(n, k)) {
                put(k, &v);
            }
        }
        inline.push((n, css));
    }
    for (n, css) in inline {
        dom.set_attr(n, "style", &css);
    }
    Some(dom.outer_html(svg))
}

fn animated<'a>(node: &SvgNode, inner: &Inner<'a>) -> Option<&'a HfElement> {
    inner.get(node.key.as_str()).copied().filter(|e| !node.key.is_empty() && !e.keyframes.is_empty())
}

fn union(a: Option<[f64; 4]>, b: [f64; 4]) -> [f64; 4] {
    a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// `getBBox`: own geometry and children in this node's user space.
fn bbox(node: &SvgNode) -> Option<[f64; 4]> {
    let mut b = node.bounds;
    if let Some(t) = &node.text {
        let w = measure_text(&t.text, &text_style(t));
        let x = t.x - w * anchor_factor(t);
        let y = t.y + baseline_shift(t);
        b = Some(union(b, [x, y - 0.95 * t.font_size, x + w, y + 0.25 * t.font_size]));
    }
    for c in &node.children {
        if let Some([x0, y0, x1, y1]) = bbox(c) {
            for p in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
                let [x, y] = apply(c.transform, p);
                b = Some(union(b, [x, y, x, y]));
            }
        }
    }
    b
}

struct Motion {
    origin: [f64; 2],
    size: [f64; 2],
    base: (f64, f64, f64, f64, f64, f64),
    /// Where the authored matrix puts the origin, less its own translation.
    pivot: [f64; 2],
}

impl Motion {
    fn new(node: &SvgNode, e: &HfElement) -> Self {
        let b = bbox(node).unwrap_or([0.0; 4]);
        let size = [b[2] - b[0], b[3] - b[1]];
        let css = &e.style.css_raw;
        let words: Vec<&str> = css.get("transform-origin").map_or("", |s| s.trim()).split_whitespace().collect();
        // Unitless pairs come from GSAP's `svgOrigin`, in user space; CSS animations without `fill-box` likewise.
        let view = css.keys().any(|k| k.starts_with("animation")) && css.get("transform-box").is_none_or(|v| v != "fill-box");
        let unitless = !words.is_empty() && words.iter().all(|w| w.parse::<f64>().is_ok_and(|v| v != 0.0));
        let from = if view || unitless { [0.0; 2] } else { [b[0], b[1]] };
        let origin = std::array::from_fn(|i| {
            let word = words.get(i).copied().unwrap_or(if words.is_empty() { "0" } else { "center" });
            from[i]
                + match word {
                    "left" | "top" => 0.0,
                    "center" => size[i] / 2.0,
                    "right" | "bottom" => size[i],
                    w => match w.strip_suffix('%') {
                        Some(p) => p.parse::<f64>().unwrap_or(0.0) / 100.0 * size[i],
                        None => w.trim_end_matches("px").parse().unwrap_or(0.0),
                    },
                }
        });
        let m = node.local;
        Self { origin, size, base: affine_decompose(&m), pivot: apply([m[0], m[1], m[2], m[3], 0.0, 0.0], origin) }
    }

    /// Writes position, scale (percent), rotation and skew; `vector` appends the given third component if needed.
    fn apply(
        &self,
        e: &HfElement,
        [position, scale, rotation]: [&mut Property; 3],
        skew: Option<&mut Property>,
        vector: &dyn Fn([f64; 2], f64) -> PropValue,
    ) {
        let (tx, ty, rot, sx, sy, sk) = self.base;
        let t = TRANSFORMS.map(|k| keys(e, k));
        let [x, y, xp, yp, kx, ky, r, k] = &t;
        let (o, size) = (self.pivot, self.size);
        apply_combined(position, &[(x, tx), (y, ty), (xp, 0.0), (yp, 0.0)], &|v| {
            vector([o[0] + at(v, 0) + at(v, 2) * size[0] / 100.0, o[1] + at(v, 1) + at(v, 3) * size[1] / 100.0], 0.0)
        });
        apply_combined(scale, &[(kx, sx), (ky, sy)], &|v| vector([at(v, 0) * 100.0, at(v, 1) * 100.0], 100.0));
        apply_combined(rotation, &[(r, rot)], &|v| PropValue::Scalar(at(v, 0)));
        if let Some(p) = skew {
            apply_combined(p, &[(k, sk)], &|v| PropValue::Scalar(at(v, 0)));
        }
    }
}

fn at(v: &[f64], i: usize) -> f64 {
    v.get(i).copied().unwrap_or(0.0)
}

fn moves(e: &HfElement) -> bool {
    e.keyframes.iter().any(|k| TRANSFORMS.contains(&k.property.as_str()))
}

/// Opacity and visibility tracks with their static values.
fn fades(node: &SvgNode, e: Option<&HfElement>) -> Vec<(Track, f64)> {
    let Some(e) = e else { return vec![(Vec::new(), node.opacity)] };
    let visible = keys(e, "visible");
    let rest = if node.opacity == 0.0 && !visible.is_empty() { 1.0 } else { node.opacity };
    vec![(keys(e, "opacity"), rest), (visible, 1.0)]
}

fn apply_fades(p: &mut Property, fades: &[(Track, f64)]) {
    let refs: Vec<(&[HfKeyframeSpec], f64)> = fades.iter().map(|(k, v)| (k.as_slice(), *v)).collect();
    apply_combined(p, &refs, &|v| PropValue::Scalar(v.iter().product::<f64>().clamp(0.0, 1.0) * 100.0));
}

fn shapes(node: &SvgNode, inner: &Inner<'_>, uid: &mut u64) -> Option<ShapeItem> {
    let e = animated(node, inner);
    let mut items = node.items.clone();
    if let Some(e) = e {
        attributes(&mut items, node, e, uid);
    }
    // The engine draws a list's own paints above its groups and earlier groups above later ones.
    items.extend(node.children.iter().rev().filter_map(|c| shapes(c, inner, uid)));
    if items.is_empty() {
        return None;
    }
    let mut g = group(uid, if node.key.is_empty() { &node.tag } else { &node.key }, &node.transform, node.opacity, items);
    if let (Some(e), ShapeItem::Group { transform: t, .. }) = (e, &mut g) {
        if moves(e) {
            let m = Motion::new(node, e);
            t.anchor_point.value = PropValue::Vec2(m.origin);
            let slots = [&mut t.position, &mut t.scale, &mut t.rotation];
            m.apply(e, slots, Some(&mut t.skew), &|v, _| PropValue::Vec2(v));
        }
        apply_fades(&mut t.opacity, &fades(node, Some(e)));
    }
    Some(g)
}

/// Keys of an SVG attribute, animated either through `attr:` or as a CSS property.
fn attr_keys(e: &HfElement, name: &str) -> Track {
    let own = keys(e, &format!("attr:{name}"));
    if !own.is_empty() || matches!(name, "x" | "y") {
        return own;
    }
    crate::anim::canonical_property(name).first().map_or_else(Vec::new, |p| keys(e, p))
}

fn pair(p: &Property) -> [f64; 2] {
    match p.value {
        PropValue::Vec2(v) => v,
        _ => [0.0; 2],
    }
}

fn dash_list(v: &Value) -> Vec<f64> {
    let mut n = v.as_f64().map_or_else(|| numbers(v.as_str().unwrap_or("")), |n| vec![n]);
    if n.len() % 2 == 1 {
        n.extend_from_within(..);
    }
    n
}

fn attributes(items: &mut [ShapeItem], node: &SvgNode, e: &HfElement, uid: &mut u64) {
    let k = |name: &str| attr_keys(e, name);
    for name in ["fill", "stroke"] {
        let track = k(name);
        if let Some(p) = attr_property_mut(items, &node.tag, name).filter(|_| !track.is_empty()) {
            apply_track(p, &track, &color_value);
        }
    }
    for (name, factor) in
        [("fill-opacity", 100.0), ("stroke-opacity", 100.0), ("stroke-width", 1.0), ("stroke-dashoffset", node.dash_scale)]
    {
        let track = k(name);
        if let Some(p) = attr_property_mut(items, &node.tag, name).filter(|_| !track.is_empty()) {
            apply_track(p, &track, &|v| Some(PropValue::Scalar(number(v)? * factor)));
        }
    }
    let dash = k("stroke-dasharray");
    let count = dash.iter().map(|d| dash_list(&d.value).len()).max().unwrap_or(0).min(64);
    let mut path_index = 0;
    for item in items.iter_mut() {
        match item {
            ShapeItem::Stroke { dashes, .. } | ShapeItem::GradientStroke { dashes, .. } if count > 0 => {
                *dashes = (0..count)
                    .map(|i| {
                        let mut p = scalar(uid, "Dash", 0.06);
                        apply_track(&mut p, &dash, &|v| {
                            let n = dash_list(v);
                            Some(PropValue::Scalar((at(&n, i % n.len().max(1)) * node.dash_scale).max(0.06)))
                        });
                        p
                    })
                    .collect();
            }
            ShapeItem::Rect { size, position, roundness, .. } => {
                let (s, c) = (pair(size), pair(position));
                let (x, y, w, h) = (k("x"), k("y"), k("width"), k("height"));
                let (x0, y0) = (c[0] - s[0] / 2.0, c[1] - s[1] / 2.0);
                apply_combined(size, &[(&w, s[0]), (&h, s[1])], &|v| PropValue::Vec2([at(v, 0).max(0.0), at(v, 1).max(0.0)]));
                apply_combined(position, &[(&x, x0), (&y, y0), (&w, s[0]), (&h, s[1])], &|v| {
                    PropValue::Vec2([at(v, 0) + at(v, 2).max(0.0) / 2.0, at(v, 1) + at(v, 3).max(0.0) / 2.0])
                });
                let rx = k("rx");
                if !rx.is_empty() {
                    apply_track(roundness, &rx, &|v| number(v).map(PropValue::Scalar));
                }
            }
            ShapeItem::Ellipse { size, position, .. } => {
                let (s, c) = (pair(size), pair(position));
                let (r, x, y) = (k("r"), k("cx"), k("cy"));
                let (rx, ry) = if r.is_empty() { (k("rx"), k("ry")) } else { (r.clone(), r) };
                apply_combined(size, &[(&rx, s[0] / 2.0), (&ry, s[1] / 2.0)], &|v| {
                    PropValue::Vec2([at(v, 0).max(0.0) * 2.0, at(v, 1).max(0.0) * 2.0])
                });
                apply_combined(position, &[(&x, c[0]), (&y, c[1])], &|v| PropValue::Vec2([at(v, 0), at(v, 1)]));
            }
            ShapeItem::Path { path, .. } => {
                path_tracks(path, path_index, node, e);
                path_index += 1;
            }
            _ => {}
        }
    }
}

fn path_tracks(path: &mut Property, index: usize, node: &SvgNode, e: &HfElement) {
    let nth = |d: &str| path_to_beziers(d).ok()?.into_iter().nth(index).map(PropValue::Path);
    let names = match node.tag.as_str() {
        "path" => {
            let d = attr_keys(e, "d");
            if !d.is_empty() {
                apply_track(path, &d, &|v| nth(v.as_str()?));
            }
            return;
        }
        "polyline" | "polygon" => {
            let points = attr_keys(e, "points");
            if !points.is_empty() {
                let close = if node.tag == "polygon" { "Z" } else { "" };
                apply_track(path, &points, &|v| nth(&format!("M{}{close}", v.as_str()?)));
            }
            return;
        }
        "line" => ["x1", "y1", "x2", "y2"],
        "circle" => ["cx", "cy", "r", "r"],
        "ellipse" => ["cx", "cy", "rx", "ry"],
        _ => return,
    };
    let tracks = names.map(|n| attr_keys(e, n));
    if tracks.iter().all(Vec::is_empty) {
        return;
    }
    let rest = |name: &str| e.attrs.get(name).and_then(|v| number(&Value::from(v.as_str()))).unwrap_or(0.0);
    let refs: Vec<(&[HfKeyframeSpec], f64)> = tracks.iter().zip(names).map(|(t, n)| (t.as_slice(), rest(n))).collect();
    let line = node.tag == "line";
    apply_combined(path, &refs, &|v| {
        let (a, b) = ([at(v, 0), at(v, 1)], [at(v, 2), at(v, 3)]);
        if line {
            let d = format!("M{} {}L{} {}", a[0], a[1], b[0], b[1]);
            nth(&d).unwrap_or(PropValue::Path(BezierPath { vertices: Vec::new(), closed: false }))
        } else {
            PropValue::Path(ellipse_path(a, b))
        }
    });
}

fn text_style(t: &SvgText) -> ComputedStyle {
    ComputedStyle {
        font_family: t.font_family.clone(),
        font_size: t.font_size,
        font_weight: t.font_weight,
        italic: t.italic,
        letter_spacing: t.letter_spacing,
        color: t.fill,
        ..ComputedStyle::default()
    }
}

fn anchor_factor(t: &SvgText) -> f64 {
    match t.anchor.as_str() {
        "middle" => 0.5,
        "end" => 1.0,
        _ => 0.0,
    }
}

fn baseline_shift(t: &SvgText) -> f64 {
    t.font_size
        * match t.baseline.as_str() {
            "middle" => 0.27,
            "central" => 0.36,
            "hanging" => 0.73,
            "text-before-edge" | "text-top" => 0.95,
            "text-after-edge" | "text-bottom" | "ideographic" => -0.24,
            _ => 0.0,
        }
}

/// Text of one layer; `track` replaces the part between `before` and `after`.
struct Run {
    text: SvgText,
    align: f64,
    track: Track,
    before: String,
    after: String,
    fill: Track,
    fades: Vec<(Track, f64)>,
}

struct Texts<'a, 'c, 'd> {
    cx: &'a mut PaintCx<'c>,
    el: &'a HfElement,
    inner: &'a Inner<'d>,
    out: Vec<Layer>,
}

impl Texts<'_, '_, '_> {
    /// `pending` maps this node's parent space onto the rig `parent` (the stage when `None`).
    fn walk(&mut self, node: &SvgNode, parent: Option<u64>, pending: Affine, above: &[(Track, f64)]) {
        if !has_text(node) {
            return;
        }
        let e = animated(node, self.inner);
        let (mut parent, mut matrix) = (parent, mul(pending, node.transform));
        if let Some(e) = e.filter(|e| moves(e)) {
            let (tx, ty, rot, sx, sy, _) = affine_decompose(&pending);
            let outer = self.rig(&format!("{}/{}/frame", self.el.id, node.key), parent, |l| {
                l.transform.position.value = PropValue::Vec3([tx, ty, 0.0]);
                l.transform.z_rotation.value = PropValue::Scalar(rot);
                l.transform.scale.value = PropValue::Vec3([sx * 100.0, sy * 100.0, 100.0]);
            });
            let m = Motion::new(node, e);
            let id = self.rig(&format!("{}/{}/rig", self.el.id, node.key), Some(outer), |l| {
                let t = &mut l.transform;
                t.anchor_point.value = PropValue::Vec3([m.origin[0], m.origin[1], 0.0]);
                let slots = [&mut t.position, &mut t.scale, &mut t.z_rotation];
                m.apply(e, slots, None, &|v, z| PropValue::Vec3([v[0], v[1], z]));
            });
            (parent, matrix) = (Some(id), IDENTITY);
        }
        if node.text.is_some() {
            self.runs(std::slice::from_ref(node), parent, matrix, above);
            return;
        }
        let mut fade = above.to_vec();
        fade.extend(fades(node, e));
        if node.tag == "text" {
            self.runs(&node.children, parent, matrix, &fade);
        } else {
            for c in &node.children {
                self.walk(c, parent, matrix, &fade);
            }
        }
    }

    fn rig(&mut self, name: &str, parent: Option<u64>, set: impl FnOnce(&mut Layer)) -> u64 {
        let uid = self.cx.project.alloc_uid();
        let mut l = Layer::new_null(uid, name, self.cx.doc.width, self.cx.doc.height, timeline(self.cx));
        l.transform.anchor_point.value = PropValue::Vec3([0.0; 3]);
        l.parent_id = parent;
        set(&mut l);
        finish(&mut l, self.el);
        self.out.push(l);
        uid
    }

    /// Lays out the runs of one `<text>`: equal-looking neighbours share a layer so counters push what follows.
    fn runs(&mut self, nodes: &[SvgNode], parent: Option<u64>, matrix: Affine, above: &[(Track, f64)]) {
        let mut lines: Vec<Vec<Run>> = Vec::new();
        for n in nodes {
            let Some(t) = &n.text else { continue };
            let e = animated(n, self.inner);
            let mut run = Run {
                text: t.clone(),
                align: anchor_factor(t),
                track: e.map_or_else(Vec::new, |e| keys(e, "text")),
                before: String::new(),
                after: String::new(),
                fill: e.map_or_else(Vec::new, |e| attr_keys(e, "fill")),
                fades: above.to_vec(),
            };
            run.fades.extend(fades(n, e));
            run.fades.retain(|(k, v)| !k.is_empty() || *v != 1.0);
            let Some(line) = lines.last_mut().filter(|_| t.flows) else {
                lines.push(vec![run]);
                continue;
            };
            match line.last_mut().filter(|r| r.joins(&run)) {
                Some(r) => {
                    if !run.track.is_empty() {
                        r.before = r.text.text.clone();
                        r.track = run.track;
                    } else if !r.track.is_empty() {
                        r.after.push_str(&t.text);
                    }
                    r.text.text.push_str(&t.text);
                }
                None => line.push(run),
            }
        }
        for mut line in lines {
            if line.len() > 1 {
                let widths: Vec<f64> = line.iter().map(|r| measure_text(&r.text.text, &text_style(&r.text))).collect();
                let total: f64 = widths.iter().sum();
                let (mut x, y) = line.first().map_or((0.0, 0.0), |r| (r.text.x - total * r.align, r.text.y));
                for (r, w) in line.iter_mut().zip(widths) {
                    (r.text.x, r.text.y, r.align) = (x, y, 0.0);
                    x += w;
                }
            }
            for r in line {
                self.layer(r, parent, matrix);
            }
        }
    }

    fn layer(&mut self, r: Run, parent: Option<u64>, matrix: Affine) {
        let (_, _, rot, sx, sy, _) = affine_decompose(&matrix);
        if (r.text.text.trim().is_empty() && r.track.is_empty()) || sx <= 0.0 {
            return;
        }
        let mut style = text_style(&r.text);
        style.font_size *= sx;
        style.letter_spacing *= sx;
        style.line_height = style.font_size * 1.2;
        let (mut doc, emboldened) = text::document(&r.text.text, &style);
        doc.align = match r.align {
            a if a > 0.9 => TextAlign::Right,
            a if a > 0.1 => TextAlign::Center,
            _ => TextAlign::Left,
        };
        if !r.track.is_empty() {
            apply_track(&mut doc.source_text, &r.track, &|v| {
                let s = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                Some(PropValue::Text(format!("{}{s}{}", r.before, r.after)))
            });
            if let Some(s) = doc.source_text.value.as_str() {
                doc.text = s.to_string();
            }
        }
        if !r.fill.is_empty() {
            uids(self.cx.project, |uid| {
                let mut a = TextAnimator::new(super::next(uid), "Color");
                *uid += 32;
                let mut p = prop(uid, "Fill Color", PropValue::Color(r.text.fill));
                apply_track(&mut p, &r.fill, &color_value);
                a.fill_color = Some(p);
                doc.animators.push(a);
            });
        }
        let origin = apply(matrix, [r.text.x, r.text.y + baseline_shift(&r.text)]);
        let name = format!("{}/text{}", self.el.id, self.out.len());
        let mut l = text::layer(self.cx, self.el, &name, doc, origin, emboldened);
        if parent.is_some() {
            l.transform.position.value = PropValue::Vec3([origin[0], origin[1], 0.0]);
        }
        l.transform.z_rotation.value = PropValue::Scalar(rot);
        l.transform.scale.value = PropValue::Vec3([100.0, sy / sx * 100.0, 100.0]);
        l.parent_id = parent;
        apply_fades(&mut l.transform.opacity, &r.fades);
        self.out.push(l);
    }
}

impl Run {
    fn joins(&self, next: &Self) -> bool {
        let look = |r: &Self| (r.text.font_size, r.text.font_weight, r.text.italic, r.text.letter_spacing, r.text.fill);
        look(self) == look(next)
            && self.text.font_family == next.text.font_family
            && self.fill == next.fill
            && self.fades == next.fades
            && (self.track.is_empty() || next.track.is_empty())
    }
}

fn has_text(node: &SvgNode) -> bool {
    node.text.is_some() || node.children.iter().any(has_text)
}

#[cfg(test)]
mod tests {
    use crate::compiler::paint::tests::{near, px, render};

    const RED: [i32; 4] = [255, 0, 0, 255];

    fn animated(body: &str, tweens: &str, time: f64) -> rattlefx_engine::model::ImageF32 {
        let html = format!(
            r#"<svg id="s" style="position:absolute;left:0;top:0" width="200" height="200" viewBox="0 0 200 200">{body}</svg>
            <script>var tl=gsap.timeline({{paused:true}});{tweens}window.__timelines={{t:tl}};</script>"#
        );
        render(200, "", &html, time)
    }

    #[test]
    fn placed_at_its_box_with_css_classes_and_vars() {
        let css = ":root{--c:#f00} #w .bar{fill:var(--c)}";
        let body = r#"<div id="w"><svg style="position:absolute;left:50px;top:40px" width="100" height="100" viewBox="0 0 50 50"><rect class="bar" x="10" y="10" width="20" height="20"/></svg></div>"#;
        let img = render(200, css, body, 0.0);
        assert!(near(px(&img, 72, 62), RED, 3) && near(px(&img, 108, 98), RED, 3), "{:?}", px(&img, 72, 62));
        assert!(!near(px(&img, 66, 62), RED, 60) && !near(px(&img, 114, 98), RED, 60));
    }

    #[test]
    fn bar_grows_from_zero_and_line_draws_on() {
        let img = animated(
            r##"<rect id="b" x="20" y="20" width="0" height="20" fill="#f00"/>
            <path id="p" d="M20 100H180" stroke="#f00" stroke-width="10" fill="none" stroke-dasharray="160"/>"##,
            r##"tl.fromTo("#b",{attr:{width:0}},{attr:{width:160},duration:2,ease:"none"},0);
            tl.fromTo("#p",{strokeDashoffset:160},{strokeDashoffset:0,duration:2,ease:"none"},0);"##,
            1.0,
        );
        for y in [30, 100] {
            assert!(near(px(&img, 90, y), RED, 3), "{y} {:?}", px(&img, 90, y));
            assert!(!near(px(&img, 110, y), RED, 60), "{y}");
        }
    }

    #[test]
    fn scale_uses_the_bbox_origin() {
        let img = animated(
            r##"<circle id="c" cx="100" cy="100" r="40" fill="#f00"/>"##,
            r##"tl.fromTo("#c",{scale:0,transformOrigin:"50% 50%"},{scale:1,duration:2,ease:"none"},0);"##,
            1.0,
        );
        assert!(near(px(&img, 84, 100), RED, 3) && near(px(&img, 116, 100), RED, 3));
        assert!(!near(px(&img, 76, 100), RED, 60) && !near(px(&img, 124, 100), RED, 60));
    }

    #[test]
    fn text_is_anchored_and_follows_its_group() {
        let img = animated(
            r##"<g id="g"><text x="100" y="60" text-anchor="middle" font-family="Inter" font-size="40" fill="#f00">HH</text></g>"##,
            r##"tl.fromTo("#g",{y:0},{y:80,duration:1,ease:"none"},0);"##,
            2.0,
        );
        let red: Vec<(i32, i32)> =
            (0..200).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&(x, y)| px(&img, x, y)[0] > 128).collect();
        let (x0, x1) = (red.iter().map(|p| p.0).min().unwrap_or(0), red.iter().map(|p| p.0).max().unwrap_or(0));
        let y1 = red.iter().map(|p| p.1).max().unwrap_or(0);
        assert!((x0 + x1 - 199).abs() <= 4, "{x0} {x1}");
        assert!((137..=142).contains(&y1), "{y1}");
    }
}
