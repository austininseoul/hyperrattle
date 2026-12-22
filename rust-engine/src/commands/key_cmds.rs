//! Property, Keyframe, Graph Editor, and Animation commands (`prop.*`, `key.*`, `keys.*`, `keyframe.*`).

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

use crate::expr::evaluate_expression;
use crate::model::{KeyInterp, Keyframe, KeyframeEase, Layer, PropValue, Property};
use crate::session::StudioSession;

use super::{
    CommandSpec, cmd, empty_schema, get_bool, get_f64, get_str, get_usize, json_to_prop_value,
    parse_vec3, prop_value_to_json,
};

pub fn catalog() -> Vec<CommandSpec> {
    vec![
        // Property (12)
        cmd("prop.get", "Get Property", "Property", "", "Read a layer property's static/evaluated value, keyframes, and expression.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"time":{"type":"number"}}})),
        cmd("prop.set", "Set Property", "Property", "", "Set a layer property value (or add/update keyframe when animated or time/keyframe given).", json!({"type":"object","required":["path","value"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"value":{},"time":{"type":"number"},"keyframe":{"type":"boolean"}}})),
        cmd("prop.list", "List Layer Properties", "Property", "", "List addressable property paths on a layer.", json!({"type":"object","properties":{"comp":{},"layer":{},"time":{"type":"number"}}})),
        cmd("prop.reset", "Reset Property", "Property", "", "Reset a property's keyframes and expression, or set to its default value.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("prop.addKey", "Add Property Keyframe", "Property", "", "Add or update a keyframe on a property at time (defaults to CTI).", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"time":{"type":"number"},"value":{}}})),
        cmd("prop.removeKey", "Remove Property Keyframe", "Property", "", "Remove a keyframe by index or time.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"time":{"type":"number"}}})),
        cmd("prop.clearKeys", "Clear All Property Keyframes", "Property", "", "Remove all keyframes from a property while preserving its value at CTI.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("prop.setExpression", "Set Property Expression", "Property", "", "Attach and enable a JS expression on a property.", json!({"type":"object","required":["path","expression"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"expression":{"type":"string"}}})),
        cmd("prop.clearExpression", "Clear Property Expression", "Property", "", "Remove expression from a property.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("prop.toggleExpression", "Toggle Property Expression", "Property", "", "Enable or disable a property's expression.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"enabled":{"type":"boolean"}}})),
        cmd("prop.separateDimensions", "Separate Position Dimensions", "Property", "", "Separate layer Position into X/Y/Z properties.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("prop.combineDimensions", "Combine Position Dimensions", "Property", "", "Recombine layer Position X/Y/Z into Vec3 Position.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),

        // Keyframe & Graph Editor (28)
        cmd("key.add", "Add Keyframe", "Animation", "", "Add or update a keyframe on a property with optional interpolation and ease.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"time":{"type":"number"},"value":{},"interp":{"type":"string"}}})),
        cmd("key.set", "Set Keyframe", "Animation", "", "Update keyframe time, value, interpolation, or ease handles.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"time":{"type":"number"},"value":{},"inInterp":{"type":"string"},"outInterp":{"type":"string"}}})),
        cmd("key.remove", "Remove Keyframe", "Animation", "", "Remove a keyframe by index or time.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"time":{"type":"number"}}})),
        cmd("key.delete", "Delete Keyframe", "Animation", "", "Delete keyframe(s) by index, time, or all.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"time":{"type":"number"},"all":{"type":"boolean"}}})),
        cmd("key.move", "Move Keyframe", "Animation", "", "Move keyframe(s) to a new time or shift by delta seconds.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"newTime":{"type":"number"},"delta":{"type":"number"}}})),
        cmd("key.copy", "Copy Keyframes", "Animation", "", "Copy keyframes of a property to session clipboard.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("key.paste", "Paste Keyframes", "Animation", "", "Paste keyframes from clipboard onto a property starting at time.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"time":{"type":"number"}}})),
        cmd("key.selectAll", "Select All Keyframes", "Animation", "", "Select the property for keyframe operations.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("key.deselectAll", "Deselect All Keyframes", "Animation", "", "Clear selected property/keyframes.", empty_schema()),
        cmd("keys.select", "Select Keyframes", "Animation", "", "Select a property/keyframes by path or property UID.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("key.setInterpolation", "Keyframe Interpolation", "Animation", "Ctrl+Alt+K", "Set temporal interpolation (Linear|Bezier|Hold|AutoBezier|ContinuousBezier) on keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"interp":{"type":"string"},"inInterp":{"type":"string"},"outInterp":{"type":"string"}}})),
        cmd("key.easyEase", "Easy Ease", "Animation", "F9", "Apply Easy Ease (33.33% influence, 0 speed) to keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"influence":{"type":"number"}}})),
        cmd("key.easyEaseIn", "Easy Ease In", "Animation", "Shift+F9", "Apply Easy Ease In to incoming side of keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"influence":{"type":"number"}}})),
        cmd("key.easyEaseOut", "Easy Ease Out", "Animation", "Ctrl+Shift+F9", "Apply Easy Ease Out to outgoing side of keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"influence":{"type":"number"}}})),
        cmd("key.linear", "Linear Keyframe", "Animation", "", "Convert keyframe(s) to Linear temporal interpolation.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("key.hold", "Hold Keyframe", "Animation", "", "Set outgoing interpolation to Hold on keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("key.toggleHold", "Toggle Hold Keyframe", "Animation", "Ctrl+Alt+H", "Toggle Hold interpolation on keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("key.autoBezier", "Auto Bezier Keyframe", "Animation", "", "Convert keyframe(s) to Auto Bezier (Catmull-Rom) interpolation.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("key.continuousBezier", "Continuous Bezier Keyframe", "Animation", "", "Convert keyframe(s) to Continuous Bezier interpolation.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("key.roving", "Rove Across Time", "Animation", "", "Toggle or set Rove Across Time on interior keyframe(s).", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"roving":{"type":"boolean"}}})),
        cmd("key.setVelocity", "Keyframe Velocity", "Animation", "Ctrl+Shift+K", "Set incoming and outgoing speed and influence (0.1..100%) on keyframe(s).", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"inSpeed":{"type":"number"},"inInfluence":{"type":"number"},"outSpeed":{"type":"number"},"outInfluence":{"type":"number"}}})),
        cmd("key.reverse", "Time-Reverse Keyframes", "Animation", "", "Reverse the values of keyframes while keeping their time span.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("key.timeReverse", "Time-Reverse Keyframes (Alias)", "Animation", "", "Reverse keyframe timing across a property's animated span.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("key.scaleTiming", "Scale Keyframe Timing", "Animation", "", "Scale keyframe times around an anchor time by factor.", json!({"type":"object","required":["path","factor"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"factor":{"type":"number"},"anchor":{"type":"number"}}})),
        cmd("key.nudge", "Nudge Keyframes", "Animation", "", "Shift keyframe(s) by a signed number of frames.", json!({"type":"object","required":["path","frames"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"frames":{"type":"number"}}})),
        cmd("key.exponentialScale", "Exponential Scale", "Animation", "", "Convert two Scale keyframes into smooth exponential scale steps.", json!({"type":"object","properties":{"comp":{},"layer":{},"steps":{"type":"integer"}}})),
        cmd("key.bakeExpression", "Convert Expression to Keyframes", "Animation", "", "Sample a property's expression into per-frame keyframes and disable the expression.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"start":{"type":"number"},"end":{"type":"number"}}})),
        cmd("key.wiggler", "The Wiggler", "Animation", "", "Insert deterministic wiggled keyframes between existing keyframes.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"frequency":{"type":"number"},"magnitude":{"type":"number"},"seed":{"type":"integer"}}})),
        cmd("key.smoother", "The Smoother", "Animation", "", "Simplify dense keyframes within a numeric tolerance.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"tolerance":{"type":"number"}}})),
        cmd("key.spatialTangents", "Set Spatial Tangents", "Animation", "", "Set spatial Bezier motion-path in/out tangents on a Vec2/Vec3 keyframe.", json!({"type":"object","required":["path","index"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"inTangent":{"type":"array"},"outTangent":{"type":"array"}}})),
        cmd("key.setLabel", "Set Keyframe Label Color", "Animation", "", "Set timeline label color index on a keyframe.", json!({"type":"object","required":["path","index","label"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"label":{"type":"integer"}}})),
        cmd("key.list", "List Keyframes", "Animation", "", "Return all keyframes on a property with time, value, interpolation, and ease handles.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("key.sampleGraph", "Sample Graph Editor Curves", "Animation", "", "Sample Value and Speed graphs over a time range.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"start":{"type":"number"},"end":{"type":"number"},"samples":{"type":"integer"}}})),

        // Keyframe UI shortcuts (aliases expected by Rune UI menus & Graph Editor) (6)
        cmd("keyframe.easyEase", "Easy Ease", "Animation", "F9", "Apply Easy Ease to selected/specified keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"influence":{"type":"number"}}})),
        cmd("keyframe.easyEaseIn", "Easy Ease In", "Animation", "Shift+F9", "Apply Easy Ease In to selected/specified keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"influence":{"type":"number"}}})),
        cmd("keyframe.easyEaseOut", "Easy Ease Out", "Animation", "Ctrl+Shift+F9", "Apply Easy Ease Out to selected/specified keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"},"influence":{"type":"number"}}})),
        cmd("keyframe.toggleHold", "Toggle Hold Keyframe", "Animation", "Ctrl+Alt+H", "Toggle Hold interpolation on selected/specified keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("keyframe.autoBezier", "Auto Bezier", "Animation", "", "Apply Auto Bezier interpolation to selected/specified keyframe(s).", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
        cmd("keyframe.setLinear", "Linear Keyframe", "Animation", "", "Reset selected/specified keyframe(s) to Linear interpolation.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"index":{"type":"integer"}}})),
    ]
}

pub fn dispatch(
    session: &mut StudioSession,
    id: &str,
    p: &Map<String, Value>,
) -> Option<Result<Value, String>> {
    let res = match id {
        "prop.get" => cmd_prop_get(session, p),
        "prop.set" => cmd_prop_set(session, p),
        "prop.list" => cmd_prop_list(session, p),
        "prop.reset" => cmd_prop_reset(session, p),
        "prop.addKey" | "key.add" => cmd_key_add(session, p),
        "prop.removeKey" | "key.remove" | "key.delete" => cmd_key_remove(session, p),
        "prop.clearKeys" => cmd_prop_clear_keys(session, p),
        "prop.setExpression" => cmd_prop_set_expression(session, p),
        "prop.clearExpression" => cmd_prop_clear_expression(session, p),
        "prop.toggleExpression" => cmd_prop_toggle_expression(session, p),
        "prop.separateDimensions" => cmd_separate_dimensions(session, p, true),
        "prop.combineDimensions" => cmd_separate_dimensions(session, p, false),

        "key.set" => cmd_key_set(session, p),
        "key.move" => cmd_key_move(session, p),
        "key.copy" => cmd_key_copy(session, p),
        "key.paste" => cmd_key_paste(session, p),
        "key.selectAll" | "keys.select" => cmd_key_select(session, p),
        "key.deselectAll" => {
            session.selected_properties.clear();
            Ok(json!({ "selectedProperties": [] }))
        }
        "key.setInterpolation" => cmd_key_set_interp(session, p),
        "key.easyEase" | "keyframe.easyEase" => cmd_key_easy_ease(session, p, EaseSide::Both),
        "key.easyEaseIn" | "keyframe.easyEaseIn" => cmd_key_easy_ease(session, p, EaseSide::In),
        "key.easyEaseOut" | "keyframe.easyEaseOut" => cmd_key_easy_ease(session, p, EaseSide::Out),
        "key.linear" | "keyframe.setLinear" => cmd_key_apply_interp_preset(session, p, KeyInterp::Linear, false),
        "key.hold" => cmd_key_apply_interp_preset(session, p, KeyInterp::Hold, false),
        "key.toggleHold" | "keyframe.toggleHold" => cmd_key_apply_interp_preset(session, p, KeyInterp::Hold, true),
        "key.autoBezier" | "keyframe.autoBezier" => cmd_key_apply_interp_preset(session, p, KeyInterp::AutoBezier, false),
        "key.continuousBezier" => cmd_key_apply_interp_preset(session, p, KeyInterp::ContinuousBezier, false),
        "key.roving" => cmd_key_roving(session, p),
        "key.setVelocity" => cmd_key_set_velocity(session, p),
        "key.reverse" | "key.timeReverse" => cmd_key_reverse(session, p),
        "key.scaleTiming" => cmd_key_scale_timing(session, p),
        "key.nudge" => cmd_key_nudge(session, p),
        "key.exponentialScale" => cmd_key_exponential_scale(session, p),
        "key.bakeExpression" => cmd_key_bake_expression(session, p),
        "key.wiggler" => cmd_key_wiggler(session, p),
        "key.smoother" => cmd_key_smoother(session, p),
        "key.spatialTangents" => cmd_key_spatial_tangents(session, p),
        "key.setLabel" => cmd_key_set_label(session, p),
        "key.list" => cmd_key_list(session, p),
        "key.sampleGraph" => cmd_key_sample_graph(session, p),
        _ => return None,
    };
    Some(res)
}

#[derive(Clone, Copy)]
enum EaseSide {
    Both,
    In,
    Out,
}

fn parse_interp(s: &str) -> Result<KeyInterp, String> {
    let k: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    match k.as_str() {
        "linear" => Ok(KeyInterp::Linear),
        "bezier" | "easyease" => Ok(KeyInterp::Bezier),
        "hold" | "step" => Ok(KeyInterp::Hold),
        "autobezier" | "auto" => Ok(KeyInterp::AutoBezier),
        "continuousbezier" | "continuous" => Ok(KeyInterp::ContinuousBezier),
        _ => Err(format!("Unknown keyframe interpolation '{s}'")),
    }
}

fn interp_name(k: KeyInterp) -> &'static str {
    match k {
        KeyInterp::Linear => "Linear",
        KeyInterp::Bezier => "Bezier",
        KeyInterp::Hold => "Hold",
        KeyInterp::AutoBezier => "AutoBezier",
        KeyInterp::ContinuousBezier => "ContinuousBezier",
    }
}

fn keyframe_to_json(idx: usize, kf: &Keyframe) -> Value {
    json!({
        "index": idx,
        "id": kf.id,
        "time": kf.time,
        "value": prop_value_to_json(&kf.value),
        "inInterp": interp_name(kf.in_interp),
        "outInterp": interp_name(kf.out_interp),
        "inEase": kf.in_ease.iter().map(|e| json!({"speed": e.speed, "influence": e.influence})).collect::<Vec<_>>(),
        "outEase": kf.out_ease.iter().map(|e| json!({"speed": e.speed, "influence": e.influence})).collect::<Vec<_>>(),
        "spatialInTangent": kf.spatial_in_tangent,
        "spatialOutTangent": kf.spatial_out_tangent,
        "roving": kf.roving,
        "label": kf.label,
    })
}

fn resolve_target(
    session: &StudioSession,
    p: &Map<String, Value>,
) -> Result<(u64, u64), String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    Ok((comp_id, layer_uid))
}

fn eval_prop_full(session: &StudioSession, comp_id: u64, layer_uid: u64, prop: &Property, time: f64) -> (PropValue, Option<String>) {
    if prop.expression_enabled
        && let Some(ref code) = prop.expression
        && let Some(comp) = session.project.comp_by_id(comp_id)
        && let Some(layer) = comp.layer_by_id(layer_uid)
    {
        match evaluate_expression(code, &session.project, comp, layer, prop, time) {
            Ok(v) => return (v, None),
            Err(e) => return (prop.eval_at(time), Some(e.to_string())),
        }
    }
    (prop.eval_at(time), None)
}

fn cmd_prop_get(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.get requires 'path'")?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path(path)
        .ok_or_else(|| format!("Property '{path}' not found on layer '{}'", layer.name))?;
    let (evaluated, expr_err) = eval_prop_full(session, comp_id, layer_uid, prop, time);
    let keys: Vec<Value> = prop.keyframes.iter().enumerate().map(|(i, k)| keyframe_to_json(i, k)).collect();
    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "uid": prop.uid,
        "name": prop.name,
        "matchName": prop.match_name,
        "time": time,
        "value": prop_value_to_json(&evaluated),
        "staticValue": prop_value_to_json(&prop.value),
        "animated": prop.is_animated(),
        "keyframeCount": prop.keyframes.len(),
        "keyframes": keys,
        "expression": prop.expression,
        "expressionEnabled": prop.expression_enabled,
        "expressionError": expr_err,
        "dimensionsSeparated": prop.dimensions_separated,
    }))
}

fn cmd_prop_set(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.set requires 'path'")?;
    let val_json = p.get("value").ok_or("prop.set requires 'value'")?;
    let explicit_time = get_f64(p, "time");
    let force_key = get_bool(p, "keyframe").unwrap_or(false);
    let cur_time = session.current_time;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let coerced = json_to_prop_value(val_json, &prop.value)?;

    let key_idx = if force_key || explicit_time.is_some() || prop.is_animated() {
        let t = explicit_time.unwrap_or(cur_time);
        Some(prop.add_keyframe(t, coerced.clone()))
    } else {
        prop.value = coerced.clone();
        None
    };

    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "value": prop_value_to_json(&coerced),
        "keyframeIndex": key_idx,
        "keyframeCount": prop.keyframes.len(),
    }))
}

fn collect_layer_property_paths(layer: &Layer) -> Vec<String> {
    let mut out = vec![
        "Transform.Anchor Point".to_string(),
        "Transform.Position".to_string(),
    ];
    if layer.transform.position_x.is_some() {
        out.push("Transform.X Position".to_string());
    }
    if layer.transform.position_y.is_some() {
        out.push("Transform.Y Position".to_string());
    }
    if layer.transform.position_z.is_some() {
        out.push("Transform.Z Position".to_string());
    }
    out.extend([
        "Transform.Scale".to_string(),
        "Transform.Orientation".to_string(),
        "Transform.X Rotation".to_string(),
        "Transform.Y Rotation".to_string(),
        "Transform.Rotation".to_string(),
        "Transform.Opacity".to_string(),
    ]);
    if layer.time_remap.is_some() {
        out.push("Time Remap".to_string());
    }
    if layer.audio_enabled {
        out.push("Audio.Audio Levels".to_string());
    }
    for m in &layer.masks {
        out.push(format!("Masks.{}.Mask Path", m.name));
        out.push(format!("Masks.{}.Mask Feather", m.name));
        out.push(format!("Masks.{}.Mask Opacity", m.name));
        out.push(format!("Masks.{}.Mask Expansion", m.name));
    }
    for eff in &layer.effects {
        for param in &eff.params {
            out.push(format!("Effects.{}.{}", eff.name, param.name));
        }
    }
    if layer.text.is_some() {
        out.push("Text.Source Text".to_string());
        if let Some(ref td) = layer.text {
            for a in &td.animators {
                out.push(format!("Text.Animators.{}.Start", a.name));
                out.push(format!("Text.Animators.{}.End", a.name));
                out.push(format!("Text.Animators.{}.Offset", a.name));
            }
        }
    }
    if layer.camera.is_some() {
        out.extend([
            "Camera Options.Zoom".to_string(),
            "Camera Options.Focus Distance".to_string(),
            "Camera Options.Aperture".to_string(),
            "Camera Options.Blur Level".to_string(),
            "Camera Options.Point of Interest".to_string(),
        ]);
    }
    if layer.light.is_some() {
        out.extend([
            "Light Options.Intensity".to_string(),
            "Light Options.Color".to_string(),
            "Light Options.Cone Angle".to_string(),
            "Light Options.Cone Feather".to_string(),
            "Light Options.Shadow Darkness".to_string(),
            "Light Options.Shadow Diffusion".to_string(),
        ]);
    }
    if let Some(ref pm) = layer.puppet {
        for pin in &pm.pins {
            out.push(format!("Puppet.Pins.{}.Position", pin.name));
            out.push(format!("Puppet.Pins.{}.Rotation", pin.name));
            out.push(format!("Puppet.Pins.{}.Scale", pin.name));
        }
    }
    out
}

fn cmd_prop_list(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let paths = collect_layer_property_paths(layer);
    let mut items = Vec::with_capacity(paths.len());
    for path in paths {
        if let Some(prop) = layer.property_by_path(&path) {
            items.push(json!({
                "path": path,
                "uid": prop.uid,
                "name": prop.name,
                "value": prop_value_to_json(&prop.eval_at(time)),
                "animated": prop.is_animated(),
                "keyframeCount": prop.keyframes.len(),
                "hasExpression": prop.expression.is_some(),
            }));
        }
    }
    Ok(json!({ "layer": layer_uid, "count": items.len(), "properties": items }))
}

fn cmd_prop_reset(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.reset requires 'path'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let cw = comp.width as f64;
    let ch = comp.height as f64;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.keyframes.clear();
    prop.expression = None;
    prop.expression_enabled = false;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with("opacity") {
        prop.value = PropValue::Scalar(100.0);
    } else if lower.ends_with("scale") {
        prop.value = PropValue::Vec3([100.0, 100.0, 100.0]);
    } else if lower.ends_with("position") {
        prop.value = PropValue::Vec3([cw * 0.5, ch * 0.5, 0.0]);
    } else if lower.ends_with("anchor point") || lower.ends_with("anchor") {
        prop.value = PropValue::Vec3([0.0, 0.0, 0.0]);
    } else if lower.contains("rotation") {
        prop.value = PropValue::Scalar(0.0);
    } else if lower.ends_with("orientation") {
        prop.value = PropValue::Vec3([0.0, 0.0, 0.0]);
    }
    Ok(json!({ "layer": layer_uid, "path": path, "value": prop_value_to_json(&prop.value) }))
}

fn cmd_key_add(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.add requires 'path'")?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let interp = get_str(p, "interp").map(parse_interp).transpose()?;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let val = if let Some(vj) = p.get("value") {
        json_to_prop_value(vj, &prop.value)?
    } else {
        prop.eval_at(time)
    };
    let idx = prop.add_keyframe(time, val);
    if let Some(ki) = interp {
        prop.keyframes[idx].in_interp = ki;
        prop.keyframes[idx].out_interp = ki;
        if ki == KeyInterp::Bezier {
            prop.easy_ease(idx);
        }
    }
    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "keyframe": keyframe_to_json(idx, &prop.keyframes[idx]),
        "keyframeCount": prop.keyframes.len(),
    }))
}

