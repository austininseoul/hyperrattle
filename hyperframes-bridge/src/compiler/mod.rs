//! [`CompositionDocument`] -> RattleFX [`Project`]: stacking, grouping, transforms, keyframes, mattes, 3D.
//!
//! Every layer list in this module is ordered bottom-to-top and lives in *stage space*: with no parent, its layers
//! show the element where CSS lays it out. Rigs keep that invariant because their anchor equals their position at
//! rest, and precomps keep it by anchoring their contents' offset at the stage origin.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use rattlefx_engine::model::property::Keyframe;
use rattlefx_engine::model::{
    BezierPath, BlendMode, FrameRate, Layer, LayerKind, Mask, Project, PropValue, Property, TrackMatteType,
};
use serde_json::Value;

use crate::anim::{apply_combined, apply_track, interpolate, sample_track};
use crate::api::{
    BridgeError, CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfElement, HfElementKind, HfKeyframeSpec,
    HfRect,
};
use crate::css::cascade::computed_from_raw;
use crate::css::color::parse_color;
use crate::css::values::{UnitCtx, parse_filters};
use crate::css::{ComputedStyle, Display, FilterFn, Position};
use crate::vfx::{effects, filters, masks, scene3d, styles};

pub mod paint;

use paint::{PaintCx, paint_element};

const MAX_DEPTH: usize = 128;
/// The engine stops rendering nested compositions at this depth.
const MAX_COMP_DEPTH: usize = 8;
const TRANSFORM_TRACKS: [&str; 13] = [
    "x", "y", "z", "xPercent", "yPercent", "scaleX", "scaleY", "rotation", "rotationX", "rotationY", "skewX", "skewY",
    "left",
];

type Tracks<'a> = BTreeMap<&'a str, Vec<HfKeyframeSpec>>;

/// Compiles a document; the diagnostics describe degraded features (missing assets, no video codec, ...).
pub fn compile(doc: &CompositionDocument) -> Result<(Project, Vec<HfDiagnostic>), BridgeError> {
    compile_with_cache(doc, None, 2.0)
}

/// Compiles a document using an optional shared [`crate::frame_stream::MediaCache`] and SVG raster scale.
pub fn compile_with_cache(
    doc: &CompositionDocument,
    media_cache: Option<&crate::frame_stream::MediaCache>,
    svg_scale: f64,
) -> Result<(Project, Vec<HfDiagnostic>), BridgeError> {
    if doc.width == 0 || doc.height == 0 {
        return Err(BridgeError::new("invalid-size", "composition width and height must be positive"));
    }
    if !(doc.fps.is_finite() && doc.fps > 0.0 && doc.duration.is_finite() && doc.duration > 0.0) {
        return Err(BridgeError::new("invalid-timing", "composition fps and duration must be positive"));
    }
    let mut project = Project::new(doc.composition_id.clone());
    project.set_bits_per_channel(32).map_err(|e| BridgeError::new("engine", e))?;
    let main =
        project.create_comp(doc.composition_id.clone(), doc.width, doc.height, FrameRate::from_f64(doc.fps), doc.duration);
    project.active_comp_id = Some(main);

    let viewport = (f64::from(doc.width), f64::from(doc.height));
    let by_id: HashMap<&str, usize> = doc.elements.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, el) in doc.elements.iter().enumerate() {
        let parent = el.parent.as_deref().and_then(|p| by_id.get(p).copied()).filter(|p| *p != i);
        children.entry(parent).or_default().push(i);
    }
    let mut c = Compiler {
        doc,
        media_cache,
        svg_scale,
        project,
        diags: Vec::new(),
        styles: doc.elements.iter().map(|e| computed_from_raw(&e.style.css_raw, viewport)).collect(),
        children,
        mattes: HashMap::new(),
        matte_sources: HashSet::new(),
        scene: Vec::new(),
        has_camera: false,
        viewport,
        pending_mattes: Vec::new(),
    };
    c.resolve_mattes(&by_id);
    c.build_scene();

    let mut layers = c.background(main);
    let window = Scope { start: 0.0, end: doc.duration, ..Scope::default() };
    layers.extend(c.emit_children(None, &window));
    layers.extend(c.scene.clone());
    layers.reverse();
    if let Some(comp) = c.project.comp_by_id_mut(main) {
        comp.layers = layers;
    }
    if comp_depth(&c.project, main, 0) > MAX_COMP_DEPTH {
        c.diag(None, "group-depth", "effect groups are nested deeper than the engine renders".into());
    }
    Ok((c.project, c.diags))
}

fn comp_depth(p: &Project, id: u64, depth: usize) -> usize {
    if depth > MAX_COMP_DEPTH {
        return depth;
    }
    let sub = p.comp_by_id(id).into_iter().flat_map(|c| &c.layers);
    1 + sub.filter(|l| l.kind == LayerKind::Precomp).filter_map(|l| l.source_id).map(|s| comp_depth(p, s, depth + 1)).max().unwrap_or(0)
}

/// Inherited emission state.
#[derive(Clone, Copy, Default)]
struct Scope {
    start: f64,
    end: f64,
    depth: usize,
    /// Some ancestor is transformed, so the stage edge no longer hides its overflow.
    moved: bool,
    /// An ancestor's `visible` track already governs the inherited `visibility: hidden`.
    visibility_handled: bool,
}

struct Compiler<'a> {
    doc: &'a CompositionDocument,
    media_cache: Option<&'a crate::frame_stream::MediaCache>,
    svg_scale: f64,
    project: Project,
    diags: Vec<HfDiagnostic>,
    styles: Vec<ComputedStyle>,
    children: HashMap<Option<usize>, Vec<usize>>,
    mattes: HashMap<usize, (TrackMatteType, usize)>,
    matte_sources: HashSet<usize>,
    /// Cameras and lights; cloned into every precomp that holds 3D layers.
    scene: Vec<Layer>,
    has_camera: bool,
    viewport: (f64, f64),
    /// Matte layers of the element being emitted; they join its layers once its own transform is applied.
    pending_mattes: Vec<Layer>,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').parse().ok()))
}

fn tracks_of(el: &HfElement) -> Tracks<'_> {
    let mut out = Tracks::new();
    for k in el.keyframes.iter().filter(|k| k.time.is_finite()) {
        out.entry(k.property.as_str()).or_default().push(k.clone());
    }
    for keys in out.values_mut() {
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    }
    out
}

fn keys<'t>(t: &'t Tracks<'_>, name: &str) -> &'t [HfKeyframeSpec] {
    t.get(name).map_or(&[], Vec::as_slice)
}

fn set_expr(p: &mut Property, code: &str) {
    p.expression = Some(code.to_string());
    p.expression_enabled = true;
}

fn is_const(p: &Property, v: f64) -> bool {
    !p.is_animated() && p.expression.is_none() && p.value.to_components().iter().all(|c| (c - v).abs() < 1e-9)
}

/// The layer is only placed, so another placement can be composed into its anchor.
fn transform_free(l: &Layer) -> bool {
    let t = &l.transform;
    let fixed = |p: &Property| !p.is_animated() && p.expression.is_none();
    l.parent_id.is_none()
        && !l.is_3d
        && l.kind != LayerKind::Adjustment
        && !t.position.dimensions_separated
        && fixed(&t.anchor_point)
        && fixed(&t.position)
        && is_const(&t.scale, 100.0)
        && [&t.orientation, &t.x_rotation, &t.y_rotation, &t.z_rotation].iter().all(|p| is_const(p, 0.0))
}

/// Opacity, blending, styles and mattes are still unused.
fn compositing_free(l: &Layer) -> bool {
    is_const(&l.transform.opacity, 100.0)
        && l.blend_mode == BlendMode::Normal
        && l.layer_styles.is_empty()
        && l.track_matte == TrackMatteType::None
}

