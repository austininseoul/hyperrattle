//! Element content -> engine layers.
//!
//! Local spaces: shape layers draw into a comp-sized canvas with local (0,0) at its centre, footage
//! has (0,0) at the image's top-left, boxed text has (0,0) at the text box's top-left.

mod svg;

use hyperframes_bridge::api::{CompositionDocument, HfElement, HfElementKind};
use rattlefx_engine::compositor::render_shape_layer;
use rattlefx_engine::model::{
    BlendMode, FillRule, FootageItem, FootageKind, ImageF32, Layer, LayerStyle, LightKind, LineCap, LineJoin, Project,
    ProjectItem, PropValue, Property, ShapeItem, ShapeTransform, TextAlign,
};

use super::compile::Assets;
use super::css::{self, Paint, Rgba, Shadow};
use super::parse::split_top;

/// Largest side of a box rasterised at build time.
const MAX_BAKE: f64 = 8192.0;
const PLACEHOLDER: Rgba = [0.5, 0.5, 0.5, 1.0];

pub(super) struct Built {
    /// Content, layer styles and size only; the caller sets transform, timing, switches, effects.
    pub layer: Layer,
    /// Layer-local coordinates of the element box's top-left corner.
    pub origin: [f64; 2],
    /// Box decoration behind a text element, with its own origin.
    pub backing: Option<(Layer, [f64; 2])>,
}

/// Builds the layer for `el`, registering footage items in `project` as needed. `None` for
/// elements with nothing to draw (audio).
pub(super) fn build(el: &HfElement, doc: &CompositionDocument, assets: &Assets, project: &mut Project) -> Option<Built> {
    let (w, h, dur) = (doc.width, doc.height, doc.duration);
    let mut cx = Cx { el, doc, project };
    let plain = |layer| Some(Built { layer, origin: [0.0; 2], backing: None });
    match el.kind {
        HfElementKind::Audio => None,
        HfElementKind::Null => plain(Layer::new_null(cx.uid(), &el.name, w, h, dur)),
        HfElementKind::Adjustment => plain(Layer::new_adjustment(cx.uid(), &el.name, w, h, dur)),
        HfElementKind::Camera => plain(Layer::new_camera(cx.uid(), &el.name, w, h, dur)),
        HfElementKind::Light => plain(Layer::new_light(cx.uid(), &el.name, LightKind::Point, w, h, dur)),
        HfElementKind::Shape => {
            let (layer, origin) = cx.decorated_box();
            Some(Built { layer, origin, backing: None })
        }
        HfElementKind::Text => Some(cx.text()),
        HfElementKind::Svg => {
            let origin = cx.shape_origin();
            let markup = el.svg_markup.as_deref().unwrap_or("");
            let shapes = svg::shapes(markup, &el.rect, origin, cx.color(), &mut || cx.project.alloc_uid());
            let (layer, origin) = cx.shape_layer(shapes, origin, 0.0);
            Some(Built { layer, origin, backing: None })
        }
        HfElementKind::Image | HfElementKind::Video | HfElementKind::Lottie | HfElementKind::Composition => {
            let image = el.src.as_deref().and_then(|s| assets.get(s)).filter(|i| !i.is_empty());
            let (layer, origin) = match image {
                Some(image) => cx.image(image),
                None => cx.placeholder(),
            };
            Some(Built { layer, origin, backing: None })
        }
    }
}

struct Cx<'a> {
    el: &'a HfElement,
    doc: &'a CompositionDocument,
    project: &'a mut Project,
}

pub(super) fn prop(uid: u64, name: &str, value: PropValue) -> Property {
    Property::new(uid, name, name, value)
}

pub(super) fn group(uid: u64, name: &str, items: Vec<ShapeItem>) -> ShapeItem {
    ShapeItem::Group {
        uid, name: name.to_owned(), enabled: true, blend_mode: BlendMode::Normal, items, transform: ShapeTransform::default(),
    }
}

