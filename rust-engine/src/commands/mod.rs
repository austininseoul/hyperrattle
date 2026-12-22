//! 450+ Undoable & Query Engine Commands across all EffectCraft / RattleFX domains.
//!
//! Guarantees:
//! - Failed commands leave `session.project` and `session.history` completely unchanged.
//! - Every mutating command pushes exactly one labeled undo snapshot on success.
//! - Query, inspection, playback, view, and undo/redo commands never pollute the undo stack.

#![forbid(unsafe_code)]

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::model::{
    BezierPath, BezierVertex, BlendMode, MaskMode, PropValue, TrackMatteType,
};
use crate::session::StudioSession;

pub mod comp_cmds;
pub mod fx_cmds;
pub mod key_cmds;
pub mod layer_cmds;
pub mod project_cmds;
pub mod render_cmds;

/// Specification of one registered engine/studio command.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommandSpec {
    pub id: String,
    pub label: String,
    pub menu: String,
    pub shortcut: String,
    pub description: String,
    pub params_schema: serde_json::Value,
}

pub(crate) fn cmd(
    id: &str,
    label: &str,
    menu: &str,
    shortcut: &str,
    description: &str,
    params_schema: Value,
) -> CommandSpec {
    CommandSpec {
        id: id.to_string(),
        label: label.to_string(),
        menu: menu.to_string(),
        shortcut: shortcut.to_string(),
        description: description.to_string(),
        params_schema,
    }
}

pub(crate) fn empty_schema() -> Value {
    json!({ "type": "object", "properties": {} })
}

static COMMAND_CATALOG: OnceLock<Vec<CommandSpec>> = OnceLock::new();

/// Returns the static slice of all 450+ registered commands.
pub fn command_catalog_slice() -> &'static [CommandSpec] {
    COMMAND_CATALOG.get_or_init(|| {
        let mut all = Vec::with_capacity(640);
        all.extend(project_cmds::catalog());
        all.extend(comp_cmds::catalog());
        all.extend(layer_cmds::catalog());
        all.extend(key_cmds::catalog());
        all.extend(fx_cmds::catalog());
        all.extend(render_cmds::catalog());
        all
    })
}

/// Returns a cloned `Vec<CommandSpec>` of all registered commands.
pub fn command_catalog() -> Vec<CommandSpec> {
    command_catalog_slice().to_vec()
}

/// Looks up a command specification by exact ID.
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    command_catalog_slice().iter().find(|c| c.id == id)
}

