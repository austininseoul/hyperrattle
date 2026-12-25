//! CSS boxes: backgrounds, borders, radii and shadows.
use std::f64::consts::SQRT_2;

use rattlefx_engine::model::{
    BezierPath, BlendMode, FillRule, GradientKind, GradientStop, Layer, LayerStyle, LineCap, LineJoin, Mask, MaskMode,
    PropValue, Property, ShapeItem,
};
use serde_json::Value;

use super::{PaintCx, color_value, fill, finish, group, keys, media, next, number, prop, rect, scalar, shape_layer, timeline, uids, vec2, warn};
use crate::anim::{apply_combined, apply_track};
use crate::api::{HfElement, HfKeyframeSpec};
use crate::css::values::{UnitCtx, parse_len, parse_shadows};
use crate::css::{BgImage, BgLayer, ColorStop, ComputedStyle, LenPct, ObjectFit, Rgba};
use crate::vfx::masks::rounded_rect_path;
use crate::vfx::styles::{box_shadow_to_layer_style, shadow_to_layer_style};

const MAX_TILES: f64 = 4096.0;
const MAX_REPEATS: f64 = 2000.0;
/// Gradients with more stops than this are painted as solid bands instead.
const MAX_STOPS: usize = 24;

type Poly = Vec<[f64; 2]>;

// ---- gradients -------------------------------------------------------------------------------------------------

/// Unit direction and length of the gradient line through the box centre.
pub(super) fn gradient_line(angle_deg: f64, corner: Option<[f64; 2]>, w: f64, h: f64) -> ([f64; 2], f64) {
    let dir = match corner {
        // The 50% line runs through the two other corners.
        Some([sx, sy]) if w > 0.0 && h > 0.0 => [h * sx / w.hypot(h), w * sy / w.hypot(h)],
        _ => [angle_deg.to_radians().sin(), -angle_deg.to_radians().cos()],
    };
    (dir, (w * dir[0]).abs() + (h * dir[1]).abs())
}

/// Horizontal and vertical radii of a radial gradient.
pub(super) fn radial_size(image: &BgImage, w: f64, h: f64) -> [f64; 2] {
    let BgImage::Radial { circle, extent, size, center, .. } = image else { return [w / 2.0, h / 2.0] };
    if let Some([a, b]) = size {
        return [a.resolve(w), if *circle { a.resolve(w) } else { b.resolve(h) }];
    }
    let (cx, cy) = (center[0].resolve(w), center[1].resolve(h));
    let (l, r, t, b) = (cx.abs(), (w - cx).abs(), cy.abs(), (h - cy).abs());
    let closest = extent.starts_with("closest");
    let pick = |a: f64, b: f64| if closest { a.min(b) } else { a.max(b) };
    let (x, y) = (pick(l, r), pick(t, b));
    match (*circle, extent.ends_with("side")) {
        (true, true) => [pick(x, y); 2],
        (true, false) => [x.hypot(y); 2],
        (false, true) => [x, y],
        (false, false) => [x * SQRT_2, y * SQRT_2],
    }
}

/// Stops in px along a line of length `len`: missing positions filled in, order enforced, repeats unrolled.
pub(super) fn resolve_stops(stops: &[ColorStop], len: f64, repeating: bool) -> Vec<(f64, Rgba)> {
    let mut pos: Vec<Option<f64>> = stops.iter().map(|s| s.pos.map(|p| p.resolve(len))).collect();
    let last = pos.len().saturating_sub(1);
    for (i, p) in pos.iter_mut().enumerate() {
        if p.is_none() && (i == 0 || i == last) {
            *p = Some(if i == 0 { 0.0 } else { len });
        }
    }
    let mut out: Vec<(f64, Rgba)> = Vec::with_capacity(stops.len());
    let mut floor = f64::MIN;
    for (i, s) in stops.iter().enumerate() {
        let at = pos.get(i).copied().flatten().unwrap_or_else(|| {
            let ahead = pos.iter().enumerate().skip(i).find_map(|(j, p)| p.map(|p| (j, p)));
            let (j, end) = ahead.unwrap_or((i, len));
            let start = if floor == f64::MIN { 0.0 } else { floor };
            start + (end.max(start) - start) / (j - i + 1) as f64
        });
        floor = floor.max(at);
        out.push((floor, s.color));
    }
    let (Some(first), Some(end)) = (out.first().map(|s| s.0), out.last().map(|s| s.0)) else { return out };
    let period = end - first;
    if !repeating || period <= len / MAX_REPEATS || period <= 0.0 {
        return out;
    }
    let from = (-first / period).floor() as i64;
    let to = ((len - first) / period).ceil() as i64;
    (from..to.max(from + 1)).flat_map(|i| out.iter().map(move |(p, c)| (p + i as f64 * period, *c))).collect()
}

/// Normalises px stops to `from..to`. CSS interpolates premultiplied colours, so transparent stops borrow the
/// colour of the neighbour they fade into.
pub(super) fn engine_stops(stops: &[(f64, Rgba)], from: f64, to: f64) -> Vec<GradientStop> {
    let span = (to - from).max(1e-6);
    let mut out = Vec::with_capacity(stops.len());
    for (i, (p, c)) in stops.iter().enumerate() {
        let offset = (p - from) / span;
        let near = |j: Option<usize>| j.and_then(|j| stops.get(j)).map(|s| s.1).filter(|n| n[3] > 0.0);
        if c[3] > 0.0 {
            out.push(GradientStop { offset, color: *c });
            continue;
        }
        let (a, b) = (near(i.checked_sub(1)), near(Some(i + 1)));
        for n in [a, b].into_iter().flatten() {
            out.push(GradientStop { offset, color: [n[0], n[1], n[2], 0.0] });
        }
        if a.is_none() && b.is_none() {
            out.push(GradientStop { offset, color: *c });
        }
    }
    out
}

