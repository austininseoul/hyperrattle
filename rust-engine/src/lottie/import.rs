//! Bodymovin / Lottie JSON (`.json`) and dotLottie (`.lottie` ZIP) importer.
//!
//! Parses standard Lottie animations back into editable RattleFX [`Comp`] trees with layers
//! (precomps, solids, shapes, text, nulls, image layers), keyframes with Bezier easing & spatial
//! tangents, masks, track mattes, blend modes, parenting, time remapping, and expressions.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde_json::Value;

use crate::lottie::{lottie_to_blend_mode, lottie_to_mask_mode, lottie_to_track_matte, read_zip_entries};
use crate::model::{
    BezierPath, BezierVertex, BlendMode, Comp, FillRule, FrameRate, GradientKind, GradientStop, KeyInterp,
    KeyframeEase, Layer, LineCap, LineJoin, Marker, Mask, MergePathsMode, PolystarKind, PropValue, Property,
    RepeaterComposite, ShapeItem, ShapeTransform, TextAlign, TextDocument, Transform, TrimMultipleShapes, ZigZagPoints,
};

/// Result of importing a Lottie JSON or dotLottie animation.
#[derive(Clone, Debug)]
pub struct LottieImportReport {
    pub comp: Comp,
    pub precomps: Vec<Comp>,
    pub warnings: Vec<String>,
}

/// Imports a dotLottie (`.lottie` ZIP) archive into an editable [`Comp`] and its precomps.
pub fn import_dotlottie(bytes: &[u8], base_uid: u64) -> Result<LottieImportReport, String> {
    let entries = read_zip_entries(bytes)?;
    let mut anim_path: Option<String> = None;

    if let Some((_, manifest_bytes)) = entries.iter().find(|(n, _)| n == "manifest.json")
        && let Ok(manifest) = serde_json::from_slice::<Value>(manifest_bytes)
        && let Some(id) = manifest
            .get("animations")
            .and_then(|a| a.as_array())
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("id"))
            .and_then(|v| v.as_str())
    {
        anim_path = Some(format!("animations/{id}.json"));
    }

    let anim_bytes = if let Some(ref target) = anim_path {
        entries
            .iter()
            .find(|(n, _)| n == target)
            .map(|(_, b)| b.as_slice())
    } else {
        None
    }
    .or_else(|| {
        entries
            .iter()
            .find(|(n, _)| n.starts_with("animations/") && n.ends_with(".json"))
            .map(|(_, b)| b.as_slice())
    })
    .or_else(|| {
        entries
            .iter()
            .find(|(n, _)| n.ends_with(".json") && n != "manifest.json")
            .map(|(_, b)| b.as_slice())
    })
    .ok_or("dotLottie archive does not contain an animation JSON entry")?;

    let json_str = std::str::from_utf8(anim_bytes).map_err(|e| format!("Invalid UTF-8 in dotLottie animation: {e}"))?;
    import_lottie_json(json_str, base_uid)
}

/// Imports a standard Bodymovin / Lottie JSON string into an editable [`Comp`] and any precomps.
pub fn import_lottie_json(json_str: &str, base_uid: u64) -> Result<LottieImportReport, String> {
    let root: Value = serde_json::from_str(json_str).map_err(|e| format!("Invalid Lottie JSON: {e}"))?;
    let mut next_uid = base_uid.max(1);
    let mut alloc = || {
        let id = next_uid;
        next_uid += 1;
        id
    };
    let mut warnings = Vec::new();

    let fps = root.get("fr").and_then(Value::as_f64).filter(|&v| v > 0.0).unwrap_or(30.0);
    let ip = root.get("ip").and_then(Value::as_f64).unwrap_or(0.0);
    let op = root.get("op").and_then(Value::as_f64).unwrap_or(fps * 5.0);
    let w = root.get("w").and_then(Value::as_u64).unwrap_or(512) as u32;
    let h = root.get("h").and_then(Value::as_u64).unwrap_or(512) as u32;
    let name = root.get("nm").and_then(Value::as_str).unwrap_or("Lottie Comp").to_string();
    let duration = ((op - ip) / fps).max(1.0 / fps);

    // Pre-allocate comp IDs for precomp assets
    let mut precomp_ids: HashMap<String, u64> = HashMap::new();
    let mut image_ids: HashMap<String, u64> = HashMap::new();
    if let Some(assets) = root.get("assets").and_then(Value::as_array) {
        for asset in assets {
            if let Some(id_str) = asset.get("id").and_then(Value::as_str) {
                if asset.get("layers").is_some() {
                    precomp_ids.insert(id_str.to_string(), alloc());
                } else {
                    image_ids.insert(id_str.to_string(), alloc());
                }
            }
        }
    }

    // Build precomp Comps
    let mut precomps = Vec::new();
    if let Some(assets) = root.get("assets").and_then(Value::as_array) {
        for asset in assets {
            if let Some(sub_layers_val) = asset.get("layers").and_then(Value::as_array)
                && let Some(id_str) = asset.get("id").and_then(Value::as_str)
                && let Some(&cid) = precomp_ids.get(id_str)
            {
                let pw = asset.get("w").and_then(Value::as_u64).unwrap_or(w as u64) as u32;
                let ph = asset.get("h").and_then(Value::as_u64).unwrap_or(h as u64) as u32;
                let pname = asset.get("nm").and_then(Value::as_str).unwrap_or(id_str);
                let mut pcomp = Comp::new(cid, pname, pw, ph, FrameRate::from_f64(fps), duration);
                pcomp.layers = import_layers(
                    sub_layers_val,
                    pw,
                    ph,
                    fps,
                    duration,
                    &precomp_ids,
                    &image_ids,
                    &mut alloc,
                    &mut warnings,
                );
                precomps.push(pcomp);
            }
        }
    }

    let comp_id = alloc();
    let mut comp = Comp::new(comp_id, name, w, h, FrameRate::from_f64(fps), duration);
    comp.work_area_start = ip / fps;
    comp.work_area_duration = duration;

    if let Some(markers) = root.get("markers").and_then(Value::as_array) {
        for m in markers {
            let tm = m.get("tm").and_then(Value::as_f64).unwrap_or(0.0) / fps;
            let dr = m.get("dr").and_then(Value::as_f64).unwrap_or(0.0) / fps;
            let cm = m.get("cm").and_then(Value::as_str).unwrap_or("").to_string();
            let mut mk = Marker::new(tm, cm);
            mk.duration = dr;
            comp.markers.push(mk);
        }
    }

    if let Some(layers_val) = root.get("layers").and_then(Value::as_array) {
        comp.layers = import_layers(
            layers_val,
            w,
            h,
            fps,
            duration,
            &precomp_ids,
            &image_ids,
            &mut alloc,
            &mut warnings,
        );
    }

    Ok(LottieImportReport { comp, precomps, warnings })
}