fn cmd_key_set(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.set requires 'path'")?;
    let cur_time = session.current_time;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;

    let idx = if let Some(i) = get_usize(p, "index") {
        if i >= prop.keyframes.len() {
            return Err(format!("Keyframe index {i} out of range (len {})", prop.keyframes.len()));
        }
        i
    } else {
        let t = get_f64(p, "time").unwrap_or(cur_time);
        if let Some(i) = prop.keyframes.iter().position(|k| (k.time - t).abs() < 1e-4) {
            i
        } else {
            let val = if let Some(vj) = p.get("value") {
                json_to_prop_value(vj, &prop.value)?
            } else {
                prop.eval_at(t)
            };
            prop.add_keyframe(t, val)
        }
    };

    if let Some(vj) = p.get("value") {
        let coerced = json_to_prop_value(vj, &prop.value)?;
        prop.keyframes[idx].value = coerced;
    }
    if let Some(t) = get_f64(p, "newTime") {
        prop.keyframes[idx].time = t;
    }
    if let Some(s) = get_str(p, "inInterp").or_else(|| get_str(p, "interp")) {
        prop.keyframes[idx].in_interp = parse_interp(s)?;
    }
    if let Some(s) = get_str(p, "outInterp").or_else(|| get_str(p, "interp")) {
        prop.keyframes[idx].out_interp = parse_interp(s)?;
    }
    prop.keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
    prop.update_roving_times();

    let final_idx = idx.min(prop.keyframes.len().saturating_sub(1));
    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "keyframe": keyframe_to_json(final_idx, &prop.keyframes[final_idx]),
    }))
}