/// Constant-colour spans `(from, to, colour)` when the gradient consists only of hard stops.
fn bands(stops: &[(f64, Rgba)], len: f64) -> Option<Vec<(f64, f64, Rgba)>> {
    let (first, last) = (stops.first()?, stops.last()?);
    let mut out = vec![(0.0, first.0, first.1)];
    for w in stops.windows(2) {
        if let [a, b] = w {
            if b.0 - a.0 > 1e-6 && a.1 != b.1 {
                return None;
            }
            out.push((a.0, b.0, a.1));
        }
    }
    out.push((last.0, len, last.1));
    let clip = |(a, b, c): (f64, f64, Rgba)| (a.max(0.0), b.min(len), c);
    Some(out.into_iter().map(clip).filter(|(a, b, c)| b - a > 1e-6 && c[3] > 0.0).collect())
}

/// Slices a smooth gradient with too many stops into bands of roughly one pixel.
fn sampled_bands(stops: &[(f64, Rgba)], len: f64) -> Vec<(f64, f64, Rgba)> {
    let n = len.ceil().clamp(1.0, 2048.0) as usize;
    let step = len / n as f64;
    let at = |t: f64| {
        let i = stops.partition_point(|s| s.0 <= t);
        match (i.checked_sub(1).and_then(|i| stops.get(i)), stops.get(i)) {
            (Some(a), Some(b)) => mix(a.1, b.1, (t - a.0) / (b.0 - a.0).max(1e-9)),
            (Some(s), None) | (None, Some(s)) => s.1,
            _ => [0.0; 4],
        }
    };
    (0..n).map(|i| (i as f64 * step, (i + 1) as f64 * step, at((i as f64 + 0.5) * step))).filter(|b| b.2[3] > 0.0).collect()
}

fn mix(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let alpha = a[3] + (b[3] - a[3]) * t;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let c = |x: f64, y: f64| (x * a[3] * (1.0 - t) + y * b[3] * t) / alpha;
    [c(a[0], b[0]), c(a[1], b[1]), c(a[2], b[2]), alpha]
}

// ---- polygons --------------------------------------------------------------------------------------------------

/// Convex polygon approximating a rounded rectangle.
fn rounded_poly(r: [f64; 4], radii: [f64; 4]) -> Poly {
    let [x, y, w, h] = r;
    let corners = [(x, y, 1.0, 1.0, 180.0), (x + w, y, -1.0, 1.0, 270.0), (x + w, y + h, -1.0, -1.0, 0.0), (x, y + h, 1.0, -1.0, 90.0)];
    let mut out = Vec::new();
    for ((cx, cy, sx, sy, from), rad) in corners.into_iter().zip(radii) {
        let rad = rad.min(w / 2.0).min(h / 2.0).max(0.0);
        let n = if rad > 0.1 { ((rad / 2.0).ceil() as usize).clamp(4, 24) } else { 0 };
        for i in 0..=n {
            let a = (from + 90.0 * i as f64 / n.max(1) as f64).to_radians();
            out.push([cx + sx * rad + rad * a.cos(), cy + sy * rad + rad * a.sin()]);
        }
    }
    out
}

