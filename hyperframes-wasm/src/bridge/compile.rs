//! `CompositionDocument` -> engine `Project`: stacking, transforms, timing, switches, effects and
//! animation. Layer content comes from [`super::content`].

use std::collections::BTreeMap;
use std::sync::Arc;

use hyperframes_bridge::api::{
    BridgeError, CompositionDocument, HfElement, HfElementKind, HfElementStyle, HfKeyframeSpec, HfRect,
};
use rattlefx_engine::effects::instantiate_effect;
use rattlefx_engine::export::parse_svg_path_d;
use rattlefx_engine::model::{
    BlendMode, CameraKind, FrameRate, ImageF32, Layer, LayerKind, LightKind, Mask, MaskMode, Project, PropValue,
    Property, TrackMatteType, Transform,
};
use serde_json::Value;

use super::content::{self, Built};
use super::easing::{animate_scalar, animate_value, json_number, merge_aligned, merge_axes};
use super::value::json_to_prop;

/// Decoded images keyed by the exact `src` string used in the HTML.
pub type Assets = BTreeMap<String, Arc<ImageF32>>;

pub struct Compiled {
    pub project: Project,
    pub comp_id: u64,
    /// `(element id, layer uid)` for every compiled layer, in document order.
    pub layers: Vec<(String, u64)>,
}

/// One element's finished layers.
struct Placed {
    main: Layer,
    backing: Option<Layer>,
    matte: TrackMatteType,
}

pub fn compile_document(doc: &CompositionDocument, assets: &Assets) -> Result<Compiled, BridgeError> {
    if doc.width == 0 || doc.height == 0 {
        return Err(BridgeError::new("invalid-size", "Composition width and height must be positive"));
    }
    let mut project = Project::new(&doc.composition_id);
    project.set_bits_per_channel(32).map_err(|e| BridgeError::new("project-error", e))?;
    let fps = if doc.fps.is_finite() && doc.fps > 0.0 { doc.fps } else { 30.0 };
    let duration = if doc.duration.is_finite() { doc.duration.max(1.0 / fps) } else { 1.0 / fps };
    let comp_id =
        project.create_comp(&doc.composition_id, doc.width, doc.height, FrameRate::from_f64(fps), duration);

    let mut placed: Vec<(i64, usize, Placed)> = Vec::new();
    let mut layers = Vec::new();
    for (index, el) in doc.elements.iter().enumerate() {
        let Some(p) = place(el, doc, assets, &mut project) else { continue };
        layers.push((el.id.clone(), p.main.uid));
        placed.push((z_index(el), index, p));
    }
    // Engine index 0 is the front.
    placed.sort_by_key(|(z, index, _)| std::cmp::Reverse((*z, *index)));
    let mut stack = stack_layers(placed.into_iter().map(|(_, _, p)| p).collect());

    let solid = css_color(&doc.background);
    let background = match solid {
        Some([.., 0.0]) => None,
        Some(color) => {
            let uid = project.alloc_uid();
            Some(Layer::new_solid(uid, "Background", doc.width, doc.height, color, duration))
        }
        None => gradient_background(doc, assets, &mut project, duration),
    };
    stack.extend(background);

    let comp = project.comp_by_id_mut(comp_id).ok_or_else(|| BridgeError::new("no-comp", "Composition missing"))?;
    comp.bg_color = solid.unwrap_or([0.0; 4]);
    comp.layers = stack;
    project.active_comp_id = Some(comp_id);
    Ok(Compiled { project, comp_id, layers })
}

