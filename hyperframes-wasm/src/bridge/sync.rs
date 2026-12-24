//! Project diff -> HTML patch ops (see the dialect in `bridge/mod.rs`).

use std::collections::{BTreeMap, HashSet};

use hyperframes_bridge::api::{
    CompositionDocument, HfEffectSpec, HfElement, HfElementKind, HfKeyframeSpec, HtmlPatchOp,
};
use rattlefx_engine::model::{
    BlendMode, Comp, EffectInstance, KeyInterp, Keyframe, KeyframeEase, Layer, LayerKind, LightKind,
    Project, PropValue, Property, TrackMatteType,
};
use serde::Serialize;
use serde_json::{Value, json};

use super::value::prop_to_json;

pub struct SyncPlan {
    pub ops: Vec<HtmlPatchOp>,
    /// Human-readable descriptions of project changes the dialect cannot express.
    pub unsynced: Vec<String>,
}

/// Diffs `after` against `before` (same comp) and expresses the edits as HTML patch ops.
pub fn diff_to_patches(
    before: &Project,
    after: &Project,
    comp_id: u64,
    doc: &CompositionDocument,
    layers: &[(String, u64)],
) -> SyncPlan {
    let mut plan = SyncPlan { ops: Vec::new(), unsynced: Vec::new() };
    let (Some(a), Some(b)) = (before.comp_by_id(comp_id), after.comp_by_id(comp_id)) else {
        plan.unsynced.push("The composition was added or removed".into());
        return plan;
    };
    diff_comp(a, b, &mut plan);

    // Deletions, last document element first.
    for (id, uid) in layers.iter().rev() {
        if a.layer_by_id(*uid).is_some() && b.layer_by_id(*uid).is_none() {
            plan.ops.push(HtmlPatchOp::DeleteElement { element_id: id.clone() });
        }
    }

    let mut taken: HashSet<String> = doc.elements.iter().map(|e| e.id.clone()).collect();
    taken.extend(layers.iter().map(|(id, _)| id.clone()));

    // Stacking: engine index 0 is the front layer.
    let kept_before: Vec<u64> =
        a.layers.iter().map(|l| l.uid).filter(|u| b.layer_by_id(*u).is_some()).collect();
    let kept_after: Vec<u64> =
        b.layers.iter().map(|l| l.uid).filter(|u| a.layer_by_id(*u).is_some()).collect();
    let added = b.layers.iter().filter(|l| a.layer_by_id(l.uid).is_none()).count();
    let added_behind = b.layers.iter().skip(added).any(|l| a.layer_by_id(l.uid).is_none());
    let has_z = doc.elements.iter().any(|e| e.style.css_raw.contains_key("z-index"));
    let restack = kept_before != kept_after || added_behind || (added > 0 && has_z);
    let count = b.layers.len();

    // Back to front, so new elements land in DOM order.
    for (index, layer) in b.layers.iter().enumerate().rev() {
        let z = (count - index).to_string();
        let Some(old) = a.layer_by_id(layer.uid) else {
            add_layer(layer, restack.then_some(z), &mut taken, &mut plan);
            continue;
        };
        let Some(id) = layers.iter().find(|(_, u)| *u == layer.uid).map(|(id, _)| id.as_str()) else {
            if old != layer {
                plan.unsynced.push(format!("Layer '{}' has no HTML element", layer.name));
            }
            continue;
        };
        if restack {
            style(&mut plan, id, "z-index", z);
        }
        if old != layer {
            diff_layer(old, layer, id, doc.elements.iter().find(|e| e.id == id), &mut plan);
        }
    }
    plan
}

fn style(plan: &mut SyncPlan, id: &str, property: &str, value: impl Into<String>) {
    plan.ops.push(HtmlPatchOp::SetStyle {
        element_id: id.to_owned(),
        property: property.to_owned(),
        value: value.into(),
    });
}

