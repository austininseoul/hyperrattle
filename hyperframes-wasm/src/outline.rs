//! Vector text for environments without a font directory.

mod font;
mod layout;

use rattlefx_engine::model::{
    BezierPath, BlendMode, Comp, FillRule, Layer, LayerKind, LineCap, LineJoin, Project, ProjectItem, PropValue,
    Property, ShapeItem, TextDocument, Transform,
};

use font::Font;

/// Replaces text layers with vector glyph outlines from the embedded Inter / JetBrains Mono faces.
///
/// The engine's global font library only loads from disk, so on wasm32 it would fall back to
/// 8x12 bitmap glyphs. Rendering goes through this copy; the live project keeps editable text.
///
/// Text that changes over time (animators, keyframed or scripted source text)
/// and puppet-warped text stay text layers.
pub fn outline_text(project: &Project) -> Project {
    let mut project = project.clone();
    for item in &mut project.items {
        if let ProjectItem::Comp(comp) = item {
            outline_comp(comp);
        }
    }
    project
}

/// Width in px of the widest line of `text`, with the metrics [`outline_text`] lays out with.
/// `tracking` is in thousandths of an em and, like CSS `letter-spacing`, follows every character.
pub fn text_width(family: &str, style: &str, size: f64, tracking: f64, text: &str) -> f64 {
    Font::select(family, style, false).map_or(0.0, |font| layout::text_width(&font, size, tracking, text))
}

fn has_expression(property: &Property) -> bool {
    property.expression_enabled && property.expression.is_some()
}

fn is_static(layer: &Layer, doc: &TextDocument) -> bool {
    doc.animators.is_empty()
        && !doc.source_text.is_animated()
        && !has_expression(&doc.source_text)
        && layer.puppet.is_none()
}

fn outline_comp(comp: &mut Comp) {
    let half = [f64::from(comp.width) / 2.0, f64::from(comp.height) / 2.0];
    for index in 0..comp.layers.len() {
        let layer = &comp.layers[index];
        let Some(doc) = layer.text.as_ref().filter(|doc| layer.kind == LayerKind::Text && is_static(layer, doc)) else {
            continue;
        };
        let Some(font) = Font::select(&doc.font_family, &doc.font_style, doc.faux_bold) else {
            continue;
        };
        let contours = layout::contours(&font, doc, &doc.text_at(0.0));

        // A shape layer draws on a comp-sized canvas with local (0, 0) in the middle, so the ink
        // is centred there and the anchor moves with it. An expression would overwrite the moved
        // anchor (or a child's moved position), so those layers stay where they are.
        let uid = layer.uid;
        let pinned = has_expression(&layer.transform.anchor_point)
            || comp.layers.iter().any(|l| l.parent_id == Some(uid) && position_has_expression(&l.transform));
        let shift = if pinned { [0.0; 2] } else { centring_shift(&contours, half) };
        let shapes = shape_items(doc, contours, shift);

        let layer = &mut comp.layers[index];
        layer.kind = LayerKind::Shape;
        layer.text = None;
        layer.shapes = shapes;
        offset(&mut layer.transform.anchor_point, shift);
        // Masks are evaluated in canvas px, not in layer-local px.
        for mask in &mut layer.masks {
            offset(&mut mask.path, [shift[0] + half[0], shift[1] + half[1]]);
        }
        for child in comp.layers.iter_mut().filter(|l| l.parent_id == Some(uid)) {
            offset_position(&mut child.transform, shift);
        }
    }
}