/// Shortens a layer to where its opacity can be non-zero, as the engine renders fully transparent layers too.
/// `false` when it never shows.
fn trim_transparent(l: &mut Layer) -> bool {
    if !l.enabled && l.audio_enabled {
        return true;
    }
    let p = &l.transform.opacity;
    if p.expression.is_some() {
        return true;
    }
    let zero = |v: &PropValue| v.as_f64().is_some_and(|v| v <= 0.0);
    if !p.is_animated() {
        return !zero(&p.value);
    }
    let Some(first) = p.keyframes.iter().position(|k| !zero(&k.value)) else { return false };
    if let Some(k) = first.checked_sub(1).and_then(|i| p.keyframes.get(i)) {
        l.in_point = l.in_point.max(k.time);
    }
    let last = p.keyframes.iter().rposition(|k| !zero(&k.value)).unwrap_or(first);
    if let Some(k) = p.keyframes.get(last + 1) {
        l.out_point = l.out_point.min(k.time);
    }
    l.out_point > l.in_point
}

/// `track_matte` sources sit disabled beside the layers they cut out.
fn sole(layers: &[Layer]) -> bool {
    layers.len() == 1
}

fn translate_path(mut p: BezierPath, dx: f64, dy: f64) -> BezierPath {
    for v in &mut p.vertices {
        v.pos = [v.pos[0] + dx, v.pos[1] + dy];
    }
    p
}

fn union(a: HfRect, b: &HfRect) -> HfRect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let (r, m) = ((a.x + a.width).max(b.x + b.width), (a.y + a.height).max(b.y + b.height));
    HfRect { x, y, width: r - x, height: m - y }
}

fn contains(a: &HfRect, b: &HfRect) -> bool {
    const E: f64 = 0.5;
    b.x >= a.x - E && b.y >= a.y - E && b.x + b.width <= a.x + a.width + E && b.y + b.height <= a.y + a.height + E
}

/// Rest value of a px length in `css_raw`.
fn raw_px(el: &HfElement, name: &str) -> Option<f64> {
    el.style.css_raw.get(name)?.trim().trim_end_matches("px").parse().ok()
}

fn has_transform(el: &HfElement, s: &ComputedStyle) -> bool {
    s.transform != Default::default()
        || el.is_3d
        || el.pos_z != 0.0
        || el.rot_xyz != [0.0; 3]
        || el.keyframes.iter().any(|k| TRANSFORM_TRACKS.contains(&k.property.as_str()) || k.property == "top")
        || el.expressions.keys().any(|k| k != "opacity" && !k.starts_with("effect:"))
}

fn stacking_key(el: &HfElement, s: &ComputedStyle, flex_parent: bool) -> (i8, i32) {
    let positioned = s.position != Position::Static || flex_parent;
    match s.z_index.filter(|_| positioned) {
        Some(z) if z != 0 => (if z < 0 { -1 } else { 2 }, z),
        Some(_) => (1, 0),
        None if s.position != Position::Static || is_context(el, s) => (1, 0),
        None => (0, 0),
    }
}

fn is_context(el: &HfElement, s: &ComputedStyle) -> bool {
    s.opacity < 1.0
        || has_transform(el, s)
        || !s.filter.is_empty()
        || !s.backdrop_filter.is_empty()
        || s.clip_path.is_some()
        || s.mask_image.is_some()
        || (s.mix_blend_mode != "normal" && !s.mix_blend_mode.is_empty())
        || (s.z_index.is_some() && s.position != Position::Static)
        || el.keyframes.iter().any(|k| matches!(k.property.as_str(), "opacity" | "filter" | "clipPath"))
}