fn cmd_key_remove(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.remove requires 'path'")?;
    let cur_time = session.current_time;
    let remove_all = get_bool(p, "all").unwrap_or(false);

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;

    if remove_all {
        let count = prop.keyframes.len();
        prop.value = prop.eval_at(cur_time);
        prop.keyframes.clear();
        return Ok(json!({ "layer": layer_uid, "path": path, "removed": count, "remaining": 0 }));
    }

    let removed = if let Some(idx) = get_usize(p, "index") {
        prop.remove_keyframe(idx)
            .ok_or_else(|| format!("Keyframe index {idx} out of range"))?
    } else {
        let t = get_f64(p, "time").unwrap_or(cur_time);
        prop.remove_keyframe_at_time(t, 1e-3)
            .ok_or_else(|| format!("No keyframe found near time {t}"))?
    };

    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "removedTime": removed.time,
        "remaining": prop.keyframes.len(),
    }))
}

fn cmd_prop_clear_keys(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.clearKeys requires 'path'")?;
    let cur_time = session.current_time;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let count = prop.keyframes.len();
    prop.value = prop.eval_at(cur_time);
    prop.keyframes.clear();
    Ok(json!({ "layer": layer_uid, "path": path, "cleared": count, "value": prop_value_to_json(&prop.value) }))
}