/// Rounds away floating-point noise so HTML stays readable.
fn tidy(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

fn diff_comp(a: &Comp, b: &Comp, plan: &mut SyncPlan) {
    let width = (a.width != b.width).then_some(b.width);
    let height = (a.height != b.height).then_some(b.height);
    let fps = (a.frame_rate != b.frame_rate).then(|| tidy(b.frame_rate.as_f64()));
    let duration = (a.duration != b.duration).then_some(b.duration);
    if width.is_some() || height.is_some() || fps.is_some() || duration.is_some() {
        plan.ops.push(HtmlPatchOp::SetCompositionMeta { width, height, fps, duration });
    }
    let mut masked = a.clone();
    masked.width = b.width;
    masked.height = b.height;
    masked.frame_rate = b.frame_rate;
    masked.duration = b.duration;
    masked.work_area_duration = b.work_area_duration;
    masked.layers.clone_from(&b.layers);
    for key in changed_keys(&masked, b) {
        plan.unsynced.push(format!("Composition {key} changed and was not written to HTML"));
    }
}

/// Top-level serialized fields that differ, as readable words.
fn changed_keys<T: Serialize>(a: &T, b: &T) -> Vec<String> {
    let (Ok(Value::Object(a)), Ok(Value::Object(b))) =
        (serde_json::to_value(a), serde_json::to_value(b))
    else {
        return Vec::new();
    };
    b.iter()
        .filter(|(k, v)| a.get(*k) != Some(v))
        .map(|(k, _)| k.replace('_', " "))
        .collect()
}

/// One scalar dialect channel: `dialect = component(dim) * scale + offset`.
struct Channel<'a> {
    name: &'static str,
    before: &'a Property,
    after: &'a Property,
    dim: usize,
    scale: f64,
    offset: f64,
}

fn component(value: &PropValue, dim: usize) -> f64 {
    value.to_components().get(dim).copied().unwrap_or(0.0)
}

fn keys(p: &Property, value: impl Fn(&Keyframe) -> Value, dim: usize, name: &str) -> Vec<HfKeyframeSpec> {
    p.keyframes
        .iter()
        .enumerate()
        .map(|(i, k)| HfKeyframeSpec {
            property: name.to_owned(),
            time: tidy(k.time),
            value: value(k),
            easing: p.keyframes.get(i + 1).map_or_else(|| "linear".into(), |n| easing(k, n, dim)),
        })
        .collect()
}

/// Easing of the segment leaving `k`.
fn easing(k: &Keyframe, next: &Keyframe, dim: usize) -> String {
    if k.out_interp == KeyInterp::Hold {
        return "hold".into();
    }
    let out_linear = k.out_interp == KeyInterp::Linear;
    let in_linear = matches!(next.in_interp, KeyInterp::Linear | KeyInterp::Hold);
    if out_linear && in_linear {
        return "linear".into();
    }
    let dt = (next.time - k.time).max(1e-9);
    let slope = (component(&next.value, dim) - component(&k.value, dim)) / dt;
    // (x, y) distance of a control point from its own end of the unit curve.
    let handle = |linear: bool, ease: &[KeyframeEase]| match ease.get(dim).or_else(|| ease.first()) {
        Some(e) if !linear => {
            let x = e.influence / 100.0;
            let y = if slope.abs() > 1e-9 { x * e.speed / slope } else { 0.0 };
            (x, y)
        }
        _ => (1.0 / 3.0, 1.0 / 3.0),
    };
    let (x1, y1) = handle(out_linear, &k.out_ease);
    let (x2, y2) = handle(in_linear, &next.in_ease);
    let easy = |x: f64, y: f64| (x - 1.0 / 3.0).abs() < 1e-4 && y.abs() < 1e-6;
    if easy(x1, y1) && easy(x2, y2) {
        return "ease".into();
    }
    format!("cubic-bezier({},{},{},{})", tidy(x1), tidy(y1), tidy(1.0 - x2), tidy(1.0 - y2))
}

fn channel_keys(c: &Channel, p: &Property) -> Vec<HfKeyframeSpec> {
    let map = |k: &Keyframe| json!(tidy(component(&k.value, c.dim) * c.scale + c.offset));
    keys(p, map, c.dim, c.name)
}

fn diff_keys(id: &str, old: &[HfKeyframeSpec], new: &[HfKeyframeSpec], plan: &mut SyncPlan) {
    for k in old.iter().rev() {
        if !new.contains(k) {
            plan.ops.push(HtmlPatchOp::RemoveKeyframe {
                element_id: id.to_owned(),
                property: k.property.clone(),
                time: k.time,
            });
        }
    }
    for k in new {
        if !old.contains(k) {
            plan.ops.push(HtmlPatchOp::AddKeyframe { element_id: id.to_owned(), keyframe: k.clone() });
        }
    }
}

/// The new static dialect value, when the channel is not animated and needs rewriting.
fn static_change(c: &Channel) -> Option<f64> {
    if !c.after.keyframes.is_empty() {
        return None;
    }
    let new = component(&c.after.value, c.dim);
    let changed = !c.before.keyframes.is_empty() || component(&c.before.value, c.dim) != new;
    changed.then(|| tidy(new * c.scale + c.offset))
}

/// A `(document, engine)` value pair describing the same state of `before`.
fn calibrate(
    element: Option<&HfElement>,
    before: &Property,
    dim: usize,
    name: &str,
    fixed: Option<f64>,
) -> (f64, f64) {
    let engine = component(&before.value, dim);
    let keyed = || {
        element?.keyframes.iter().filter(|k| k.property == name).find_map(|spec| {
            let key = before.keyframes.iter().find(|k| (k.time - spec.time).abs() < 1e-5)?;
            Some((spec.value.as_f64()?, component(&key.value, dim)))
        })
    };
    let pair = if before.keyframes.is_empty() { None } else { keyed() };
    pair.unwrap_or((fixed.unwrap_or(engine), engine))
}