/// Paint item; gradient points are offset by `at`, the painted box's top-left.
pub(super) fn fill(uid: &mut dyn FnMut() -> u64, paint: &Paint, opacity: f64, fill_rule: FillRule, at: [f64; 2]) -> ShapeItem {
    let alpha = |uid, a: f64| prop(uid, "Opacity", PropValue::Scalar((a * 100.0).clamp(0.0, 100.0)));
    match paint {
        Paint::Solid(c) => ShapeItem::Fill {
            uid: uid(), name: "Fill".to_owned(), enabled: true, blend_mode: BlendMode::Normal,
            color: prop(uid(), "Color", PropValue::Color([c[0], c[1], c[2], 1.0])),
            opacity: alpha(uid(), c[3] * opacity),
            fill_rule,
        },
        Paint::Gradient(g) => {
            let mut point = |name, p: [f64; 2]| prop(uid(), name, PropValue::Vec2([p[0] + at[0], p[1] + at[1]]));
            let (start_point, end_point) = (point("Start Point", g.start), point("End Point", g.end));
            ShapeItem::GradientFill {
                uid: uid(), name: "Gradient Fill".to_owned(), enabled: true, blend_mode: BlendMode::Normal,
                kind: g.kind, start_point, end_point,
                highlight_length: prop(uid(), "Highlight Length", PropValue::Scalar(0.0)),
                highlight_angle: prop(uid(), "Highlight Angle", PropValue::Scalar(0.0)),
                stops: g.stops.clone(),
                opacity: alpha(uid(), opacity),
                fill_rule,
            }
        }
    }
}

pub(super) struct Pen {
    pub width: f64,
    pub color: Rgba,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter: f64,
    pub dashes: Vec<f64>,
    pub dash_offset: f64,
}

pub(super) fn stroke(uid: &mut dyn FnMut() -> u64, pen: &Pen) -> ShapeItem {
    let c = pen.color;
    ShapeItem::Stroke {
        uid: uid(), name: "Stroke".to_owned(), enabled: true, blend_mode: BlendMode::Normal,
        color: prop(uid(), "Color", PropValue::Color([c[0], c[1], c[2], 1.0])),
        opacity: prop(uid(), "Opacity", PropValue::Scalar((c[3] * 100.0).clamp(0.0, 100.0))),
        width: prop(uid(), "Stroke Width", PropValue::Scalar(pen.width)),
        line_cap: pen.cap,
        line_join: pen.join,
        miter_limit: prop(uid(), "Miter Limit", PropValue::Scalar(pen.miter)),
        dashes: pen.dashes.iter().map(|d| prop(uid(), "Dash", PropValue::Scalar(*d))).collect(),
        dash_offset: prop(uid(), "Dash Offset", PropValue::Scalar(pen.dash_offset)),
    }
}

impl<'a> Cx<'a> {
    fn uid(&mut self) -> u64 {
        self.project.alloc_uid()
    }

    fn css(&self, name: &str) -> Option<&'a str> {
        self.el.style.css_raw.get(name).map(String::as_str)
    }

    fn font_size(&self) -> f64 {
        self.el.style.font_size.filter(|v| *v > 0.0).unwrap_or(16.0)
    }

    fn color(&self) -> Rgba {
        self.el.style.color.as_deref().and_then(css::color).unwrap_or([0.0, 0.0, 0.0, 1.0])
    }

    fn size(&self) -> [f64; 2] {
        [self.el.rect.width.max(0.0), self.el.rect.height.max(0.0)]
    }

    /// Box top-left that keeps the box centred on local (0,0) while landing on whole canvas pixels,
    /// so integer CSS positions render without resampling blur.
    fn shape_origin(&self) -> [f64; 2] {
        let [w, h] = self.size();
        let snap = |comp: u32, side: f64| {
            let half = f64::from(comp.max(1)) / 2.0;
            (half - side / 2.0).round() - half
        };
        [snap(self.doc.width, w), snap(self.doc.height, h)]
    }

    fn border(&self) -> Option<(f64, Rgba, bool)> {
        let parts = ["border-width", "border-style", "border-color"].map(|k| self.css(k).unwrap_or(""));
        // Longhands first: the first width and colour found win.
        let all = format!("{} {}", parts.join(" "), self.css("border").unwrap_or(""));
        if parts[1] == "none" {
            return None;
        }
        css::border(&all, self.font_size(), self.color())
    }

    fn radius(&self) -> f64 {
        self.el.style.border_radius.unwrap_or(0.0).max(0.0)
    }

    fn drop_shadow(&mut self, s: &Shadow, knocks_out: bool) -> LayerStyle {
        let [dx, dy] = s.offset;
        let mut scalar = |name, v| prop(self.project.alloc_uid(), name, PropValue::Scalar(v));
        LayerStyle::DropShadow {
            enabled: true,
            blend_mode: BlendMode::Normal,
            opacity: scalar("Opacity", s.color[3] * 100.0),
            use_global_light: false,
            // The engine casts towards (-cos, sin) of the light angle.
            angle: scalar("Angle", dy.atan2(-dx).to_degrees()),
            distance: scalar("Distance", dx.hypot(dy)),
            spread: scalar("Spread", 0.0),
            size: scalar("Size", s.blur),
            noise: scalar("Noise", 0.0),
            layer_knocks_out: knocks_out,
            color: prop(self.project.alloc_uid(), "Color", PropValue::Color([s.color[0], s.color[1], s.color[2], 1.0])),
        }
    }

    fn box_shadow(&self) -> Option<Shadow> {
        css::shadow(self.css("box-shadow")?, self.font_size(), self.color()).filter(|s| s.color[3] > 0.0)
    }
}