fn cmd_prop_set_expression(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.setExpression requires 'path'")?;
    let expr = get_str(p, "expression")
        .or_else(|| get_str(p, "code"))
        .ok_or("prop.setExpression requires 'expression'")?;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression = Some(expr.to_string());
    prop.expression_enabled = true;
    Ok(json!({ "layer": layer_uid, "path": path, "expression": expr, "enabled": true }))
}

fn cmd_prop_clear_expression(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.clearExpression requires 'path'")?;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression = None;
    prop.expression_enabled = false;
    Ok(json!({ "layer": layer_uid, "path": path, "cleared": true }))
}

fn cmd_prop_toggle_expression(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("prop.toggleExpression requires 'path'")?;
    let explicit = get_bool(p, "enabled");

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression_enabled = explicit.unwrap_or(!prop.expression_enabled);
    Ok(json!({ "layer": layer_uid, "path": path, "enabled": prop.expression_enabled }))
}

fn cmd_separate_dimensions(session: &mut StudioSession, p: &Map<String, Value>, separate: bool) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    if separate {
        layer.transform.separate_dimensions();
    } else {
        layer.transform.combine_dimensions();
    }
    Ok(json!({
        "layer": layer_uid,
        "dimensionsSeparated": layer.transform.position.dimensions_separated,
    }))
}