/// Part of a convex polygon where `n . p >= d`.
fn clip_half(poly: &[[f64; 2]], n: [f64; 2], d: f64) -> Poly {
    let side = |p: &[f64; 2]| p[0] * n[0] + p[1] * n[1] - d;
    let mut out = Vec::with_capacity(poly.len() + 2);
    for (i, a) in poly.iter().enumerate() {
        let Some(b) = poly.get((i + 1) % poly.len()) else { continue };
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            out.push(*a);
        }
        if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

fn path_item(uid: &mut u64, path: BezierPath) -> ShapeItem {
    ShapeItem::Path { uid: next(uid), name: "Path".into(), enabled: true, path: prop(uid, "Path", PropValue::Path(path)), reversed: false }
}

fn poly_item(uid: &mut u64, poly: &[[f64; 2]]) -> ShapeItem {
    let vertices = poly
        .iter()
        .map(|&pos| rattlefx_engine::model::BezierVertex { pos, in_tangent: [0.0; 2], out_tangent: [0.0; 2] })
        .collect();
    path_item(uid, BezierPath { vertices, closed: true })
}

/// One group per colour, so that a pattern of thousands of cells costs only a few fills.
#[derive(Default)]
struct Cells(Vec<(Rgba, Vec<ShapeItem>)>);

impl Cells {
    fn push(&mut self, color: Rgba, item: ShapeItem) {
        match self.0.iter_mut().find(|c| c.0 == color) {
            Some(c) => c.1.push(item),
            None => self.0.push((color, vec![item])),
        }
    }

    fn into_groups(self, uid: &mut u64) -> Vec<ShapeItem> {
        self.0
            .into_iter()
            .map(|(color, mut items)| {
                items.push(fill(uid, color));
                group(uid, "Bands", items)
            })
            .collect()
    }
}

// ---- box geometry ----------------------------------------------------------------------------------------------

/// The border box, possibly with animated size and radius.
struct Geom {
    r: [f64; 4],
    radii: [f64; 4],
    wk: Vec<HfKeyframeSpec>,
    hk: Vec<HfKeyframeSpec>,
    rk: Vec<HfKeyframeSpec>,
}

impl Geom {
    fn new(el: &HfElement, style: &ComputedStyle) -> Self {
        let r = [el.rect.x, el.rect.y, el.rect.width.max(0.0), el.rect.height.max(0.0)];
        let radii = style.border_radius.map(|c| c.resolve(r[2].min(r[3])).max(0.0));
        Self { r, radii, wk: keys(el, "width"), hk: keys(el, "height"), rk: keys(el, "borderRadius") }
    }

    /// Largest box reached by the animation.
    fn bounds(&self) -> [f64; 4] {
        let max = |k: &[HfKeyframeSpec], v: f64| k.iter().filter_map(|k| number(&k.value)).fold(v, f64::max);
        [self.r[0], self.r[1], max(&self.wk, self.r[2]), max(&self.hk, self.r[3])]
    }

    fn animated(&self) -> bool {
        !(self.wk.is_empty() && self.hk.is_empty() && self.rk.is_empty())
    }

    /// Outline shrunk by `inset` px on every side.
    fn outline(&self, uid: &mut u64, inset: f64) -> ShapeItem {
        let [x, y, w, h] = self.r;
        let [r0, r1, r2, r3] = self.radii;
        let uniform = [r1, r2, r3].iter().all(|r| (r - r0).abs() < 0.01);
        if !uniform && self.rk.is_empty() {
            let path = |w: f64, h: f64| {
                let radii = self.radii.map(|r| (r - inset).max(0.0));
                rounded_rect_path(x + inset, y + inset, w - 2.0 * inset, h - 2.0 * inset, radii)
            };
            let mut item = path_item(uid, path(w, h));
            if let ShapeItem::Path { path: p, .. } = &mut item
                && self.animated()
            {
                apply_combined(p, &[(&self.wk, w), (&self.hk, h)], &|v| match v {
                    [w, h] => PropValue::Path(path(*w, *h)),
                    _ => PropValue::Path(path(0.0, 0.0)),
                });
            }
            return item;
        }
        let mut item = rect(uid, [x + inset, y + inset, (w - 2.0 * inset).max(0.0), (h - 2.0 * inset).max(0.0)], (r0 - inset).max(0.0));
        if let ShapeItem::Rect { size, position, roundness, .. } = &mut item
            && self.animated()
        {
            let tracks: [(&[HfKeyframeSpec], f64); 2] = [(&self.wk, w), (&self.hk, h)];
            if !(self.wk.is_empty() && self.hk.is_empty()) {
                let pair = |v: &[f64]| (v.first().copied().unwrap_or(w), v.get(1).copied().unwrap_or(h));
                apply_combined(size, &tracks, &|v| {
                    let (w, h) = pair(v);
                    PropValue::Vec2([(w - 2.0 * inset).max(0.0), (h - 2.0 * inset).max(0.0)])
                });
                apply_combined(position, &tracks, &|v| {
                    let (w, h) = pair(v);
                    PropValue::Vec2([x + w / 2.0, y + h / 2.0])
                });
            }
            if !self.rk.is_empty() {
                apply_track(roundness, &self.rk, &|v| Some(PropValue::Scalar((number(v)? - inset).max(0.0))));
            }
        }
        item
    }
}

// ---- painting --------------------------------------------------------------------------------------------------

pub(super) fn paint(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
    let geom = Geom::new(el, style);
    let bounds = geom.bounds();
    if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
        return Vec::new();
    }
    let bg_keys = keys(el, "backgroundColor");
    // Paint order is bottom-to-top here; shape lists are top-to-bottom and get reversed when a layer is cut.
    let mut run: Vec<ShapeItem> = Vec::new();
    let mut out: Vec<Layer> = Vec::new();
    let mut opaque = style.background_color[3] >= 0.999 && bg_keys.is_empty();
    if !style.background_clip_text {
        if style.background_color[3] > 0.0 || !bg_keys.is_empty() {
            run.push(uids(cx.project, |uid| {
                let mut f = fill(uid, style.background_color);
                if let ShapeItem::Fill { color, .. } = &mut f
                    && !bg_keys.is_empty()
                {
                    apply_track(color, &bg_keys, &color_value);
                }
                let outline = geom.outline(uid, 0.0);
                group(uid, "Background", vec![outline, f])
            }));
        }
        for layer in style.background_layers.iter().rev() {
            opaque |= covers(layer);
            background(cx, el, layer, &geom, &mut run, &mut out);
        }
    }
    uids(cx.project, |uid| border(uid, el, style, &geom, &mut run));
    if !run.is_empty() {
        flush(cx, el, &geom, &mut run, &mut out);
    }
    if style.outline_width > 0.0 && style.outline_color[3] > 0.0 {
        let mut out_run = Vec::new();
        uids(cx.project, |uid| outline_stroke(uid, style, &geom, &mut out_run));
        if !out_run.is_empty() {
            let pad = style.outline_width + style.outline_offset.max(0.0) + 2.0;
            let b = geom.bounds();
            let expanded = [b[0] - pad, b[1] - pad, b[2] + 2.0 * pad, b[3] + 2.0 * pad];
            let items: Vec<ShapeItem> = out_run.into_iter().rev().collect();
            out.push(shape_layer(cx, el, &format!("{}/outline", el.id), items, Some(expanded)));
        }
    }
    shadows(cx, el, style, &geom, opaque, &mut out);
    out
}

/// The image alone hides whatever is beneath the whole box.
fn covers(l: &BgLayer) -> bool {
    match &l.image {
        BgImage::Linear { stops, .. } | BgImage::Radial { stops, .. } | BgImage::Conic { stops, .. } => {
            tile_size(l, 1.0, 1.0).is_none() && stops.iter().all(|s| s.color[3] >= 0.999)
        }
        BgImage::Url(_) => false,
    }
}