/// Position source and component for one axis, respecting separated dimensions.
fn axis(layer: &Layer, dim: usize) -> (&Property, usize) {
    let t = &layer.transform;
    let separated = [&t.position_x, &t.position_y, &t.position_z].get(dim).and_then(|p| p.as_ref());
    match separated {
        Some(p) if t.position.dimensions_separated => (p, 0),
        _ => (&t.position, dim),
    }
}

fn diff_transform(a: &Layer, b: &Layer, id: &str, element: Option<&HfElement>, plan: &mut SyncPlan) {
    let mut moved = [None; 3];
    for (dim, name) in ["x", "y", "z"].into_iter().enumerate() {
        let ((before, bd), (after, ad)) = (axis(a, dim), axis(b, dim));
        let base = element.map(|e| [e.rect.x, e.rect.y, e.pos_z][dim]);
        let (doc_value, engine_value) = calibrate(element, before, bd, name, base);
        let offset = doc_value - engine_value;
        let old = Channel { name, before, after: before, dim: bd, scale: 1.0, offset };
        let new = Channel { name, before, after, dim: ad, scale: 1.0, offset };
        // z keys only matter when some depth is involved.
        let flat = |p: &Property, d: usize| {
            component(&p.value, d) == 0.0 && p.keyframes.iter().all(|k| component(&k.value, d) == 0.0)
        };
        if dim == 2 && flat(before, bd) && flat(after, ad) {
            continue;
        }
        diff_keys(id, &channel_keys(&old, before), &channel_keys(&new, after), plan);
        let value = component(&after.value, ad);
        if after.keyframes.is_empty()
            && (!before.keyframes.is_empty() || component(&before.value, bd) != value)
        {
            moved[dim] = Some(tidy(value + offset));
        }
    }
    if let Some(z) = moved[2] {
        style(plan, id, "data-pos-z", z.to_string());
    }

    let (ta, tb) = (&a.transform, &b.transform);

    // Scale: keep whatever factor the document already applies on top of the engine percentage.
    let factor = |dim: usize, doc_scale: Option<f64>| {
        let fixed = doc_scale.or(Some(component(&ta.scale.value, dim) / 100.0));
        let (doc_value, engine) = calibrate(element, &ta.scale, dim, "scale", fixed);
        if engine.abs() > 1e-9 { doc_value / engine } else { 0.01 }
    };
    let fx = factor(0, element.and_then(|e| e.style.scale_x));
    let fy = factor(1, element.and_then(|e| e.style.scale_y));
    fn channel<'a>(name: &'static str, before: &'a Property, after: &'a Property, dim: usize, scale: f64) -> Channel<'a> {
        Channel { name, before, after, dim, scale, offset: 0.0 }
    }
    let uniform = |p: &Property| {
        let same = |v: &PropValue| (component(v, 0) * fx - component(v, 1) * fy).abs() < 1e-9;
        if p.keyframes.is_empty() { same(&p.value) } else { p.keyframes.iter().all(|k| same(&k.value)) }
    };
    let scale_keys = |p: &Property| {
        if uniform(p) {
            channel_keys(&channel("scale", p, p, 0, fx), p)
        } else {
            let mut out = channel_keys(&channel("scale_x", p, p, 0, fx), p);
            out.extend(channel_keys(&channel("scale_y", p, p, 1, fy), p));
            out
        }
    };
    diff_keys(id, &scale_keys(&ta.scale), &scale_keys(&tb.scale), plan);
    let scale_x = static_change(&channel("scale_x", &ta.scale, &tb.scale, 0, fx));
    let scale_y = static_change(&channel("scale_y", &ta.scale, &tb.scale, 1, fy));

    let rotation = channel("rotation", &ta.z_rotation, &tb.z_rotation, 0, 1.0);
    let opacity = channel("opacity", &ta.opacity, &tb.opacity, 0, 0.01);
    let rot_x = channel("rotation_x", &ta.x_rotation, &tb.x_rotation, 0, 1.0);
    let rot_y = channel("rotation_y", &ta.y_rotation, &tb.y_rotation, 0, 1.0);
    for c in [&rotation, &opacity, &rot_x, &rot_y] {
        diff_keys(id, &channel_keys(c, c.before), &channel_keys(c, c.after), plan);
    }
    for (c, attr) in [(&rot_x, "data-rot-x"), (&rot_y, "data-rot-y")] {
        if let Some(v) = static_change(c) {
            style(plan, id, attr, v.to_string());
        }
    }

    let (x, y) = (moved[0], moved[1]);
    let (rotation, opacity) = (static_change(&rotation), static_change(&opacity));
    if [x, y, rotation, scale_x, scale_y, opacity].iter().any(Option::is_some) {
        plan.ops.push(HtmlPatchOp::SetTransform {
            element_id: id.to_owned(),
            x,
            y,
            width: None,
            height: None,
            rotation,
            scale_x,
            scale_y,
            opacity,
        });
    }

    for (name, old, new) in [
        ("position", &ta.position, &tb.position),
        ("scale", &ta.scale, &tb.scale),
        ("rotation", &ta.z_rotation, &tb.z_rotation),
        ("opacity", &ta.opacity, &tb.opacity),
    ] {
        let active = |p: &Property| p.expression.clone().filter(|_| p.expression_enabled);
        if active(old) != active(new) {
            plan.ops.push(HtmlPatchOp::SetExpression {
                element_id: id.to_owned(),
                property: name.into(),
                expression: active(new),
            });
        }
    }
}