fn cmd_key_move(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.move requires 'path'")?;
    let index = get_usize(p, "index");
    let new_time = get_f64(p, "newTime");
    let delta = get_f64(p, "delta");
    if new_time.is_none() && delta.is_none() {
        return Err("key.move requires 'newTime' or 'delta'".to_string());
    }

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;

    if let Some(i) = index {
        let kf = prop
            .keyframes
            .get_mut(i)
            .ok_or_else(|| format!("Keyframe index {i} out of range"))?;
        if let Some(nt) = new_time {
            kf.time = nt;
        } else if let Some(d) = delta {
            kf.time += d;
        }
    } else if let Some(d) = delta {
        for kf in &mut prop.keyframes {
            kf.time += d;
        }
    } else if let Some(nt) = new_time {
        if let Some(first_t) = prop.keyframes.first().map(|k| k.time) {
            let shift = nt - first_t;
            for kf in &mut prop.keyframes {
                kf.time += shift;
            }
        }
    }
    prop.keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
    prop.update_roving_times();
    Ok(json!({ "layer": layer_uid, "path": path, "keyframeCount": prop.keyframes.len() }))
}

fn cmd_key_copy(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.copy requires 'path'")?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let serialized = serde_json::to_string(&prop.keyframes).map_err(|e| format!("Serialize keyframes error: {e}"))?;
    let count = prop.keyframes.len();
    session.clipboard_text = Some(serialized);
    Ok(json!({ "copied": count, "path": path }))
}

fn cmd_key_paste(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let raw = session
        .clipboard_text
        .clone()
        .ok_or("No keyframes in clipboard")?;
    let copied: Vec<Keyframe> =
        serde_json::from_str(&raw).map_err(|_| "Clipboard does not contain valid keyframes".to_string())?;
    if copied.is_empty() {
        return Err("Clipboard keyframe list is empty".to_string());
    }
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.paste requires 'path'")?;
    let paste_time = get_f64(p, "time").unwrap_or(session.current_time);
    let base_time = copied[0].time;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;

    let mut pasted = 0usize;
    for kf in &copied {
        let t = paste_time + (kf.time - base_time);
        let idx = prop.add_keyframe(t, kf.value.clone());
        prop.keyframes[idx].in_interp = kf.in_interp;
        prop.keyframes[idx].out_interp = kf.out_interp;
        prop.keyframes[idx].in_ease = kf.in_ease.clone();
        prop.keyframes[idx].out_ease = kf.out_ease.clone();
        prop.keyframes[idx].spatial_in_tangent = kf.spatial_in_tangent;
        prop.keyframes[idx].spatial_out_tangent = kf.spatial_out_tangent;
        pasted += 1;
    }
    Ok(json!({ "pasted": pasted, "path": path, "keyframeCount": prop.keyframes.len() }))
}

fn cmd_key_select(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    if let Some(path) = get_str(p, "path") {
        let prop = layer
            .property_by_path(path)
            .ok_or_else(|| format!("Property '{path}' not found"))?;
        let uid = prop.uid;
        session.selected_properties = vec![uid];
        return Ok(json!({ "selectedProperties": [uid], "keyframeCount": prop.keyframes.len() }));
    }
    let mut uids = Vec::new();
    for path in collect_layer_property_paths(layer) {
        if let Some(prop) = layer.property_by_path(&path)
            && prop.is_animated()
        {
            uids.push(prop.uid);
        }
    }
    session.selected_properties = uids.clone();
    Ok(json!({ "selectedProperties": uids }))
}