fn flush(cx: &mut PaintCx<'_>, el: &HfElement, geom: &Geom, run: &mut Vec<ShapeItem>, out: &mut Vec<Layer>) {
    let name = if out.is_empty() { el.id.clone() } else { format!("{}/box{}", el.id, out.len() + 1) };
    let items: Vec<ShapeItem> = std::mem::take(run).into_iter().rev().collect();
    out.push(shape_layer(cx, el, &name, items, Some(geom.bounds())));
}

/// Explicit `background-size` in px; `None` when one image fills the box.
fn tile_size(l: &BgLayer, w: f64, h: f64) -> Option<[f64; 2]> {
    let ctx = UnitCtx::default();
    let mut it = l.size.split_whitespace();
    let first = it.next()?;
    if matches!(first, "auto" | "cover" | "contain") && it.next().is_none() {
        return None;
    }
    let axis = |t: &str, basis: f64| if t == "auto" { Some(basis) } else { parse_len(t, &ctx).map(|l| l.resolve(basis)) };
    let tw = axis(first, w)?;
    let th = l.size.split_whitespace().nth(1).map_or(Some(h), |t| axis(t, h))?;
    let full = (tw - w).abs() < 0.01 && (th - h).abs() < 0.01;
    (tw > 0.0 && th > 0.0 && !full).then_some([tw, th])
}

fn background(cx: &mut PaintCx<'_>, el: &HfElement, l: &BgLayer, geom: &Geom, run: &mut Vec<ShapeItem>, out: &mut Vec<Layer>) {
    let [x, y, w, h] = geom.r;
    if let BgImage::Url(src) = &l.image {
        if !run.is_empty() {
            flush(cx, el, geom, run, out);
        }
        let fit = match l.size.trim() {
            "cover" => ObjectFit::Cover,
            "contain" => ObjectFit::Contain,
            "100% 100%" => ObjectFit::Fill,
            _ => ObjectFit::None,
        };
        let name = format!("{}/image{}", el.id, out.len() + 1);
        out.extend(media::image(cx, el, &name, src, geom.r, fit, l.position, geom.radii));
        return;
    }
    let tile = tile_size(l, w, h);
    let size = tile.unwrap_or([w, h]);
    let base = [l.position[0].resolve(w - size[0]), l.position[1].resolve(h - size[1])];
    let mut cells = Vec::new();
    if tile.is_some() && l.repeat {
        let span = |base: f64, t: f64, full: f64| (-(base / t).ceil() as i64, ((full - base) / t).ceil() as i64);
        let (mut xs, mut ys) = (span(base[0], size[0], w), span(base[1], size[1], h));
        // A gradient along one axis does not vary along the other: paint whole rows or columns.
        let mut size = size;
        let mut base = base;
        if let BgImage::Linear { angle_deg, corner: None, .. } = &l.image {
            let a = angle_deg.rem_euclid(180.0);
            if a < 0.01 {
                (xs, size[0], base[0]) = ((0, 1), w, 0.0);
            } else if (a - 90.0).abs() < 0.01 {
                (ys, size[1], base[1]) = ((0, 1), h, 0.0);
            }
        }
        if (xs.1 - xs.0) as f64 * (ys.1 - ys.0) as f64 > MAX_TILES {
            warn(cx, el, "background-tiles", "background-size is too small to tile; painted once");
        } else {
            for j in ys.0..ys.1 {
                for i in xs.0..xs.1 {
                    cells.push([x + base[0] + i as f64 * size[0], y + base[1] + j as f64 * size[1], size[0], size[1]]);
                }
            }
        }
    } else {
        cells.push([x + base[0], y + base[1], size[0], size[1]]);
    }
    let whole = tile.is_none();
    // Ellipses exist only as circles on a stretched layer.
    if let BgImage::Radial { stops, center, repeating, .. } = &l.image
        && whole
    {
        let [rx, ry] = radial_size(&l.image, w, h).map(|r| r.max(0.01));
        if (rx / ry - 1.0).abs() > 0.01 {
            if !run.is_empty() {
                flush(cx, el, geom, run, out);
            }
            let r0 = rx.min(ry);
            let k = [rx / r0, ry / r0];
            let stops = engine_stops(&resolve_stops(stops, rx, *repeating), 0.0, rx);
            let mut poly = rounded_poly(geom.bounds(), geom.radii);
            for p in &mut poly {
                *p = [p[0] / k[0], p[1] / k[1]];
            }
            let c = [(x + center[0].resolve(w)) / k[0], (y + center[1].resolve(h)) / k[1]];
            let items = uids(cx.project, |uid| {
                let items = vec![poly_item(uid, &poly), gradient_fill(uid, GradientKind::Radial, c, [c[0] + r0, c[1]], stops)];
                vec![group(uid, "Radial", items)]
            });
            let b = geom.bounds();
            let name = if out.is_empty() { el.id.clone() } else { format!("{}/box{}", el.id, out.len() + 1) };
            let mut layer = shape_layer(cx, el, &name, items, Some([b[0] / k[0], b[1] / k[1], b[2] / k[0], b[3] / k[1]]));
            let t = &mut layer.transform;
            if let (Some(p), Some(s)) = (t.position.value.as_vec3(), t.scale.value.as_vec3()) {
                t.position.value = PropValue::Vec3([p[0] * k[0], p[1] * k[1], 0.0]);
                t.scale.value = PropValue::Vec3([s[0] * k[0], s[1] * k[1], 100.0]);
            }
            out.push(layer);
            return;
        }
    }
    uids(cx.project, |uid| {
        let clip = rounded_poly(geom.r, geom.radii);
        let mut solid = Cells::default();
        for cell in cells {
            gradient_cell(uid, &l.image, cell, whole, geom, &clip, &mut solid, run);
        }
        run.extend(solid.into_groups(uid));
    });
}