fn effect_spec(e: &EffectInstance, active: bool) -> HfEffectSpec {
    HfEffectSpec {
        effect_id: e.effect_id.clone(),
        display_name: e.name.clone(),
        enabled: e.enabled && active,
        params: e.params.iter().map(|p| (p.match_name.clone(), prop_to_json(&p.value))).collect(),
    }
}

fn effect_keys(effects: &[EffectInstance]) -> Vec<HfKeyframeSpec> {
    let mut out = Vec::new();
    for (i, e) in effects.iter().enumerate() {
        for p in &e.params {
            let name = format!("vfx.{i}.{}", p.match_name);
            out.extend(keys(p, |k| prop_to_json(&k.value), 0, &name));
        }
    }
    out
}

fn diff_effects(a: &Layer, b: &Layer, id: &str, plan: &mut SyncPlan) {
    let exists = |uid| b.effects.iter().any(|e| e.uid == uid);
    let on = |e: &EffectInstance, l: &Layer| e.enabled && l.effects_active;
    let survivors: Vec<&EffectInstance> = a.effects.iter().filter(|e| exists(e.uid)).collect();
    // Patch ops can only remove and append, so anything else rebuilds the stack.
    let rebuild = survivors.len() > b.effects.len()
        || survivors.iter().zip(&b.effects).any(|(old, new)| {
            old.uid != new.uid || old.effect_id != new.effect_id || on(old, a) != on(new, b)
        });
    let shifted = rebuild
        || b.effects.len() < a.effects.len()
        || a.effects.iter().zip(&b.effects).any(|(old, new)| old.uid != new.uid);

    let old_keys = effect_keys(&a.effects);
    let new_keys = effect_keys(&b.effects);
    // Indices move: drop old keys while their indices are still valid.
    if shifted {
        diff_keys(id, &old_keys, &[], plan);
    }
    for (i, e) in a.effects.iter().enumerate().rev() {
        if rebuild || !exists(e.uid) {
            plan.ops.push(HtmlPatchOp::RemoveEffect { element_id: id.to_owned(), effect_index: i });
        }
    }
    let kept = if rebuild { 0 } else { survivors.len() };
    for (i, (old, new)) in survivors.iter().zip(&b.effects).take(kept).enumerate() {
        for p in &new.params {
            let previous = old.params.iter().find(|q| q.match_name == p.match_name);
            let changed = previous.is_none_or(|q| q.value != p.value || !q.keyframes.is_empty());
            if p.keyframes.is_empty() && changed {
                plan.ops.push(HtmlPatchOp::UpdateEffectParam {
                    element_id: id.to_owned(),
                    effect_index: i,
                    param: p.match_name.clone(),
                    value: prop_to_json(&p.value),
                });
            }
        }
    }
    for e in b.effects.iter().skip(kept) {
        plan.ops.push(HtmlPatchOp::AddEffect {
            element_id: id.to_owned(),
            effect: effect_spec(e, b.effects_active),
        });
    }
    diff_keys(id, if shifted { &[] } else { &old_keys }, &new_keys, plan);

    let expressions = |l: &Layer| {
        l.effects
            .iter()
            .flat_map(|e| &e.params)
            .filter_map(|p| p.expression.clone().filter(|_| p.expression_enabled).map(|x| (p.uid, x)))
            .collect::<BTreeMap<_, _>>()
    };
    if expressions(a) != expressions(b) {
        plan.unsynced.push(format!("Layer '{}': effect parameter expressions changed", b.name));
    }
}

fn css_color([r, g, b, a]: [f64; 4]) -> String {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a >= 1.0 {
        format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
    } else {
        format!("rgba({}, {}, {}, {})", byte(r), byte(g), byte(b), tidy(a.max(0.0)))
    }
}