fn z_index(el: &HfElement) -> i64 {
    el.style.css_raw.get("z-index").and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

fn gradient_background(
    doc: &CompositionDocument,
    assets: &Assets,
    project: &mut Project,
    duration: f64,
) -> Option<Layer> {
    let css = doc.background.trim();
    if css.is_empty() || css == "none" {
        return None;
    }
    let el = HfElement {
        id: "background".into(),
        hf_id: "background".into(),
        tag: "div".into(),
        kind: HfElementKind::Shape,
        name: "Background".into(),
        start: 0.0,
        duration,
        track_index: 0,
        track_kind: None,
        trim_start: 0.0,
        playback_rate: 1.0,
        volume: 1.0,
        rect: HfRect { x: 0.0, y: 0.0, width: doc.width.into(), height: doc.height.into() },
        style: HfElementStyle {
            background: Some(css.to_owned()),
            css_raw: BTreeMap::from([("background".to_owned(), css.to_owned())]),
            ..HfElementStyle::default()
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
    Some(place(&el, doc, assets, project)?.main)
}

fn place(el: &HfElement, doc: &CompositionDocument, assets: &Assets, project: &mut Project) -> Option<Placed> {
    let (w, h, dur) = (doc.width, doc.height, doc.duration);
    let mut bare = |make: &dyn Fn(u64) -> Layer| {
        Some(Built { layer: make(project.alloc_uid()), origin: [0.0; 2], backing: None })
    };
    let built = match el.kind {
        HfElementKind::Camera => bare(&|uid| camera_layer(uid, el, doc)),
        HfElementKind::Light => bare(&|uid| light_layer(uid, el, doc)),
        HfElementKind::Adjustment => bare(&|uid| Layer::new_adjustment(uid, &el.name, w, h, dur)),
        HfElementKind::Null => bare(&|uid| Layer::new_null(uid, &el.name, w, h, dur)),
        _ => content::build(el, doc, assets, project),
    }?;
    Some(finish(el, built, project))
}

fn attr<'a>(el: &'a HfElement, name: &str) -> Option<&'a str> {
    el.style.css_raw.get(name).map(|v| v.trim()).filter(|v| !v.is_empty())
}

fn attr_num(el: &HfElement, name: &str) -> Option<f64> {
    super::parse::number(attr(el, name)?)
}

fn flag(el: &HfElement, name: &str) -> bool {
    // A bare attribute (`data-hidden`) is stored with an empty value.
    el.style.css_raw.get(name).is_some_and(|v| !matches!(v.trim(), "false" | "0"))
}

fn keys<'a>(el: &'a HfElement, property: &str) -> Vec<&'a HfKeyframeSpec> {
    el.keyframes.iter().filter(|k| k.property == property).collect()
}

fn has_rotation(el: &HfElement) -> bool {
    el.style.rotation.unwrap_or(0.0) != 0.0
        || el.rot_xyz.iter().any(|r| *r != 0.0)
        || el.keyframes.iter().any(|k| k.property.starts_with("rotation"))
        || el.expressions.contains_key("rotation")
}

fn camera_layer(uid: u64, el: &HfElement, doc: &CompositionDocument) -> Layer {
    let mut layer = Layer::new_camera(uid, &el.name, doc.width, doc.height, doc.duration);
    if let Some(camera) = &mut layer.camera {
        if let Some(zoom) = attr_num(el, "data-zoom").filter(|z| *z > 0.0) {
            camera.zoom.value = PropValue::Scalar(zoom);
        }
        if has_rotation(el) {
            camera.kind = CameraKind::OneNode;
        }
    }
    layer
}

fn light_layer(uid: u64, el: &HfElement, doc: &CompositionDocument) -> Layer {
    let kind = match attr(el, "data-light-type").map(str::to_ascii_lowercase).as_deref() {
        Some("parallel") => LightKind::Parallel,
        Some("point") => LightKind::Point,
        Some("ambient") => LightKind::Ambient,
        _ => LightKind::Spot,
    };
    let mut layer = Layer::new_light(uid, &el.name, kind, doc.width, doc.height, doc.duration);
    if let Some(light) = &mut layer.light {
        light.point_of_interest.value =
            PropValue::Vec3([f64::from(doc.width) * 0.5, f64::from(doc.height) * 0.5, 0.0]);
        for (property, name) in [
            (&mut light.intensity, "data-intensity"),
            (&mut light.cone_angle, "data-cone-angle"),
            (&mut light.shadow_darkness, "data-shadow-darkness"),
            (&mut light.shadow_diffusion, "data-shadow-diffusion"),
        ] {
            if let Some(v) = attr_num(el, name) {
                property.value = PropValue::Scalar(v);
            }
        }
        if let Some(color) = attr(el, "data-light-color").and_then(css_color) {
            light.color.value = PropValue::Color(color);
        }
        light.casts_shadows.value = PropValue::Bool(el.casts_shadows);
    }
    layer
}