/// Translation that centres the ink, snapped so the text origin lands on a whole canvas pixel at
/// full, half and quarter resolution and the layer is not resampled.
fn centring_shift(contours: &[BezierPath], half: [f64; 2]) -> [f64; 2] {
    let ink = contours.iter().filter_map(BezierPath::bounds).reduce(|a, b| {
        [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
    });
    ink.map_or([0.0; 2], |b| {
        [0, 1].map(|d| ((half[d] - (b[d] + b[d + 2]) / 2.0) / 4.0).round() * 4.0 - half[d])
    })
}

fn shape_items(doc: &TextDocument, contours: Vec<BezierPath>, shift: [f64; 2]) -> Vec<ShapeItem> {
    let property = |name: &str, value: PropValue| Property::new(0, name, "", value);
    let fill = (doc.apply_fill).then(|| ShapeItem::Fill {
        uid: 1,
        name: "Fill".to_owned(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        color: property("Color", PropValue::Color(doc.fill_color)),
        opacity: property("Opacity", PropValue::Scalar(100.0)),
        fill_rule: FillRule::NonZero,
    });
    let stroke = (doc.apply_stroke && doc.stroke_width > 0.0).then(|| ShapeItem::Stroke {
        uid: 2,
        name: "Stroke".to_owned(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        color: property("Color", PropValue::Color(doc.stroke_color)),
        opacity: property("Opacity", PropValue::Scalar(100.0)),
        width: property("Stroke Width", PropValue::Scalar(doc.stroke_width)),
        line_cap: LineCap::Butt,
        line_join: LineJoin::Miter,
        miter_limit: property("Miter Limit", PropValue::Scalar(4.0)),
        dashes: Vec::new(),
        dash_offset: property("Offset", PropValue::Scalar(0.0)),
    });
    // All contours share one paint list, so a counter's opposite winding cuts a hole. The first
    // paint in the list ends up on top.
    let paints = if doc.stroke_over_fill { [stroke, fill] } else { [fill, stroke] };
    let paths = (3..).zip(contours).map(|(uid, mut path)| {
        translate(&mut path, shift);
        ShapeItem::Path {
            uid,
            name: String::new(),
            enabled: true,
            path: property("", PropValue::Path(path)),
            reversed: false,
        }
    });
    paints.into_iter().flatten().chain(paths).collect()
}

fn translate(path: &mut BezierPath, by: [f64; 2]) {
    for vertex in &mut path.vertices {
        vertex.pos[0] += by[0];
        vertex.pos[1] += by[1];
    }
}

/// Moves a point or path property, keyframes included.
fn offset(property: &mut Property, by: [f64; 2]) {
    let values = std::iter::once(&mut property.value).chain(property.keyframes.iter_mut().map(|k| &mut k.value));
    for value in values {
        match value {
            PropValue::Vec2([x, y]) | PropValue::Vec3([x, y, _]) => {
                *x += by[0];
                *y += by[1];
            }
            PropValue::Path(path) => translate(path, by),
            _ => {}
        }
    }
}

fn position_has_expression(transform: &Transform) -> bool {
    let separated = [&transform.position_x, &transform.position_y];
    has_expression(&transform.position) || separated.into_iter().flatten().any(has_expression)
}

fn offset_position(transform: &mut Transform, by: [f64; 2]) {
    offset(&mut transform.position, by);
    for (axis, delta) in [(&mut transform.position_x, by[0]), (&mut transform.position_y, by[1])] {
        let Some(axis) = axis else { continue };
        for value in std::iter::once(&mut axis.value).chain(axis.keyframes.iter_mut().map(|k| &mut k.value)) {
            if let PropValue::Scalar(v) = value {
                *v += delta;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rattlefx_engine::model::{FrameRate, ImageF32, Mask, TextAlign};
    use rattlefx_engine::session::StudioSession;

    use super::*;

    const BOX_AT: [f64; 2] = [40.0, 30.0];

    fn text_layer(text: &str, edit: impl FnOnce(&mut TextDocument)) -> Layer {
        let mut layer = Layer::new_text(7, "t", text, 640, 360, 1.0);
        layer.transform.position.value = PropValue::Vec3([BOX_AT[0], BOX_AT[1], 0.0]);
        layer.transform.anchor_point.value = PropValue::Vec3([0.0; 3]);
        let doc = layer.text.as_mut().unwrap();
        doc.font_family = "Inter".to_owned();
        doc.font_style = "Regular".to_owned();
        doc.font_size = 100.0;
        doc.fill_color = [1.0; 4];
        doc.apply_fill = true;
        doc.apply_stroke = false;
        doc.box_size = Some([560.0, 300.0]);
        edit(doc);
        layer
    }

    fn outlined(layers: Vec<Layer>) -> Project {
        let mut comp = Comp::new(1, "c", 640, 360, FrameRate::default(), 1.0);
        comp.bg_color = [0.0, 0.0, 0.0, 1.0];
        comp.layers = layers;
        let mut project = Project::new("p");
        project.items.push(ProjectItem::Comp(comp));
        outline_text(&project)
    }

    fn render(layers: Vec<Layer>) -> ImageF32 {
        let mut session = StudioSession::new();
        session.project = outlined(layers);
        session.render_frame_at(1, 0.0, &Default::default()).unwrap().color
    }

    fn lit(image: &ImageF32, x: usize, y: usize) -> bool {
        image.data[(y * image.width as usize + x) * 4] > 0.5
    }

    /// `[left, top, right, bottom]` of lit pixels in rows `rows`.
    fn ink(image: &ImageF32, rows: std::ops::Range<usize>) -> [f64; 4] {
        let mut b = [f64::MAX, f64::MAX, 0.0, 0.0];
        for y in rows {
            for x in (0..image.width as usize).filter(|&x| lit(image, x, y)) {
                let (x, y) = (x as f64, y as f64);
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1.0), b[3].max(y + 1.0)];
            }
        }
        b
    }

    fn assert_near(actual: [f64; 4], expected: [f64; 4]) {
        assert!(actual.iter().zip(expected).all(|(a, e)| (a - e).abs() <= 1.0), "{actual:?} vs {expected:?}");
    }

    #[test]
    fn capital_ink_matches_font_metrics_at_the_box_position() {
        let font = Font::select("Inter", "Regular", false).unwrap();
        let glyph = font.face.glyph_bounding_box(font.glyph('H')).unwrap();
        let px = |units: i16| f64::from(units) * 100.0 / font.units_per_em();
        let (ascent, descent) = font.vertical_metrics();
        let baseline = BOX_AT[1] + (120.0 - (ascent + descent) * 100.0) / 2.0 + ascent * 100.0;
        assert_near(
            ink(&render(vec![text_layer("H", |_| {})]), 0..360),
            [BOX_AT[0] + px(glyph.x_min), baseline - px(glyph.y_max), BOX_AT[0] + px(glyph.x_max), baseline],
        );
    }

    #[test]
    fn counters_are_holes() {
        let image = render(vec![text_layer("O", |_| {})]);
        let [left, top, right, bottom] = ink(&image, 0..360);
        let middle = ((top + bottom) / 2.0) as usize;
        assert!(!lit(&image, ((left + right) / 2.0) as usize, middle));
        assert!(lit(&image, left as usize + 4, middle));
    }

    #[test]
    fn wrapped_lines_are_centred_and_browser_measured_boxes_do_not_reflow() {
        let measured = text_width("Inter", "Regular", 60.0, 0.0, "HIIH HOOH");
        let layer = |width: f64| {
            text_layer("HIIH HOOH", |doc| {
                doc.font_size = 60.0;
                doc.align = TextAlign::Center;
                doc.box_size = Some([width, 200.0]);
            })
        };
        let one_line = ink(&render(vec![layer(measured - 0.4)]), 0..360);
        assert!(one_line[3] < BOX_AT[1] + 72.0, "{one_line:?}");

        let image = render(vec![layer(measured - 5.0)]);
        let centre = BOX_AT[0] + (measured - 5.0) / 2.0;
        for rows in [30..102, 102..174] {
            let [left, _, right, _] = ink(&image, rows);
            assert!(((left + right) / 2.0 - centre).abs() <= 1.0, "{left}..{right} around {centre}");
        }
        assert_eq!(ink(&image, 174..360)[2], 0.0);
    }

    #[test]
    fn kerning_tightens_pairs() {
        let width = |text| text_width("Inter", "Regular", 100.0, 0.0, text);
        assert!(width("AV") < width("A") + width("V") - 2.0);
        assert_eq!(text_width("Menlo", "Bold", 100.0, 0.0, "AV"), 120.0);
    }

    #[test]
    fn children_and_masks_keep_their_comp_position() {
        let mut parent = text_layer("HHHH", |_| {});
        // Layer-local px: only the left 60 px of the box stay visible.
        parent.masks.push(Mask::new(9, "m", BezierPath::rect(0.0, 0.0, 60.0, 300.0)));
        let masked = ink(&render(vec![parent.clone()]), 0..360);
        assert!((masked[2] - (BOX_AT[0] + 60.0)).abs() <= 1.0, "{masked:?}");

        parent.enabled = false;
        let mut child = Layer::new_solid(8, "s", 10, 10, [1.0; 4], 1.0);
        child.parent_id = Some(7);
        child.transform.anchor_point.value = PropValue::Vec3([0.0; 3]);
        child.transform.position.value = PropValue::Vec3([5.0, 6.0, 0.0]);
        assert_near(ink(&render(vec![child, parent]), 0..360), [45.0, 36.0, 55.0, 46.0]);
    }

    #[test]
    fn animated_source_text_stays_a_text_layer() {
        let layer = text_layer("a", |doc| {
            doc.source_text.add_keyframe(0.5, PropValue::Text("b".to_owned()));
        });
        assert_eq!(outlined(vec![layer]).comp_by_id(1).unwrap().layers[0].kind, LayerKind::Text);
    }
}