#[allow(clippy::too_many_arguments)]
fn import_layers<F: FnMut() -> u64>(
    layers_val: &[Value],
    comp_w: u32,
    comp_h: u32,
    fps: f64,
    duration: f64,
    precomp_ids: &HashMap<String, u64>,
    image_ids: &HashMap<String, u64>,
    alloc: &mut F,
    warnings: &mut Vec<String>,
) -> Vec<Layer> {
    // First pass: map Lottie `ind` -> new layer UID
    let mut ind_to_uid: HashMap<i64, u64> = HashMap::new();
    let mut pre_uids: Vec<u64> = Vec::with_capacity(layers_val.len());
    for (idx, lv) in layers_val.iter().enumerate() {
        let uid = alloc();
        let ind = lv.get("ind").and_then(Value::as_i64).unwrap_or((idx + 1) as i64);
        ind_to_uid.insert(ind, uid);
        pre_uids.push(uid);
    }

    let mut out = Vec::with_capacity(layers_val.len());
    for (idx, lv) in layers_val.iter().enumerate() {
        let uid = pre_uids[idx];
        let ty = lv.get("ty").and_then(Value::as_i64).unwrap_or(3);
        let name = lv.get("nm").and_then(Value::as_str).unwrap_or("Layer").to_string();

        let mut layer = match ty {
            0 => {
                let ref_id = lv.get("refId").and_then(Value::as_str).unwrap_or("");
                let cid = precomp_ids.get(ref_id).copied().unwrap_or(0);
                Layer::new_precomp(uid, &name, cid, comp_w, comp_h, duration)
            }
            1 => {
                let sw = lv.get("sw").and_then(Value::as_u64).unwrap_or(comp_w as u64) as u32;
                let sh = lv.get("sh").and_then(Value::as_u64).unwrap_or(comp_h as u64) as u32;
                let color = lv.get("sc").and_then(Value::as_str).and_then(parse_hex_color).unwrap_or([1.0, 1.0, 1.0, 1.0]);
                Layer::new_solid(uid, &name, sw, sh, color, duration)
            }
            2 => {
                let ref_id = lv.get("refId").and_then(Value::as_str).unwrap_or("");
                let fid = image_ids.get(ref_id).copied().unwrap_or(0);
                Layer::new_footage(uid, &name, fid, comp_w, comp_h, duration)
            }
            3 => Layer::new_null(uid, &name, comp_w, comp_h, duration),
            4 => Layer::new_shape(uid, &name, comp_w, comp_h, duration),
            5 => Layer::new_text(uid, &name, "", comp_w, comp_h, duration),
            other => {
                warnings.push(format!("Lottie layer '{name}': unsupported layer type ty={other}; imported as Null"));
                Layer::new_null(uid, &name, comp_w, comp_h, duration)
            }
        };

        layer.enabled = !lv.get("hd").and_then(Value::as_bool).unwrap_or(false);
        layer.is_3d = lv.get("ddd").and_then(Value::as_i64).unwrap_or(0) != 0;
        layer.in_point = lv.get("ip").and_then(Value::as_f64).unwrap_or(0.0) / fps;
        layer.out_point = lv.get("op").and_then(Value::as_f64).unwrap_or(duration * fps) / fps;
        layer.start_time = lv.get("st").and_then(Value::as_f64).unwrap_or(0.0) / fps;
        layer.time_stretch = lv.get("sr").and_then(Value::as_f64).unwrap_or(1.0) * 100.0;
        layer.blend_mode = lottie_to_blend_mode(lv.get("bm").and_then(Value::as_i64).unwrap_or(0));

        if let Some(parent_ind) = lv.get("parent").and_then(Value::as_i64) {
            layer.parent_id = ind_to_uid.get(&parent_ind).copied();
        }
        if let Some(tt) = lv.get("tt").and_then(Value::as_i64) {
            layer.track_matte = lottie_to_track_matte(tt);
            if idx > 0 {
                layer.track_matte_layer_id = Some(pre_uids[idx - 1]);
            }
        }

        if let Some(ks) = lv.get("ks") {
            import_transform(&mut layer.transform, ks, fps);
        }

        // Time remapping
        if let Some(tm) = lv.get("tm") {
            let mut prop = Property::new(alloc(), "Time Remap", "ADBE Time Remapping", PropValue::Scalar(0.0));
            import_property(&mut prop, tm, fps, ImportKind::Scalar);
            layer.time_remap = Some(prop);
        }

        // Masks
        if let Some(masks) = lv.get("masksProperties").and_then(Value::as_array) {
            for (mi, mv) in masks.iter().enumerate() {
                let mname = mv.get("nm").and_then(Value::as_str).unwrap_or("Mask").to_string();
                let mut mask = Mask::new(alloc(), if mname.is_empty() { format!("Mask {}", mi + 1) } else { mname }, BezierPath::default());
                mask.inverted = mv.get("inv").and_then(Value::as_bool).unwrap_or(false);
                mask.mode = lottie_to_mask_mode(mv.get("mode").and_then(Value::as_str).unwrap_or("a"));
                if let Some(pt) = mv.get("pt") {
                    import_property(&mut mask.path, pt, fps, ImportKind::Path);
                }
                if let Some(o) = mv.get("o") {
                    import_property(&mut mask.opacity, o, fps, ImportKind::Scalar);
                }
                if let Some(x) = mv.get("x") {
                    import_property(&mut mask.expansion, x, fps, ImportKind::Scalar);
                }
                layer.masks.push(mask);
            }
        }

        // Shapes
        if let Some(shapes) = lv.get("shapes").and_then(Value::as_array) {
            for sv in shapes {
                if let Some(item) = import_shape_item(sv, fps, alloc, warnings) {
                    layer.shapes.push(item);
                }
            }
        }

        // Text
        if ty == 5
            && let Some(tv) = lv.get("t")
        {
            layer.text = Some(import_text_doc(tv));
        }

        out.push(layer);
    }
    out
}