/// Applies everything that is not content to `built`.
fn finish(el: &HfElement, built: Built, project: &mut Project) -> Placed {
    let Built { mut layer, origin, backing } = built;
    layer.name.clone_from(&el.name);
    apply_common(el, &mut layer);
    apply_transform(el, &mut layer, origin);
    apply_effects(el, &mut layer, project);
    // The engine applies adjustment masks in composition space, ignoring the transform.
    let mask_origin = if layer.kind == LayerKind::Adjustment { [el.rect.x, el.rect.y] } else { origin };
    apply_masks(el, &mut layer, mask_origin, project);
    if let Some(label) = attr_num(el, "data-label") {
        layer.label = label.clamp(0.0, 16.0) as u8;
    }

    let backing = backing.map(|(mut back, back_origin)| {
        apply_common(el, &mut back);
        back.name = format!("{} Box", el.name);
        back.label = layer.label;
        // Parented, so keyframes and expressions on the main layer move both as one.
        back.parent_id = Some(layer.uid);
        back.transform = Transform::new_centered(origin[0], origin[1]);
        back.transform.anchor_point.value = PropValue::Vec3([back_origin[0], back_origin[1], 0.0]);
        if el.is_3d {
            // Coplanar cards have no defined depth order.
            back.transform.position.value = PropValue::Vec3([origin[0], origin[1], 0.1]);
        }
        back.transform.opacity = layer.transform.opacity.clone();
        apply_masks(el, &mut back, back_origin, project);
        back
    });
    let matte = match el.track_matte.as_deref().map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        Some("alpha") => TrackMatteType::Alpha,
        Some("alpha-inverted") => TrackMatteType::AlphaInverted,
        Some("luma") => TrackMatteType::Luma,
        Some("luma-inverted") => TrackMatteType::LumaInverted,
        _ => TrackMatteType::None,
    };
    Placed { main: layer, backing, matte }
}

/// Timing, switches, blending and material.
fn apply_common(el: &HfElement, layer: &mut Layer) {
    let rate = if el.playback_rate.is_finite() && el.playback_rate > 0.0 { el.playback_rate } else { 1.0 };
    layer.in_point = el.start;
    layer.out_point = el.start + el.duration;
    layer.start_time = el.start - el.trim_start / rate;
    layer.time_stretch = 100.0 / rate;
    layer.enabled = !flag(el, "data-hidden");
    layer.solo = flag(el, "data-solo");
    layer.locked = flag(el, "data-locked");
    layer.is_3d = el.is_3d || matches!(layer.kind, LayerKind::Camera | LayerKind::Light);
    layer.blend_mode = el.style.blend_mode.as_deref().and_then(blend_mode).unwrap_or_default();
    layer.material.casts_shadows.value = PropValue::Enum(i32::from(el.casts_shadows));
    layer.material.accepts_shadows.value = PropValue::Bool(el.accepts_shadows);
}

fn blend_mode(name: &str) -> Option<BlendMode> {
    match name.trim() {
        "plus-lighter" => Some(BlendMode::Add),
        name => BlendMode::from_name(name),
    }
}

fn scalar(name: &str, value: f64) -> Property {
    Property::new(0, name, name, PropValue::Scalar(value))
}