/// Helper to mutate either one explicit property path or all animated properties of a layer.
fn mutate_target_properties<F>(
    session: &mut StudioSession,
    p: &Map<String, Value>,
    mut f: F,
) -> Result<(u64, usize), String>
where
    F: FnMut(&mut Property) -> Result<usize, String>,
{
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;

    if let Some(path) = get_str(p, "path") {
        let prop = layer
            .property_by_path_mut(path)
            .ok_or_else(|| format!("Property '{path}' not found"))?;
        let count = f(prop)?;
        return Ok((layer_uid, count));
    }

    let paths = collect_layer_property_paths(layer);
    let mut modified = 0usize;
    for path in paths {
        if let Some(prop) = layer.property_by_path_mut(&path)
            && !prop.keyframes.is_empty()
        {
            modified += f(prop)?;
        }
    }
    Ok((layer_uid, modified))
}

fn cmd_key_set_interp(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let in_i = get_str(p, "inInterp").or_else(|| get_str(p, "interp")).map(parse_interp).transpose()?;
    let out_i = get_str(p, "outInterp").or_else(|| get_str(p, "interp")).map(parse_interp).transpose()?;
    if in_i.is_none() && out_i.is_none() {
        return Err("key.setInterpolation requires 'interp', 'inInterp', or 'outInterp'".to_string());
    }
    let idx = get_usize(p, "index");
    let (layer_uid, count) = mutate_target_properties(session, p, |prop| {
        let range: Vec<usize> = match idx {
            Some(i) => {
                if i >= prop.keyframes.len() {
                    return Err(format!("Keyframe index {i} out of range"));
                }
                vec![i]
            }
            None => (0..prop.keyframes.len()).collect(),
        };
        for i in &range {
            if let Some(ii) = in_i {
                prop.keyframes[*i].in_interp = ii;
            }
            if let Some(oi) = out_i {
                prop.keyframes[*i].out_interp = oi;
            }
        }
        Ok(range.len())
    })?;
    Ok(json!({ "layer": layer_uid, "modified": count }))
}

fn cmd_key_easy_ease(session: &mut StudioSession, p: &Map<String, Value>, side: EaseSide) -> Result<Value, String> {
    let infl = get_f64(p, "influence").unwrap_or(KeyframeEase::EASY_EASE_INFLUENCE).clamp(0.1, 100.0);
    let ease = KeyframeEase::new(0.0, infl);
    let idx = get_usize(p, "index");
    let (layer_uid, count) = mutate_target_properties(session, p, |prop| {
        let range: Vec<usize> = match idx {
            Some(i) => {
                if i >= prop.keyframes.len() {
                    return Err(format!("Keyframe index {i} out of range"));
                }
                vec![i]
            }
            None => (0..prop.keyframes.len()).collect(),
        };
        for &i in &range {
            match side {
                EaseSide::Both => {
                    prop.set_easy_ease(i, Some(ease), Some(ease));
                }
                EaseSide::In => {
                    prop.set_easy_ease(i, Some(ease), None);
                }
                EaseSide::Out => {
                    prop.set_easy_ease(i, None, Some(ease));
                }
            }
        }
        Ok(range.len())
    })?;
    Ok(json!({ "layer": layer_uid, "modified": count, "influence": infl }))
}

fn cmd_key_apply_interp_preset(
    session: &mut StudioSession,
    p: &Map<String, Value>,
    interp: KeyInterp,
    toggle_hold: bool,
) -> Result<Value, String> {
    let idx = get_usize(p, "index");
    let (layer_uid, count) = mutate_target_properties(session, p, |prop| {
        let range: Vec<usize> = match idx {
            Some(i) => {
                if i >= prop.keyframes.len() {
                    return Err(format!("Keyframe index {i} out of range"));
                }
                vec![i]
            }
            None => (0..prop.keyframes.len()).collect(),
        };
        for &i in &range {
            if toggle_hold {
                prop.toggle_hold(i);
            } else if interp == KeyInterp::Hold {
                prop.keyframes[i].out_interp = KeyInterp::Hold;
            } else {
                prop.keyframes[i].in_interp = interp;
                prop.keyframes[i].out_interp = interp;
            }
        }
        Ok(range.len())
    })?;
    Ok(json!({ "layer": layer_uid, "modified": count, "interp": interp_name(interp) }))
}

fn cmd_key_roving(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.roving requires 'path'")?;
    let explicit = get_bool(p, "roving");
    let idx = get_usize(p, "index");

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;

    let mut updated = 0usize;
    if let Some(i) = idx {
        let desired = explicit.unwrap_or(!prop.keyframes.get(i).map(|k| k.roving).unwrap_or(false));
        if !prop.set_roving(i, desired) {
            return Err("Cannot set roving on first/last or invalid keyframe index".to_string());
        }
        updated = 1;
    } else if prop.keyframes.len() > 2 {
        for i in 1..(prop.keyframes.len() - 1) {
            let desired = explicit.unwrap_or(!prop.keyframes[i].roving);
            if prop.set_roving(i, desired) {
                updated += 1;
            }
        }
    }
    Ok(json!({ "layer": layer_uid, "path": path, "updated": updated }))
}