fn import_transform(tr: &mut Transform, ks: &Value, fps: f64) {
    if let Some(o) = ks.get("o") {
        import_property(&mut tr.opacity, o, fps, ImportKind::Scalar);
    }
    if let Some(r) = ks.get("r") {
        import_property(&mut tr.z_rotation, r, fps, ImportKind::Scalar);
    }
    if let Some(a) = ks.get("a") {
        import_property(&mut tr.anchor_point, a, fps, ImportKind::Vec3);
    }
    if let Some(s) = ks.get("s") {
        import_property(&mut tr.scale, s, fps, ImportKind::Vec3);
    }
    if let Some(p) = ks.get("p") {
        if p.get("s").and_then(Value::as_bool).unwrap_or(false) {
            tr.separate_dimensions();
            if let (Some(px), Some(pv)) = (tr.position_x.as_mut(), p.get("x")) {
                import_property(px, pv, fps, ImportKind::Scalar);
            }
            if let (Some(py), Some(pv)) = (tr.position_y.as_mut(), p.get("y")) {
                import_property(py, pv, fps, ImportKind::Scalar);
            }
        } else {
            import_property(&mut tr.position, p, fps, ImportKind::Vec3);
        }
    }
}

fn import_shape_transform(tr_val: &Value, fps: f64) -> ShapeTransform {
    let mut tr = ShapeTransform::default();
    if let Some(a) = tr_val.get("a") {
        import_property(&mut tr.anchor_point, a, fps, ImportKind::Vec2);
    }
    if let Some(p) = tr_val.get("p") {
        import_property(&mut tr.position, p, fps, ImportKind::Vec2);
    }
    if let Some(s) = tr_val.get("s") {
        import_property(&mut tr.scale, s, fps, ImportKind::Vec2);
    }
    if let Some(r) = tr_val.get("r") {
        import_property(&mut tr.rotation, r, fps, ImportKind::Scalar);
    }
    if let Some(o) = tr_val.get("o") {
        import_property(&mut tr.opacity, o, fps, ImportKind::Scalar);
    }
    if let Some(sk) = tr_val.get("sk") {
        import_property(&mut tr.skew, sk, fps, ImportKind::Scalar);
    }
    if let Some(sa) = tr_val.get("sa") {
        import_property(&mut tr.skew_axis, sa, fps, ImportKind::Scalar);
    }
    tr
}

fn mk_lottie_prop<F: FnMut() -> u64>(
    alloc: &mut F,
    fps: f64,
    n: &str,
    mn: &str,
    v: Option<&Value>,
    def: PropValue,
    kind: ImportKind,
) -> Property {
    let mut p = Property::new(alloc(), n, mn, def);
    if let Some(src) = v {
        import_property(&mut p, src, fps, kind);
    }
    p
}