impl Compiler<'_> {
    fn diag(&mut self, el: Option<&HfElement>, code: &str, message: String) {
        self.diags.push(HfDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: code.to_string(),
            message,
            element_id: el.map(|e| e.id.clone()),
            attribute: None,
            span: el.map(|e| e.html_span),
        });
    }

    fn unit_ctx(&self, s: &ComputedStyle) -> UnitCtx {
        UnitCtx { font_size: s.font_size, viewport: self.viewport, current_color: s.color, ..UnitCtx::default() }
    }

    fn new_mask(&mut self, name: &str, path: BezierPath) -> Mask {
        let uid = self.project.alloc_uid();
        self.project.next_uid += 4;
        Mask::new(uid, name, path)
    }

    fn null(&mut self, name: String) -> Layer {
        let uid = self.project.alloc_uid();
        let mut l = Layer::new_null(uid, name, self.doc.width, self.doc.height, self.doc.duration);
        l.transform.position.value = PropValue::Vec3([0.0; 3]);
        l
    }

    fn resolve_mattes(&mut self, by_id: &HashMap<&str, usize>) {
        let doc = self.doc;
        for (i, el) in doc.elements.iter().enumerate() {
            let Some(raw) = el.track_matte.as_deref().filter(|s| !s.trim().is_empty() && *s != "none") else { continue };
            let Some((kind, target)) = masks::parse_track_matte(raw) else {
                self.diag(Some(el), "track-matte", format!("invalid track matte `{raw}`"));
                continue;
            };
            // Without a target, After Effects uses the layer directly above: the next sibling.
            let source = match &target {
                Some(id) => by_id.get(id.trim_start_matches('#')).copied(),
                None => doc.elements.iter().enumerate().skip(i + 1).find(|(_, e)| e.parent == el.parent).map(|(j, _)| j),
            };
            match source.filter(|s| *s != i) {
                Some(s) => {
                    if doc.elements.get(s).is_some_and(|e| e.parent != el.parent) {
                        self.diag(Some(el), "track-matte", "matte source has another parent; its ancestors' transforms are ignored".into());
                    }
                    self.mattes.insert(i, (kind, s));
                    self.matte_sources.insert(s);
                }
                None => self.diag(Some(el), "track-matte", format!("track matte source not found for `{raw}`")),
            }
        }
    }

    /// Camera and light tracks are absolute engine-world values, like their attributes.
    fn build_scene(&mut self) {
        let doc = self.doc;
        for el in &doc.elements {
            let build = match el.kind {
                HfElementKind::Camera => scene3d::build_camera,
                HfElementKind::Light => scene3d::build_light,
                _ => continue,
            };
            let (mut l, warnings) =
                build(&el.attrs, &el.id, (doc.width, doc.height), doc.duration, &mut self.project.next_uid);
            for w in warnings {
                self.diag(Some(el), "scene3d", w);
            }
            self.has_camera |= el.kind == HfElementKind::Camera;
            l.in_point = el.start.max(0.0);
            l.out_point = (el.start + el.duration).min(doc.duration);
            if l.out_point <= l.in_point {
                continue;
            }
            let t = tracks_of(el);
            let rest = l.transform.position.value.as_vec3().unwrap_or([0.0; 3]);
            if ["x", "y", "z"].iter().any(|k| t.contains_key(k)) {
                let axes = [(keys(&t, "x"), rest[0]), (keys(&t, "y"), rest[1]), (keys(&t, "z"), rest[2])];
                apply_combined(&mut l.transform.position, &axes, &vec3);
            }
            for (name, track) in &t {
                let scalar = |v: &Value| num(v).map(PropValue::Scalar);
                match *name {
                    "x" | "y" | "z" => {}
                    "rotation" => apply_track(&mut l.transform.z_rotation, track, &scalar),
                    "rotationX" => apply_track(&mut l.transform.x_rotation, track, &scalar),
                    "rotationY" => apply_track(&mut l.transform.y_rotation, track, &scalar),
                    _ => {
                        let Some(p) = option_mut(&mut l, name) else {
                            self.diag(Some(el), "keyframes", format!("`{name}` cannot be animated on a camera or light"));
                            continue;
                        };
                        apply_track(p, track, &|v| match v.as_str().and_then(parse_color) {
                            Some(c) => Some(PropValue::Color(c)),
                            None => num(v).map(PropValue::Scalar),
                        });
                    }
                }
            }
            for (name, code) in &el.expressions {
                let p = match name.as_str() {
                    "position" => Some(&mut l.transform.position),
                    "rotation" => Some(&mut l.transform.z_rotation),
                    "rotationX" => Some(&mut l.transform.x_rotation),
                    "rotationY" => Some(&mut l.transform.y_rotation),
                    _ => option_mut(&mut l, name),
                };
                if let Some(p) = p {
                    set_expr(p, code);
                }
            }
            self.scene.push(l);
        }
    }

    /// A plain colour becomes the comp background; anything else is painted as a full-stage element.
    fn background(&mut self, main: u64) -> Vec<Layer> {
        let doc = self.doc;
        let raw = doc.background.trim();
        if raw.is_empty() || raw == "none" {
            return Vec::new();
        }
        if let Some(c) = parse_color(raw) {
            if let Some(comp) = self.project.comp_by_id_mut(main) {
                // Browsers show the page's white canvas through a translucent root; video frames use black.
                comp.bg_color = [c[0] * c[3], c[1] * c[3], c[2] * c[3], 1.0];
            }
            return Vec::new();
        }
        let (width, height) = self.viewport;
        let el = HfElement {
            id: "background".into(),
            hf_id: "background".into(),
            tag: "div".into(),
            kind: HfElementKind::Shape,
            name: "Background".into(),
            start: 0.0,
            duration: doc.duration,
            track_index: 0,
            track_kind: None,
            trim_start: 0.0,
            playback_rate: 1.0,
            volume: 1.0,
            rect: HfRect { x: 0.0, y: 0.0, width, height },
            style: crate::api::HfElementStyle {
                background: Some(raw.to_string()),
                css_raw: BTreeMap::from([("background".to_string(), raw.to_string()), ("font-size".into(), "16px".into())]),
                ..Default::default()
            },
            vfx_effects: Vec::new(),
            keyframes: Vec::new(),
            expressions: BTreeMap::new(),
            mask_path: None,
            mask_mode: None,
            track_matte: None,
            is_3d: false,
            pos_z: 0.0,
            rot_xyz: [0.0; 3],
            casts_shadows: false,
            accepts_shadows: true,
            text: None,
            src: None,
            svg_markup: None,
            html_span: (0, 0),
            parent: None,
            timed: false,
            lines: Vec::new(),
            layer_styles: Vec::new(),
            attrs: BTreeMap::new(),
        };
        let style = computed_from_raw(&el.style.css_raw, self.viewport);
        self.paint(&el, &style)
    }

    fn paint(&mut self, el: &HfElement, style: &ComputedStyle) -> Vec<Layer> {
        #[cfg(test)]
        if style.raw.is_empty() {
            return tests::solid(self, el);
        }
        let mut cx = PaintCx {
            doc: self.doc,
            project: &mut self.project,
            base_dir: self.doc.base_dir.as_deref().map(Path::new),
            diagnostics: &mut self.diags,
            svg_scale: self.svg_scale,
            media_cache: self.media_cache,
        };
        paint_element(&mut cx, el, style)
    }

    fn has_own_visual(el: &HfElement, s: &ComputedStyle) -> bool {
        if matches!(
            el.kind,
            HfElementKind::Image
                | HfElementKind::Video
                | HfElementKind::Svg
                | HfElementKind::Lottie
                | HfElementKind::Adjustment
        ) {
            return true;
        }
        if !el.lines.is_empty()
            || s.background_color[3] > 0.0
            || !s.background_layers.is_empty()
            || s.border_width.iter().any(|&w| w > 0.0)
            || s.outline_width > 0.0
            || !s.box_shadow.is_empty()
        {
            return true;
        }
        false
    }

    fn effective_stacking_key(&self, i: usize, flex: bool, depth: usize) -> (i8, i32) {
        let (Some(el), Some(s)) = (self.doc.elements.get(i), self.styles.get(i)) else {
            return (0, 0);
        };
        let own = stacking_key(el, s, flex);
        if own != (0, 0) || is_context(el, s) || Self::has_own_visual(el, s) || depth >= 16 {
            return own;
        }
        let child_flex = matches!(
            s.display,
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
        );
        self.children
            .get(&Some(i))
            .into_iter()
            .flatten()
            .map(|&c| self.effective_stacking_key(c, child_flex, depth + 1))
            .max()
            .unwrap_or(own)
    }

    fn sorted_children(&self, parent: Option<usize>) -> Vec<(usize, (i8, i32))> {
        let flex = parent.and_then(|p| self.styles.get(p)).is_some_and(|s| {
            matches!(s.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid)
        });
        let mut out: Vec<(usize, (i8, i32))> = self
            .children
            .get(&parent)
            .into_iter()
            .flatten()
            .filter_map(|&i| {
                let _ = self.doc.elements.get(i)?;
                Some((i, self.effective_stacking_key(i, flex, 0)))
            })
            .collect();
        out.sort_by_key(|(_, k)| *k);
        out
    }

    fn emit_children(&mut self, parent: Option<usize>, scope: &Scope) -> Vec<Layer> {
        let order = self.sorted_children(parent);
        let mut out = Vec::new();
        for (i, _) in order {
            if !self.matte_sources.contains(&i) {
                out.extend(self.emit(i, scope));
            }
        }
        out
    }

    /// Moves `layers` into a transparent precomp and returns the layer showing it, still in stage space.
    /// `center` forces the precomp's centre (the vanishing point of its camera).
    fn wrap(&mut self, layers: Vec<Layer>, name: &str, bounds: &HfRect, center: Option<([f64; 2], f64)>) -> Layer {
        let (w, h) = self.viewport;
        let in_3d = layers.iter().any(|l| l.is_3d);
        // Content laid out off stage may be moved into view by an outer transform.
        const MAX_PAD: f64 = 4096.0;
        let pad = |v: f64| if v.is_finite() { v.ceil().clamp(0.0, MAX_PAD) } else { 0.0 };
        let [mut l, mut t, mut r, mut b] = if in_3d && center.is_none() {
            [0.0; 4]
        } else {
            [pad(-bounds.x), pad(-bounds.y), pad(bounds.x + bounds.width - w), pad(bounds.y + bounds.height - h)]
        };
        if let Some(([cx, cy], _)) = center {
            let (hx, hy) = ((cx + l).max(w + r - cx), (cy + t).max(h + b - cy));
            (l, r) = (pad(hx - cx), pad(cx + hx - w));
            (t, b) = (pad(hy - cy), pad(cy + hy - h));
        }
        let (cw, ch) = ((w + l + r) as u32, (h + t + b) as u32);
        let d = self.doc.duration;
        let id = self.project.create_comp(name, cw, ch, FrameRate::from_f64(self.doc.fps), d);
        let (start, end) = layers.iter().filter(|l| l.kind != LayerKind::Null).fold((d, 0.0f64), |(s, e), l| (s.min(l.in_point), e.max(l.out_point)));

        let mut inner = layers;
        if l > 0.0 || t > 0.0 {
            let mut offset = self.null(format!("{name}/offset"));
            offset.transform.position.value = PropValue::Vec3([l, t, 0.0]);
            for layer in inner.iter_mut().filter(|l| l.parent_id.is_none()) {
                layer.parent_id = Some(offset.uid);
            }
            inner.push(offset);
        }
        if let Some((_, zoom)) = center {
            let attrs = BTreeMap::from([("zoom".to_string(), zoom.to_string())]);
            let (cam, _) = scene3d::build_camera(&attrs, "Perspective", (cw, ch), d, &mut self.project.next_uid);
            inner.push(cam);
        } else if in_3d {
            for mut s in self.scene.clone() {
                s.uid = self.project.alloc_uid();
                inner.push(s);
            }
        }
        inner.reverse();
        if let Some(comp) = self.project.comp_by_id_mut(id) {
            comp.layers = inner;
        }
        let uid = self.project.alloc_uid();
        let mut p = Layer::new_precomp(uid, name, id, cw, ch, d);
        p.transform.anchor_point.value = PropValue::Vec3([l, t, 0.0]);
        p.transform.position.value = PropValue::Vec3([0.0; 3]);
        p.in_point = start.min(end);
        p.out_point = end;
        p
    }

    /// Union of the untransformed boxes of `i` and its descendants.
    fn bounds(&self, i: usize) -> HfRect {
        let mut out = self.doc.elements.get(i).map(|e| e.rect.clone()).unwrap_or_default();
        let mut todo = vec![(i, 0usize)];
        while let Some((n, depth)) = todo.pop() {
            for &c in self.children.get(&Some(n)).into_iter().flatten() {
                if let Some(e) = self.doc.elements.get(c)
                    && depth < MAX_DEPTH
                {
                    out = union(out, &e.rect);
                    todo.push((c, depth + 1));
                }
            }
        }
        out
    }

    /// Whether any descendant can paint outside `rect`.
    fn can_overflow(&self, i: usize, rect: &HfRect, depth: usize) -> bool {
        self.children.get(&Some(i)).into_iter().flatten().any(|&c| {
            let (Some(e), Some(s)) = (self.doc.elements.get(c), self.styles.get(c)) else { return false };
            !contains(rect, &e.rect)
                || has_transform(e, s)
                || !s.box_shadow.is_empty()
                || !s.filter.is_empty()
                || !e.vfx_effects.is_empty()
                || e.keyframes.iter().any(|k| matches!(k.property.as_str(), "width" | "height" | "boxShadow" | "filter"))
                || depth >= MAX_DEPTH
                || self.can_overflow(c, rect, depth + 1)
        })
    }

    fn radii(s: &ComputedStyle, r: &HfRect) -> [f64; 4] {
        s.border_radius.map(|v| v.px + v.pct * r.width.min(r.height))
    }

    fn emit(&mut self, i: usize, scope: &Scope) -> Vec<Layer> {
        let doc = self.doc;
        let (Some(el), Some(style)) = (doc.elements.get(i), self.styles.get(i).cloned()) else { return Vec::new() };
        if matches!(el.kind, HfElementKind::Camera | HfElementKind::Light)
            || (style.display == Display::None && el.kind != HfElementKind::Audio)
        {
            return Vec::new();
        }
        if scope.depth >= MAX_DEPTH {
            self.diag(Some(el), "nesting-depth", "element is nested too deeply".into());
            return Vec::new();
        }
        let (start, end) = (scope.start.max(el.start), scope.end.min(el.start + el.duration));
        if end <= start || !(end - start).is_finite() {
            return Vec::new();
        }
        let tracks = tracks_of(el);
        let moved = has_transform(el, &style);
        let inner_scope = Scope {
            start,
            end,
            depth: scope.depth + 1,
            moved: scope.moved || moved,
            visibility_handled: scope.visibility_handled || (!style.visible && tracks.contains_key("visible")),
        };
        if el.kind == HfElementKind::Adjustment {
            let mut out = self.adjustment(el, &style, &tracks, start, end);
            out.extend(self.emit_children(Some(i), &inner_scope));
            return out;
        }

        let hidden = !style.visible && !inner_scope.visibility_handled && !self.matte_sources.contains(&i);
        let mut own = if hidden && el.kind != HfElementKind::Audio { Vec::new() } else { self.paint(el, &style) };
        for l in &mut own {
            l.in_point = l.in_point.max(start);
            l.out_point = l.out_point.min(end);
        }
        own.retain(|l| l.out_point > l.in_point);

        // `<svg>` descendants are painted with their root.
        let mut kids = Vec::new();
        let mut below = Vec::new();
        if el.kind != HfElementKind::Svg {
            let context = is_context(el, &style);
            for (c, key) in self.sorted_children(Some(i)) {
                if !self.matte_sources.contains(&c) {
                    let layers = self.emit(c, &inner_scope);
                    if key.0 < 0 && !context { below.extend(layers) } else { kids.extend(layers) }
                }
            }
        }
        let stage = HfRect { x: 0.0, y: 0.0, width: self.viewport.0, height: self.viewport.1 };
        let bounds = self.bounds(i);
        if style.overflow_hidden
            && !kids.is_empty()
            && (inner_scope.moved || !contains(&el.rect, &stage))
            && (self.can_overflow(i, &el.rect, 0) || style.border_radius.iter().any(|r| r.px != 0.0 || r.pct != 0.0))
        {
            kids = vec![self.clip_children(el, &style, &tracks, kids, &bounds)];
        }
        if let Some(d) = style.raw.get("perspective").and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok())
            && d > 0.0
            && !self.has_camera
            && kids.iter().any(|l| l.is_3d)
        {
            let r = &el.rect;
            let center = [r.x + r.width * 0.5, r.y + r.height * 0.5];
            kids = vec![self.wrap(kids, &format!("{}/perspective", el.id), &bounds, Some((center, d)))];
        }
        let mut layers = below;
        layers.extend(own);
        layers.extend(kids);
        if layers.is_empty() {
            return layers;
        }
        layers = self.group(i, el, &style, &tracks, layers, &bounds, &inner_scope);
        if moved && !layers.is_empty() {
            layers = self.transform(el, &style, &tracks, layers, &bounds);
        }
        layers.append(&mut self.pending_mattes);
        if !style.backdrop_filter.is_empty() {
            let mut out = vec![self.backdrop(el, &style, &tracks, start, end)];
            if scope.moved {
                self.diag(Some(el), "backdrop-filter", "backdrop-filter ignores transforms of ancestors".into());
            }
            out.append(&mut layers);
            return out;
        }
        layers
    }

    fn clip_children(&mut self, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>, kids: Vec<Layer>, bounds: &HfRect) -> Layer {
        let mut p = self.wrap(kids, &format!("{}/clip", el.id), bounds, None);
        let [ox, oy, _] = p.transform.anchor_point.value.as_vec3().unwrap_or([0.0; 3]);
        let r = el.rect.clone();
        // CSS clips at the padding box.
        let [bt, br, bb, bl] = s.border_width;
        let rad = Self::radii(s, &r).map(|v| (v - bt.max(bl)).max(0.0));
        let path = |w: f64, h: f64, rad: [f64; 4]| {
            masks::rounded_rect_path(r.x + ox + bl, r.y + oy + bt, w - bl - br, h - bt - bb, rad)
        };
        let mut m = self.new_mask("overflow", path(r.width, r.height, rad));
        if ["width", "height", "borderRadius"].iter().any(|k| t.contains_key(k)) {
            let sources = [(keys(t, "width"), r.width), (keys(t, "height"), r.height), (keys(t, "borderRadius"), -1.0)];
            apply_combined(&mut m.path, &sources, &|v| match v {
                [w, h, q] => PropValue::Path(path(*w, *h, if *q >= 0.0 { [*q; 4] } else { rad })),
                _ => PropValue::Path(path(r.width, r.height, rad)),
            });
        }
        p.masks.push(m);
        p
    }

    /// CSS filter list (optionally animated) as engine effects.
    fn filter_effects(&mut self, s: &ComputedStyle, list: &[FilterFn], track: &[HfKeyframeSpec]) -> Vec<rattlefx_engine::model::EffectInstance> {
        let ctx = self.unit_ctx(s);
        let parse = |v: &Value| v.as_str().map(|f| parse_filters(f, &ctx)).unwrap_or_default();
        let Some(reference) = track.iter().find(|k| !parse(&k.value).is_empty()) else {
            return filters::filters_to_effects(list, &mut self.project.next_uid);
        };
        let mut out = filters::filters_to_effects(&parse(&reference.value), &mut self.project.next_uid);
        for (index, id, _) in filters::filter_param_values(&parse(&reference.value)) {
            let Some(p) = out.get_mut(index).and_then(|e| e.params.iter_mut().find(|p| p.match_name == id || p.name == id)) else {
                continue;
            };
            apply_track(p, track, &|v| {
                let mut f = parse(v);
                if f.is_empty() {
                    f = parse(&interpolate(&Value::from("none"), &reference.value, 0.0)?);
                }
                filters::filter_param_values(&f).into_iter().find(|(i, n, _)| *i == index && *n == id).map(|(_, _, v)| v)
            });
        }
        out
    }

    fn vfx(&mut self, el: &HfElement, tracks: &Tracks<'_>) -> Vec<rattlefx_engine::model::EffectInstance> {
        let mut out = Vec::new();
        for (i, spec) in el.vfx_effects.iter().enumerate() {
            let mut fx = match effects::build_effect(spec, &mut self.project.next_uid) {
                Ok((fx, warnings)) => {
                    for w in warnings {
                        self.diag(Some(el), "effect-param", w);
                    }
                    fx
                }
                Err(e) => {
                    self.diag(Some(el), "unknown-effect", e);
                    continue;
                }
            };
            let prefix = format!("effect:{i}:");
            for (name, keys) in tracks {
                let Some(param) = name.strip_prefix(&prefix) else { continue };
                let Some(p) = effects::effect_param_mut(&mut fx, param) else {
                    self.diag(Some(el), "effect-param", format!("`{}` has no parameter `{param}`", spec.effect_id));
                    continue;
                };
                let like = p.value.clone();
                apply_track(p, keys, &|v| like_value(&like, v));
            }
            for (name, code) in &el.expressions {
                if let Some(p) = name.strip_prefix(&prefix).and_then(|n| effects::effect_param_mut(&mut fx, n)) {
                    set_expr(p, code);
                }
            }
            out.push(fx);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn group(&mut self, i: usize, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>, mut layers: Vec<Layer>, bounds: &HfRect, scope: &Scope) -> Vec<Layer> {
        // Inner stage: data-mask, then filters and effects (After Effects order).
        let mut fx = self.filter_effects(s, &s.filter, keys(t, "filter"));
        fx.extend(self.vfx(el, t));
        let preset = el.attrs.get("data-preset").map(|n| (n, effects::resolve_preset(n)));
        if let Some((n, None)) = preset {
            self.diag(Some(el), "unknown-preset", format!("unknown preset `{n}`"));
        }
        let preset = preset.and_then(|p| p.1);
        let shape = if let Some(d) = &el.mask_path {
            let feather = el.attrs.get("data-mask-feather").map(String::as_str);
            masks::build_masks(d, el.mask_mode.as_deref(), feather, &mut self.project.next_uid).unwrap_or_else(|e| {
                self.diag(Some(el), "mask", e);
                Vec::new()
            })
        } else {
            Vec::new()
        };
        if !fx.is_empty() || !shape.is_empty() || preset.is_some() {
            // Text and solid sources are cropped to their pixels, which would cut blurs and glows.
            let direct = shape.is_empty()
                && preset.is_none()
                && sole(&layers)
                && layers.first().is_some_and(|l| {
                    l.kind == LayerKind::Shape && transform_free(l) && compositing_free(l)
                        && !fx.iter().any(|e| e.params.iter().any(|p| matches!(p.value, PropValue::Vec2(_) | PropValue::Vec3(_))))
                });
            if !direct {
                layers = vec![self.wrap(layers, &format!("{}/effects", el.id), bounds, None)];
            }
            if let Some(l) = layers.first_mut() {
                let [ox, oy, _] = l.transform.anchor_point.value.as_vec3().unwrap_or([0.0; 3]);
                for mut m in shape {
                    if let PropValue::Path(p) = &mut m.path.value {
                        *p = translate_path(std::mem::take(p), el.rect.x + ox, el.rect.y + oy);
                    }
                    l.masks.push(m);
                }
                l.effects.extend(fx);
            }
        }

        // `clip-path` cuts the filtered result.
        let clip_keys = keys(t, "clipPath");
        if s.clip_path.is_some() || !clip_keys.is_empty() {
            let (w, h) = (el.rect.width, el.rect.height);
            let shape = |v: &str| masks::clip_path_to_bezier(v, w, h);
            let first = clip_keys.iter().find_map(|k| shape(k.value.as_str()?));
            match s.clip_path.as_deref().and_then(shape).or(first) {
                None => self.diag(Some(el), "clip-path", "unsupported clip-path".into()),
                Some(path) => {
                    let mut p = self.wrap(layers, &format!("{}/clip-path", el.id), bounds, None);
                    let [ox, oy, _] = p.transform.anchor_point.value.as_vec3().unwrap_or([0.0; 3]);
                    let (dx, dy) = (el.rect.x + ox, el.rect.y + oy);
                    let mut m = self.new_mask("clip-path", translate_path(path, dx, dy));
                    apply_track(&mut m.path, clip_keys, &|v| {
                        let b = shape(v.as_str()?).unwrap_or_else(|| BezierPath::rect(-1e4, -1e4, w + 2e4, h + 2e4));
                        Some(PropValue::Path(translate_path(b, dx, dy)))
                    });
                    p.masks.push(m);
                    layers = vec![p];
                }
            }
        }

        // CSS `mask-image` / `-webkit-mask` gradient alpha matte (moves with element transform).
        if let Some(ref mask_bg) = s.mask_image
            && !layers.is_empty()
        {
            let mut cx = PaintCx {
                doc: self.doc,
                project: &mut self.project,
                base_dir: self.doc.base_dir.as_deref().map(Path::new),
                diagnostics: &mut self.diags,
                svg_scale: self.svg_scale,
                media_cache: self.media_cache,
            };
            if let Some(mut mask_layer) = paint::paint_gradient_mask(&mut cx, el, s, mask_bg) {
                let mut target = if sole(&layers) {
                    layers.remove(0)
                } else {
                    self.wrap(layers, &format!("{}/mask-target", el.id), bounds, None)
                };
                mask_layer.in_point = target.in_point;
                mask_layer.out_point = target.out_point;
                mask_layer.enabled = false;
                target.track_matte = TrackMatteType::Alpha;
                target.track_matte_layer_id = Some(mask_layer.uid);
                layers = vec![self.wrap(vec![target, mask_layer], &format!("{}/masked", el.id), bounds, None)];
            }
        }

        // Outer stage: opacity, blending, layer styles, matte.
        let opacity_expr = el.expressions.get("opacity");
        let fades = s.opacity < 1.0 || t.contains_key("opacity") || t.contains_key("visible") || opacity_expr.is_some();
        let blend_name = el.style.blend_mode.as_deref().or(el.attrs.get("data-blend-mode").map(String::as_str)).unwrap_or(&s.mix_blend_mode);
        let blend = masks::parse_blend_mode(blend_name).unwrap_or_else(|| {
            self.diag(Some(el), "blend-mode", format!("unknown blend mode `{blend_name}`"));
            BlendMode::Normal
        });
        let mut layer_styles = Vec::new();
        for v in &el.layer_styles {
            match styles::build_layer_style(v, &mut self.project.next_uid) {
                Ok(st) => layer_styles.push(st),
                Err(e) => self.diag(Some(el), "layer-style", e),
            }
        }
        let matte = self.mattes.get(&i).copied();
        let source = self.matte_sources.contains(&i);
        let is_3d = self.is_3d(el, s, t);
        let flatten = (is_3d || source) && !sole(&layers) && !(is_3d && layers.iter().any(|l| l.is_3d));
        let unit = fades || blend != BlendMode::Normal || !layer_styles.is_empty() || matte.is_some() || preset.is_some();
        let text_fade = blend == BlendMode::Normal && layer_styles.is_empty() && matte.is_none() && preset.is_none()
            && !(t.contains_key("opacity") || t.contains_key("visible") || opacity_expr.is_some())
            && layers.iter().all(|l| l.kind == LayerKind::Text && compositing_free(l));
        let reusable = sole(&layers) && layers.first().is_some_and(|l| compositing_free(l) && l.kind != LayerKind::Adjustment);
        if flatten || (unit && !reusable && !(text_fade && !is_3d)) {
            layers = vec![self.wrap(layers, &el.id, bounds, None)];
        }
        if fades {
            let tracks = [(keys(t, "opacity"), s.opacity), (keys(t, "visible"), 1.0)];
            for l in &mut layers {
                apply_combined(&mut l.transform.opacity, &tracks, &|v| {
                    PropValue::Scalar(v.iter().product::<f64>().clamp(0.0, 1.0) * 100.0)
                });
                if let Some(code) = opacity_expr {
                    set_expr(&mut l.transform.opacity, code);
                }
            }
        }
        if let Some(l) = layers.first_mut().filter(|_| unit && !text_fade) {
            l.blend_mode = blend;
            l.layer_styles = layer_styles;
            if let Some(p) = preset {
                effects::apply_preset(l, p, scope.start, &mut self.project.next_uid);
            }
        }
        if fades && !source {
            layers.retain_mut(trim_transparent);
        }
        if let Some((kind, source)) = matte.filter(|_| !layers.is_empty()) {
            let mut m = self.emit(source, &Scope { depth: scope.depth + 1, ..*scope });
            let uid = m.iter().rev().find(|l| l.kind != LayerKind::Null).map(|l| l.uid);
            if let (Some(l), Some(uid)) = (layers.first_mut(), uid) {
                l.track_matte = kind;
                l.track_matte_layer_id = Some(uid);
                for l in &mut m {
                    l.enabled = false;
                }
                self.pending_mattes.extend(m);
            }
        }
        layers
    }
}

fn vec3(v: &[f64]) -> PropValue {
    PropValue::Vec3(std::array::from_fn(|i| v.get(i).copied().unwrap_or(0.0)))
}

fn option_mut<'l>(l: &'l mut Layer, name: &str) -> Option<&'l mut Property> {
    match (&mut l.camera, &mut l.light) {
        (Some(c), _) => c.property_by_name_mut(name),
        (_, Some(o)) => o.property_by_name_mut(name),
        _ => None,
    }
}