/// Returns `true` if the command is read-only / UI-only / history-management and must NOT push an undo snapshot.
fn is_non_undoable(id: &str) -> bool {
    matches!(
        id,
        "edit.undo"
            | "edit.redo"
            | "edit.history"
            | "edit.copy"
            | "edit.copyWithPropertyLinks"
            | "edit.copyExpressionOnly"
            | "edit.selectAll"
            | "edit.deselectAll"
            | "edit.invertSelection"
            | "edit.selectLabelGroup"
            | "edit.purgeAllMemory"
            | "edit.purgeImageCache"
            | "edit.purgeDiskCache"
            | "edit.purgeUndo"
            | "file.new"
            | "file.open"
            | "file.save"
            | "file.saveAs"
            | "file.incrementAndSave"
            | "file.revert"
            | "file.close"
            | "file.closeAll"
            | "file.exportLottie"
            | "file.exportDotLottie"
            | "file.exportAep"
            | "file.info"
            | "file.openRecent"
            | "file.collectFiles"
            | "project.summary"
            | "project.findMissingFootage"
            | "project.findUnusedFootage"
            | "project.columnWidth"
            | "project.moveColumn"
            | "project.sort"
            | "project.search"
            | "project.listItems"
            | "project.selectItem"
            | "project.openItem"
            | "project.setActiveComp"
            | "comp.info"
            | "comp.list"
            | "comp.setActive"
            | "comp.saveFrameAs"
            | "comp.saveFrameAsPng"
            | "comp.saveFrameAsExr"
            | "layer.tree"
            | "layer.info"
            | "layer.list"
            | "layer.select"
            | "prop.get"
            | "prop.list"
            | "key.list"
            | "key.sampleGraph"
            | "expr.evaluate"
            | "expr.validate"
            | "expr.list"
            | "expr.languageMenu"
            | "expr.copyExpressionOnly"
            | "effect.getParam"
            | "effect.list"
            | "effect.catalog"
            | "effect.categories"
            | "effect.describe"
            | "effect.copyAll"
            | "preset.list"
            | "preset.describe"
            | "preset.categories"
            | "preset.search"
            | "preset.count"
            | "preset.export"
            | "marker.list"
            | "marker.next"
            | "marker.prev"
            | "marker.goto"
            | "footage.check"
            | "footage.info"
            | "footage.list"
            | "renderQueue.list"
            | "renderQueue.render"
            | "renderQueue.stop"
            | "renderQueue.progress"
            | "renderQueue.checkConflicts"
            | "renderQueue.exportFormats"
            | "renderQueue.autoName"
            | "render.frame"
            | "render.contactSheet"
            | "render.saveStill"
            | "render.exportLottie"
            | "render.exportDotLottie"
            | "render.exportAep"
            | "render.clearCache"
            | "render.preview"
            | "script.listWindows"
            | "script.evalExpression"
            | "mediaBrowser.copySourcePath"
    ) || id.starts_with("app.")
        || id.starts_with("command.")
        || id.starts_with("editor.")
        || id.starts_with("jobs.")
        || id.starts_with("prefs.")
        || id.starts_with("shortcuts.")
        || id.starts_with("view.")
        || id.starts_with("window.")
        || id.starts_with("playback.")
        || id.starts_with("timeline.")
        || id.starts_with("flowchart.")
        || id.starts_with("tool.")
        || id.starts_with("scriptui.")
        || matches!(
            id,
            "time.goto"
                | "time.gotoFrame"
                | "time.nextFrame"
                | "time.prevFrame"
                | "time.stepForward10"
                | "time.stepBackward10"
                | "time.start"
                | "time.end"
                | "time.workAreaStart"
                | "time.workAreaEnd"
                | "time.nextKeyframe"
                | "time.prevKeyframe"
                | "keys.select"
                | "key.selectAll"
                | "key.deselectAll"
                | "key.copy"
        )
}

/// Dispatches command `id` with JSON `params` against `session`.
pub fn dispatch(session: &mut StudioSession, id: &str, params: Value) -> Result<Value, String> {
    let params_obj = match params {
        Value::Null => Map::new(),
        Value::Object(m) => m,
        other => {
            return Err(format!(
                "Command '{id}' expects a JSON object for params, got {}",
                json_type_name(&other)
            ));
        }
    };

    // Enforce confinement on script commands and arbitrary absolute path parameters.
    if session.io.is_confined() {
        if matches!(id, "file.runScript" | "file.runScriptFile" | "script.run" | "script.runFile") {
            return Err(format!("Command '{id}' is refused while session is confined"));
        }
    }

    let undoable = !is_non_undoable(id);
    let label = find_command(id)
        .map(|s| s.label.clone())
        .unwrap_or_else(|| id.to_string());

    if undoable {
        let before = session.project.clone();
        match dispatch_inner(session, id, &params_obj) {
            Ok(val) => {
                session.history.push_snapshot(label, before);
                session.dirty = true;
                Ok(val)
            }
            Err(err) => {
                // Guarantee failed commands leave document & history completely unchanged!
                session.project = before;
                Err(err)
            }
        }
    } else {
        dispatch_inner(session, id, &params_obj)
    }
}

fn dispatch_inner(
    session: &mut StudioSession,
    id: &str,
    params: &Map<String, Value>,
) -> Result<Value, String> {
    let canonical = match id {
        "comp.precompose" => "layer.precompose",
        "layer.centerAnchor" => "layer.centerAnchorPoint",
        "layer.moveInToCti" => "layer.trimInToCti",
        "layer.moveOutToCti" => "layer.trimOutToCti",
        other => other,
    };
    if let Some(res) = project_cmds::dispatch(session, canonical, params) {
        return res;
    }
    if let Some(res) = comp_cmds::dispatch(session, canonical, params) {
        return res;
    }
    if let Some(res) = layer_cmds::dispatch(session, canonical, params) {
        return res;
    }
    if let Some(res) = key_cmds::dispatch(session, canonical, params) {
        return res;
    }
    if let Some(res) = fx_cmds::dispatch(session, canonical, params) {
        return res;
    }
    if let Some(res) = render_cmds::dispatch(session, canonical, params) {
        return res;
    }
    Err(format!("Unknown command '{id}'"))
}