fn apply_transform(el: &HfElement, layer: &mut Layer, origin: [f64; 2]) {
    let (camera, light) = (layer.kind == LayerKind::Camera, layer.kind == LayerKind::Light);
    let size = [el.rect.width, el.rect.height];
    let pivot = if camera || light {
        [0.0; 2]
    } else {
        [("data-anchor-x", 0), ("data-anchor-y", 1)].map(|(a, i)| attr_num(el, a).unwrap_or(0.5) * size[i])
    };
    let mut base = [el.rect.x + pivot[0], el.rect.y + pivot[1], el.pos_z];
    if camera || light {
        // Unplaced cameras and lights keep the engine's default viewpoint.
        let default = layer.transform.position.value.as_vec3().unwrap_or_default();
        for (dim, side, at) in [(0, "left", el.rect.x), (1, "top", el.rect.y), (2, "data-pos-z", el.pos_z)] {
            if at == 0.0 && attr(el, side).is_none() {
                base[dim] = default[dim];
            }
        }
    }
    let t = &mut layer.transform;
    t.anchor_point.value = PropValue::Vec3([origin[0] + pivot[0], origin[1] + pivot[1], 0.0]);

    let expression = |property: &mut Property, name: &str| {
        if let Some(js) = el.expressions.get(name).filter(|js| !js.trim().is_empty()) {
            property.expression = Some(js.clone());
            property.expression_enabled = true;
        }
    };

    let offsets = [pivot[0], pivot[1], 0.0];
    let mut axes = [scalar("X Position", base[0]), scalar("Y Position", base[1]), scalar("Z Position", base[2])];
    for ((axis, name), offset) in axes.iter_mut().zip(["x", "y", "z"]).zip(offsets) {
        animate_scalar(axis, &keys(el, name), &|v| v + offset);
    }
    let refs = [&axes[0], &axes[1], &axes[2]];
    expression(&mut t.position, "position");
    let aimed_by_rotation = light && has_rotation(el);
    if t.position.expression.is_some() || aimed_by_rotation {
        // Expressions run on the combined property only.
        merge_axes(&mut t.position, refs, 0.25);
    } else if !merge_aligned(&mut t.position, refs) {
        t.position.value = PropValue::Vec3(refs.map(|p| p.value.as_f64().unwrap_or(0.0)));
        t.position.keyframes.clear();
        t.separate_dimensions();
        for (slot, axis) in [&mut t.position_x, &mut t.position_y, &mut t.position_z].into_iter().zip(axes) {
            if let Some(p) = slot {
                p.value = axis.value;
                p.keyframes = axis.keyframes;
            }
        }
    }

    let percent = |v: f64| v * 100.0;
    let mut scales = [
        scalar("x", percent(el.style.scale_x.unwrap_or(1.0))),
        scalar("y", percent(el.style.scale_y.unwrap_or(1.0))),
        scalar("z", 100.0),
    ];
    for (axis, name) in scales.iter_mut().zip(["scale_x", "scale_y"]) {
        // A per-axis channel wins over the uniform one.
        let own = keys(el, name);
        animate_scalar(axis, &if own.is_empty() { keys(el, "scale") } else { own }, &percent);
    }
    merge_axes(&mut t.scale, [&scales[0], &scales[1], &scales[2]], 0.02);
    expression(&mut t.scale, "scale");

    let spin = el.style.rotation.unwrap_or(0.0) + el.rot_xyz[2];
    for (property, name, value) in [
        (&mut t.x_rotation, "rotation_x", el.rot_xyz[0]),
        (&mut t.y_rotation, "rotation_y", el.rot_xyz[1]),
        (&mut t.z_rotation, "rotation", spin),
        (&mut t.opacity, "opacity", percent(el.style.opacity.unwrap_or(1.0)).clamp(0.0, 100.0)),
    ] {
        property.value = PropValue::Scalar(value);
        let unit = if name == "opacity" { 100.0 } else { 1.0 };
        animate_scalar(property, &keys(el, name), &|v| v * unit);
        expression(property, name);
    }

    // With the target on the light itself the engine aims along the rotated +Z axis.
    if aimed_by_rotation && let Some(l) = &mut layer.light {
        l.point_of_interest.value = layer.transform.position.value.clone();
        l.point_of_interest.keyframes.clone_from(&layer.transform.position.keyframes);
    }
}

/// JSON as the parameter's type; numbers and booleans stand in for each other.
fn param_value(json: &Value, like: &PropValue) -> Option<PropValue> {
    json_to_prop(json, like).or_else(|| match like {
        PropValue::Bool(_) => Some(PropValue::Bool(json_number(json)? != 0.0)),
        PropValue::Enum(_) => {
            let n = json.as_bool().map(f64::from).or_else(|| json_number(json))?;
            Some(PropValue::Enum(n.round() as i32))
        }
        PropValue::Scalar(_) => {
            Some(PropValue::Scalar(json.as_bool().map(f64::from).or_else(|| json_number(json))?))
        }
        PropValue::Color(_) => Some(PropValue::Color(css_color(json.as_str()?)?)),
        _ => None,
    })
}