fn shadow_pad(s: Option<&Shadow>) -> f64 {
    s.map_or(0.0, |s| (s.offset[0].abs().max(s.offset[1].abs()) + s.blur * 1.5).ceil() + 1.0)
}

impl Cx<'_> {
    /// Rectangle, rounded rectangle or ellipse outline inset by `inset` from the element box.
    fn outline(&mut self, origin: [f64; 2], inset: f64) -> ShapeItem {
        let [w, h] = self.size();
        let radius = self.radius();
        let size = [(w - inset * 2.0).max(0.0), (h - inset * 2.0).max(0.0)];
        let size = prop(self.uid(), "Size", PropValue::Vec2(size));
        let position = prop(self.uid(), "Position", PropValue::Vec2([origin[0] + w / 2.0, origin[1] + h / 2.0]));
        // `border_radius` resolves % against the shorter side, so 50% of an oblong box is only
        // recognisable from the raw value.
        let half = self.css("border-radius").and_then(|v| v.split_whitespace().next()?.strip_suffix('%')?.parse::<f64>().ok());
        if half.is_some_and(|p| p >= 50.0) || (radius > 0.0 && radius * 2.0 >= w.max(h)) && w == h {
            return ShapeItem::Ellipse { uid: self.uid(), name: "Ellipse".to_owned(), enabled: true, size, position, reversed: false };
        }
        let radius = (radius.min(w / 2.0).min(h / 2.0) - inset).max(0.0);
        let roundness = prop(self.uid(), "Roundness", PropValue::Scalar(radius));
        ShapeItem::Rect { uid: self.uid(), name: "Rect".to_owned(), enabled: true, size, position, roundness, reversed: false }
    }

    /// Background and border as shape groups, front first.
    fn box_shapes(&mut self, origin: [f64; 2]) -> Vec<ShapeItem> {
        let [w, h] = self.size();
        let mut out = Vec::new();
        if w <= 0.0 || h <= 0.0 {
            return out;
        }
        let border = self.border().map(|(bw, c, dashed)| (bw.min(w / 2.0).min(h / 2.0), c, dashed));
        let inset = border.map_or(0.0, |b| b.0);
        if let Some((width, color, dashed)) = border {
            let path = self.outline(origin, width / 2.0);
            let pen = Pen {
                width, color, cap: LineCap::Butt, join: LineJoin::Miter, miter: 4.0,
                dashes: if dashed { vec![width * 2.0; 2] } else { Vec::new() }, dash_offset: 0.0,
            };
            let paint = stroke(&mut || self.project.alloc_uid(), &pen);
            out.push(group(self.uid(), "Border", vec![path, paint]));
        }
        let (iw, ih, font) = (w - inset * 2.0, h - inset * 2.0, self.font_size());
        let mut paints = Vec::new();
        for name in ["background-image", "background", "background-color"] {
            if let Some(v) = self.css(name) {
                paints.extend(css::paints(v, iw, ih, font));
            }
        }
        if paints.is_empty()
            && let Some(v) = self.el.style.background.as_deref()
        {
            paints = css::paints(v, iw, ih, font);
        }
        if !paints.is_empty() {
            let mut items = vec![self.outline(origin, 0.0)];
            let at = [origin[0] + inset, origin[1] + inset];
            items.extend(paints.iter().map(|p| fill(&mut || self.project.alloc_uid(), p, 1.0, FillRule::NonZero, at)));
            out.push(group(self.uid(), "Background", items));
        }
        out
    }

    fn decorated_box(&mut self) -> (Layer, [f64; 2]) {
        let origin = self.shape_origin();
        let shapes = self.box_shapes(origin);
        let shadow = self.box_shadow();
        let (mut layer, origin) = self.shape_layer(shapes, origin, shadow_pad(shadow.as_ref()));
        if let Some(s) = shadow {
            layer.layer_styles.push(self.drop_shadow(&s, true));
        }
        (layer, origin)
    }

    /// Shape layers are clipped to a comp-sized canvas, so larger boxes become an image instead.
    fn shape_layer(&mut self, shapes: Vec<ShapeItem>, origin: [f64; 2], pad: f64) -> (Layer, [f64; 2]) {
        let [w, h] = self.size();
        let (cw, ch) = (f64::from(self.doc.width), f64::from(self.doc.height));
        let (bw, bh) = ((w + pad * 2.0).ceil(), (h + pad * 2.0).ceil());
        if (w > cw || h > ch) && bw <= MAX_BAKE && bh <= MAX_BAKE && !shapes.is_empty() {
            let at = [(pad - origin[0]) as f32, (pad - origin[1]) as f32];
            let image = render_shape_layer(&shapes, bw as u32, bh as u32, 0.0, at);
            return (self.footage(image), [pad; 2]);
        }
        let mut layer = Layer::new_shape(self.uid(), &self.el.name, self.doc.width, self.doc.height, self.doc.duration);
        layer.shapes = shapes;
        (layer, origin)
    }

    fn placeholder(&mut self) -> (Layer, [f64; 2]) {
        let origin = self.shape_origin();
        let [w, h] = self.size();
        let mut shapes = Vec::new();
        if w > 0.0 && h > 0.0 {
            let path = self.outline(origin, 0.0);
            let paint = fill(&mut || self.project.alloc_uid(), &Paint::Solid(PLACEHOLDER), 1.0, FillRule::NonZero, origin);
            shapes.push(group(self.uid(), "Placeholder", vec![path, paint]));
        }
        self.shape_layer(shapes, origin, 0.0)
    }

    fn footage(&mut self, image: ImageF32) -> Layer {
        let id = self.uid();
        let mut item = FootageItem::new(id, &self.el.name, self.el.src.as_deref().unwrap_or(""), FootageKind::Still);
        (item.width, item.height) = (image.width, image.height);
        item.cached_image = Some(image);
        let id = self.project.add_item(ProjectItem::Footage(item));
        Layer::new_footage(self.uid(), &self.el.name, id, self.doc.width, self.doc.height, self.doc.duration)
    }

    fn image(&mut self, src: &ImageF32) -> (Layer, [f64; 2]) {
        let [w, h] = self.size().map(|v| v.round().clamp(1.0, MAX_BAKE));
        let shadow = self.box_shadow();
        let pad = shadow_pad(shadow.as_ref()).min(1024.0);
        let mut image = fit(src, w as u32, h as u32, self.css("object-fit").unwrap_or("fill"), pad as u32);
        if self.radius() > 0.0 {
            let path = self.outline([pad; 2], 0.0);
            let white = fill(&mut || self.project.alloc_uid(), &Paint::Solid([1.0; 4]), 1.0, FillRule::NonZero, [0.0; 2]);
            let mask = render_shape_layer(&[path, white], image.width, image.height, 0.0, [0.0; 2]);
            for (p, m) in image.data.as_chunks_mut::<4>().0.iter_mut().zip(mask.data.as_chunks::<4>().0) {
                p[3] *= m[3];
            }
        }
        let mut layer = self.footage(image);
        if let Some(s) = shadow {
            layer.layer_styles.push(self.drop_shadow(&s, true));
        }
        (layer, [pad; 2])
    }
}