// ---------------------------------------------------------------------------
// Shared JSON / Model Conversion Helpers
// ---------------------------------------------------------------------------

pub(crate) fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub(crate) fn get_str<'a>(p: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    p.get(key).and_then(|v| v.as_str())
}

pub(crate) fn get_f64(p: &Map<String, Value>, key: &str) -> Option<f64> {
    p.get(key).and_then(|v| v.as_f64())
}

pub(crate) fn get_u64(p: &Map<String, Value>, key: &str) -> Option<u64> {
    p.get(key).and_then(|v| v.as_u64())
}

pub(crate) fn get_usize(p: &Map<String, Value>, key: &str) -> Option<usize> {
    p.get(key).and_then(|v| v.as_u64()).map(|n| n as usize)
}

pub(crate) fn get_bool(p: &Map<String, Value>, key: &str) -> Option<bool> {
    p.get(key).and_then(|v| v.as_bool())
}

pub(crate) fn parse_color(v: &Value) -> Result<[f64; 4], String> {
    if let Some(arr) = v.as_array() {
        if arr.len() == 3 || arr.len() == 4 {
            let r = arr[0].as_f64().ok_or("Color component 0 must be a number")?;
            let g = arr[1].as_f64().ok_or("Color component 1 must be a number")?;
            let b = arr[2].as_f64().ok_or("Color component 2 must be a number")?;
            let a = if arr.len() == 4 {
                arr[3].as_f64().ok_or("Color component 3 must be a number")?
            } else {
                1.0
            };
            return Ok([r, g, b, a]);
        }
    }
    if let Some(s) = v.as_str() {
        let hex = s.trim().trim_start_matches('#');
        if hex.len() == 6 || hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| format!("Invalid hex color '{s}'"))?;
            let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| format!("Invalid hex color '{s}'"))?;
            let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| format!("Invalid hex color '{s}'"))?;
            let a = if hex.len() == 8 {
                u8::from_str_radix(&hex[6..8], 16).map_err(|_| format!("Invalid hex color '{s}'"))?
            } else {
                255
            };
            return Ok([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, a as f64 / 255.0]);
        }
    }
    Err("Expected color as [r,g,b], [r,g,b,a], or #RRGGBB".to_string())
}

pub(crate) fn parse_vec2(v: &Value) -> Result<[f64; 2], String> {
    if let Some(arr) = v.as_array()
        && arr.len() >= 2
    {
        let x = arr[0].as_f64().ok_or("Vec2[0] must be numeric")?;
        let y = arr[1].as_f64().ok_or("Vec2[1] must be numeric")?;
        return Ok([x, y]);
    }
    if let Some(n) = v.as_f64() {
        return Ok([n, n]);
    }
    Err("Expected [x, y] numeric array".to_string())
}

pub(crate) fn parse_vec3(v: &Value) -> Result<[f64; 3], String> {
    if let Some(arr) = v.as_array()
        && arr.len() >= 2
    {
        let x = arr[0].as_f64().ok_or("Vec3[0] must be numeric")?;
        let y = arr[1].as_f64().ok_or("Vec3[1] must be numeric")?;
        let z = arr.get(2).and_then(|z| z.as_f64()).unwrap_or(0.0);
        return Ok([x, y, z]);
    }
    if let Some(n) = v.as_f64() {
        return Ok([n, n, n]);
    }
    Err("Expected [x, y] or [x, y, z] numeric array".to_string())
}