fn cmd_key_set_velocity(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.setVelocity requires 'path'")?;
    let in_speed = get_f64(p, "inSpeed");
    let in_infl = get_f64(p, "inInfluence");
    let out_speed = get_f64(p, "outSpeed");
    let out_infl = get_f64(p, "outInfluence");

    if let Some(inf) = in_infl
        && !(0.1..=100.0).contains(&inf)
    {
        return Err(format!("inInfluence must be in 0.1..=100.0, got {inf}"));
    }
    if let Some(inf) = out_infl
        && !(0.1..=100.0).contains(&inf)
    {
        return Err(format!("outInfluence must be in 0.1..=100.0, got {inf}"));
    }

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let indices: Vec<usize> = match get_usize(p, "index") {
        Some(i) => {
            if i >= prop.keyframes.len() {
                return Err(format!("Keyframe index {i} out of range"));
            }
            vec![i]
        }
        None => (0..prop.keyframes.len()).collect(),
    };
    for i in &indices {
        let cur_in = prop.keyframes[*i].in_ease.first().copied().unwrap_or_default();
        let cur_out = prop.keyframes[*i].out_ease.first().copied().unwrap_or_default();
        let new_in = if in_speed.is_some() || in_infl.is_some() {
            Some(KeyframeEase::new(in_speed.unwrap_or(cur_in.speed), in_infl.unwrap_or(cur_in.influence)))
        } else {
            None
        };
        let new_out = if out_speed.is_some() || out_infl.is_some() {
            Some(KeyframeEase::new(out_speed.unwrap_or(cur_out.speed), out_infl.unwrap_or(cur_out.influence)))
        } else {
            None
        };
        prop.set_easy_ease(*i, new_in, new_out);
    }
    Ok(json!({ "layer": layer_uid, "path": path, "modified": indices.len() }))
}

fn cmd_key_reverse(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.reverse requires 'path'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    if prop.keyframes.len() < 2 {
        return Ok(json!({ "layer": layer_uid, "path": path, "reversed": 0 }));
    }
    let t_min = prop.keyframes.first().unwrap().time;
    let t_max = prop.keyframes.last().unwrap().time;
    for kf in &mut prop.keyframes {
        kf.time = t_min + (t_max - kf.time);
        std::mem::swap(&mut kf.in_interp, &mut kf.out_interp);
        std::mem::swap(&mut kf.in_ease, &mut kf.out_ease);
        std::mem::swap(&mut kf.spatial_in_tangent, &mut kf.spatial_out_tangent);
    }
    prop.keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
    prop.update_roving_times();
    Ok(json!({ "layer": layer_uid, "path": path, "reversed": prop.keyframes.len() }))
}

fn cmd_key_scale_timing(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.scaleTiming requires 'path'")?;
    let factor = get_f64(p, "factor").ok_or("key.scaleTiming requires 'factor'")?;
    if !factor.is_finite() || factor <= 0.0 {
        return Err("factor must be positive and finite".to_string());
    }
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let anchor = get_f64(p, "anchor").or_else(|| prop.keyframes.first().map(|k| k.time)).unwrap_or(0.0);
    for kf in &mut prop.keyframes {
        kf.time = anchor + (kf.time - anchor) * factor;
    }
    prop.keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
    prop.update_roving_times();
    Ok(json!({ "layer": layer_uid, "path": path, "scaled": prop.keyframes.len(), "factor": factor }))
}

fn cmd_key_nudge(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.nudge requires 'path'")?;
    let frames = get_f64(p, "frames").ok_or("key.nudge requires 'frames'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let fps = comp.frame_rate.as_f64().max(1.0);
    let delta = frames / fps;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    if let Some(i) = get_usize(p, "index") {
        let kf = prop.keyframes.get_mut(i).ok_or("Keyframe index out of range")?;
        kf.time += delta;
    } else {
        for kf in &mut prop.keyframes {
            kf.time += delta;
        }
    }
    prop.keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
    prop.update_roving_times();
    Ok(json!({ "layer": layer_uid, "path": path, "deltaSeconds": delta }))
}

fn cmd_key_exponential_scale(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let fps = comp.frame_rate.as_f64().max(1.0);
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = &mut layer.transform.scale;
    if prop.keyframes.len() < 2 {
        return Err("Exponential Scale requires at least 2 Scale keyframes".to_string());
    }
    let k0 = prop.keyframes[0].clone();
    let k1 = prop.keyframes[prop.keyframes.len() - 1].clone();
    let s0 = k0.value.as_vec3().unwrap_or([100.0, 100.0, 100.0]);
    let s1 = k1.value.as_vec3().unwrap_or([100.0, 100.0, 100.0]);
    let dt = (k1.time - k0.time).max(1.0 / fps);
    let steps = get_usize(p, "steps").unwrap_or_else(|| (dt * fps).round().clamp(2.0, 300.0) as usize);
    prop.keyframes.clear();
    for i in 0..=steps {
        let u = i as f64 / steps as f64;
        let t = k0.time + dt * u;
        let exp_interp = |a: f64, b: f64| -> f64 {
            if a > 1e-6 && b > 1e-6 {
                a * (b / a).powf(u)
            } else {
                a + (b - a) * u
            }
        };
        let val = PropValue::Vec3([exp_interp(s0[0], s1[0]), exp_interp(s0[1], s1[1]), exp_interp(s0[2], s1[2])]);
        prop.add_keyframe(t, val);
    }
    Ok(json!({ "layer": layer_uid, "keyframeCount": prop.keyframes.len() }))
}

fn cmd_key_bake_expression(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.bakeExpression requires 'path'")?;

    let (fps, start, end, samples) = {
        let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
        let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
        let prop = layer
            .property_by_path(path)
            .ok_or_else(|| format!("Property '{path}' not found"))?;
        let code = prop
            .expression
            .as_deref()
            .ok_or_else(|| format!("Property '{path}' has no expression to bake"))?;
        let fps = comp.frame_rate.as_f64().max(1.0);
        let start = get_f64(p, "start").unwrap_or(comp.work_area_start);
        let end = get_f64(p, "end").unwrap_or((comp.work_area_start + comp.work_area_duration).min(comp.duration));
        let frame_count = (((end - start).max(0.0) * fps).ceil() as usize).clamp(1, 3600);
        let mut baked = Vec::with_capacity(frame_count + 1);
        for i in 0..=frame_count {
            let t = (start + i as f64 / fps).min(end);
            let val = evaluate_expression(code, &session.project, comp, layer, prop, t)
                .map_err(|e| format!("Expression error at t={t:.3}s: {e}"))?;
            baked.push((t, val));
        }
        (fps, start, end, baked)
    };

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.keyframes.clear();
    for (t, v) in &samples {
        prop.add_keyframe(*t, v.clone());
    }
    prop.expression_enabled = false;
    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "bakedKeyframes": prop.keyframes.len(),
        "start": start,
        "end": end,
        "fps": fps,
    }))
}