fn apply_effects(el: &HfElement, layer: &mut Layer, project: &mut Project) {
    for (index, spec) in el.vfx_effects.iter().enumerate() {
        let uid = project.alloc_uid();
        let Some(mut effect) = instantiate_effect(uid, &mut project.next_uid, &spec.effect_id) else { continue };
        effect.enabled = spec.enabled;
        if !spec.display_name.is_empty() {
            effect.name.clone_from(&spec.display_name);
        }
        for (name, json) in &spec.params {
            if let Some(p) = effect.param_by_name_mut(name)
                && let Some(value) = param_value(json, &p.value)
            {
                p.value = value;
            }
        }
        // `vfx.<i>` counts entries in `data-vfx`, including unknown effects skipped above.
        let prefix = format!("vfx.{index}.");
        let mut channels: BTreeMap<&str, Vec<&HfKeyframeSpec>> = BTreeMap::new();
        for key in &el.keyframes {
            if let Some(param) = key.property.strip_prefix(&prefix) {
                channels.entry(param).or_default().push(key);
            }
        }
        for (name, keys) in channels {
            if let Some(p) = effect.param_by_name_mut(name) {
                let like = p.value.clone();
                animate_value(p, &keys, &|v| param_value(v, &like));
            }
        }
        layer.effects.push(effect);
    }
}

fn apply_masks(el: &HfElement, layer: &mut Layer, origin: [f64; 2], project: &mut Project) {
    let Some(d) = &el.mask_path else { return };
    let mode = match el.mask_mode.as_deref().map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        Some("none") => MaskMode::None,
        Some("subtract") => MaskMode::Subtract,
        Some("intersect") => MaskMode::Intersect,
        Some("lighten") => MaskMode::Lighten,
        Some("darken") => MaskMode::Darken,
        Some("difference") => MaskMode::Difference,
        _ => MaskMode::Add,
    };
    for mut path in parse_svg_path_d(d) {
        for v in &mut path.vertices {
            v.pos = [v.pos[0] + origin[0], v.pos[1] + origin[1]];
        }
        // Masks fill their contour whether or not the path ends in `Z`.
        path.closed = true;
        let uid = project.alloc_uid();
        // `Mask::new` numbers its four properties from `uid + 1`.
        project.next_uid += 4;
        let mut mask = Mask::new(uid, format!("Mask {}", layer.masks.len() + 1), path);
        mask.mode = mode;
        layer.masks.push(mask);
    }
}

fn draws(kind: LayerKind) -> bool {
    !matches!(kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null | LayerKind::Adjustment)
}

/// Flattens elements (front first) and pairs each matte with the nearest drawable element above.
///
/// The engine hides a matte only when it is the implicit `index - 1` layer, so a matte separated
/// from its target is referenced by id and switched off instead.
fn stack_layers(mut placed: Vec<Placed>) -> Vec<Layer> {
    for i in 0..placed.len() {
        if placed[i].matte == TrackMatteType::None {
            continue;
        }
        let Some(m) = (0..i).rev().find(|&m| draws(placed[m].main.kind)) else { continue };
        let adjacent = m + 1 == i && placed[m].backing.is_none();
        let matte_uid = placed[m].main.uid;
        if !adjacent {
            placed[m].main.enabled = false;
        }
        if let Some(back) = &mut placed[m].backing {
            back.enabled = false;
        }
        let target = &mut placed[i];
        target.main.track_matte = target.matte;
        target.main.track_matte_layer_id = (!adjacent).then_some(matte_uid);
        if let Some(back) = &mut target.backing {
            back.track_matte = target.matte;
            back.track_matte_layer_id = Some(matte_uid);
        }
    }
    placed.into_iter().flat_map(|p| std::iter::once(p.main).chain(p.backing)).collect()
}