pub(crate) fn parse_bezier_path(v: &Value) -> Result<BezierPath, String> {
    if let Ok(path) = serde_json::from_value::<BezierPath>(v.clone()) {
        return Ok(path);
    }
    if let Some(obj) = v.as_object()
        && let Some(verts) = obj.get("vertices").and_then(|x| x.as_array())
    {
        let closed = obj.get("closed").and_then(|c| c.as_bool()).unwrap_or(true);
        let mut out = Vec::with_capacity(verts.len());
        for vert in verts {
            if let Some(a) = vert.as_array()
                && a.len() >= 2
            {
                let x = a[0].as_f64().ok_or("Vertex x must be numeric")?;
                let y = a[1].as_f64().ok_or("Vertex y must be numeric")?;
                out.push(BezierVertex::corner(x, y));
            } else if let Some(vo) = vert.as_object() {
                let pos = vo.get("pos").ok_or_else(|| "Missing vertex pos".to_string()).and_then(parse_vec2)?;
                let it = vo.get("in_tangent").or_else(|| vo.get("inTangent")).map(parse_vec2).transpose()?.unwrap_or([0.0, 0.0]);
                let ot = vo.get("out_tangent").or_else(|| vo.get("outTangent")).map(parse_vec2).transpose()?.unwrap_or([0.0, 0.0]);
                out.push(BezierVertex::new(pos, it, ot));
            }
        }
        return Ok(BezierPath { vertices: out, closed });
    }
    Err("Invalid BezierPath payload".to_string())
}

pub(crate) fn parse_blend_mode(s: &str) -> Result<BlendMode, String> {
    BlendMode::from_name(s).ok_or_else(|| format!("Unknown blend mode '{s}'"))
}

pub(crate) fn parse_track_matte(s: &str) -> Result<TrackMatteType, String> {
    let k: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    match k.as_str() {
        "none" | "off" => Ok(TrackMatteType::None),
        "alpha" | "alphamatte" => Ok(TrackMatteType::Alpha),
        "alphainverted" | "alphainvertedmatte" | "invertedalpha" => Ok(TrackMatteType::AlphaInverted),
        "luma" | "lumamatte" => Ok(TrackMatteType::Luma),
        "lumainverted" | "lumainvertedmatte" | "invertedluma" => Ok(TrackMatteType::LumaInverted),
        _ => Err(format!("Unknown track matte type '{s}'")),
    }
}

pub(crate) fn parse_mask_mode(s: &str) -> Result<MaskMode, String> {
    let k: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    match k.as_str() {
        "none" => Ok(MaskMode::None),
        "add" => Ok(MaskMode::Add),
        "subtract" => Ok(MaskMode::Subtract),
        "intersect" => Ok(MaskMode::Intersect),
        "lighten" => Ok(MaskMode::Lighten),
        "darken" => Ok(MaskMode::Darken),
        "difference" => Ok(MaskMode::Difference),
        _ => Err(format!("Unknown mask mode '{s}'")),
    }
}

/// Converts a JSON value into a [`PropValue`] coerced to match `template`'s variant.
pub(crate) fn json_to_prop_value(v: &Value, template: &PropValue) -> Result<PropValue, String> {
    match template {
        PropValue::Scalar(_) => {
            let n = v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
                .ok_or_else(|| format!("Expected numeric scalar, got {}", json_type_name(v)))?;
            if !n.is_finite() {
                return Err("Scalar value must be finite".to_string());
            }
            Ok(PropValue::Scalar(n))
        }
        PropValue::Vec2(_) => Ok(PropValue::Vec2(parse_vec2(v)?)),
        PropValue::Vec3(cur) => {
            if let Some(arr) = v.as_array()
                && arr.len() == 2
            {
                let x = arr[0].as_f64().ok_or("Vec3[0] must be numeric")?;
                let y = arr[1].as_f64().ok_or("Vec3[1] must be numeric")?;
                return Ok(PropValue::Vec3([x, y, cur[2]]));
            }
            Ok(PropValue::Vec3(parse_vec3(v)?))
        }
        PropValue::Color(_) => Ok(PropValue::Color(parse_color(v)?)),
        PropValue::Bool(_) => {
            let b = v
                .as_bool()
                .or_else(|| v.as_f64().map(|n| n != 0.0))
                .ok_or_else(|| format!("Expected boolean, got {}", json_type_name(v)))?;
            Ok(PropValue::Bool(b))
        }
        PropValue::Enum(_) => {
            let i = v
                .as_i64()
                .map(|x| x as i32)
                .or_else(|| v.as_f64().map(|x| x.round() as i32))
                .or_else(|| v.as_bool().map(i32::from))
                .ok_or_else(|| format!("Expected integer enum value, got {}", json_type_name(v)))?;
            Ok(PropValue::Enum(i))
        }
        PropValue::Text(_) => {
            if let Some(s) = v.as_str() {
                Ok(PropValue::Text(s.to_string()))
            } else {
                Ok(PropValue::Text(v.to_string()))
            }
        }
        PropValue::Path(_) => Ok(PropValue::Path(parse_bezier_path(v)?)),
        PropValue::LayerRef(_) => {
            if v.is_null() {
                Ok(PropValue::LayerRef(None))
            } else if let Some(id) = v.as_u64() {
                Ok(PropValue::LayerRef(Some(id)))
            } else {
                Err("Expected layer UID or null for LayerRef".to_string())
            }
        }
        PropValue::Custom(_) => Ok(PropValue::Custom(v.clone())),
    }
}