/// Draws `src` into a `w` x `h` box surrounded by `pad` transparent pixels, per `object-fit`.
fn fit(src: &ImageF32, w: u32, h: u32, mode: &str, pad: u32) -> ImageF32 {
    if pad == 0 && (src.width, src.height) == (w, h) {
        return src.clone();
    }
    let (sw, sh, bw, bh) = (f64::from(src.width), f64::from(src.height), f64::from(w), f64::from(h));
    let (sx, sy) = (bw / sw, bh / sh);
    let scale = match mode {
        "contain" => [sx.min(sy); 2],
        "cover" => [sx.max(sy); 2],
        "none" => [1.0; 2],
        "scale-down" => [sx.min(sy).min(1.0); 2],
        _ => [sx, sy],
    };
    // Per output pixel: covered source range and its box-filter weight.
    let spans = |n: u32, s: f64, len: f64, max: u32| -> Vec<Vec<(usize, f32)>> {
        let lead = (f64::from(n) - len * s) / 2.0;
        (0..n).map(|i| {
            let (a, b) = ((f64::from(i) - lead) / s, (f64::from(i) + 1.0 - lead) / s);
            let inside = ((b.min(len) - a.max(0.0)) / (b - a)).clamp(0.0, 1.0);
            if inside <= 0.0 {
                return Vec::new();
            }
            let clamp = |v: f64| v.clamp(0.0, f64::from(max - 1)) as usize;
            if s >= 1.0 {
                let c = (a + b) / 2.0 - 0.5;
                let t = c - c.floor();
                return vec![(clamp(c.floor()), ((1.0 - t) * inside) as f32), (clamp(c.floor() + 1.0), (t * inside) as f32)];
            }
            (clamp(a.floor())..=clamp(b.ceil() - 1.0))
                .map(|p| (p, (((p as f64 + 1.0).min(b) - (p as f64).max(a)).max(0.0) / (b - a)) as f32))
                .collect()
        }).collect()
    };
    let (xs, ys) = (spans(w, scale[0], sw, src.width), spans(h, scale[1], sh, src.height));
    let mut out = ImageF32::new(w + pad * 2, h + pad * 2);
    for (y, rows) in ys.iter().enumerate() {
        for (x, cols) in xs.iter().enumerate() {
            let mut sum = [0.0f32; 4];
            for &(py, wy) in rows {
                for &(px, wx) in cols {
                    let i = (py * src.width as usize + px) * 4;
                    let Some(&[r, g, b, a]) = src.data.get(i..i + 4) else { continue };
                    let k = wx * wy;
                    sum = [sum[0] + r * a * k, sum[1] + g * a * k, sum[2] + b * a * k, sum[3] + a * k];
                }
            }
            if sum[3] > 0.0 {
                let a = sum[3];
                out.set_pixel(x as u32 + pad, y as u32 + pad, [sum[0] / a, sum[1] / a, sum[2] / a, a.min(1.0)]);
            }
        }
    }
    out
}