fn cmd_key_wiggler(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.wiggler requires 'path'")?;
    let freq = get_f64(p, "frequency").unwrap_or(4.0).clamp(0.1, 60.0);
    let mag = get_f64(p, "magnitude").unwrap_or(15.0);
    let seed = p.get("seed").and_then(|v| v.as_u64()).unwrap_or(1337);

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    if prop.keyframes.len() < 2 {
        return Err("The Wiggler requires at least 2 keyframes on the property".to_string());
    }
    let t0 = prop.keyframes.first().unwrap().time;
    let t1 = prop.keyframes.last().unwrap().time;
    let span = (t1 - t0).max(0.01);
    let steps = ((span * freq).ceil() as usize).clamp(2, 600);
    let mut additions = Vec::new();
    for i in 1..steps {
        let u = i as f64 / steps as f64;
        let t = t0 + span * u;
        let base = prop.eval_at(t);
        let comps = base.to_components();
        let mut wiggled = Vec::with_capacity(comps.len());
        for (d, c) in comps.iter().enumerate() {
            let h = splitmix64(seed ^ ((i as u64).wrapping_mul(0x9E37_79B9)) ^ ((d as u64) << 32));
            let unit = ((h as f64) / (u64::MAX as f64)) * 2.0 - 1.0;
            wiggled.push(*c + unit * mag);
        }
        additions.push((t, base.from_components_like(&wiggled)));
    }
    for (t, v) in additions {
        prop.add_keyframe(t, v);
    }
    Ok(json!({ "layer": layer_uid, "path": path, "keyframeCount": prop.keyframes.len() }))
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn cmd_key_smoother(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.smoother requires 'path'")?;
    let tol = get_f64(p, "tolerance").unwrap_or(2.0).max(0.0);

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let before = prop.keyframes.len();
    if before <= 2 {
        return Ok(json!({ "layer": layer_uid, "path": path, "before": before, "after": before }));
    }

    let mut keep = vec![false; before];
    keep[0] = true;
    keep[before - 1] = true;
    rdp_mark(&prop.keyframes, 0, before - 1, tol, &mut keep);
    let mut kept = Vec::new();
    for (i, kf) in prop.keyframes.drain(..).enumerate() {
        if keep[i] {
            kept.push(kf);
        }
    }
    prop.keyframes = kept;
    Ok(json!({ "layer": layer_uid, "path": path, "before": before, "after": prop.keyframes.len() }))
}

fn rdp_mark(keys: &[Keyframe], start: usize, end: usize, tol: f64, keep: &mut [bool]) {
    if end <= start + 1 {
        return;
    }
    let t0 = keys[start].time;
    let t1 = keys[end].time;
    let dt = (t1 - t0).max(1e-9);
    let c0 = keys[start].value.to_components();
    let c1 = keys[end].value.to_components();
    let mut max_dist = 0.0;
    let mut max_idx = start;
    for i in (start + 1)..end {
        let u = (keys[i].time - t0) / dt;
        let ci = keys[i].value.to_components();
        let dist: f64 = ci
            .iter()
            .enumerate()
            .map(|(d, &v)| {
                let interp = c0.get(d).copied().unwrap_or(0.0) * (1.0 - u) + c1.get(d).copied().unwrap_or(0.0) * u;
                (v - interp).powi(2)
            })
            .sum::<f64>()
            .sqrt();
        if dist > max_dist {
            max_dist = dist;
            max_idx = i;
        }
    }
    if max_dist > tol {
        keep[max_idx] = true;
        rdp_mark(keys, start, max_idx, tol, keep);
        rdp_mark(keys, max_idx, end, tol, keep);
    }
}

fn cmd_key_spatial_tangents(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.spatialTangents requires 'path'")?;
    let idx = get_usize(p, "index").ok_or("key.spatialTangents requires 'index'")?;
    let in_t = p.get("inTangent").map(parse_vec3).transpose()?;
    let out_t = p.get("outTangent").map(parse_vec3).transpose()?;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let kf = prop.keyframes.get_mut(idx).ok_or("Keyframe index out of range")?;
    if let Some(it) = in_t {
        kf.spatial_in_tangent = it;
    }
    if let Some(ot) = out_t {
        kf.spatial_out_tangent = ot;
    }
    Ok(json!({ "layer": layer_uid, "path": path, "keyframe": keyframe_to_json(idx, kf) }))
}

fn cmd_key_set_label(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.setLabel requires 'path'")?;
    let idx = get_usize(p, "index").ok_or("key.setLabel requires 'index'")?;
    let label = p.get("label").and_then(|v| v.as_u64()).ok_or("key.setLabel requires 'label'")? as u8;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let kf = prop.keyframes.get_mut(idx).ok_or("Keyframe index out of range")?;
    kf.label = label.min(16);
    Ok(json!({ "layer": layer_uid, "path": path, "index": idx, "label": kf.label }))
}

fn cmd_key_list(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.list requires 'path'")?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let keys: Vec<Value> = prop.keyframes.iter().enumerate().map(|(i, k)| keyframe_to_json(i, k)).collect();
    Ok(json!({ "layer": layer_uid, "path": path, "count": keys.len(), "keyframes": keys }))
}

fn cmd_key_sample_graph(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let (comp_id, layer_uid) = resolve_target(session, p)?;
    let path = get_str(p, "path").ok_or("key.sampleGraph requires 'path'")?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let start = get_f64(p, "start").unwrap_or(0.0);
    let end = get_f64(p, "end").unwrap_or(comp.duration);
    let samples = get_usize(p, "samples").unwrap_or(64).clamp(2, 1024);
    let values: Vec<Value> = prop
        .sample_value_curve(start, end, samples)
        .into_iter()
        .map(|(t, v)| json!({ "time": t, "value": prop_value_to_json(&v) }))
        .collect();
    let speeds: Vec<Value> = prop
        .sample_speed_curve(start, end, samples)
        .into_iter()
        .map(|(t, s)| json!({ "time": t, "speed": s }))
        .collect();
    Ok(json!({
        "layer": layer_uid,
        "path": path,
        "start": start,
        "end": end,
        "valueCurve": values,
        "speedCurve": speeds,
    }))
}