/// Converts a track value to the kind of an effect parameter.
fn like_value(like: &PropValue, v: &Value) -> Option<PropValue> {
    if let Some(c) = v.as_str().and_then(parse_color) {
        return Some(PropValue::Color(c));
    }
    if let Some(items) = v.as_array() {
        return Some(like.from_components_like(&items.iter().filter_map(num).collect::<Vec<_>>()));
    }
    match (like, v) {
        (PropValue::Bool(_), Value::Bool(b)) => Some(PropValue::Bool(*b)),
        _ => num(v).map(|n| like.from_components_like(&vec![n; like.dimension_count().max(1)])),
    }
}

impl Compiler<'_> {
    fn is_3d(&self, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>) -> bool {
        let p = &s.transform;
        el.is_3d
            || el.pos_z != 0.0
            || el.rot_xyz != [0.0; 3]
            || [p.z, p.rotation_x, p.rotation_y].iter().any(|v| *v != 0.0)
            || ["z", "rotationX", "rotationY"].iter().any(|k| t.contains_key(k))
            || el.expressions.keys().any(|k| matches!(k.as_str(), "z" | "rotationX" | "rotationY"))
    }

    fn transform(&mut self, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>, mut layers: Vec<Layer>, bounds: &HfRect) -> Vec<Layer> {
        let p = s.transform;
        let (w, h) = (el.rect.width, el.rect.height);
        let is_3d = self.is_3d(el, s, t);
        // An authored position expression yields absolute stage coordinates of the element's centre.
        let origin = if el.expressions.contains_key("position") {
            [el.rect.x + w * 0.5, el.rect.y + h * 0.5]
        } else {
            [el.rect.x + s.transform_origin[0].resolve(w), el.rect.y + s.transform_origin[1].resolve(h)]
        };
        let (skew_key, skew) = if p.skew_x != 0.0 || t.contains_key("skewX") { ("skewX", p.skew_x) } else { ("skewY", p.skew_y) };
        let skewed = skew != 0.0 || t.contains_key(skew_key);
        if skew_key == "skewX" && (p.skew_y != 0.0 || t.contains_key("skewY")) {
            self.diag(Some(el), "skew", "skewY is ignored when combined with skewX".into());
        }
        let direct = !skewed && sole(&layers) && layers.first().is_some_and(transform_free);
        let mut rigs = if direct { Vec::new() } else { vec![self.null(format!("{}/rig", el.id))] };
        if skewed {
            rigs.push(self.null(format!("{}/skew", el.id)));
            rigs.push(self.null(format!("{}/scale", el.id)));
        }
        for r in 1..rigs.len() {
            rigs[r].parent_id = Some(rigs[r - 1].uid);
        }
        if let Some(inner) = rigs.last().map(|r| r.uid) {
            for l in layers.iter_mut().filter(|l| l.parent_id.is_none()) {
                l.parent_id = Some(inner);
            }
        }
        for l in &mut layers {
            l.is_3d |= is_3d;
            if is_3d {
                if el.casts_shadows {
                    l.material.casts_shadows.value = PropValue::Enum(1);
                }
                l.material.accepts_shadows.value = PropValue::Bool(el.accepts_shadows);
                scene3d::apply_material(l, &el.attrs);
            }
        }
        for r in &mut rigs {
            r.is_3d = is_3d;
            r.transform.anchor_point.value = PropValue::Vec3([origin[0], origin[1], 0.0]);
            r.transform.position.value = PropValue::Vec3([origin[0], origin[1], 0.0]);
        }

        let (left, top) = (raw_px(el, "left"), raw_px(el, "top"));
        let rest = |v: Option<f64>, name: &str| v.or_else(|| keys(t, name).first().and_then(|k| num(&k.value))).unwrap_or(0.0);
        let (left, top) = (rest(left, "left"), rest(top, "top"));
        let axes = [
            (keys(t, "x"), p.x),
            (keys(t, "y"), p.y),
            (keys(t, "z"), p.z),
            (keys(t, "xPercent"), p.x_percent),
            (keys(t, "yPercent"), p.y_percent),
            (keys(t, "left"), left),
            (keys(t, "top"), top),
        ];
        let pos_z = el.pos_z;
        let position = |v: &[f64]| {
            let g = |i: usize| v.get(i).copied().unwrap_or(0.0);
            [origin[0] + g(0) + g(3) * w * 0.01 + g(5) - left, origin[1] + g(1) + g(4) * h * 0.01 + g(6) - top, pos_z - g(2)]
        };
        let count = rigs.len();
        let Some(target) = rigs.first_mut().or(layers.first_mut()) else { return layers };
        let tr = &mut target.transform;
        if direct {
            // Compose with the layer's own placement: T(p) R S T(-o) T(p0 - a0).
            let a = tr.anchor_point.value.as_vec3().unwrap_or([0.0; 3]);
            let q = tr.position.value.as_vec3().unwrap_or([0.0; 3]);
            tr.anchor_point.value = PropValue::Vec3([a[0] + origin[0] - q[0], a[1] + origin[1] - q[1], a[2] - q[2]]);
        }
        apply_combined(&mut tr.position, &axes, &|v| PropValue::Vec3(position(v)));
        if ["x", "y", "z"].iter().any(|k| el.expressions.contains_key(*k)) {
            tr.separate_dimensions();
            let slots = [(&mut tr.position_x, "x"), (&mut tr.position_y, "y"), (&mut tr.position_z, "z")];
            for (i, (slot, name)) in slots.into_iter().enumerate() {
                if let Some(prop) = slot {
                    apply_combined(prop, &axes, &|v| PropValue::Scalar(position(v).get(i).copied().unwrap_or(0.0)));
                    if let Some(code) = el.expressions.get(name) {
                        set_expr(prop, code);
                    }
                }
            }
        }
        let [rx, ry, rz] = el.rot_xyz;
        apply_combined(&mut tr.x_rotation, &[(keys(t, "rotationX"), p.rotation_x)], &|v| PropValue::Scalar(rx - v.iter().sum::<f64>()));
        apply_combined(&mut tr.y_rotation, &[(keys(t, "rotationY"), p.rotation_y)], &|v| PropValue::Scalar(ry - v.iter().sum::<f64>()));
        let scale = [(keys(t, "scaleX"), p.scale_x), (keys(t, "scaleY"), p.scale_y)];
        let to_scale = |v: &[f64]| vec3(&[v.first().unwrap_or(&1.0) * 100.0, v.get(1).unwrap_or(&1.0) * 100.0, 100.0]);
        let turn = [(keys(t, "rotation"), p.rotation), (keys(t, skew_key), skew)];
        if skewed {
            // skewX(k) = R(atan(1/s)) diag(s, 1/s) R(-atan(s)) with s - 1/s = tan k; skewY is its transpose.
            let transpose = skew_key == "skewY";
            let stretch = |k: f64| {
                let m = k.clamp(-89.0, 89.0).to_radians().tan();
                (m + m.hypot(2.0)) * 0.5
            };
            let angles = |k: f64| {
                let s = stretch(k);
                let (outer, inner) = ((1.0 / s).atan().to_degrees(), s.atan().to_degrees());
                if transpose { (inner, outer) } else { (outer, inner) }
            };
            let k = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
            apply_combined(&mut tr.z_rotation, &turn, &|v| PropValue::Scalar(rz + k(v, 0) + angles(k(v, 1)).0));
            apply_combined(&mut tr.scale, &turn[1..], &|v| {
                let s = stretch(k(v, 0));
                PropValue::Vec3([s * 100.0, 100.0 / s, 100.0])
            });
            if let Some(r) = rigs.get_mut(1) {
                apply_combined(&mut r.transform.z_rotation, &turn[1..], &|v| PropValue::Scalar(-angles(k(v, 0)).1));
            }
        } else {
            apply_combined(&mut tr.z_rotation, &turn[..1], &|v| PropValue::Scalar(rz + v.iter().sum::<f64>()));
        }
        let expressive = [("position", 0usize), ("rotation", 0), ("rotationX", 0), ("rotationY", 0), ("scale", count.saturating_sub(1))];
        if let Some(l) = if direct { layers.first_mut() } else { rigs.last_mut() } {
            apply_combined(&mut l.transform.scale, &scale, &to_scale);
        }
        for (name, slot) in expressive {
            let Some(code) = el.expressions.get(name) else { continue };
            let Some(l) = (if direct { layers.first_mut() } else { rigs.get_mut(slot) }) else { continue };
            let t = &mut l.transform;
            set_expr(
                match name {
                    "position" => &mut t.position,
                    "scale" => &mut t.scale,
                    "rotationX" => &mut t.x_rotation,
                    "rotationY" => &mut t.y_rotation,
                    _ => &mut t.z_rotation,
                },
                code,
            );
        }
        layers.extend(rigs);
        // `transform: perspective(d)` has its vanishing point at the transform origin.
        if is_3d && p.perspective > 0.0 && !self.has_camera {
            let name = format!("{}/perspective", el.id);
            layers.append(&mut self.pending_mattes);
            return vec![self.wrap(layers, &name, bounds, Some((origin, p.perspective)))];
        }
        layers
    }

    fn adjustment(&mut self, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>, start: f64, end: f64) -> Vec<Layer> {
        let mut fx = self.filter_effects(s, &s.filter, keys(t, "filter"));
        fx.extend(self.vfx(el, t));
        let stage = HfRect { x: 0.0, y: 0.0, width: self.viewport.0, height: self.viewport.1 };
        let mut l = self.adjustment_layer(el, &el.id, s, t, start, end);
        if el.rect.width > 0.0 && el.rect.height > 0.0 && !contains(&el.rect, &stage) {
            l.masks.push(self.box_mask(el, s, t));
        }
        l.effects = fx;
        let blend = el.style.blend_mode.as_deref().unwrap_or(&s.mix_blend_mode);
        l.blend_mode = masks::parse_blend_mode(blend).unwrap_or(BlendMode::Normal);
        vec![l]
    }

    fn backdrop(&mut self, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>, start: f64, end: f64) -> Layer {
        let mut l = self.adjustment_layer(el, &format!("{}/backdrop", el.id), s, t, start, end);
        l.effects = self.filter_effects(s, &s.backdrop_filter, keys(t, "backdropFilter"));
        l.masks.push(self.box_mask(el, s, t));
        l
    }

    fn adjustment_layer(&mut self, el: &HfElement, name: &str, s: &ComputedStyle, t: &Tracks<'_>, start: f64, end: f64) -> Layer {
        let uid = self.project.alloc_uid();
        let mut l = Layer::new_adjustment(uid, name, self.doc.width, self.doc.height, self.doc.duration);
        (l.in_point, l.out_point) = (start, end);
        let base = if s.visible || t.contains_key("visible") { s.opacity } else { 0.0 };
        let tracks = [(keys(t, "opacity"), base), (keys(t, "visible"), 1.0)];
        apply_combined(&mut l.transform.opacity, &tracks, &|v| PropValue::Scalar(v.iter().product::<f64>().clamp(0.0, 1.0) * 100.0));
        if let Some(code) = el.expressions.get("opacity") {
            set_expr(&mut l.transform.opacity, code);
        }
        l
    }

    /// Border box in stage space. The engine ignores adjustment-layer transforms, so the element's own 2D transform
    /// is baked into the path, sampled per frame while it is animated.
    fn box_mask(&mut self, el: &HfElement, s: &ComputedStyle, t: &Tracks<'_>) -> Mask {
        const MAX_KEYS: f64 = 1200.0;
        let r = &el.rect;
        let p = s.transform;
        let at = |time: f64| {
            let v = |name: &str, rest: f64| sample_track(keys(t, name), time).as_ref().and_then(num).unwrap_or(rest);
            let delta = |name: &str| {
                let first = keys(t, name).first().and_then(|k| num(&k.value));
                first.map_or(0.0, |f| v(name, f) - raw_px(el, name).unwrap_or(f))
            };
            let (w, h) = (v("width", r.width), v("height", r.height));
            let o = [r.x + s.transform_origin[0].resolve(w), r.y + s.transform_origin[1].resolve(h)];
            let d = [
                v("x", p.x) + v("xPercent", p.x_percent) * w * 0.01 + delta("left"),
                v("y", p.y) + v("yPercent", p.y_percent) * h * 0.01 + delta("top"),
            ];
            let (sin, cos) = v("rotation", p.rotation).to_radians().sin_cos();
            let (sx, sy) = (v("scaleX", p.scale_x), v("scaleY", p.scale_y));
            let linear = |q: [f64; 2]| [q[0] * sx * cos - q[1] * sy * sin, q[0] * sx * sin + q[1] * sy * cos];
            let mut path = masks::rounded_rect_path(r.x, r.y, w, h, Self::radii(s, r));
            for vertex in &mut path.vertices {
                let q = linear([vertex.pos[0] - o[0], vertex.pos[1] - o[1]]);
                vertex.pos = [q[0] + o[0] + d[0], q[1] + o[1] + d[1]];
                vertex.in_tangent = linear(vertex.in_tangent);
                vertex.out_tangent = linear(vertex.out_tangent);
            }
            path
        };
        let mut m = self.new_mask("box", at(0.0));
        let animated = t.iter().filter(|(k, _)| TRANSFORM_TRACKS.contains(k) || matches!(**k, "top" | "width" | "height"));
        let (from, to) = animated.flat_map(|(_, v)| v).fold((f64::MAX, f64::MIN), |(a, b), k| (a.min(k.time), b.max(k.time)));
        let (from, to) = (from.max(0.0), to.min(self.doc.duration));
        if to > from {
            let steps = ((to - from) * self.doc.fps).ceil().clamp(1.0, MAX_KEYS);
            m.path.keyframes = (0..=steps as u64)
                .map(|i| {
                    let time = from + (to - from) * i as f64 / steps;
                    Keyframe::new(i + 1, time, PropValue::Path(at(time)))
                })
                .collect();
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::compositor::RenderOptions;
    use rattlefx_engine::model::ImageF32;
    use rattlefx_engine::session::StudioSession;
    use serde_json::json;

    /// Independent of the painter: a solid covering the element's rect.
    pub(super) fn solid(c: &mut Compiler<'_>, el: &HfElement) -> Vec<Layer> {
        let Some(color) = el.style.background.as_deref().and_then(parse_color) else { return Vec::new() };
        let r = &el.rect;
        let uid = c.project.alloc_uid();
        let mut l = Layer::new_solid(uid, &el.id, r.width as u32, r.height as u32, color, c.doc.duration);
        l.transform.position.value = PropValue::Vec3([r.x + r.width * 0.5, r.y + r.height * 0.5, 0.0]);
        vec![l]
    }

    fn el(id: &str, parent: Option<&str>, rect: [f64; 4], color: &str, keys: Value) -> Value {
        let keys: Vec<Value> =
            keys.as_object().into_iter().flatten().map(|(p, v)| json!({"property": p, "time": 0.0, "value": v})).collect();
        json!({
            "id": id, "hf_id": id, "tag": "div", "kind": "shape", "name": id, "start": 0.0, "duration": 2.0,
            "track_index": 0, "parent": parent, "keyframes": keys, "style": {"background": color},
            "rect": {"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]},
        })
    }

    fn render(elements: Vec<Value>, time: f64) -> (Project, ImageF32) {
        let doc: CompositionDocument = serde_json::from_value(json!({
            "composition_id": "t", "width": 200, "height": 100, "fps": 30.0, "duration": 2.0, "resolution_preset": "",
            "background": "#000", "elements": elements, "raw_html": "",
        }))
        .unwrap();
        let (project, _) = compile(&doc).unwrap();
        let mut s = StudioSession::new();
        s.project = project;
        let id = s.project.active_comp_id.unwrap();
        let f = s.render_frame_at(id, time, &RenderOptions::default()).unwrap();
        (s.project, f.color)
    }

    #[track_caller]
    fn check(img: &ImageF32, x: i32, y: i32, want: [f32; 3]) {
        let p = img.get_pixel(x, y);
        assert!((0..3).all(|i| (p[i] - want[i]).abs() < 0.03), "({x},{y}) = {p:?}, want {want:?}");
    }

    const RED: [f32; 3] = [1.0, 0.0, 0.0];
    const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
    const BLACK: [f32; 3] = [0.0; 3];

    #[test]
    fn nested_rigs_compose() {
        let (_, img) = render(
            vec![
                el("p", None, [20.0, 20.0, 40.0, 40.0], "#f00", json!({"x": 60, "rotation": 90})),
                // Local top-right corner; a quarter turn takes it to the bottom right.
                el("c", Some("p"), [50.0, 20.0, 10.0, 10.0], "#0f0", json!({})),
            ],
            0.0,
        );
        check(&img, 85, 25, RED);
        check(&img, 115, 55, GREEN);
        check(&img, 115, 25, RED);
        check(&img, 30, 30, BLACK);
    }

    #[test]
    fn negative_scale_percent_and_skew() {
        let keys = json!({"xPercent": 100, "scaleX": -2, "scaleY": 0.5});
        let (_, img) = render(vec![el("a", None, [40.0, 40.0, 20.0, 20.0], "#f00", keys)], 0.0);
        check(&img, 53, 50, RED);
        check(&img, 86, 50, RED);
        check(&img, 70, 42, BLACK);
        let (_, img) = render(vec![el("a", None, [80.0, 30.0, 40.0, 40.0], "#f00", json!({"skewX": 45}))], 0.0);
        check(&img, 135, 67, RED);
        check(&img, 65, 33, RED);
        check(&img, 85, 67, BLACK);
        check(&img, 115, 33, BLACK);
    }

    #[test]
    fn opacity_applies_to_the_group_once() {
        let (_, img) = render(
            vec![
                el("p", None, [20.0, 20.0, 60.0, 60.0], "#f00", json!({"opacity": 0.5})),
                el("c", Some("p"), [30.0, 30.0, 20.0, 20.0], "#0f0", json!({})),
            ],
            0.0,
        );
        check(&img, 40, 40, [0.0, 0.5, 0.0]);
        check(&img, 70, 70, [0.5, 0.0, 0.0]);
    }

    #[test]
    fn clip_path_follows_the_transform() {
        let keys = json!({"clipPath": "inset(0 50% 0 0)", "x": 100});
        let (_, img) = render(vec![el("a", None, [20.0, 20.0, 40.0, 40.0], "#f00", keys)], 0.0);
        check(&img, 130, 40, RED);
        check(&img, 150, 40, BLACK);
    }

    #[test]
    fn matte_source_is_hidden_and_cuts() {
        let mut a = el("a", None, [20.0, 20.0, 80.0, 40.0], "#f00", json!({}));
        a["track_matte"] = json!("alpha:#m");
        let (_, img) = render(vec![a, el("m", None, [60.0, 10.0, 80.0, 80.0], "#0f0", json!({}))], 0.0);
        check(&img, 80, 40, RED);
        check(&img, 40, 40, BLACK);
        check(&img, 120, 40, BLACK);
    }

    #[test]
    fn flat_3d_is_identity_and_offstage_groups_survive() {
        let mut a = el("a", None, [20.0, 20.0, 40.0, 40.0], "#f00", json!({}));
        a["is_3d"] = json!(true);
        let (_, img) = render(vec![a], 0.0);
        check(&img, 23, 23, RED);
        check(&img, 57, 57, RED);
        check(&img, 16, 40, BLACK);
        check(&img, 64, 40, BLACK);
        let keys = json!({"x": 100, "clipPath": "inset(0)"});
        let (_, img) = render(vec![el("a", None, [-80.0, 20.0, 40.0, 40.0], "#f00", keys)], 0.0);
        check(&img, 40, 40, RED);
        check(&img, 70, 40, BLACK);
    }

    #[test]
    fn child_windows_are_clipped_and_position_expression_is_absolute() {
        let mut p = el("p", None, [0.0, 0.0, 10.0, 10.0], "#f00", json!({}));
        p["duration"] = json!(1.0);
        let c = el("c", Some("p"), [30.0, 30.0, 20.0, 20.0], "#0f0", json!({}));
        let (_, img) = render(vec![p, c], 1.5);
        check(&img, 40, 40, BLACK);
        let mut e = el("e", None, [0.0, 0.0, 20.0, 20.0], "#f00", json!({}));
        e["expressions"] = json!({"position": "[150, 50]"});
        let (_, img) = render(vec![e], 0.0);
        check(&img, 150, 50, RED);
        check(&img, 135, 50, BLACK);
    }
}
