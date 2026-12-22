//! Bodymovin / Lottie v5.12 JSON and dotLottie (`.lottie` ZIP) exporter.
//!
//! Exports RattleFX [`Comp`] trees (precomps, solids, shapes, text, nulls, image layers,
//! linear/bezier/hold/eased/spatial keyframes, masks, track mattes, blend modes, time remapping,
//! and optional expressions) and reports unsupported features in [`LottieExportReport::warnings`].

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::lottie::{blend_mode_to_lottie, mask_mode_to_lottie, track_matte_to_lottie, write_zip_entries};
use crate::model::{
    BezierPath, Comp, FillRule, GradientKind, GradientStop, KeyInterp, Layer, LayerKind, LineCap, LineJoin, Mask,
    MergePathsMode, PolystarKind, Project, PropValue, Property, RepeaterComposite, ShapeItem, ShapeTransform,
    TextAlign, TextDocument, TrackMatteType, Transform, TrimMultipleShapes, ZigZagPoints,
};

/// Result of exporting a [`Comp`] to Bodymovin / Lottie JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct LottieExportReport {
    pub json: String,
    pub warnings: Vec<String>,
}

/// Exports a [`Comp`] (with optional [`Project`] for resolving precomps and footage assets)
/// to standard Bodymovin / Lottie v5.12 JSON along with diagnostic warnings for unsupported features.
pub fn export_comp_to_lottie(comp: &Comp, project: Option<&Project>) -> LottieExportReport {
    let mut warnings = Vec::new();
    let mut assets: Vec<Value> = Vec::new();
    let mut emitted_assets: HashSet<String> = HashSet::new();
    let fps = comp.frame_rate.as_f64().max(1.0);

    let layers = export_comp_layers(comp, project, fps, &mut assets, &mut emitted_assets, &mut warnings);

    let markers: Vec<Value> = comp
        .markers
        .iter()
        .map(|m| {
            json!({
                "tm": m.time * fps,
                "cm": m.comment,
                "dr": m.duration * fps,
            })
        })
        .collect();

    let mut root = Map::new();
    root.insert("v".to_string(), json!("5.12.2"));
    root.insert("fr".to_string(), json!(fps));
    root.insert("ip".to_string(), json!(comp.work_area_start * fps));
    root.insert("op".to_string(), json!((comp.work_area_start + comp.work_area_duration).max(comp.duration) * fps));
    root.insert("w".to_string(), json!(comp.width));
    root.insert("h".to_string(), json!(comp.height));
    root.insert("nm".to_string(), json!(comp.name));
    root.insert("ddd".to_string(), json!(0));
    root.insert("assets".to_string(), Value::Array(assets));
    root.insert("layers".to_string(), Value::Array(layers));
    if !markers.is_empty() {
        root.insert("markers".to_string(), Value::Array(markers));
    }

    let json = serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_else(|_| "{}".to_string());
    LottieExportReport { json, warnings }
}

/// Exports a [`Comp`] into a `.lottie` (dotLottie v1) ZIP container containing `manifest.json`
/// and `animations/<id>.json`.
pub fn export_comp_to_dotlottie(comp: &Comp, project: Option<&Project>) -> Result<(Vec<u8>, Vec<String>), String> {
    let report = export_comp_to_lottie(comp, project);
    let anim_id = sanitize_id(&comp.name);
    let manifest = serde_json::to_string_pretty(&json!({
        "version": "1.0",
        "generator": "RattleFX",
        "author": "RattleFX",
        "animations": [{
            "id": anim_id,
            "speed": 1.0,
            "themeColor": "#000000",
            "loop": true,
            "direction": 1
        }]
    }))
    .map_err(|e| format!("Failed to serialize dotLottie manifest: {e}"))?;

    let anim_path = format!("animations/{anim_id}.json");
    let zip = write_zip_entries(&[
        ("manifest.json", manifest.as_bytes()),
        (&anim_path, report.json.as_bytes()),
    ])?;
    Ok((zip, report.warnings))
}