fn import_shape_item<F: FnMut() -> u64>(
    val: &Value,
    fps: f64,
    alloc: &mut F,
    warnings: &mut Vec<String>,
) -> Option<ShapeItem> {
    let ty = val.get("ty").and_then(Value::as_str)?;
    let name = val.get("nm").and_then(Value::as_str).unwrap_or(ty).to_string();
    let enabled = !val.get("hd").and_then(Value::as_bool).unwrap_or(false);
    let reversed = val.get("d").and_then(Value::as_i64).unwrap_or(1) == 3;

    match ty {
        "gr" => {
            let mut items = Vec::new();
            let mut transform = ShapeTransform::default();
            if let Some(arr) = val.get("it").and_then(Value::as_array) {
                for child in arr {
                    if child.get("ty").and_then(Value::as_str) == Some("tr") {
                        transform = import_shape_transform(child, fps);
                    } else if let Some(item) = import_shape_item(child, fps, alloc, warnings) {
                        items.push(item);
                    }
                }
            }
            Some(ShapeItem::Group { uid: alloc(), name, enabled, blend_mode: BlendMode::Normal, items, transform })
        }
        "rc" => Some(ShapeItem::Rect {
            uid: alloc(),
            name,
            enabled,
            size: mk_lottie_prop(alloc, fps, "Size", "ADBE Vector Rect Size", val.get("s"), PropValue::Vec2([100.0, 100.0]), ImportKind::Vec2),
            position: mk_lottie_prop(alloc, fps, "Position", "ADBE Vector Rect Position", val.get("p"), PropValue::Vec2([0.0, 0.0]), ImportKind::Vec2),
            roundness: mk_lottie_prop(alloc, fps, "Roundness", "ADBE Vector Rect Roundness", val.get("r"), PropValue::Scalar(0.0), ImportKind::Scalar),
            reversed,
        }),
        "el" => Some(ShapeItem::Ellipse {
            uid: alloc(),
            name,
            enabled,
            size: mk_lottie_prop(alloc, fps, "Size", "ADBE Vector Ellipse Size", val.get("s"), PropValue::Vec2([100.0, 100.0]), ImportKind::Vec2),
            position: mk_lottie_prop(alloc, fps, "Position", "ADBE Vector Ellipse Position", val.get("p"), PropValue::Vec2([0.0, 0.0]), ImportKind::Vec2),
            reversed,
        }),
        "sr" => Some(ShapeItem::Polystar {
            uid: alloc(),
            name,
            enabled,
            kind: if val.get("sy").and_then(Value::as_i64) == Some(2) { PolystarKind::Polygon } else { PolystarKind::Star },
            points: mk_lottie_prop(alloc, fps, "Points", "ADBE Vector Star Points", val.get("pt"), PropValue::Scalar(5.0), ImportKind::Scalar),
            position: mk_lottie_prop(alloc, fps, "Position", "ADBE Vector Star Position", val.get("p"), PropValue::Vec2([0.0, 0.0]), ImportKind::Vec2),
            rotation: mk_lottie_prop(alloc, fps, "Rotation", "ADBE Vector Star Rotation", val.get("r"), PropValue::Scalar(0.0), ImportKind::Scalar),
            inner_radius: mk_lottie_prop(alloc, fps, "Inner Radius", "ADBE Vector Star Inner Radius", val.get("ir"), PropValue::Scalar(50.0), ImportKind::Scalar),
            outer_radius: mk_lottie_prop(alloc, fps, "Outer Radius", "ADBE Vector Star Outer Radius", val.get("or"), PropValue::Scalar(100.0), ImportKind::Scalar),
            inner_roundness: mk_lottie_prop(alloc, fps, "Inner Roundness", "ADBE Vector Star Inner Round", val.get("is"), PropValue::Scalar(0.0), ImportKind::Scalar),
            outer_roundness: mk_lottie_prop(alloc, fps, "Outer Roundness", "ADBE Vector Star Outer Round", val.get("os"), PropValue::Scalar(0.0), ImportKind::Scalar),
            reversed,
        }),
        "sh" => Some(ShapeItem::Path {
            uid: alloc(),
            name,
            enabled,
            path: mk_lottie_prop(alloc, fps, "Path", "ADBE Vector Shape", val.get("ks"), PropValue::Path(BezierPath::default()), ImportKind::Path),
            reversed,
        }),
        "fl" => Some(ShapeItem::Fill {
            uid: alloc(),
            name,
            enabled,
            blend_mode: BlendMode::Normal,
            color: mk_lottie_prop(alloc, fps, "Color", "ADBE Vector Fill Color", val.get("c"), PropValue::Color([1.0, 1.0, 1.0, 1.0]), ImportKind::Color),
            opacity: mk_lottie_prop(alloc, fps, "Opacity", "ADBE Vector Fill Opacity", val.get("o"), PropValue::Scalar(100.0), ImportKind::Scalar),
            fill_rule: if val.get("r").and_then(Value::as_i64) == Some(2) { FillRule::EvenOdd } else { FillRule::NonZero },
        }),
        "st" => {
            let mut dashes = Vec::new();
            let mut dash_offset = Property::new(alloc(), "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0));
            if let Some(d_arr) = val.get("d").and_then(Value::as_array) {
                for item in d_arr {
                    let kind_str = item.get("n").and_then(Value::as_str).unwrap_or("d");
                    if kind_str == "o" {
                        if let Some(v) = item.get("v") {
                            import_property(&mut dash_offset, v, fps, ImportKind::Scalar);
                        }
                    } else if let Some(v) = item.get("v") {
                        let mut p = Property::new(alloc(), "Dash", "ADBE Vector Stroke Dash", PropValue::Scalar(10.0));
                        import_property(&mut p, v, fps, ImportKind::Scalar);
                        dashes.push(p);
                    }
                }
            }
            Some(ShapeItem::Stroke {
                uid: alloc(),
                name,
                enabled,
                blend_mode: BlendMode::Normal,
                color: mk_lottie_prop(alloc, fps, "Color", "ADBE Vector Stroke Color", val.get("c"), PropValue::Color([1.0, 1.0, 1.0, 1.0]), ImportKind::Color),
                opacity: mk_lottie_prop(alloc, fps, "Opacity", "ADBE Vector Stroke Opacity", val.get("o"), PropValue::Scalar(100.0), ImportKind::Scalar),
                width: mk_lottie_prop(alloc, fps, "Stroke Width", "ADBE Vector Stroke Width", val.get("w"), PropValue::Scalar(2.0), ImportKind::Scalar),
                line_cap: match val.get("lc").and_then(Value::as_i64) {
                    Some(2) => LineCap::Round,
                    Some(3) => LineCap::Projecting,
                    _ => LineCap::Butt,
                },
                line_join: match val.get("lj").and_then(Value::as_i64) {
                    Some(2) => LineJoin::Round,
                    Some(3) => LineJoin::Bevel,
                    _ => LineJoin::Miter,
                },
                miter_limit: Property::new(
                    alloc(),
                    "Miter Limit",
                    "ADBE Vector Stroke Miter Limit",
                    PropValue::Scalar(val.get("ml").and_then(Value::as_f64).unwrap_or(4.0)),
                ),
                dashes,
                dash_offset,
            })
        }
        "gf" => Some(ShapeItem::GradientFill {
            uid: alloc(),
            name,
            enabled,
            blend_mode: BlendMode::Normal,
            kind: if val.get("t").and_then(Value::as_i64) == Some(2) { GradientKind::Radial } else { GradientKind::Linear },
            start_point: mk_lottie_prop(alloc, fps, "Start Point", "ADBE Vector Grad Start Pt", val.get("s"), PropValue::Vec2([0.0, 0.0]), ImportKind::Vec2),
            end_point: mk_lottie_prop(alloc, fps, "End Point", "ADBE Vector Grad End Pt", val.get("e"), PropValue::Vec2([100.0, 0.0]), ImportKind::Vec2),
            highlight_length: mk_lottie_prop(alloc, fps, "Highlight Length", "ADBE Vector Grad HiLite Length", val.get("h"), PropValue::Scalar(0.0), ImportKind::Scalar),
            highlight_angle: mk_lottie_prop(alloc, fps, "Highlight Angle", "ADBE Vector Grad HiLite Angle", val.get("a"), PropValue::Scalar(0.0), ImportKind::Scalar),
            stops: import_gradient_stops(val.get("g")),
            opacity: mk_lottie_prop(alloc, fps, "Opacity", "ADBE Vector Fill Opacity", val.get("o"), PropValue::Scalar(100.0), ImportKind::Scalar),
            fill_rule: if val.get("r").and_then(Value::as_i64) == Some(2) { FillRule::EvenOdd } else { FillRule::NonZero },
        }),
        "gs" => Some(ShapeItem::GradientStroke {
            uid: alloc(),
            name,
            enabled,
            blend_mode: BlendMode::Normal,
            kind: if val.get("t").and_then(Value::as_i64) == Some(2) { GradientKind::Radial } else { GradientKind::Linear },
            start_point: mk_lottie_prop(alloc, fps, "Start Point", "ADBE Vector Grad Start Pt", val.get("s"), PropValue::Vec2([0.0, 0.0]), ImportKind::Vec2),
            end_point: mk_lottie_prop(alloc, fps, "End Point", "ADBE Vector Grad End Pt", val.get("e"), PropValue::Vec2([100.0, 0.0]), ImportKind::Vec2),
            highlight_length: mk_lottie_prop(alloc, fps, "Highlight Length", "ADBE Vector Grad HiLite Length", val.get("h"), PropValue::Scalar(0.0), ImportKind::Scalar),
            highlight_angle: mk_lottie_prop(alloc, fps, "Highlight Angle", "ADBE Vector Grad HiLite Angle", val.get("a"), PropValue::Scalar(0.0), ImportKind::Scalar),
            stops: import_gradient_stops(val.get("g")),
            opacity: mk_lottie_prop(alloc, fps, "Opacity", "ADBE Vector Stroke Opacity", val.get("o"), PropValue::Scalar(100.0), ImportKind::Scalar),
            width: mk_lottie_prop(alloc, fps, "Stroke Width", "ADBE Vector Stroke Width", val.get("w"), PropValue::Scalar(2.0), ImportKind::Scalar),
            line_cap: match val.get("lc").and_then(Value::as_i64) {
                Some(2) => LineCap::Round,
                Some(3) => LineCap::Projecting,
                _ => LineCap::Butt,
            },
            line_join: match val.get("lj").and_then(Value::as_i64) {
                Some(2) => LineJoin::Round,
                Some(3) => LineJoin::Bevel,
                _ => LineJoin::Miter,
            },
            miter_limit: Property::new(
                alloc(),
                "Miter Limit",
                "ADBE Vector Stroke Miter Limit",
                PropValue::Scalar(val.get("ml").and_then(Value::as_f64).unwrap_or(4.0)),
            ),
            dashes: Vec::new(),
            dash_offset: Property::new(alloc(), "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
        }),
        "tm" => Some(ShapeItem::TrimPaths {
            uid: alloc(),
            name,
            enabled,
            start: mk_lottie_prop(alloc, fps, "Start", "ADBE Vector Trim Start", val.get("s"), PropValue::Scalar(0.0), ImportKind::Scalar),
            end: mk_lottie_prop(alloc, fps, "End", "ADBE Vector Trim End", val.get("e"), PropValue::Scalar(100.0), ImportKind::Scalar),
            offset: mk_lottie_prop(alloc, fps, "Offset", "ADBE Vector Trim Offset", val.get("o"), PropValue::Scalar(0.0), ImportKind::Scalar),
            mode: if val.get("m").and_then(Value::as_i64) == Some(2) {
                TrimMultipleShapes::Individually
            } else {
                TrimMultipleShapes::Simultaneously
            },
        }),
        "rp" => {
            let tr_val = val.get("tr");
            let transform = tr_val.map(|t| import_shape_transform(t, fps)).unwrap_or_default();
            Some(ShapeItem::Repeater {
                uid: alloc(),
                name,
                enabled,
                copies: mk_lottie_prop(alloc, fps, "Copies", "ADBE Vector Repeater Copies", val.get("c"), PropValue::Scalar(3.0), ImportKind::Scalar),
                offset: mk_lottie_prop(alloc, fps, "Offset", "ADBE Vector Repeater Offset", val.get("o"), PropValue::Scalar(0.0), ImportKind::Scalar),
                composite: if val.get("m").and_then(Value::as_i64) == Some(2) {
                    RepeaterComposite::Above
                } else {
                    RepeaterComposite::Below
                },
                transform,
                start_opacity: mk_lottie_prop(alloc, fps, "Start Opacity", "ADBE Vector Repeater Opacity 1", tr_val.and_then(|t| t.get("so")), PropValue::Scalar(100.0), ImportKind::Scalar),
                end_opacity: mk_lottie_prop(alloc, fps, "End Opacity", "ADBE Vector Repeater Opacity 2", tr_val.and_then(|t| t.get("eo")), PropValue::Scalar(100.0), ImportKind::Scalar),
            })
        }
        "rd" => Some(ShapeItem::RoundCorners {
            uid: alloc(),
            name,
            enabled,
            radius: mk_lottie_prop(alloc, fps, "Radius", "ADBE Vector RoundCorner Radius", val.get("r"), PropValue::Scalar(10.0), ImportKind::Scalar),
        }),
        "op" => Some(ShapeItem::OffsetPaths {
            uid: alloc(),
            name,
            enabled,
            amount: mk_lottie_prop(alloc, fps, "Amount", "ADBE Vector Offset Amount", val.get("a"), PropValue::Scalar(0.0), ImportKind::Scalar),
            line_join: match val.get("lj").and_then(Value::as_i64) {
                Some(2) => LineJoin::Round,
                Some(3) => LineJoin::Bevel,
                _ => LineJoin::Miter,
            },
            miter_limit: mk_lottie_prop(alloc, fps, "Miter Limit", "ADBE Vector Offset Miter Limit", val.get("ml"), PropValue::Scalar(4.0), ImportKind::Scalar),
            copies: Property::new(alloc(), "Copies", "ADBE Vector Offset Copies", PropValue::Scalar(1.0)),
            copy_offset: Property::new(alloc(), "Copy Offset", "ADBE Vector Offset Copy Offset", PropValue::Scalar(0.0)),
        }),
        "zz" => Some(ShapeItem::ZigZag {
            uid: alloc(),
            name,
            enabled,
            size: mk_lottie_prop(alloc, fps, "Size", "ADBE Vector Zigzag Size", val.get("s"), PropValue::Scalar(10.0), ImportKind::Scalar),
            ridges_per_segment: mk_lottie_prop(alloc, fps, "Ridges per segment", "ADBE Vector Zigzag Detail", val.get("r"), PropValue::Scalar(5.0), ImportKind::Scalar),
            points: if val.get("pt").and_then(|p| p.get("k")).and_then(Value::as_i64) == Some(2) {
                ZigZagPoints::Smooth
            } else {
                ZigZagPoints::Corner
            },
        }),
        "tw" => Some(ShapeItem::Twist {
            uid: alloc(),
            name,
            enabled,
            angle: mk_lottie_prop(alloc, fps, "Angle", "ADBE Vector Twist Angle", val.get("a"), PropValue::Scalar(0.0), ImportKind::Scalar),
            center: mk_lottie_prop(alloc, fps, "Center", "ADBE Vector Twist Center", val.get("c"), PropValue::Vec2([0.0, 0.0]), ImportKind::Vec2),
        }),
        "pb" => Some(ShapeItem::PuckerBloat {
            uid: alloc(),
            name,
            enabled,
            amount: mk_lottie_prop(alloc, fps, "Amount", "ADBE Vector PuckerBloat Amount", val.get("a"), PropValue::Scalar(0.0), ImportKind::Scalar),
        }),
        "mm" => Some(ShapeItem::MergePaths {
            uid: alloc(),
            name,
            enabled,
            mode: match val.get("mm").and_then(Value::as_i64) {
                Some(2) => MergePathsMode::Add,
                Some(3) => MergePathsMode::Subtract,
                Some(4) => MergePathsMode::Intersect,
                Some(5) => MergePathsMode::ExcludeIntersections,
                _ => MergePathsMode::Merge,
            },
        }),
        "tr" => None,
        other => {
            warnings.push(format!("Unsupported Lottie shape item type '{other}' skipped"));
            None
        }
    }
}

fn import_gradient_stops(g: Option<&Value>) -> Vec<GradientStop> {
    let Some(g) = g else { return Vec::new() };
    let count = g.get("p").and_then(Value::as_u64).unwrap_or(0) as usize;
    let Some(arr) = g.get("k").and_then(|k| k.get("k")).and_then(Value::as_array) else {
        return Vec::new();
    };
    let nums: Vec<f64> = arr.iter().filter_map(Value::as_f64).collect();
    let count = count.min(nums.len() / 4);
    let mut stops = Vec::with_capacity(count);
    for i in 0..count {
        let base = i * 4;
        if base + 3 < nums.len() {
            let alpha_idx = count * 4 + i * 2 + 1;
            let a = nums.get(alpha_idx).copied().unwrap_or(1.0);
            stops.push(GradientStop { offset: nums[base], color: [nums[base + 1], nums[base + 2], nums[base + 3], a] });
        }
    }
    stops
}

fn import_text_doc(tv: &Value) -> TextDocument {
    let mut doc = TextDocument::default();
    if let Some(s) = tv
        .get("d")
        .and_then(|d| d.get("k"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|kf| kf.get("s"))
    {
        if let Some(text) = s.get("t").and_then(Value::as_str) {
            doc.text = text.to_string();
            doc.source_text.value = PropValue::Text(doc.text.clone());
        }
        if let Some(f) = s.get("f").and_then(Value::as_str) {
            doc.font_family = f.to_string();
        }
        if let Some(sz) = s.get("s").and_then(Value::as_f64) {
            doc.font_size = sz;
        }
        if let Some(tr) = s.get("tr").and_then(Value::as_f64) {
            doc.tracking = tr;
        }
        if let Some(lh) = s.get("lh").and_then(Value::as_f64) {
            doc.leading = Some(lh);
        }
        if let Some(ls) = s.get("ls").and_then(Value::as_f64) {
            doc.baseline_shift = ls;
        }
        if let Some(fc) = s.get("fc").and_then(Value::as_array)
            && fc.len() >= 3
        {
            doc.fill_color = [
                fc[0].as_f64().unwrap_or(1.0),
                fc[1].as_f64().unwrap_or(1.0),
                fc[2].as_f64().unwrap_or(1.0),
                fc.get(3).and_then(Value::as_f64).unwrap_or(1.0),
            ];
        }
        if let Some(sc) = s.get("sc").and_then(Value::as_array)
            && sc.len() >= 3
        {
            doc.apply_stroke = true;
            doc.stroke_color = [
                sc[0].as_f64().unwrap_or(0.0),
                sc[1].as_f64().unwrap_or(0.0),
                sc[2].as_f64().unwrap_or(0.0),
                1.0,
            ];
        }
        if let Some(sw) = s.get("sw").and_then(Value::as_f64) {
            doc.stroke_width = sw;
        }
        if let Some(j) = s.get("j").and_then(Value::as_i64) {
            doc.align = match j {
                1 => TextAlign::Right,
                2 => TextAlign::Center,
                3 => TextAlign::JustifyLeft,
                4 => TextAlign::JustifyRight,
                5 => TextAlign::JustifyCenter,
                6 => TextAlign::JustifyAll,
                _ => TextAlign::Left,
            };
        }
        if let Some(sz) = s.get("sz").and_then(Value::as_array)
            && sz.len() >= 2
        {
            doc.box_size = Some([sz[0].as_f64().unwrap_or(0.0), sz[1].as_f64().unwrap_or(0.0)]);
        }
    }
    doc
}

#[derive(Clone, Copy)]
enum ImportKind {
    Scalar,
    Vec2,
    Vec3,
    Color,
    Path,
}

fn lottie_val_to_prop(v: &Value, kind: ImportKind) -> PropValue {
    match kind {
        ImportKind::Scalar => {
            if let Some(n) = v.as_f64() {
                PropValue::Scalar(n)
            } else if let Some(arr) = v.as_array() {
                PropValue::Scalar(arr.first().and_then(Value::as_f64).unwrap_or(0.0))
            } else {
                PropValue::Scalar(0.0)
            }
        }
        ImportKind::Vec2 => {
            let arr = v.as_array();
            let x = arr.and_then(|a| a.first()).and_then(Value::as_f64).unwrap_or(0.0);
            let y = arr.and_then(|a| a.get(1)).and_then(Value::as_f64).unwrap_or(0.0);
            PropValue::Vec2([x, y])
        }
        ImportKind::Vec3 => {
            let arr = v.as_array();
            let x = arr.and_then(|a| a.first()).and_then(Value::as_f64).unwrap_or(0.0);
            let y = arr.and_then(|a| a.get(1)).and_then(Value::as_f64).unwrap_or(0.0);
            let z = arr.and_then(|a| a.get(2)).and_then(Value::as_f64).unwrap_or(0.0);
            PropValue::Vec3([x, y, z])
        }
        ImportKind::Color => {
            let arr = v.as_array();
            let mut r = arr.and_then(|a| a.first()).and_then(Value::as_f64).unwrap_or(1.0);
            let mut g = arr.and_then(|a| a.get(1)).and_then(Value::as_f64).unwrap_or(1.0);
            let mut b = arr.and_then(|a| a.get(2)).and_then(Value::as_f64).unwrap_or(1.0);
            let mut a = arr.and_then(|a| a.get(3)).and_then(Value::as_f64).unwrap_or(1.0);
            // Older Bodymovin files occasionally use 0..255 colors
            if r > 1.0 || g > 1.0 || b > 1.0 {
                r /= 255.0;
                g /= 255.0;
                b /= 255.0;
                if a > 1.0 {
                    a /= 255.0;
                }
            }
            PropValue::Color([r, g, b, a])
        }
        ImportKind::Path => {
            let target = if let Some(arr) = v.as_array() { arr.first().unwrap_or(v) } else { v };
            PropValue::Path(lottie_to_bezier_path(target))
        }
    }
}

fn lottie_to_bezier_path(v: &Value) -> BezierPath {
    let closed = v.get("c").and_then(Value::as_bool).unwrap_or(false);
    let verts = v.get("v").and_then(Value::as_array);
    let ins = v.get("i").and_then(Value::as_array);
    let outs = v.get("o").and_then(Value::as_array);
    let Some(verts) = verts else {
        return BezierPath { vertices: Vec::new(), closed };
    };
    let mut vertices = Vec::with_capacity(verts.len());
    for idx in 0..verts.len() {
        let p = read_pair(&verts[idx]);
        let it = ins.and_then(|a| a.get(idx)).map(read_pair).unwrap_or([0.0, 0.0]);
        let ot = outs.and_then(|a| a.get(idx)).map(read_pair).unwrap_or([0.0, 0.0]);
        vertices.push(BezierVertex::new(p, it, ot));
    }
    BezierPath { vertices, closed }
}

fn read_pair(v: &Value) -> [f64; 2] {
    if let Some(a) = v.as_array() {
        [a.first().and_then(Value::as_f64).unwrap_or(0.0), a.get(1).and_then(Value::as_f64).unwrap_or(0.0)]
    } else {
        [0.0, 0.0]
    }
}

fn read_triple(v: &Value) -> [f64; 3] {
    if let Some(a) = v.as_array() {
        [
            a.first().and_then(Value::as_f64).unwrap_or(0.0),
            a.get(1).and_then(Value::as_f64).unwrap_or(0.0),
            a.get(2).and_then(Value::as_f64).unwrap_or(0.0),
        ]
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn extract_ease_axis(obj: &Value, axis: &str) -> Vec<f64> {
    match obj.get(axis) {
        Some(Value::Number(n)) => vec![n.as_f64().unwrap_or(0.0)],
        Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_f64).collect(),
        _ => Vec::new(),
    }
}

fn import_property(prop: &mut Property, val: &Value, fps: f64, kind: ImportKind) {
    if let Some(expr) = val.get("x").and_then(Value::as_str)
        && !expr.is_empty()
    {
        prop.expression = Some(expr.to_string());
        prop.expression_enabled = true;
    }

    let animated = val.get("a").and_then(Value::as_i64).unwrap_or(0) == 1;
    let Some(k) = val.get("k") else { return };

    if !animated {
        prop.value = lottie_val_to_prop(k, kind);
        return;
    }

    let Some(kfs) = k.as_array() else { return };
    if kfs.is_empty() {
        return;
    }

    for (idx, kf_val) in kfs.iter().enumerate() {
        let t = kf_val.get("t").and_then(Value::as_f64).unwrap_or(0.0) / fps;
        // Lottie final keyframe may carry `s` (v5+) or rely on previous keyframe's `e` (v4).
        let pv = if let Some(s) = kf_val.get("s") {
            lottie_val_to_prop(s, kind)
        } else if idx > 0
            && let Some(prev_e) = kfs[idx - 1].get("e")
        {
            lottie_val_to_prop(prev_e, kind)
        } else {
            prop.value.clone()
        };
        if idx == 0 {
            prop.value = pv.clone();
        }
        prop.add_keyframe(t, pv);
    }

    // Second pass: apply Hold, Bezier easing handles (`o` / `i`), and spatial tangents (`to` / `ti`)
    let n = prop.keyframes.len().min(kfs.len());
    for idx in 0..n {
        let kf_val = &kfs[idx];
        if kf_val.get("h").and_then(Value::as_i64).unwrap_or(0) == 1 {
            prop.keyframes[idx].out_interp = KeyInterp::Hold;
            continue;
        }
        if idx + 1 < n {
            if let Some(to) = kf_val.get("to") {
                prop.keyframes[idx].spatial_out_tangent = read_triple(to);
            }
            if let Some(ti) = kf_val.get("ti") {
                prop.keyframes[idx + 1].spatial_in_tangent = read_triple(ti);
            }

            if let (Some(o_obj), Some(i_obj)) = (kf_val.get("o"), kf_val.get("i")) {
                let ox = extract_ease_axis(o_obj, "x");
                let oy = extract_ease_axis(o_obj, "y");
                let ix = extract_ease_axis(i_obj, "x");
                let iy = extract_ease_axis(i_obj, "y");

                let dt = (prop.keyframes[idx + 1].time - prop.keyframes[idx].time).max(1e-6);
                let c0 = prop.keyframes[idx].value.to_components();
                let c1 = prop.keyframes[idx + 1].value.to_components();
                let dims = c0.len().max(1);

                let mut out_eases = Vec::with_capacity(dims);
                let mut in_eases = Vec::with_capacity(dims);
                for d in 0..dims {
                    let dv = if d < c0.len() && d < c1.len() { c1[d] - c0[d] } else { 1.0 };
                    let ox_v = ox.get(d).or_else(|| ox.first()).copied().unwrap_or(1.0 / 3.0).clamp(0.001, 1.0);
                    let oy_v = oy.get(d).or_else(|| oy.first()).copied().unwrap_or(ox_v);
                    let ix_v = ix.get(d).or_else(|| ix.first()).copied().unwrap_or(2.0 / 3.0).clamp(0.0, 0.999);
                    let iy_v = iy.get(d).or_else(|| iy.first()).copied().unwrap_or(ix_v);
                    let in_infl_frac = (1.0 - ix_v).clamp(0.001, 1.0);

                    let out_speed = (oy_v * dv) / (dt * ox_v);
                    let in_speed = ((1.0 - iy_v) * dv) / (dt * in_infl_frac);
                    out_eases.push(KeyframeEase::new(out_speed, (ox_v * 100.0).clamp(0.1, 100.0)));
                    in_eases.push(KeyframeEase::new(in_speed, (in_infl_frac * 100.0).clamp(0.1, 100.0)));
                }
                prop.keyframes[idx].out_interp = KeyInterp::Bezier;
                prop.keyframes[idx].out_ease = out_eases;
                prop.keyframes[idx + 1].in_interp = KeyInterp::Bezier;
                prop.keyframes[idx + 1].in_ease = in_eases;
            }
        }
    }
}

fn parse_hex_color(hex: &str) -> Option<[f64; 4]> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).ok()?;
        let g = u8::from_str_radix(&h[2..4], 16).ok()?;
        let b = u8::from_str_radix(&h[4..6], 16).ok()?;
        Some([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0])
    } else if h.len() == 3 {
        let r = u8::from_str_radix(&h[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&h[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&h[2..3], 16).ok()? * 17;
        Some([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lottie::{export_comp_to_dotlottie, export_comp_to_lottie};
    use crate::model::{EffectInstance, LayerKind, LightKind, MaskMode, TrackMatteType};

    #[test]
    fn lottie_and_dotlottie_bidirectional_roundtrip_with_warnings() {
        let mut comp = Comp::new(1, "Hero Anim", 800, 600, FrameRate::FPS_30, 3.0);

        // Animated shape layer with Easy Ease, mask, track matte, blend mode, expression
        let mut shape = Layer::new_shape(10, "Badge", 800, 600, 3.0);
        shape.blend_mode = BlendMode::Multiply;
        shape.track_matte = TrackMatteType::Alpha;
        shape.transform.position.add_keyframe(0.0, PropValue::Vec3([100.0, 300.0, 0.0]));
        shape.transform.position.add_keyframe(1.0, PropValue::Vec3([700.0, 300.0, 0.0]));
        shape.transform.position.easy_ease(0);
        shape.transform.position.easy_ease(1);
        shape.transform.opacity.expression = Some("wiggle(2, 10)".to_string());
        shape.transform.opacity.expression_enabled = true;
        let mut mask = Mask::new(20, "Mask 1", BezierPath::rect(0.0, 0.0, 200.0, 200.0));
        mask.mode = MaskMode::Subtract;
        shape.masks.push(mask);
        shape.shapes.push(ShapeItem::Group {
            uid: 30,
            name: "Group 1".to_string(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            items: vec![
                ShapeItem::Rect {
                    uid: 31,
                    name: "Rect".to_string(),
                    enabled: true,
                    size: Property::new(32, "Size", "size", PropValue::Vec2([120.0, 80.0])),
                    position: Property::new(33, "Pos", "pos", PropValue::Vec2([0.0, 0.0])),
                    roundness: Property::new(34, "Round", "round", PropValue::Scalar(12.0)),
                    reversed: false,
                },
                ShapeItem::Fill {
                    uid: 35,
                    name: "Fill".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: Property::new(36, "Color", "color", PropValue::Color([1.0, 0.2, 0.1, 1.0])),
                    opacity: Property::new(37, "Opacity", "opacity", PropValue::Scalar(100.0)),
                    fill_rule: FillRule::NonZero,
                },
            ],
            transform: ShapeTransform::default(),
        });
        shape.effects.push(EffectInstance::new(40, "ec.blur.gaussian", "Gaussian Blur", vec![]));

        let matte = Layer::new_solid(9, "Matte", 800, 600, [1.0, 1.0, 1.0, 1.0], 3.0);
        let text = Layer::new_text(11, "Title", "Hello RattleFX", 800, 600, 3.0);
        let light = Layer::new_light(12, "Key Light", LightKind::Spot, 800, 600, 3.0);

        comp.layers.push(matte);
        comp.layers.push(shape);
        comp.layers.push(text);
        comp.layers.push(light);

        let report = export_comp_to_lottie(&comp, None);
        // Should warn about unsupported 3D Light and non-Lottie effect
        assert!(report.warnings.iter().any(|w| w.contains("Light")));
        assert!(report.warnings.iter().any(|w| w.contains("Gaussian Blur")));

        // Import JSON back
        let imported = import_lottie_json(&report.json, 500).unwrap();
        assert_eq!(imported.comp.width, 800);
        assert_eq!(imported.comp.layers.len(), 3); // Light skipped
        let imp_shape = &imported.comp.layers[1];
        assert_eq!(imp_shape.kind, LayerKind::Shape);
        assert_eq!(imp_shape.blend_mode, BlendMode::Multiply);
        assert_eq!(imp_shape.track_matte, TrackMatteType::Alpha);
        assert_eq!(imp_shape.masks.len(), 1);
        assert_eq!(imp_shape.masks[0].mode, MaskMode::Subtract);
        assert_eq!(imp_shape.transform.position.keyframes.len(), 2);
        assert_eq!(imp_shape.transform.opacity.expression.as_deref(), Some("wiggle(2, 10)"));
        // Verify Bezier easing preserved closely at midpoint
        let orig_mid = comp.layers[1].transform.position.eval_at(0.25).as_vec3().unwrap()[0];
        let imp_mid = imp_shape.transform.position.eval_at(0.25).as_vec3().unwrap()[0];
        assert!((orig_mid - imp_mid).abs() < 5.0, "orig={orig_mid} imp={imp_mid}");

        // dotLottie ZIP roundtrip
        let (dot_bytes, _) = export_comp_to_dotlottie(&comp, None).unwrap();
        assert!(dot_bytes.starts_with(b"PK\x03\x04"));
        let dot_imp = import_dotlottie(&dot_bytes, 1000).unwrap();
        assert_eq!(dot_imp.comp.layers.len(), 3);
        assert_eq!(dot_imp.comp.layers[2].text.as_ref().unwrap().text, "Hello RattleFX");
    }
}