impl Cx<'_> {
    fn text(&mut self) -> Built {
        let font = self.font_size();
        let style = &self.el.style;
        let raw = self.el.text.as_deref().unwrap_or("");
        let caps = self.css("text-transform").unwrap_or("none");
        let text = match caps {
            "uppercase" => raw.to_uppercase(),
            "lowercase" => raw.to_lowercase(),
            _ => raw.to_owned(),
        };
        let mut layer = Layer::new_text(self.project.alloc_uid(), &self.el.name, text, self.doc.width, self.doc.height, self.doc.duration);

        let [w, h] = self.size();
        let border = self.border().map_or(0.0, |b| b.0);
        let sides = self.padding(font, w);
        let [top, right, bottom, left] = sides.map(|p| p + border);
        if let Some(doc) = layer.text.as_mut() {
            doc.font_family = family(style.font_family.as_deref().unwrap_or("sans-serif"));
            doc.font_style = style_name(style.font_weight.unwrap_or(400), self.css("font-style"));
            doc.font_size = font;
            doc.fill_color = self.color();
            doc.all_caps = caps == "uppercase";
            doc.align = match style.text_align.as_deref() {
                Some("center") => TextAlign::Center,
                Some("right" | "end") => TextAlign::Right,
                Some("justify") => TextAlign::JustifyLeft,
                _ => TextAlign::Left,
            };
            doc.tracking = self.css("letter-spacing").and_then(|v| css::length(v, font, font)).unwrap_or(0.0) / font * 1000.0;
            let line = self.css("line-height").unwrap_or("normal");
            let leading = line.parse::<f64>().ok().map(|v| v * font).or_else(|| css::length(line, font, font));
            doc.leading = Some(leading.filter(|v| *v > 0.0).unwrap_or(font * 1.2));
            doc.box_size = Some([(w - left - right).max(1.0), (h - top - bottom).max(1.0)]);
            let short = self.css("-webkit-text-stroke").unwrap_or("");
            let [sw, sc] = ["-webkit-text-stroke-width", "-webkit-text-stroke-color"].map(|k| self.css(k).unwrap_or(""));
            if !(short.is_empty() && sw.is_empty())
                && let Some((width, color, _)) = css::border(&format!("solid {sw} {sc} {short}"), font, self.color())
            {
                doc.apply_stroke = true;
                doc.stroke_width = width;
                doc.stroke_color = color;
                doc.stroke_over_fill = true;
            }
        }
        let shadow = self.css("text-shadow").and_then(|v| css::shadow(v, font, self.color())).filter(|s| s.color[3] > 0.0);
        if let Some(s) = shadow {
            layer.layer_styles.push(self.drop_shadow(&s, false));
        }
        let (backing, origin) = self.decorated_box();
        let drawn = !backing.shapes.is_empty() || backing.source_id.is_some();
        Built { layer, origin: [-left, -top], backing: drawn.then_some((backing, origin)) }
    }

    /// Top, right, bottom, left.
    fn padding(&self, font: f64, basis: f64) -> [f64; 4] {
        let v: Vec<f64> = split_top(self.css("padding").unwrap_or(""), char::is_whitespace)
            .iter()
            .map(|t| css::length(t, basis, font).unwrap_or(0.0))
            .collect();
        let at = |i: usize| v.get(i).copied();
        let top = at(0).unwrap_or(0.0);
        let right = at(1).unwrap_or(top);
        let all = [top, right, at(2).unwrap_or(top), at(3).unwrap_or(right)];
        let mut names = ["padding-top", "padding-right", "padding-bottom", "padding-left"].into_iter().zip(all);
        std::array::from_fn(|_| {
            names.next().map_or(0.0, |(n, d)| self.css(n).and_then(|v| css::length(v, basis, font)).unwrap_or(d)).max(0.0)
        })
    }
}