fn export_comp_layers(
    comp: &Comp,
    project: Option<&Project>,
    fps: f64,
    assets: &mut Vec<Value>,
    emitted_assets: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Vec<Value> {
    // Map layer UID -> 1-based Lottie `ind`
    let uid_to_ind: HashMap<u64, usize> = comp.layers.iter().enumerate().map(|(i, l)| (l.uid, i + 1)).collect();

    // Determine which layers serve as track matte sources (`td: 1`)
    let mut matte_sources: HashSet<u64> = HashSet::new();
    for (idx, layer) in comp.layers.iter().enumerate() {
        if layer.track_matte != TrackMatteType::None {
            if let Some(tid) = layer.track_matte_layer_id {
                matte_sources.insert(tid);
            } else if idx > 0 {
                matte_sources.insert(comp.layers[idx - 1].uid);
            }
        }
    }

    let mut out = Vec::new();
    for (idx, layer) in comp.layers.iter().enumerate() {
        let ind = idx + 1;
        if let Some(val) = export_layer(
            layer,
            ind,
            comp,
            project,
            fps,
            &uid_to_ind,
            matte_sources.contains(&layer.uid),
            assets,
            emitted_assets,
            warnings,
        ) {
            out.push(val);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn export_layer(
    layer: &Layer,
    ind: usize,
    comp: &Comp,
    project: Option<&Project>,
    fps: f64,
    uid_to_ind: &HashMap<u64, usize>,
    is_matte_source: bool,
    assets: &mut Vec<Value>,
    emitted_assets: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Option<Value> {
    let ty: u8 = match layer.kind {
        LayerKind::Precomp => 0,
        LayerKind::Solid => 1,
        LayerKind::Footage => 2,
        LayerKind::Null => 3,
        LayerKind::Shape => 4,
        LayerKind::Text => 5,
        LayerKind::Camera => {
            warnings.push(format!("Layer '{}': 3D Camera layers are not supported in Lottie; skipped", layer.name));
            return None;
        }
        LayerKind::Light => {
            warnings.push(format!("Layer '{}': 3D Light layers are not supported in Lottie; skipped", layer.name));
            return None;
        }
        LayerKind::Adjustment => {
            warnings.push(format!("Layer '{}': Adjustment layers are not natively supported in Lottie; skipped", layer.name));
            return None;
        }
        LayerKind::Guide => {
            warnings.push(format!("Layer '{}': Guide layers are omitted from Lottie export", layer.name));
            return None;
        }
    };

    if layer.is_3d {
        warnings.push(format!("Layer '{}': 3D layer transforms may have limited Lottie player support", layer.name));
    }
    if !layer.effects.is_empty() {
        let names: Vec<&str> = layer.effects.iter().map(|e| e.name.as_str()).collect();
        warnings.push(format!("Layer '{}': Non-Lottie effects omitted: {}", layer.name, names.join(", ")));
    }
    if !layer.layer_styles.is_empty() {
        warnings.push(format!("Layer '{}': {} layer style(s) are not supported by standard Lottie", layer.name, layer.layer_styles.len()));
    }
    if layer.puppet.is_some() {
        warnings.push(format!("Layer '{}': Puppet mesh deformation is not supported in Lottie", layer.name));
    }

    let (bm, bm_exact) = blend_mode_to_lottie(layer.blend_mode);
    if !bm_exact {
        warnings.push(format!(
            "Layer '{}': Blend mode '{}' approximated in Lottie (bm={bm})",
            layer.name,
            layer.blend_mode.name()
        ));
    }

    let mut obj = Map::new();
    obj.insert("ddd".to_string(), json!(if layer.is_3d { 1 } else { 0 }));
    obj.insert("ind".to_string(), json!(ind));
    obj.insert("ty".to_string(), json!(ty));
    obj.insert("nm".to_string(), json!(layer.name));
    obj.insert("sr".to_string(), json!((layer.time_stretch / 100.0).max(0.01)));
    obj.insert("ks".to_string(), export_transform(&layer.transform, fps));
    obj.insert("ao".to_string(), json!(0));
    obj.insert("ip".to_string(), json!(layer.in_point * fps));
    obj.insert("op".to_string(), json!(layer.out_point * fps));
    obj.insert("st".to_string(), json!(layer.start_time * fps));
    obj.insert("bm".to_string(), json!(bm));
    if !layer.enabled {
        obj.insert("hd".to_string(), json!(true));
    }
    if let Some(pid) = layer.parent_id
        && let Some(&p_ind) = uid_to_ind.get(&pid)
    {
        obj.insert("parent".to_string(), json!(p_ind));
    }
    if let Some(tt) = track_matte_to_lottie(layer.track_matte) {
        obj.insert("tt".to_string(), json!(tt));
    }
    if is_matte_source {
        obj.insert("td".to_string(), json!(1));
    }

    // Masks
    if !layer.masks.is_empty() {
        obj.insert("hasMask".to_string(), json!(true));
        let masks: Vec<Value> = layer.masks.iter().map(|m| export_mask(m, fps)).collect();
        obj.insert("masksProperties".to_string(), Value::Array(masks));
    }

    // Kind-specific fields
    match layer.kind {
        LayerKind::Solid => {
            let rgba = layer.solid_color.unwrap_or([1.0, 1.0, 1.0, 1.0]);
            let [sw, sh] = layer.solid_size.unwrap_or([comp.width, comp.height]);
            obj.insert("sc".to_string(), json!(rgba_to_hex(rgba)));
            obj.insert("sw".to_string(), json!(sw));
            obj.insert("sh".to_string(), json!(sh));
        }
        LayerKind::Shape => {
            let shapes: Vec<Value> = layer
                .shapes
                .iter()
                .filter_map(|item| export_shape_item(item, fps, &layer.name, warnings))
                .collect();
            obj.insert("shapes".to_string(), Value::Array(shapes));
        }
        LayerKind::Text => {
            if let Some(ref doc) = layer.text {
                obj.insert("t".to_string(), export_text_doc(doc, fps));
            }
        }
        LayerKind::Precomp => {
            let ref_id = format!("comp_{}", layer.source_id.unwrap_or(layer.uid));
            obj.insert("refId".to_string(), json!(ref_id));
            let (pw, ph) = if let Some(proj) = project
                && let Some(cid) = layer.source_id
                && let Some(sub) = proj.comp_by_id(cid)
            {
                if emitted_assets.insert(ref_id.clone()) {
                    let sub_layers = export_comp_layers(sub, project, fps, assets, emitted_assets, warnings);
                    assets.push(json!({
                        "id": ref_id,
                        "nm": sub.name,
                        "w": sub.width,
                        "h": sub.height,
                        "layers": sub_layers,
                    }));
                }
                (sub.width, sub.height)
            } else {
                if emitted_assets.insert(ref_id.clone()) {
                    assets.push(json!({
                        "id": ref_id,
                        "nm": layer.name,
                        "w": comp.width,
                        "h": comp.height,
                        "layers": [],
                    }));
                }
                (comp.width, comp.height)
            };
            obj.insert("w".to_string(), json!(pw));
            obj.insert("h".to_string(), json!(ph));
            if let Some(ref remap) = layer.time_remap {
                obj.insert("tm".to_string(), export_property(remap, fps, PropKind::Scalar));
            }
        }
        LayerKind::Footage => {
            let ref_id = format!("image_{}", layer.source_id.unwrap_or(layer.uid));
            obj.insert("refId".to_string(), json!(ref_id));
            if emitted_assets.insert(ref_id.clone()) {
                let (w, h, fname) = if let Some(proj) = project
                    && let Some(fid) = layer.source_id
                    && let Some(f) = proj.footage_by_id(fid)
                {
                    let name = f
                        .path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&f.name)
                        .to_string();
                    (f.width.max(1), f.height.max(1), name)
                } else {
                    (comp.width, comp.height, format!("{}.png", layer.name))
                };
                assets.push(json!({
                    "id": ref_id,
                    "w": w,
                    "h": h,
                    "u": "images/",
                    "p": fname,
                    "e": 0
                }));
            }
        }
        LayerKind::Null => {}
        _ => {}
    }

    Some(Value::Object(obj))
}

fn export_transform(tr: &Transform, fps: f64) -> Value {
    let mut ks = Map::new();
    ks.insert("o".to_string(), export_property(&tr.opacity, fps, PropKind::Scalar));
    ks.insert("r".to_string(), export_property(&tr.z_rotation, fps, PropKind::Scalar));
    if tr.position.dimensions_separated {
        let mut p = Map::new();
        p.insert("s".to_string(), json!(true));
        if let Some(ref px) = tr.position_x {
            p.insert("x".to_string(), export_property(px, fps, PropKind::Scalar));
        }
        if let Some(ref py) = tr.position_y {
            p.insert("y".to_string(), export_property(py, fps, PropKind::Scalar));
        }
        ks.insert("p".to_string(), Value::Object(p));
    } else {
        ks.insert("p".to_string(), export_property(&tr.position, fps, PropKind::VecMulti));
    }
    ks.insert("a".to_string(), export_property(&tr.anchor_point, fps, PropKind::VecMulti));
    ks.insert("s".to_string(), export_property(&tr.scale, fps, PropKind::VecMulti));
    Value::Object(ks)
}

fn export_shape_transform(tr: &ShapeTransform, fps: f64) -> Value {
    json!({
        "ty": "tr",
        "nm": "Transform",
        "a": export_property(&tr.anchor_point, fps, PropKind::Vec2),
        "p": export_property(&tr.position, fps, PropKind::Vec2),
        "s": export_property(&tr.scale, fps, PropKind::Vec2),
        "r": export_property(&tr.rotation, fps, PropKind::Scalar),
        "o": export_property(&tr.opacity, fps, PropKind::Scalar),
        "sk": export_property(&tr.skew, fps, PropKind::Scalar),
        "sa": export_property(&tr.skew_axis, fps, PropKind::Scalar),
    })
}

fn export_mask(mask: &Mask, fps: f64) -> Value {
    json!({
        "inv": mask.inverted,
        "mode": mask_mode_to_lottie(mask.mode),
        "nm": mask.name,
        "pt": export_property(&mask.path, fps, PropKind::Path),
        "o": export_property(&mask.opacity, fps, PropKind::Scalar),
        "x": export_property(&mask.expansion, fps, PropKind::Scalar),
    })
}

fn export_shape_item(item: &ShapeItem, fps: f64, layer_name: &str, warnings: &mut Vec<String>) -> Option<Value> {
    match item {
        ShapeItem::Group { name, enabled, items, transform, .. } => {
            let mut it: Vec<Value> = items
                .iter()
                .filter_map(|child| export_shape_item(child, fps, layer_name, warnings))
                .collect();
            it.push(export_shape_transform(transform, fps));
            Some(json!({ "ty": "gr", "nm": name, "hd": !*enabled, "it": it }))
        }
        ShapeItem::Rect { name, enabled, size, position, roundness, reversed, .. } => Some(json!({
            "ty": "rc",
            "nm": name,
            "hd": !*enabled,
            "d": if *reversed { 3 } else { 1 },
            "s": export_property(size, fps, PropKind::Vec2),
            "p": export_property(position, fps, PropKind::Vec2),
            "r": export_property(roundness, fps, PropKind::Scalar),
        })),
        ShapeItem::Ellipse { name, enabled, size, position, reversed, .. } => Some(json!({
            "ty": "el",
            "nm": name,
            "hd": !*enabled,
            "d": if *reversed { 3 } else { 1 },
            "s": export_property(size, fps, PropKind::Vec2),
            "p": export_property(position, fps, PropKind::Vec2),
        })),
        ShapeItem::Polystar {
            name,
            enabled,
            kind,
            points,
            position,
            rotation,
            inner_radius,
            outer_radius,
            inner_roundness,
            outer_roundness,
            reversed,
            ..
        } => Some(json!({
            "ty": "sr",
            "nm": name,
            "hd": !*enabled,
            "d": if *reversed { 3 } else { 1 },
            "sy": match kind { PolystarKind::Star => 1, PolystarKind::Polygon => 2 },
            "pt": export_property(points, fps, PropKind::Scalar),
            "p": export_property(position, fps, PropKind::Vec2),
            "r": export_property(rotation, fps, PropKind::Scalar),
            "ir": export_property(inner_radius, fps, PropKind::Scalar),
            "or": export_property(outer_radius, fps, PropKind::Scalar),
            "is": export_property(inner_roundness, fps, PropKind::Scalar),
            "os": export_property(outer_roundness, fps, PropKind::Scalar),
        })),
        ShapeItem::Path { name, enabled, path, reversed, .. } => Some(json!({
            "ty": "sh",
            "nm": name,
            "hd": !*enabled,
            "d": if *reversed { 3 } else { 1 },
            "ks": export_property(path, fps, PropKind::Path),
        })),
        ShapeItem::Fill { name, enabled, color, opacity, fill_rule, .. } => Some(json!({
            "ty": "fl",
            "nm": name,
            "hd": !*enabled,
            "c": export_property(color, fps, PropKind::Color),
            "o": export_property(opacity, fps, PropKind::Scalar),
            "r": match fill_rule { FillRule::NonZero => 1, FillRule::EvenOdd => 2 },
        })),
        ShapeItem::Stroke {
            name,
            enabled,
            color,
            opacity,
            width,
            line_cap,
            line_join,
            miter_limit,
            dashes,
            dash_offset,
            ..
        } => {
            let mut obj = Map::new();
            obj.insert("ty".to_string(), json!("st"));
            obj.insert("nm".to_string(), json!(name));
            obj.insert("hd".to_string(), json!(!*enabled));
            obj.insert("c".to_string(), export_property(color, fps, PropKind::Color));
            obj.insert("o".to_string(), export_property(opacity, fps, PropKind::Scalar));
            obj.insert("w".to_string(), export_property(width, fps, PropKind::Scalar));
            obj.insert("lc".to_string(), json!(match line_cap { LineCap::Butt => 1, LineCap::Round => 2, LineCap::Projecting => 3 }));
            obj.insert("lj".to_string(), json!(match line_join { LineJoin::Miter => 1, LineJoin::Round => 2, LineJoin::Bevel => 3 }));
            obj.insert("ml".to_string(), json!(miter_limit.value.as_f64().unwrap_or(4.0)));
            if !dashes.is_empty() {
                let mut d_arr: Vec<Value> = dashes
                    .iter()
                    .enumerate()
                    .map(|(i, p)| json!({ "n": if i % 2 == 0 { "d" } else { "g" }, "v": export_property(p, fps, PropKind::Scalar) }))
                    .collect();
                d_arr.push(json!({ "n": "o", "v": export_property(dash_offset, fps, PropKind::Scalar) }));
                obj.insert("d".to_string(), Value::Array(d_arr));
            }
            Some(Value::Object(obj))
        }
        ShapeItem::GradientFill {
            name,
            enabled,
            kind,
            start_point,
            end_point,
            highlight_length,
            highlight_angle,
            stops,
            opacity,
            fill_rule,
            ..
        } => Some(json!({
            "ty": "gf",
            "nm": name,
            "hd": !*enabled,
            "t": match kind { GradientKind::Linear => 1, GradientKind::Radial => 2 },
            "s": export_property(start_point, fps, PropKind::Vec2),
            "e": export_property(end_point, fps, PropKind::Vec2),
            "h": export_property(highlight_length, fps, PropKind::Scalar),
            "a": export_property(highlight_angle, fps, PropKind::Scalar),
            "g": export_gradient_stops(stops),
            "o": export_property(opacity, fps, PropKind::Scalar),
            "r": match fill_rule { FillRule::NonZero => 1, FillRule::EvenOdd => 2 },
        })),
        ShapeItem::GradientStroke {
            name,
            enabled,
            kind,
            start_point,
            end_point,
            highlight_length,
            highlight_angle,
            stops,
            opacity,
            width,
            line_cap,
            line_join,
            miter_limit,
            ..
        } => Some(json!({
            "ty": "gs",
            "nm": name,
            "hd": !*enabled,
            "t": match kind { GradientKind::Linear => 1, GradientKind::Radial => 2 },
            "s": export_property(start_point, fps, PropKind::Vec2),
            "e": export_property(end_point, fps, PropKind::Vec2),
            "h": export_property(highlight_length, fps, PropKind::Scalar),
            "a": export_property(highlight_angle, fps, PropKind::Scalar),
            "g": export_gradient_stops(stops),
            "o": export_property(opacity, fps, PropKind::Scalar),
            "w": export_property(width, fps, PropKind::Scalar),
            "lc".to_string(): match line_cap { LineCap::Butt => 1, LineCap::Round => 2, LineCap::Projecting => 3 },
            "lj".to_string(): match line_join { LineJoin::Miter => 1, LineJoin::Round => 2, LineJoin::Bevel => 3 },
            "ml": miter_limit.value.as_f64().unwrap_or(4.0),
        })),
        ShapeItem::TrimPaths { name, enabled, start, end, offset, mode, .. } => Some(json!({
            "ty": "tm",
            "nm": name,
            "hd": !*enabled,
            "s": export_property(start, fps, PropKind::Scalar),
            "e": export_property(end, fps, PropKind::Scalar),
            "o": export_property(offset, fps, PropKind::Scalar),
            "m": match mode { TrimMultipleShapes::Simultaneously => 1, TrimMultipleShapes::Individually => 2 },
        })),
        ShapeItem::Repeater { name, enabled, copies, offset, composite, transform, start_opacity, end_opacity, .. } => {
            let mut tr = export_shape_transform(transform, fps);
            if let Some(map) = tr.as_object_mut() {
                map.insert("so".to_string(), export_property(start_opacity, fps, PropKind::Scalar));
                map.insert("eo".to_string(), export_property(end_opacity, fps, PropKind::Scalar));
            }
            Some(json!({
                "ty": "rp",
                "nm": name,
                "hd": !*enabled,
                "c": export_property(copies, fps, PropKind::Scalar),
                "o": export_property(offset, fps, PropKind::Scalar),
                "m": match composite { RepeaterComposite::Below => 1, RepeaterComposite::Above => 2 },
                "tr": tr,
            }))
        }
        ShapeItem::RoundCorners { name, enabled, radius, .. } => Some(json!({
            "ty": "rd",
            "nm": name,
            "hd": !*enabled,
            "r": export_property(radius, fps, PropKind::Scalar),
        })),
        ShapeItem::OffsetPaths { name, enabled, amount, line_join, miter_limit, .. } => Some(json!({
            "ty": "op",
            "nm": name,
            "hd": !*enabled,
            "a": export_property(amount, fps, PropKind::Scalar),
            "lj": match line_join { LineJoin::Miter => 1, LineJoin::Round => 2, LineJoin::Bevel => 3 },
            "ml": export_property(miter_limit, fps, PropKind::Scalar),
        })),
        ShapeItem::ZigZag { name, enabled, size, ridges_per_segment, points, .. } => Some(json!({
            "ty": "zz",
            "nm": name,
            "hd": !*enabled,
            "s": export_property(size, fps, PropKind::Scalar),
            "r": export_property(ridges_per_segment, fps, PropKind::Scalar),
            "pt": json!({ "a": 0, "k": match points { ZigZagPoints::Corner => 1, ZigZagPoints::Smooth => 2 } }),
        })),
        ShapeItem::Twist { name, enabled, angle, center, .. } => Some(json!({
            "ty": "tw",
            "nm": name,
            "hd": !*enabled,
            "a": export_property(angle, fps, PropKind::Scalar),
            "c": export_property(center, fps, PropKind::Vec2),
        })),
        ShapeItem::PuckerBloat { name, enabled, amount, .. } => Some(json!({
            "ty": "pb",
            "nm": name,
            "hd": !*enabled,
            "a": export_property(amount, fps, PropKind::Scalar),
        })),
        ShapeItem::MergePaths { name, enabled, mode, .. } => Some(json!({
            "ty": "mm",
            "nm": name,
            "hd": !*enabled,
            "mm": match mode {
                MergePathsMode::Merge => 1,
                MergePathsMode::Add => 2,
                MergePathsMode::Subtract => 3,
                MergePathsMode::Intersect => 4,
                MergePathsMode::ExcludeIntersections => 5,
            }
        })),
        ShapeItem::WigglePaths { name, .. } | ShapeItem::WiggleTransform { name, .. } => {
            warnings.push(format!("Layer '{layer_name}': Shape modifier '{name}' is not supported in standard Lottie"));
            None
        }
    }
}

fn export_gradient_stops(stops: &[GradientStop]) -> Value {
    let mut k: Vec<f64> = Vec::with_capacity(stops.len() * 6);
    for s in stops {
        k.push(s.offset);
        k.push(s.color[0]);
        k.push(s.color[1]);
        k.push(s.color[2]);
    }
    for s in stops {
        k.push(s.offset);
        k.push(s.color[3]);
    }
    json!({
        "p": stops.len(),
        "k": { "a": 0, "k": k }
    })
}

fn export_text_doc(doc: &TextDocument, _fps: f64) -> Value {
    let justify = match doc.align {
        TextAlign::Left => 0,
        TextAlign::Right => 1,
        TextAlign::Center => 2,
        TextAlign::JustifyLeft => 3,
        TextAlign::JustifyRight => 4,
        TextAlign::JustifyCenter => 5,
        TextAlign::JustifyAll => 6,
    };
    let mut s = Map::new();
    s.insert("s".to_string(), json!(doc.font_size));
    s.insert("f".to_string(), json!(doc.font_family));
    s.insert("t".to_string(), json!(doc.text));
    s.insert("j".to_string(), json!(justify));
    s.insert("tr".to_string(), json!(doc.tracking));
    s.insert("lh".to_string(), json!(doc.leading.unwrap_or(doc.font_size * 1.2)));
    s.insert("ls".to_string(), json!(doc.baseline_shift));
    s.insert("fc".to_string(), json!([doc.fill_color[0], doc.fill_color[1], doc.fill_color[2]]));
    if doc.apply_stroke {
        s.insert("sc".to_string(), json!([doc.stroke_color[0], doc.stroke_color[1], doc.stroke_color[2]]));
        s.insert("sw".to_string(), json!(doc.stroke_width));
        s.insert("of".to_string(), json!(!doc.stroke_over_fill));
    }
    if let Some(bs) = doc.box_size {
        s.insert("sz".to_string(), json!(bs));
    }
    json!({
        "d": {
            "k": [{ "t": 0, "s": Value::Object(s) }]
        },
        "p": {},
        "m": { "g": 1, "a": { "a": 0, "k": [0, 0] } },
        "a": []
    })
}

#[derive(Clone, Copy)]
enum PropKind {
    Scalar,
    Vec2,
    VecMulti,
    Color,
    Path,
}

fn prop_value_to_lottie(val: &PropValue, kind: PropKind) -> Value {
    match kind {
        PropKind::Scalar => json!(val.as_f64().unwrap_or(0.0)),
        PropKind::Vec2 => {
            let v = val.as_vec2().unwrap_or([0.0, 0.0]);
            json!([v[0], v[1]])
        }
        PropKind::VecMulti => {
            let v = val.as_vec3().unwrap_or([0.0, 0.0, 0.0]);
            json!([v[0], v[1], v[2]])
        }
        PropKind::Color => {
            let c = val.as_color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
            json!([c[0], c[1], c[2], c[3]])
        }
        PropKind::Path => match val.as_path() {
            Some(p) => bezier_path_to_lottie(p),
            None => bezier_path_to_lottie(&BezierPath::default()),
        },
    }
}

fn bezier_path_to_lottie(path: &BezierPath) -> Value {
    let mut i_arr = Vec::with_capacity(path.vertices.len());
    let mut o_arr = Vec::with_capacity(path.vertices.len());
    let mut v_arr = Vec::with_capacity(path.vertices.len());
    for vert in &path.vertices {
        i_arr.push(json!([vert.in_tangent[0], vert.in_tangent[1]]));
        o_arr.push(json!([vert.out_tangent[0], vert.out_tangent[1]]));
        v_arr.push(json!([vert.pos[0], vert.pos[1]]));
    }
    json!({ "c": path.closed, "i": i_arr, "o": o_arr, "v": v_arr })
}

fn export_property(prop: &Property, fps: f64, kind: PropKind) -> Value {
    let mut out = Map::new();
    if prop.keyframes.is_empty() {
        out.insert("a".to_string(), json!(0));
        out.insert("k".to_string(), prop_value_to_lottie(&prop.value, kind));
    } else {
        out.insert("a".to_string(), json!(1));
        let mut kfs = Vec::with_capacity(prop.keyframes.len());
        let n = prop.keyframes.len();
        for idx in 0..n {
            let k0 = &prop.keyframes[idx];
            let mut kf = Map::new();
            kf.insert("t".to_string(), json!(k0.time * fps));
            let s_val = match kind {
                PropKind::Scalar => json!([k0.value.as_f64().unwrap_or(0.0)]),
                PropKind::Path => json!([prop_value_to_lottie(&k0.value, PropKind::Path)]),
                _ => prop_value_to_lottie(&k0.value, kind),
            };
            kf.insert("s".to_string(), s_val);

            if idx + 1 < n {
                let k1 = &prop.keyframes[idx + 1];
                if k0.out_interp == KeyInterp::Hold {
                    kf.insert("h".to_string(), json!(1));
                } else {
                    let dt = (k1.time - k0.time).max(1e-6);
                    let c0 = k0.value.to_components();
                    let c1 = k1.value.to_components();
                    let dims = c0.len().min(c1.len());

                    if dims > 0 && !matches!(kind, PropKind::Path) {
                        let mut ox = Vec::with_capacity(dims);
                        let mut oy = Vec::with_capacity(dims);
                        let mut ix = Vec::with_capacity(dims);
                        let mut iy = Vec::with_capacity(dims);
                        for d in 0..dims {
                            let dv = c1[d] - c0[d];
                            let (o_inf, o_spd) = match k0.out_interp {
                                KeyInterp::Linear => (1.0 / 3.0, dv / dt),
                                _ => {
                                    let e = k0.out_ease.get(d).or_else(|| k0.out_ease.first()).copied().unwrap_or_default();
                                    (e.influence_fraction(), e.speed)
                                }
                            };
                            let (i_inf, i_spd) = match k1.in_interp {
                                KeyInterp::Linear => (1.0 / 3.0, dv / dt),
                                _ => {
                                    let e = k1.in_ease.get(d).or_else(|| k1.in_ease.first()).copied().unwrap_or_default();
                                    (e.influence_fraction(), e.speed)
                                }
                            };
                            ox.push(o_inf);
                            ix.push(1.0 - i_inf);
                            if dv.abs() > 1e-9 {
                                oy.push((o_spd * dt * o_inf) / dv);
                                iy.push(1.0 - (i_spd * dt * i_inf) / dv);
                            } else {
                                oy.push(o_inf);
                                iy.push(1.0 - i_inf);
                            }
                        }
                        if dims == 1 {
                            kf.insert("o".to_string(), json!({ "x": [ox[0]], "y": [oy[0]] }));
                            kf.insert("i".to_string(), json!({ "x": [ix[0]], "y": [iy[0]] }));
                        } else {
                            kf.insert("o".to_string(), json!({ "x": ox, "y": oy }));
                            kf.insert("i".to_string(), json!({ "x": ix, "y": iy }));
                        }
                    } else {
                        // Path / scalar progress tangent
                        let o_inf = k0.out_ease.first().map(|e| e.influence_fraction()).unwrap_or(1.0 / 3.0);
                        let i_inf = k1.in_ease.first().map(|e| e.influence_fraction()).unwrap_or(1.0 / 3.0);
                        let o_y = if k0.out_interp == KeyInterp::Linear { o_inf } else { 0.0 };
                        let i_y = if k1.in_interp == KeyInterp::Linear { 1.0 - i_inf } else { 1.0 };
                        kf.insert("o".to_string(), json!({ "x": [o_inf], "y": [o_y] }));
                        kf.insert("i".to_string(), json!({ "x": [1.0 - i_inf], "y": [i_y] }));
                    }

                    // Spatial motion path tangents
                    if k0.spatial_out_tangent.iter().any(|v| v.abs() > 1e-9)
                        || k1.spatial_in_tangent.iter().any(|v| v.abs() > 1e-9)
                    {
                        kf.insert("to".to_string(), json!(k0.spatial_out_tangent));
                        kf.insert("ti".to_string(), json!(k1.spatial_in_tangent));
                    }
                }
            }
            kfs.push(Value::Object(kf));
        }
        out.insert("k".to_string(), Value::Array(kfs));
    }

    if prop.expression_enabled
        && let Some(ref expr) = prop.expression
        && !expr.is_empty()
    {
        out.insert("x".to_string(), json!(expr));
    }
    Value::Object(out)
}

fn rgba_to_hex(rgba: [f64; 4]) -> String {
    let r = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn sanitize_id(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    if s.is_empty() { "animation".to_string() } else { s }
}