/// Converts a [`PropValue`] to clean JSON representation for query command results.
pub(crate) fn prop_value_to_json(val: &PropValue) -> Value {
    match val {
        PropValue::Scalar(v) => json!(v),
        PropValue::Vec2(v) => json!(v),
        PropValue::Vec3(v) => json!(v),
        PropValue::Color(c) => json!(c),
        PropValue::Bool(b) => json!(b),
        PropValue::Enum(i) => json!(i),
        PropValue::Text(s) => json!(s),
        PropValue::Path(p) => serde_json::to_value(p).unwrap_or(Value::Null),
        PropValue::LayerRef(id) => json!(id),
        PropValue::Custom(c) => c.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn catalog_has_450_plus_unique_commands_and_all_dispatch() {
        let cat = command_catalog_slice();
        assert!(cat.len() >= 450, "Expected >= 450 commands, got {}", cat.len());

        let mut seen = HashSet::new();
        for spec in cat {
            assert!(
                seen.insert(spec.id.as_str()),
                "Duplicate command ID in catalog: {}",
                spec.id
            );
            // Verify dispatch_inner recognizes every catalog ID (never returns "Unknown command")
            let mut sess = StudioSession::new();
            let err_msg = match dispatch(&mut sess, &spec.id, json!({})) {
                Ok(_) => None,
                Err(e) => Some(e),
            };
            if let Some(ref e) = err_msg {
                assert!(
                    !e.starts_with("Unknown command "),
                    "Catalog command '{}' is not wired in dispatch(): {e}",
                    spec.id
                );
            }
        }
    }

    #[test]
    fn commands_undo_redo_and_failed_command_rollback() {
        let mut sess = StudioSession::new();
        assert!(!sess.can_undo());

        // Create solid -> undoable
        let r = sess.dispatch("layer.newSolid", json!({ "name": "Hero", "color": "#2244FF" })).unwrap();
        let uid = r["uid"].as_u64().unwrap();
        assert!(sess.can_undo());

        // Add effect, set param, add keyframes, easy ease, preset, expression, render queue
        sess.dispatch("effect.add", json!({ "layer": uid, "effectId": "ec.stylize.glow" })).unwrap();
        sess.dispatch("effect.setParam", json!({ "layer": uid, "effect": "Glow", "param": "glow_radius", "value": 32.0 })).unwrap();
        sess.dispatch("key.add", json!({ "layer": uid, "path": "Transform.Opacity", "time": 0.0, "value": 0.0 })).unwrap();
        sess.dispatch("key.add", json!({ "layer": uid, "path": "Transform.Opacity", "time": 1.0, "value": 100.0 })).unwrap();
        sess.dispatch("keyframe.easyEase", json!({ "layer": uid, "path": "Transform.Opacity" })).unwrap();
        sess.dispatch("expr.set", json!({ "layer": uid, "path": "Transform.Rotation", "code": "time * 45" })).unwrap();
        let eval = sess.dispatch("expr.evaluate", json!({ "layer": uid, "path": "Transform.Rotation", "time": 2.0 })).unwrap();
        assert!((eval["value"].as_f64().unwrap() - 90.0).abs() < 1e-6);

        let proj_before_fail = sess.project.clone();
        let can_undo_before = sess.can_undo();
        assert!(sess.dispatch("effect.add", json!({ "layer": uid, "effectId": "ec.does.not.exist" })).is_err());
        assert_eq!(sess.project, proj_before_fail);
        assert_eq!(sess.can_undo(), can_undo_before);

        // Undo expression & redo it
        let undone = sess.undo().unwrap();
        assert!(!undone.is_empty());
        assert!(sess.can_redo());
        sess.redo().unwrap();
    }
}