fn family(list: &str) -> String {
    let first = split_top(list, |c| c == ',').first().map_or("", |f| f.trim_matches(['"', '\'']));
    match first {
        "" | "sans-serif" | "system-ui" | "-apple-system" | "ui-sans-serif" => "Inter",
        "monospace" | "ui-monospace" => "JetBrains Mono",
        f => f,
    }
    .to_owned()
}

fn style_name(weight: u32, slant: Option<&str>) -> String {
    let name = match weight {
        0..150 => "Thin",
        150..250 => "ExtraLight",
        250..350 => "Light",
        350..450 => "Regular",
        450..550 => "Medium",
        550..650 => "SemiBold",
        650..750 => "Bold",
        750..850 => "ExtraBold",
        _ => "Black",
    };
    match slant {
        Some("italic" | "oblique") if name == "Regular" => "Italic".to_owned(),
        Some("italic" | "oblique") => format!("{name} Italic"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rattlefx_engine::compositor::RenderOptions;
    use rattlefx_engine::model::FrameRate;
    use rattlefx_engine::session::StudioSession;

    use super::*;

    const BG: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

    /// Compiles the children of a 400x300 white composition, placing each box at its CSS rect.
    fn render(body: &str, assets: &Assets) -> ImageF32 {
        let html = format!("<div data-composition-id=\"c\" data-width=\"400\" data-height=\"300\" data-duration=\"1\">{body}</div>");
        let doc = super::super::parse::parse_html(&html).unwrap();
        let mut project = Project::new("t");
        project.set_bits_per_channel(32).unwrap();
        let comp = project.create_comp("c", 400, 300, FrameRate::from_f64(30.0), 1.0);
        let mut layers = vec![Layer::new_solid(project.alloc_uid(), "bg", 400, 300, [1.0; 4], 1.0)];
        for el in &doc.elements {
            let built = build(el, &doc, assets, &mut project).unwrap();
            for (mut layer, o) in built.backing.into_iter().chain([(built.layer, built.origin)]) {
                layer.transform.anchor_point.value = PropValue::Vec3([0.0; 3]);
                layer.transform.position.value = PropValue::Vec3([el.rect.x - o[0], el.rect.y - o[1], 0.0]);
                layers.push(layer);
            }
        }
        layers.reverse();
        project.comp_by_id_mut(comp).unwrap().layers = layers;
        let mut session = StudioSession::new();
        session.project = project;
        session.render_frame_at(comp, 0.0, &RenderOptions::default()).unwrap().color
    }

    #[track_caller]
    fn near(img: &ImageF32, x: i32, y: i32, want: [f32; 4], tol: f32) {
        let got = img.get_pixel(x, y);
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= tol), "({x},{y}): got {got:?}, want {want:?}");
    }

    fn rgb(r: u8, g: u8, b: u8) -> [f32; 4] {
        [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
    }

    #[test]
    fn shape_fill_border_and_radius_match_css_pixels() {
        let img = render(
            r#"<div style="left:21px;top:30px;width:101px;height:60px;background:#3366cc;border:4px solid #ff8000"></div>
               <div style="left:200px;top:30px;width:80px;height:80px;background:teal;border-radius:50%"></div>
               <div style="left:-50px;top:200px;width:600px;height:40px;background:linear-gradient(to right,#f00,#00f)"></div>"#,
            &Assets::new(),
        );
        near(&img, 70, 60, rgb(0x33, 0x66, 0xcc), 0.002);
        for (x, y) in [(21, 60), (24, 60), (121, 60), (70, 30), (70, 89)] {
            near(&img, x, y, rgb(0xff, 0x80, 0), 0.01);
        }
        for (x, y) in [(20, 60), (122, 60), (70, 29), (70, 90), (203, 33), (276, 106)] {
            near(&img, x, y, BG, 0.01);
        }
        near(&img, 25, 60, rgb(0x33, 0x66, 0xcc), 0.01);
        near(&img, 240, 70, rgb(0, 128, 128), 0.002);
        // Wider than the composition: not clipped, gradient still spans the full 600px box.
        near(&img, 1, 220, [1.0 - 51.5 / 600.0, 0.0, 51.5 / 600.0, 1.0], 0.01);
        near(&img, 398, 220, [1.0 - 448.5 / 600.0, 0.0, 448.5 / 600.0, 1.0], 0.01);
    }

    #[test]
    fn gradient_ends_and_shadow_direction() {
        let img = render(
            r#"<div style="left:20px;top:20px;width:100px;height:200px;background:linear-gradient(#ff0000,#0000ff)"></div>
               <div style="left:200px;top:50px;width:80px;height:80px;background:#fff;box-shadow:20px 10px 0 rgba(0,0,0,.5)"></div>"#,
            &Assets::new(),
        );
        near(&img, 70, 21, rgb(255, 0, 0), 0.015);
        near(&img, 70, 218, rgb(0, 0, 255), 0.015);
        near(&img, 70, 120, [0.5, 0.0, 0.5, 1.0], 0.01);
        near(&img, 290, 135, [0.5, 0.5, 0.5, 1.0], 0.01);
        near(&img, 190, 90, BG, 0.01);
        near(&img, 290, 55, BG, 0.01);
        near(&img, 240, 90, BG, 0.01);
    }

    #[test]
    fn images_honour_object_fit_and_missing_ones_are_grey() {
        // Left half red, right half green, 40x20.
        let mut src = ImageF32::filled(40, 20, [1.0, 0.0, 0.0, 1.0]);
        for (x, y) in (20..40).flat_map(|x| (0..20).map(move |y| (x, y))) {
            src.set_pixel(x, y, [0.0, 1.0, 0.0, 1.0]);
        }
        let assets = Assets::from([("a.png".to_owned(), Arc::new(src))]);
        let img = render(
            r#"<img src="a.png" style="left:0;top:0;width:100px;height:100px;object-fit:contain">
               <img src="a.png" style="left:100px;top:0;width:100px;height:100px;object-fit:cover">
               <img src="a.png" style="left:200px;top:0;width:100px;height:100px">
               <img src="b.png" style="left:300px;top:0;width:100px;height:100px">"#,
            &assets,
        );
        near(&img, 50, 10, BG, 0.0);
        near(&img, 10, 50, rgb(255, 0, 0), 0.01);
        near(&img, 110, 5, rgb(255, 0, 0), 0.01);
        near(&img, 190, 95, rgb(0, 255, 0), 0.01);
        near(&img, 210, 5, rgb(255, 0, 0), 0.01);
        near(&img, 350, 50, [0.5, 0.5, 0.5, 1.0], 0.01);
    }

    #[test]
    fn svg_view_box_groups_transforms_and_arcs() {
        let img = render(
            r##"<svg viewBox="10 10 100 100" style="left:100px;top:50px;width:200px;height:200px">
                <g fill="#00f" transform="translate(10 10)"><rect width="20" height="20"/>
                <rect x="10" width="20" height="20" fill="red" transform="translate(40)"/></g>
                <path d="M30 80a20 20 0 0140 0z" fill="lime"/>
                <line x1="10" y1="105" x2="110" y2="105" stroke="#000" stroke-width="4"/></svg>"##,
            &Assets::new(),
        );
        near(&img, 105, 55, rgb(0, 0, 255), 0.01);
        near(&img, 145, 55, BG, 0.01);
        near(&img, 210, 60, rgb(255, 0, 0), 0.01);
        near(&img, 180, 160, rgb(0, 255, 0), 0.01);
        near(&img, 180, 145, BG, 0.01);
        near(&img, 200, 240, rgb(0, 0, 0), 0.01);
    }

    #[test]
    fn svg_round_joins_and_caps_are_solid() {
        let img = render(
            r##"<svg viewBox="0 0 100 100" style="left:0;top:0;width:200px;height:200px"><path d="M20 80V20H80" fill="none"
                stroke="#000" stroke-width="16" stroke-linejoin="round" stroke-linecap="round"/></svg>"##,
            &Assets::new(),
        );
        for (x, y) in [(40, 40), (44, 36), (36, 44), (44, 44), (40, 154), (40, 170), (154, 40), (170, 40)] {
            near(&img, x, y, rgb(0, 0, 0), 0.01);
        }
        near(&img, 26, 26, BG, 0.01);
    }

    #[test]
    fn text_document_and_backing() {
        let html = r#"<div data-composition-id="c" data-width="400" data-height="300" data-duration="1"><div
            style="left:10px;top:20px;width:200px;height:80px;padding:10px 20px;background:navy;color:#fff;font:700 40px/1.5 'JetBrains Mono',serif;letter-spacing:.1em;text-align:center;text-transform:uppercase">Hey</div></div>"#;
        let doc = super::super::parse::parse_html(html).unwrap();
        let built = build(&doc.elements[0], &doc, &Assets::new(), &mut Project::new("t")).unwrap();
        let t = built.layer.text.unwrap();
        assert_eq!((t.text.as_str(), t.font_family.as_str(), t.font_style.as_str()), ("HEY", "JetBrains Mono", "Bold"));
        assert_eq!((t.leading, t.box_size, t.align), (Some(60.0), Some([160.0, 60.0]), TextAlign::Center));
        assert!((t.tracking - 100.0).abs() < 1e-9);
        assert_eq!(built.origin, [-20.0, -10.0]);
        assert!(built.backing.is_some());
    }

    #[test]
    #[ignore = "writes /tmp/content_sheet.png for eyeballing"]
    fn sheet() {
        let img = render(
            r##"<div style="left:20px;top:20px;width:120px;height:80px;border-radius:16px;background:linear-gradient(135deg,#f0f,#0ff);border:4px solid #222;box-shadow:8px 8px 12px rgba(0,0,0,.5)"></div>
               <div style="left:160px;top:20px;width:100px;height:100px;border-radius:50%;background:radial-gradient(circle,yellow,red 60%,transparent)"></div>
               <div style="left:20px;top:130px;width:200px;height:60px;padding:8px;background:navy;color:#fff;font-size:32px;text-align:center">Hello box</div>
               <svg viewBox="0 0 24 24" style="left:280px;top:20px;width:100px;height:100px"><path fill="none" stroke="crimson" stroke-width="2" stroke-linejoin="round" d="M12 2l3 7 7 .5-5.500 4.500 2 7.500L12 17l-6.500 4.500 2-7.500L2 9.500 9 9z"/><circle cx="12" cy="12" r="2" fill="green"/></svg>
               <div style="left:-100px;top:220px;width:600px;height:50px;background:repeating-linear-gradient(red,blue),linear-gradient(90deg,#000,#fff)"></div>"##,
            &Assets::new(),
        );
        std::fs::write("/tmp/content_sheet.png", rattlefx_engine::export::encode_png(&img).unwrap()).unwrap();
    }
}