fn gradient_fill(uid: &mut u64, kind: GradientKind, start: [f64; 2], end: [f64; 2], stops: Vec<GradientStop>) -> ShapeItem {
    ShapeItem::GradientFill {
        uid: next(uid),
        name: "Gradient".into(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        kind,
        start_point: vec2(uid, "Start Point", start),
        end_point: vec2(uid, "End Point", end),
        highlight_length: scalar(uid, "Highlight Length", 0.0),
        highlight_angle: scalar(uid, "Highlight Angle", 0.0),
        stops,
        opacity: scalar(uid, "Opacity", 100.0),
        fill_rule: FillRule::NonZero,
    }
}

/// Paints one gradient image into `cell`, clipped to the box.
#[allow(clippy::too_many_arguments)]
fn gradient_cell(
    uid: &mut u64,
    image: &BgImage,
    cell: [f64; 4],
    whole: bool,
    geom: &Geom,
    clip: &[[f64; 2]],
    solid: &mut Cells,
    run: &mut Vec<ShapeItem>,
) {
    let [x, y, w, h] = cell;
    let clipped = || {
        let p = clip_half(clip, [1.0, 0.0], x);
        let p = clip_half(&p, [-1.0, 0.0], -(x + w));
        let p = clip_half(&p, [0.0, 1.0], y);
        clip_half(&p, [0.0, -1.0], -(y + h))
    };
    let outline = |uid: &mut u64| if whole { geom.outline(uid, 0.0) } else { poly_item(uid, &clipped()) };
    match image {
        BgImage::Linear { angle_deg, corner, stops, repeating } => {
            let (dir, len) = gradient_line(*angle_deg, *corner, w, h);
            let stops = resolve_stops(stops, len, *repeating);
            let mid = [x + w / 2.0, y + h / 2.0];
            let start = [mid[0] - dir[0] * len / 2.0, mid[1] - dir[1] * len / 2.0];
            let hard = if geom.animated() { None } else { bands(&stops, len) };
            let hard = hard.or_else(|| (stops.len() > MAX_STOPS).then(|| sampled_bands(&stops, len)));
            if let Some(bands) = hard {
                let cell = clipped();
                let origin = start[0] * dir[0] + start[1] * dir[1];
                for (a, b, color) in bands {
                    let p = clip_half(&cell, dir, origin + a);
                    let p = clip_half(&p, [-dir[0], -dir[1]], -(origin + b));
                    if p.len() > 2 {
                        solid.push(color, poly_item(uid, &p));
                    }
                }
                return;
            }
            let end = [start[0] + dir[0] * len, start[1] + dir[1] * len];
            let items = vec![outline(uid), gradient_fill(uid, GradientKind::Linear, start, end, engine_stops(&stops, 0.0, len))];
            run.push(group(uid, "Linear", items));
        }
        BgImage::Radial { center, stops, repeating, .. } => {
            let [rx, ry] = radial_size(image, w, h).map(|r| r.max(0.01));
            let c = [x + center[0].resolve(w), y + center[1].resolve(h)];
            let stops = resolve_stops(stops, rx, *repeating);
            // Dot patterns.
            if !whole
                && let Some(b) = bands(&stops, rx)
                && let [(a, b, color)] = b.as_slice()
                && *a <= 0.0
            {
                let d = [2.0 * b, 2.0 * b * ry / rx];
                let dot = ShapeItem::Ellipse {
                    uid: next(uid),
                    name: "Dot".into(),
                    enabled: true,
                    size: vec2(uid, "Size", d),
                    position: vec2(uid, "Position", c),
                    reversed: false,
                };
                if c[0] >= geom.r[0] && c[1] >= geom.r[1] && c[0] <= geom.r[0] + geom.r[2] && c[1] <= geom.r[1] + geom.r[3] {
                    solid.push(*color, dot);
                }
                return;
            }
            let stops = engine_stops(&stops, 0.0, rx);
            let items = vec![outline(uid), gradient_fill(uid, GradientKind::Radial, c, [c[0] + rx, c[1]], stops)];
            run.push(group(uid, "Radial", items));
        }
        BgImage::Conic { from_deg, center, stops } => {
            let c = [x + center[0].resolve(w), y + center[1].resolve(h)];
            // Percentages resolve against a full turn; angles arrive in degrees.
            let stops = resolve_stops(stops, 360.0, false);
            let wedges = bands(&stops, 360.0).unwrap_or_else(|| {
                let step = 3.0;
                sampled_bands(&stops.iter().map(|s| (s.0 / step, s.1)).collect::<Vec<_>>(), 360.0 / step)
                    .into_iter()
                    .map(|(a, b, c)| (a * step, b * step, c))
                    .collect()
            });
            let cell = clipped();
            for (a, b, color) in wedges {
                let parts = ((b - a) / 90.0).ceil().max(1.0);
                for i in 0..parts as usize {
                    // Neighbouring wedges overlap slightly to hide the seam.
                    let lap = if color[3] >= 0.999 && b - a < 359.0 { 0.2 } else { 0.0 };
                    let from = (from_deg + a + (b - a) * i as f64 / parts).to_radians();
                    let to = (from_deg + a + (b - a) * (i + 1) as f64 / parts + lap).to_radians();
                    let n0 = [from.cos(), from.sin()];
                    let n1 = [-to.cos(), -to.sin()];
                    let p = clip_half(&cell, n0, n0[0] * c[0] + n0[1] * c[1]);
                    let p = clip_half(&p, n1, n1[0] * c[0] + n1[1] * c[1]);
                    if p.len() > 2 {
                        solid.push(color, poly_item(uid, &p));
                    }
                }
            }
        }
        BgImage::Url(_) => {}
    }
}


fn outline_stroke(uid: &mut u64, style: &ComputedStyle, geom: &Geom, run: &mut Vec<ShapeItem>) {
    let width = style.outline_width;
    let color = style.outline_color;
    let line = style.outline_style.as_str();
    let dash = match line {
        "dashed" => vec![width * 3.0, width * 3.0],
        "dotted" => vec![0.01, width * 2.0],
        _ => Vec::new(),
    };
    let stroke = ShapeItem::Stroke {
        uid: next(uid),
        name: "Outline".into(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        color: prop(uid, "Color", PropValue::Color(color)),
        opacity: scalar(uid, "Opacity", 100.0),
        width: scalar(uid, "Stroke Width", width),
        line_cap: if line == "dotted" { LineCap::Round } else { LineCap::Butt },
        line_join: LineJoin::Miter,
        miter_limit: scalar(uid, "Miter Limit", 4.0),
        dashes: dash.into_iter().map(|d| scalar(uid, "Dash", d)).collect(),
        dash_offset: scalar(uid, "Offset", 0.0),
    };
    let outset = width / 2.0 + style.outline_offset;
    let [x, y, w, h] = geom.r;
    let radii = geom.radii.map(|r| if r > 0.0 { (r + outset).max(0.0) } else { 0.0 });
    let shape = if radii.iter().all(|r| (*r - radii[0]).abs() < 0.01) {
        rect(uid, [x - outset, y - outset, (w + 2.0 * outset).max(0.0), (h + 2.0 * outset).max(0.0)], radii[0])
    } else {
        path_item(uid, rounded_rect_path(x - outset, y - outset, (w + 2.0 * outset).max(0.0), (h + 2.0 * outset).max(0.0), radii))
    };
    run.push(group(uid, "Outline", vec![shape, stroke]));
}

/// Paints a CSS `mask-image` gradient or image URL as a standalone layer for Alpha Track Matte compositing.
pub(crate) fn paint_gradient_mask_layer(
    cx: &mut PaintCx<'_>,
    el: &HfElement,
    style: &ComputedStyle,
    image: &BgImage,
) -> Option<Layer> {
    let geom = Geom::new(el, style);
    let b = geom.bounds();
    if b[2] <= 0.0 || b[3] <= 0.0 {
        return None;
    }
    let size = style
        .raw
        .get("mask-size")
        .or_else(|| style.raw.get("-webkit-mask-size"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "auto".to_string());
    let ctx = UnitCtx { font_size: style.font_size, ..UnitCtx::default() };
    let position = style
        .raw
        .get("mask-position")
        .or_else(|| style.raw.get("-webkit-mask-position"))
        .and_then(|raw| {
            let toks = crate::css::values::split_top_level(raw, ' ');
            crate::css::values::parse_position(&toks, &ctx)
        })
        .unwrap_or([LenPct::ZERO; 2]);
    let layer = BgLayer {
        image: image.clone(),
        position,
        size,
        repeat: false,
    };
    let mut run = Vec::new();
    let mut out = Vec::new();
    background(cx, el, &layer, &geom, &mut run, &mut out);
    if !run.is_empty() {
        flush(cx, el, &geom, &mut run, &mut out);
    }
    out.into_iter().next()
}

fn border(uid: &mut u64, el: &HfElement, style: &ComputedStyle, geom: &Geom, run: &mut Vec<ShapeItem>) {
    let color_keys = keys(el, "borderColor");
    let seen = |i: usize| style.border_width[i] > 0.0 && (style.border_color[i][3] > 0.0 || !color_keys.is_empty());
    let sides: Vec<usize> = (0..4).filter(|&i| seen(i)).collect();
    let Some(&lead) = sides.first() else { return };
    let animate = |p: &mut Property| {
        if !color_keys.is_empty() {
            apply_track(p, &color_keys, &color_value);
        }
    };
    let width = style.border_width[lead];
    let color = style.border_color[lead];
    let same_color = sides.iter().all(|&i| style.border_color[i] == color);
    let same = same_color && sides.len() == 4 && style.border_width.iter().all(|w| (w - width).abs() < 0.01);
    if same {
        let line = style.border_style[lead].as_str();
        let dash = match line {
            "dashed" => vec![width * 3.0, width * 3.0],
            "dotted" => vec![0.01, width * 2.0],
            _ => Vec::new(),
        };
        let mut stroke = ShapeItem::Stroke {
            uid: next(uid),
            name: "Border".into(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: prop(uid, "Color", PropValue::Color(color)),
            opacity: scalar(uid, "Opacity", 100.0),
            width: scalar(uid, "Stroke Width", width),
            line_cap: if line == "dotted" { LineCap::Round } else { LineCap::Butt },
            line_join: LineJoin::Miter,
            miter_limit: scalar(uid, "Miter Limit", 4.0),
            dashes: dash.into_iter().map(|d| scalar(uid, "Dash", d)).collect(),
            dash_offset: scalar(uid, "Offset", 0.0),
        };
        if let ShapeItem::Stroke { color, .. } = &mut stroke {
            animate(color);
        }
        let outline = geom.outline(uid, width / 2.0);
        run.push(group(uid, "Border", vec![outline, stroke]));
        return;
    }
    let [x, y, w, h] = geom.r;
    let [t, r, b, l] = std::array::from_fn(|i| if seen(i) { style.border_width[i] } else { 0.0 });
    let mut paint = |uid: &mut u64, mut items: Vec<ShapeItem>, color: Rgba| {
        let mut f = fill(uid, color);
        if let ShapeItem::Fill { color, fill_rule, .. } = &mut f {
            *fill_rule = FillRule::EvenOdd;
            animate(color);
        }
        items.push(f);
        run.push(group(uid, "Border", items));
    };
    if same_color {
        // Outer outline minus padding box, which also draws the crescents of one-sided rounded borders.
        let inner = [
            geom.radii[0] - t.max(l),
            geom.radii[1] - t.max(r),
            geom.radii[2] - b.max(r),
            geom.radii[3] - b.max(l),
        ];
        let hole = rounded_rect_path(x + l, y + t, w - l - r, h - t - b, inner.map(|r| r.max(0.0)));
        let items = vec![geom.outline(uid, 0.0), path_item(uid, hole)];
        paint(uid, items, color);
        return;
    }
    let (o, i) = ([[x, y], [x + w, y], [x + w, y + h], [x, y + h]], [[x + l, y + t], [x + w - r, y + t], [x + w - r, y + h - b], [x + l, y + h - b]]);
    let quads = [[o[0], o[1], i[1], i[0]], [o[1], o[2], i[2], i[1]], [o[2], o[3], i[3], i[2]], [o[3], o[0], i[0], i[3]]];
    for side in sides {
        let items = vec![poly_item(uid, &quads[side])];
        paint(uid, items, style.border_color[side]);
    }
}

fn shadows(cx: &mut PaintCx<'_>, el: &HfElement, style: &ComputedStyle, geom: &Geom, opaque: bool, out: &mut Vec<Layer>) {
    let track = keys(el, "boxShadow");
    let ctx = UnitCtx::default();
    let mut list = style.box_shadow.clone();
    if !track.is_empty() {
        // Keep one style per shadow of the richest key.
        for k in &track {
            let s = parse_shadows(k.value.as_str().unwrap_or(""), &ctx);
            if s.len() > list.len() {
                list = s;
            }
        }
    }
    list.retain(|s| s.color[3] > 0.0 || !track.is_empty());
    if list.is_empty() {
        return;
    }
    let build = |uid: &mut u64, knock: bool, inset: bool| -> Vec<LayerStyle> {
        list.iter()
            .enumerate()
            .filter(|(_, s)| s.inset == inset)
            .map(|(i, s)| {
                let make = |s: &crate::css::Shadow, uid: &mut u64| {
                    if knock { box_shadow_to_layer_style(s, uid) } else { shadow_to_layer_style(s, uid) }
                };
                let mut style = make(s, uid);
                if !track.is_empty() {
                    for at in 0..style_props(&mut style).len() {
                        let map = |v: &Value| {
                            let mut now = parse_shadows(v.as_str()?, &ctx).get(i).cloned().unwrap_or_else(|| {
                                let mut gone = *s;
                                gone.color[3] = 0.0;
                                gone
                            });
                            now.inset = inset;
                            let mut st = make(&now, &mut 0);
                            style_props(&mut st).get(at).map(|p| p.value.clone())
                        };
                        if let Some(p) = style_props(&mut style).into_iter().nth(at) {
                            apply_track(p, &track, &map);
                        }
                    }
                }
                style
            })
            .collect()
    };
    let inner = uids(cx.project, |uid| build(uid, true, true));
    let outer = uids(cx.project, |uid| build(uid, true, false));
    if let Some(last) = out.last_mut() {
        last.layer_styles.extend(inner);
    }
    if outer.is_empty() {
        return;
    }
    if opaque && let Some(first) = out.first_mut() {
        first.layer_styles.extend(outer);
        return;
    }
    // A translucent box still casts a full shadow, visible only outside of it: render an opaque stand-in in its
    // own composition and cut the box out of the result.
    let items = uids(cx.project, |uid| {
        let items = vec![geom.outline(uid, 0.0), fill(uid, [0.0, 0.0, 0.0, 1.0])];
        vec![group(uid, "Caster", items)]
    });
    let mut caster = shape_layer(cx, el, &format!("{}/shadow", el.id), items, Some(geom.bounds()));
    caster.layer_styles = uids(cx.project, |uid| build(uid, false, false));
    let fps = cx.project.active_comp().map_or_else(|| rattlefx_engine::model::FrameRate::from_f64(cx.doc.fps), |c| c.frame_rate);
    let duration = timeline(cx);
    let active = cx.project.active_comp_id;
    let id = cx.project.create_comp(format!("{} shadow", el.id), cx.doc.width, cx.doc.height, fps, duration);
    cx.project.active_comp_id = active;
    if let Some(c) = cx.project.comp_by_id_mut(id) {
        c.bg_color = [0.0; 4];
        c.layers = vec![caster];
    }
    let uid = cx.project.alloc_uid();
    let mut l = Layer::new_precomp(uid, format!("{}/shadow", el.id), id, cx.doc.width, cx.doc.height, duration);
    l.transform.anchor_point.value = PropValue::Vec3([0.0; 3]);
    l.transform.position.value = PropValue::Vec3([0.0; 3]);
    let [x, y, w, h] = geom.r;
    l.masks = uids(cx.project, |uid| {
        let mut m = Mask::new(next(uid), "Box", rounded_rect_path(x, y, w, h, geom.radii));
        *uid += 16;
        m.mode = MaskMode::Subtract;
        if geom.animated() {
            let (r, radii) = (geom.r, geom.radii);
            apply_combined(&mut m.path, &[(&geom.wk, r[2]), (&geom.hk, r[3])], &|v| {
                let (w, h) = (v.first().copied().unwrap_or(r[2]), v.get(1).copied().unwrap_or(r[3]));
                PropValue::Path(rounded_rect_path(r[0], r[1], w, h, radii))
            });
        }
        vec![m]
    });
    finish(&mut l, el);
    out.insert(0, l);
}

fn style_props(s: &mut LayerStyle) -> Vec<&mut Property> {
    match s {
        LayerStyle::DropShadow { color, opacity, angle, distance, spread, size, .. } => {
            vec![color, opacity, angle, distance, spread, size]
        }
        LayerStyle::InnerShadow { color, opacity, angle, distance, choke, size, .. } => {
            vec![color, opacity, angle, distance, choke, size]
        }
        _ => Vec::new(),
    }
}

/// Offset of an object fitted into an `area`-sized box, and its painted size.
pub(super) fn fit_object(size: [f64; 2], area: [f64; 2], fit: ObjectFit, position: [LenPct; 2]) -> ([f64; 2], [f64; 2]) {
    let s = [size[0].max(1e-3), size[1].max(1e-3)];
    let (contain, cover) = ((area[0] / s[0]).min(area[1] / s[1]), (area[0] / s[0]).max(area[1] / s[1]));
    let k = match fit {
        ObjectFit::Fill => [area[0] / s[0], area[1] / s[1]],
        ObjectFit::Contain => [contain; 2],
        ObjectFit::Cover => [cover; 2],
        ObjectFit::None => [1.0; 2],
        ObjectFit::ScaleDown => [contain.min(1.0); 2],
    };
    let painted = [s[0] * k[0], s[1] * k[1]];
    ([position[0].resolve(area[0] - painted[0]), position[1].resolve(area[1] - painted[1])], painted)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{near, px, render};
    use super::*;

    #[test]
    fn solid_box_with_radius_and_border() {
        let img = render(200, "", r#"<div style="position:absolute;left:40px;top:50px;width:100px;height:80px;background:#f00;border-radius:20px;border:4px solid #00f;box-sizing:border-box"></div>"#, 0.0);
        assert!(near(px(&img, 90, 90), [255, 0, 0, 255], 2), "{:?}", px(&img, 90, 90));
        assert!(near(px(&img, 41, 90), [0, 0, 255, 255], 2), "{:?}", px(&img, 41, 90));
        assert!(px(&img, 41, 51)[0] < 20 && px(&img, 41, 51)[2] < 20, "{:?}", px(&img, 41, 51));
        assert!(near(px(&img, 38, 90), px(&img, 10, 10), 1));
    }

    #[test]
    fn linear_radial_and_conic_gradients() {
        let img = render(100, "", r#"<div style="width:100px;height:100px;background:linear-gradient(90deg,#f00,#00f)"></div>"#, 0.0);
        assert!(px(&img, 1, 50)[0] > 245 && px(&img, 98, 50)[2] > 245);
        assert!(near(px(&img, 50, 50), [127, 0, 128, 255], 6), "{:?}", px(&img, 50, 50));
        let img = render(100, "", r#"<div style="width:100px;height:50px;background:radial-gradient(ellipse closest-side,#fff,#f00)"></div>"#, 0.0);
        assert!(px(&img, 50, 25)[1] > 235 && px(&img, 2, 25)[1] < 25 && px(&img, 50, 2)[1] < 30, "{:?}", px(&img, 50, 2));
        assert!((px(&img, 75, 25)[1] - px(&img, 50, 37)[1]).abs() < 20);
        let img = render(100, "", r#"<div style="width:100px;height:100px;background:conic-gradient(#f00 0 25%,#00f 25% 100%)"></div>"#, 0.0);
        assert!(px(&img, 75, 25)[0] > 250 && px(&img, 75, 75)[2] > 250 && px(&img, 25, 25)[2] > 250);
    }

    #[test]
    fn grid_pattern_tiles() {
        let img = render(100, "", r#"<div style="width:100px;height:100px;background:linear-gradient(#fff 2px,transparent 2px) 0 0/20px 20px"></div>"#, 0.0);
        let white: Vec<i32> = (0..100).filter(|&y| px(&img, 50, y)[1] > 200).collect();
        assert_eq!(white, [0, 1, 20, 21, 40, 41, 60, 61, 80, 81]);
    }

    #[test]
    fn shadow_shows_outside_translucent_box_only() {
        let img = render(200, "#s{background:#fff}", r#"<div id="s" style="width:200px;height:200px"><div style="position:absolute;left:50px;top:50px;width:100px;height:100px;background:rgba(255,0,0,.01);box-shadow:0 0 0 10px #00f"></div></div>"#, 0.0);
        assert!(near(px(&img, 100, 100), [255, 252, 252, 255], 4), "{:?}", px(&img, 100, 100));
        assert!(px(&img, 45, 100)[0] < 60, "{:?}", px(&img, 45, 100));
        assert!(near(px(&img, 20, 100), [255, 255, 255, 255], 3));
    }

    #[test]
    fn stops_are_normalised() {
        let stop = |p: Option<f64>| ColorStop { color: [1.0; 4], pos: p.map(LenPct::px) };
        let at = |s: &[ColorStop], rep| resolve_stops(s, 100.0, rep).iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(at(&[stop(None), stop(None), stop(None)], false), [0.0, 50.0, 100.0]);
        assert_eq!(at(&[stop(Some(40.0)), stop(Some(10.0))], false), [40.0, 40.0]);
        assert_eq!(at(&[stop(Some(0.0)), stop(Some(50.0))], true), [0.0, 50.0, 50.0, 100.0]);
    }
}