fn blend_name(mode: BlendMode) -> String {
    use BlendMode as B;
    match mode {
        B::Add => "plus-lighter".into(),
        B::Normal | B::Multiply | B::Screen | B::Overlay | B::Darken | B::Lighten | B::ColorDodge
        | B::ColorBurn | B::HardLight | B::SoftLight | B::Difference | B::Exclusion | B::Hue
        | B::Saturation | B::Color | B::Luminosity => mode.name().to_ascii_lowercase().replace(' ', "-"),
        _ => mode.name().into(),
    }
}

fn diff_layer(a: &Layer, b: &Layer, id: &str, element: Option<&HfElement>, plan: &mut SyncPlan) {
    if a.name != b.name {
        style(plan, id, "data-name", b.name.as_str());
    }
    if a.label != b.label {
        style(plan, id, "data-label", b.label.to_string());
    }
    for (old, new, attr) in [
        (!a.enabled, !b.enabled, "data-hidden"),
        (a.solo, b.solo, "data-solo"),
        (a.locked, b.locked, "data-locked"),
        (a.is_3d, b.is_3d, "data-3d"),
    ] {
        if old != new {
            style(plan, id, attr, if new { "true" } else { "" });
        }
    }
    if a.track_matte != b.track_matte {
        let matte = match b.track_matte {
            TrackMatteType::None => "",
            TrackMatteType::Alpha => "alpha",
            TrackMatteType::AlphaInverted => "alpha-inverted",
            TrackMatteType::Luma => "luma",
            TrackMatteType::LumaInverted => "luma-inverted",
        };
        style(plan, id, "data-track-matte", matte);
    }
    if a.blend_mode != b.blend_mode {
        plan.ops.push(HtmlPatchOp::SetBlendMode {
            element_id: id.to_owned(),
            blend_mode: blend_name(b.blend_mode),
        });
    }
    let length = |l: &Layer| tidy(l.out_point - l.in_point);
    let start = (a.in_point != b.in_point).then(|| tidy(b.in_point));
    let duration = (length(a) != length(b)).then(|| length(b));
    if start.is_some() || duration.is_some() {
        plan.ops.push(HtmlPatchOp::SetTiming {
            element_id: id.to_owned(),
            start,
            duration,
            track_index: None,
        });
    }
    // start_time is expressed as the source offset at the in point.
    let trim = |l: &Layer| tidy((l.in_point - l.start_time) * 100.0 / l.time_stretch.abs().max(1e-6));
    if trim(a) != trim(b) && matches!(b.kind, LayerKind::Footage | LayerKind::Precomp) {
        let base = element.map_or(0.0, |e| e.trim_start);
        style(plan, id, "data-media-start", tidy((base + trim(b) - trim(a)).max(0.0)).to_string());
    }

    diff_transform(a, b, id, element, plan);
    diff_effects(a, b, id, plan);

    // `masked` is `a` with everything expressed above (and below) taken from `b`.
    let mut masked = a.clone();
    if let (Some(old), Some(new)) = (&a.text, &b.text) {
        if old.text != new.text {
            plan.ops.push(HtmlPatchOp::SetText { element_id: id.to_owned(), text: new.text.clone() });
        }
        if old.font_size != new.font_size {
            style(plan, id, "font-size", format!("{}px", tidy(new.font_size)));
        }
        if old.fill_color != new.fill_color {
            style(plan, id, "color", css_color(new.fill_color));
        }
        if let Some(text) = masked.text.as_mut() {
            text.text.clone_from(&new.text);
            text.font_size = new.font_size;
            text.fill_color = new.fill_color;
            text.source_text.clone_from(&new.source_text);
        }
    }
    if a.solid_color != b.solid_color
        && let Some(color) = b.solid_color
    {
        style(plan, id, "background", css_color(color));
        masked.solid_color = b.solid_color;
    }
    if a.solid_size != b.solid_size
        && let Some([w, h]) = b.solid_size
    {
        plan.ops.push(HtmlPatchOp::SetTransform {
            element_id: id.to_owned(),
            x: None,
            y: None,
            width: Some(w.into()),
            height: Some(h.into()),
            rotation: None,
            scale_x: None,
            scale_y: None,
            opacity: None,
        });
        masked.solid_size = b.solid_size;
    }
    // Static camera and light settings; animated ones stay unmasked and are reported.
    let mut option = |masked: &mut Property, new: &Property, attr: &str| {
        if masked.value != new.value && masked.keyframes.is_empty() && new.keyframes.is_empty() {
            let value = match new.value {
                PropValue::Color(c) => css_color(c),
                ref v => tidy(component(v, 0)).to_string(),
            };
            style(plan, id, attr, value);
            masked.value.clone_from(&new.value);
        }
    };
    if let (Some(m), Some(new)) = (masked.camera.as_mut(), &b.camera) {
        option(&mut m.zoom, &new.zoom, "data-zoom");
    }
    if let (Some(m), Some(new)) = (masked.light.as_mut(), &b.light) {
        option(&mut m.intensity, &new.intensity, "data-intensity");
        option(&mut m.color, &new.color, "data-light-color");
        option(&mut m.cone_angle, &new.cone_angle, "data-cone-angle");
        option(&mut m.shadow_darkness, &new.shadow_darkness, "data-shadow-darkness");
        option(&mut m.shadow_diffusion, &new.shadow_diffusion, "data-shadow-diffusion");
    }

    masked.name.clone_from(&b.name);
    masked.label = b.label;
    masked.enabled = b.enabled;
    masked.solo = b.solo;
    masked.locked = b.locked;
    masked.is_3d = b.is_3d;
    masked.track_matte = b.track_matte;
    masked.track_matte_layer_id = b.track_matte_layer_id;
    masked.blend_mode = b.blend_mode;
    masked.in_point = b.in_point;
    masked.out_point = b.out_point;
    masked.start_time = b.start_time;
    masked.effects.clone_from(&b.effects);
    masked.effects_active = b.effects_active;
    let (m, t) = (&mut masked.transform, &b.transform);
    m.position.clone_from(&t.position);
    m.position_x.clone_from(&t.position_x);
    m.position_y.clone_from(&t.position_y);
    m.position_z.clone_from(&t.position_z);
    m.scale.clone_from(&t.scale);
    m.x_rotation.clone_from(&t.x_rotation);
    m.y_rotation.clone_from(&t.y_rotation);
    m.z_rotation.clone_from(&t.z_rotation);
    m.opacity.clone_from(&t.opacity);
    for key in changed_keys(&masked, b) {
        plan.unsynced.push(format!("Layer '{}': {key} changed and was not written to HTML", b.name));
    }
    let curved = |l: &Layer| {
        l.transform
            .position
            .keyframes
            .iter()
            .map(|k| (k.spatial_in_tangent, k.spatial_out_tangent, k.roving))
            .filter(|&(i, o, roving)| roving || i != [0.0; 3] || o != [0.0; 3])
            .collect::<Vec<_>>()
    };
    if curved(a) != curved(b) {
        plan.unsynced.push(format!("Layer '{}': motion path curves changed", b.name));
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn add_layer(layer: &Layer, z: Option<String>, taken: &mut HashSet<String>, plan: &mut SyncPlan) {
    let kind = match layer.kind {
        LayerKind::Solid | LayerKind::Shape => "shape",
        LayerKind::Text => "text",
        LayerKind::Null => "null",
        LayerKind::Adjustment => "adjustment",
        LayerKind::Camera => "camera",
        LayerKind::Light => "light",
        LayerKind::Footage | LayerKind::Precomp | LayerKind::Guide => {
            plan.unsynced.push(format!(
                "New {} layer '{}' was not written to HTML",
                layer.kind.name().to_lowercase(),
                layer.name
            ));
            return;
        }
    };
    let mut id = format!("layer-{}", layer.uid);
    while !taken.insert(id.clone()) {
        id.push('x');
    }

    let position = [0, 1, 2].map(|d| {
        let (p, c) = axis(layer, d);
        component(&p.value, c)
    });
    let anchor = [0, 1].map(|d| component(&layer.transform.anchor_point.value, d));
    let size: Option<[f64; 2]> = match (&layer.text, layer.solid_size) {
        (Some(t), _) => Some(t.box_size.unwrap_or_else(|| {
            let columns = t.text.lines().map(|l| l.chars().count()).max().unwrap_or(1);
            let rows = t.text.lines().count().max(1);
            [columns as f64 * t.font_size * 0.6, rows as f64 * t.font_size * 1.2]
        })),
        (None, Some([w, h])) => Some([w.into(), h.into()]),
        _ => None,
    };
    let origin = [position[0] - anchor[0], position[1] - anchor[1]];

    let mut attrs = format!(
        "id=\"{id}\" data-name=\"{}\" data-kind=\"{kind}\" data-start=\"{}\" data-duration=\"{}\"",
        escape(&layer.name),
        tidy(layer.in_point),
        tidy(layer.out_point - layer.in_point)
    );
    let mut css = format!("position: absolute; left: {}px; top: {}px", tidy(origin[0]), tidy(origin[1]));
    if let Some([w, h]) = size {
        css.push_str(&format!("; width: {}px; height: {}px", tidy(w), tidy(h)));
        for (d, (name, extent)) in [("x", w), ("y", h)].into_iter().enumerate() {
            let fraction = tidy(anchor[d] / extent.max(1e-9));
            if fraction != 0.5 {
                attrs.push_str(&format!(" data-anchor-{name}=\"{fraction}\""));
            }
        }
    }
    if let Some(color) = layer.solid_color {
        css.push_str(&format!("; background: {}", css_color(color)));
    }
    if let Some(t) = &layer.text {
        css.push_str(&format!(
            "; color: {}; font-size: {}px; font-family: {}",
            css_color(t.fill_color),
            tidy(t.font_size),
            escape(&t.font_family)
        ));
    }
    if let Some(z) = z {
        css.push_str(&format!("; z-index: {z}"));
    }
    if layer.is_3d {
        attrs.push_str(" data-3d=\"true\"");
    }
    if position[2] != 0.0 {
        attrs.push_str(&format!(" data-pos-z=\"{}\"", tidy(position[2])));
    }
    if let Some(camera) = &layer.camera {
        attrs.push_str(&format!(" data-zoom=\"{}\"", tidy(component(&camera.zoom.value, 0))));
    }
    if let Some(light) = &layer.light {
        let light_type = match light.kind {
            LightKind::Parallel => "parallel",
            LightKind::Spot => "spot",
            LightKind::Point => "point",
            LightKind::Ambient => "ambient",
        };
        attrs.push_str(&format!(
            " data-light-type=\"{light_type}\" data-intensity=\"{}\"",
            tidy(component(&light.intensity.value, 0))
        ));
        if let PropValue::Color(c) = light.color.value {
            attrs.push_str(&format!(" data-light-color=\"{}\"", css_color(c)));
        }
    }
    let content = layer.text.as_ref().map_or_else(String::new, |t| escape(&t.text));
    plan.ops.push(HtmlPatchOp::AddElement {
        html_snippet: format!("<div {attrs} style=\"{css}\">{content}</div>"),
    });
    if !layer.shapes.is_empty() {
        plan.unsynced.push(format!("Layer '{}': shape contents were not written to HTML", layer.name));
    }
    if !layer.masks.is_empty() {
        plan.unsynced.push(format!("Layer '{}': masks were not written to HTML", layer.name));
    }

    // Everything the snippet does not carry is a diff from an untouched copy of the layer.
    let mut plain = layer.clone();
    plain.effects.clear();
    plain.effects_active = true;
    plain.blend_mode = BlendMode::Normal;
    plain.enabled = true;
    plain.solo = false;
    plain.locked = false;
    let t = &mut plain.transform;
    for (p, value) in [
        (&mut t.scale, PropValue::Vec3([100.0; 3])),
        (&mut t.x_rotation, PropValue::Scalar(0.0)),
        (&mut t.y_rotation, PropValue::Scalar(0.0)),
        (&mut t.z_rotation, PropValue::Scalar(0.0)),
        (&mut t.opacity, PropValue::Scalar(100.0)),
    ] {
        p.value = value;
        p.keyframes.clear();
        p.expression = None;
    }
    for p in [Some(&mut t.position), t.position_x.as_mut(), t.position_y.as_mut(), t.position_z.as_mut()]
        .into_iter()
        .flatten()
    {
        p.keyframes.clear();
        p.expression = None;
    }
    // Stand-in for the element the snippet creates, so keys stay in left/top coordinates.
    let shell = HfElement {
        id: id.clone(),
        hf_id: String::new(),
        tag: "div".into(),
        kind: HfElementKind::Null,
        name: String::new(),
        start: 0.0,
        duration: 0.0,
        track_index: 0,
        track_kind: None,
        trim_start: 0.0,
        playback_rate: 1.0,
        volume: 1.0,
        rect: hyperframes_bridge::api::HfRect { x: origin[0], y: origin[1], width: 0.0, height: 0.0 },
        style: Default::default(),
        vfx_effects: Vec::new(),
        keyframes: Vec::new(),
        expressions: BTreeMap::new(),
        mask_path: None,
        mask_mode: None,
        track_matte: None,
        is_3d: false,
        pos_z: position[2],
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
    diff_transform(&plain, layer, &id, Some(&shell), plan);
    diff_effects(&plain, layer, &id, plan);
    if layer.blend_mode != BlendMode::Normal {
        plan.ops.push(HtmlPatchOp::SetBlendMode {
            element_id: id.clone(),
            blend_mode: blend_name(layer.blend_mode),
        });
    }
    for (on, attr) in [(!layer.enabled, "data-hidden"), (layer.solo, "data-solo"), (layer.locked, "data-locked")] {
        if on {
            style(plan, &id, attr, "true");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::model::FrameRate;
    use rattlefx_engine::session::StudioSession;

    fn setup() -> (StudioSession, u64, u64, CompositionDocument, Vec<(String, u64)>) {
        let mut s = StudioSession::new();
        s.project = Project::new("t");
        let comp = s.project.create_comp("main", 1920, 1080, FrameRate::FPS_30, 5.0);
        let uid = s.project.alloc_uid();
        let mut layer = Layer::new_solid(uid, "Box", 200, 100, [1.0, 0.0, 0.0, 1.0], 5.0);
        layer.transform.position.value = PropValue::Vec3([400.0, 300.0, 0.0]);
        s.project.comp_by_id_mut(comp).expect("comp").layers.push(layer);
        let mut doc = hyperframes_bridge::api::parse_html("<div></div>", None).expect("doc");
        doc.elements.clear();
        (s, comp, uid, doc, vec![("box".into(), uid)])
    }

    fn run(s: &mut StudioSession, id: &str, params: Value) {
        s.dispatch(id, params).expect(id);
    }

    #[test]
    fn no_change_is_empty() {
        let (s, comp, _, doc, map) = setup();
        let plan = diff_to_patches(&s.project, &s.project, comp, &doc, &map);
        assert!(plan.ops.is_empty() && plan.unsynced.is_empty());
    }

    #[test]
    fn move_and_opacity_use_dialect_units() {
        let (mut s, comp, uid, doc, map) = setup();
        let before = s.project.clone();
        run(&mut s, "prop.set", json!({"comp": comp, "layer": uid, "path": "position", "value": [410.0, 280.0, 0.0]}));
        run(&mut s, "prop.set", json!({"comp": comp, "layer": uid, "path": "opacity", "value": 40}));
        let plan = diff_to_patches(&before, &s.project, comp, &doc, &map);
        assert!(plan.unsynced.is_empty(), "{:?}", plan.unsynced);
        assert!(plan.ops.iter().any(|op| matches!(op,
            HtmlPatchOp::SetTransform { x: Some(x), y: Some(y), opacity: Some(o), scale_x: None, .. }
                if *x == 410.0 && *y == 280.0 && *o == 0.4)), "{:?}", plan.ops);
    }

    #[test]
    fn removed_effects_go_highest_first_and_new_keys_are_emitted() {
        let (mut s, comp, uid, doc, map) = setup();
        for effect in ["Gaussian Blur", "Invert"] {
            run(&mut s, "effect.add", json!({"comp": comp, "layer": uid, "effect": effect}));
        }
        let before = s.project.clone();
        let layer = &mut s.project.comp_by_id_mut(comp).expect("comp").layers[0];
        assert_eq!(layer.effects.len(), 2);
        layer.effects.clear();
        layer.transform.z_rotation.add_keyframe(0.0, PropValue::Scalar(0.0));
        layer.transform.z_rotation.add_keyframe(1.0, PropValue::Scalar(90.0));
        layer.transform.z_rotation.easy_ease(0);
        layer.transform.z_rotation.easy_ease(1);
        let plan = diff_to_patches(&before, &s.project, comp, &doc, &map);
        let removed: Vec<usize> = plan.ops.iter().filter_map(|op| match op {
            HtmlPatchOp::RemoveEffect { effect_index, .. } => Some(*effect_index),
            _ => None,
        }).collect();
        assert_eq!(removed, [1, 0]);
        assert!(plan.ops.iter().any(|op| matches!(op, HtmlPatchOp::AddKeyframe { keyframe, .. }
            if keyframe.property == "rotation" && keyframe.time == 0.0 && keyframe.easing == "ease")));
    }

    #[test]
    fn added_and_deleted_layers() {
        let (mut s, comp, uid, doc, map) = setup();
        let before = s.project.clone();
        run(&mut s, "layer.newText", json!({"comp": comp, "text": "a<b"}));
        run(&mut s, "layer.delete", json!({"comp": comp, "layer": uid}));
        let plan = diff_to_patches(&before, &s.project, comp, &doc, &map);
        assert!(matches!(&plan.ops[0], HtmlPatchOp::DeleteElement { element_id } if element_id == "box"));
        assert!(plan.ops.iter().any(|op| matches!(op, HtmlPatchOp::AddElement { html_snippet }
            if html_snippet.contains("a&lt;b") && html_snippet.contains("data-kind=\"text\""))), "{:?}", plan.ops);
    }

    #[test]
    fn inexpressible_change_is_reported() {
        let (s, comp, _, doc, map) = setup();
        let mut after = s.project.clone();
        after.comp_by_id_mut(comp).expect("comp").layers[0].motion_blur = true;
        let plan = diff_to_patches(&s.project, &after, comp, &doc, &map);
        assert!(plan.ops.is_empty());
        assert_eq!(plan.unsynced, ["Layer 'Box': motion blur changed and was not written to HTML"]);
    }
}