/// Straight-alpha sRGB from a CSS colour; `None` for gradients and anything else.
fn css_color(s: &str) -> Option<[f64; 4]> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
        let bytes: Vec<u32> = match digits.len() {
            3 | 4 => digits.iter().map(|d| d * 17).collect(),
            6 | 8 => digits.chunks(2).map(|p| p[0] * 16 + p[1]).collect(),
            _ => return None,
        };
        let channel = |i: usize| bytes.get(i).map_or(1.0, |b| f64::from(*b) / 255.0);
        return Some([channel(0), channel(1), channel(2), channel(3)]);
    }
    if let Some((name, rest)) = s.split_once('(') {
        let body = rest.strip_suffix(')')?.replace(['/', ','], " ");
        let args: Vec<&str> = body.split_whitespace().collect();
        let num = |i: usize, percent_of: f64| -> Option<f64> {
            let a = args.get(i)?;
            match a.strip_suffix('%') {
                Some(p) => Some(p.parse::<f64>().ok()? / 100.0 * percent_of),
                None => a.trim_end_matches("deg").parse().ok(),
            }
            .filter(|v: &f64| v.is_finite())
        };
        let alpha = if args.len() > 3 { num(3, 1.0)?.clamp(0.0, 1.0) } else { 1.0 };
        return match name {
            "rgb" | "rgba" => {
                let c = |i| Some((num(i, 255.0)? / 255.0).clamp(0.0, 1.0));
                Some([c(0)?, c(1)?, c(2)?, alpha])
            }
            "hsl" | "hsla" => {
                let (h, s, l) = (num(0, 360.0)?, num(1, 100.0)? / 100.0, num(2, 100.0)? / 100.0);
                let a = s * l.min(1.0 - l);
                let f = |n: f64| {
                    let k = (n + h / 30.0).rem_euclid(12.0);
                    (l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)).clamp(0.0, 1.0)
                };
                Some([f(0.0), f(8.0), f(4.0), alpha])
            }
            _ => None,
        };
    }
    let hex = match s.as_str() {
        "transparent" => return Some([0.0; 4]),
        "black" => "#000",
        "white" => "#fff",
        "red" => "#f00",
        "lime" => "#0f0",
        "green" => "#008000",
        "blue" => "#00f",
        "yellow" => "#ff0",
        "cyan" | "aqua" => "#0ff",
        "magenta" | "fuchsia" => "#f0f",
        "gray" | "grey" => "#808080",
        "silver" => "#c0c0c0",
        "maroon" => "#800000",
        "olive" => "#808000",
        "navy" => "#000080",
        "teal" => "#008080",
        "purple" => "#800080",
        "orange" => "#ffa500",
        "pink" => "#ffc0cb",
        "gold" => "#ffd700",
        _ => return None,
    };
    css_color(hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::parse_html;

    fn doc(body: &str) -> CompositionDocument {
        parse_html(&format!(
            r##"<div id="c" data-composition-id="c" data-width="400" data-height="200" data-duration="4" style="background:#336699">{body}</div>"##
        ))
        .expect("doc")
    }

    fn compile(body: &str) -> (Compiled, Vec<Layer>) {
        let c = compile_document(&doc(body), &Assets::new()).expect("compile");
        let layers = c.project.comp_by_id(c.comp_id).expect("comp").layers.clone();
        (c, layers)
    }

    fn solid(uid: u64) -> Built {
        Built { layer: Layer::new_solid(uid, "s", 100, 50, [1.0; 4], 4.0), origin: [10.0, 5.0], backing: None }
    }

    #[test]
    fn box_lands_on_its_rect_and_keys_are_absolute() {
        let d = doc(
            r##"<div id="a" data-start="1" data-duration="2" data-anchor-x="0.25" data-mask-path="M0 0 L10 0 L10 10 Z"
            data-keyframes='[{"property":"x","time":1,"value":40},{"property":"x","time":2,"value":140},{"property":"y","time":1.5,"value":60},{"property":"opacity","time":1,"value":0.5}]'
            style="left:40px;top:60px;width:100px;height:50px;opacity:.3;transform:rotate(30deg) scale(2);background:red"></div>"##,
        );
        let mut project = Project::new("t");
        let l = finish(&d.elements[0], solid(1), &mut project).main;
        assert_eq!(l.transform.anchor_point.value.as_vec3(), Some([35.0, 30.0, 0.0]));
        assert_eq!(l.transform.eval_position(1.0), [65.0, 85.0, 0.0]);
        assert_eq!(l.transform.eval_position(1.5), [115.0, 85.0, 0.0]);
        assert_eq!(l.transform.scale.value.as_vec3(), Some([200.0, 200.0, 100.0]));
        assert_eq!(l.transform.z_rotation.value.as_f64(), Some(30.0));
        assert_eq!(l.transform.opacity.eval_at(3.0).as_f64(), Some(50.0));
        assert_eq!((l.in_point, l.out_point), (1.0, 3.0));
        assert_eq!(l.masks[0].path.value.as_path().and_then(|p| p.bounds()), Some([10.0, 5.0, 20.0, 15.0]));
    }

    #[test]
    fn position_expression_sees_misaligned_keys() {
        let mut d = doc(
            r##"<div id="a" data-kind="null" data-keyframes='[{"property":"x","time":0,"value":0,"easing":"ease"},{"property":"x","time":2,"value":100},{"property":"y","time":1,"value":0},{"property":"y","time":3,"value":80}]'></div>"##,
        );
        let mut project = Project::new("t");
        let split = finish(&d.elements[0], solid(1), &mut project).main;
        assert!(split.transform.position.dimensions_separated);
        d.elements[0].expressions.insert("position".into(), "value".into());
        let merged = finish(&d.elements[0], solid(1), &mut project).main;
        assert!(merged.transform.position.expression_enabled && !merged.transform.position.dimensions_separated);
        for i in 0..=30 {
            let t = f64::from(i) / 10.0;
            let (a, b) = (split.transform.eval_position(t), merged.transform.eval_position(t));
            assert!((0..3).all(|d| (a[d] - b[d]).abs() < 0.5), "{t}: {a:?} {b:?}");
        }
    }

    #[test]
    fn front_first_by_z_index_then_dom_over_background() {
        let (c, layers) = compile(
            r##"<div id="a" data-kind="null" style="z-index:5"></div><div id="b" data-kind="null"></div><div id="d" data-kind="adjustment"></div>"##,
        );
        let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["a", "d", "b", "Background"]);
        let ids: Vec<&str> = c.layers.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "d"]);
        assert_eq!(layers[3].solid_color, Some([0.2, 0.4, 0.6, 1.0]));
    }

    #[test]
    fn mattes_pair_with_the_drawable_layer_above() {
        let placed = |uid, matte, backing: bool| Placed {
            main: solid(uid).layer,
            backing: backing.then(|| solid(uid + 10).layer),
            matte,
        };
        let plain = stack_layers(vec![placed(1, TrackMatteType::None, false), placed(2, TrackMatteType::Luma, true)]);
        assert_eq!((plain[1].track_matte, plain[1].track_matte_layer_id), (TrackMatteType::Luma, None));
        assert_eq!(plain[2].track_matte_layer_id, Some(1));
        let boxed = stack_layers(vec![placed(1, TrackMatteType::None, true), placed(2, TrackMatteType::Alpha, false)]);
        assert!(!boxed[0].enabled && !boxed[1].enabled);
        assert_eq!(boxed[2].track_matte_layer_id, Some(1));
    }

    #[test]
    fn cameras_and_lights_aim_at_the_centre() {
        let (_, l) = compile(
            r##"<div id="cam" data-kind="camera" data-zoom="700"></div><div id="turn" data-kind="camera" data-rot-y="10"></div>
            <div id="key" data-kind="light" data-light-type="point" data-intensity="80" data-light-color="#f00" data-casts-shadows="true" data-pos-z="-300" style="left:20px;top:30px"></div>"##,
        );
        let (light, turned, cam) = (&l[0], &l[1], &l[2]);
        let options = cam.camera.as_ref().expect("camera");
        assert_eq!((options.kind, options.zoom.value.as_f64()), (CameraKind::TwoNode, Some(700.0)));
        assert_eq!(cam.transform.eval_position(0.0), [200.0, 100.0, -400.0 * 50.0 / 36.0]);
        assert_eq!(turned.camera.as_ref().map(|c| c.kind), Some(CameraKind::OneNode));
        assert_eq!(light.transform.eval_position(0.0), [20.0, 30.0, -300.0]);
        let o = light.light.as_ref().expect("light");
        assert_eq!((o.kind, o.casts_shadows.value.as_bool()), (LightKind::Point, Some(true)));
        assert_eq!(o.point_of_interest.value.as_vec3(), Some([200.0, 100.0, 0.0]));
        assert_eq!(o.color.value.as_color(), Some([1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn effect_params_and_keys_reach_the_instance() {
        let (_, l) = compile(
            r##"<div id="a" data-kind="adjustment" data-vfx='[{"effect_id":"nope"},{"effect_id":"Gaussian Blur","enabled":false,"params":{"blurriness":12,"bogus":1}}]'
            data-keyframes='[{"property":"vfx.1.blurriness","time":0,"value":0},{"property":"vfx.1.blurriness","time":2,"value":20}]'></div>"##,
        );
        assert_eq!(l[0].effects.len(), 1);
        assert!(!l[0].effects[0].enabled);
        assert_eq!(l[0].effects[0].param_value_at("blurriness", 1.0), Some(PropValue::Scalar(10.0)));
    }
}
