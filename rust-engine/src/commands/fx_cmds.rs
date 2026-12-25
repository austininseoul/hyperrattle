//! Effects (308 HDR visual & audio), Animation Presets (84 built-in), and Expression commands
//! (`effect.*`, `preset.*`, `expr.*`).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::effects::{
    AnimationPreset, EffectSpec, builtin_presets, effect_catalog, effect_categories, find_effect,
    instantiate_effect,
};
use crate::expr::{evaluate_expression, expression_language_menu};
use crate::model::{EffectInstance, PropValue};
use crate::session::StudioSession;

use super::{
    CommandSpec, cmd, empty_schema, get_bool, get_f64, get_str, get_usize, json_to_prop_value,
    prop_value_to_json,
};

pub fn catalog() -> Vec<CommandSpec> {
    vec![
        // Effects (18)
        cmd("effect.add", "Add Effect", "Effect", "", "Add any of the 308 built-in effects to a layer by id or display name.", json!({"type":"object","properties":{"comp":{},"layer":{},"effectId":{"type":"string"},"effect":{"type":"string"},"name":{"type":"string"},"params":{"type":"object"}}})),
        cmd("effect.remove", "Remove Effect", "Effect", "", "Remove an effect instance from a layer.", json!({"type":"object","required":["effect"],"properties":{"comp":{},"layer":{},"effect":{}}})),
        cmd("effect.removeAll", "Remove All Effects", "Effect", "Ctrl+Shift+E", "Remove all effects from a layer.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("effect.duplicate", "Duplicate Effect", "Effect", "", "Duplicate an effect instance on a layer.", json!({"type":"object","required":["effect"],"properties":{"comp":{},"layer":{},"effect":{}}})),
        cmd("effect.reorder", "Reorder Effect", "Effect", "", "Move an effect to a new 0-based index in the layer effect stack.", json!({"type":"object","required":["effect","index"],"properties":{"comp":{},"layer":{},"effect":{},"index":{"type":"integer"}}})),
        cmd("effect.rename", "Rename Effect", "Effect", "", "Rename an effect instance.", json!({"type":"object","required":["effect","name"],"properties":{"comp":{},"layer":{},"effect":{},"name":{"type":"string"}}})),
        cmd("effect.toggle", "Toggle Effect Active", "Effect", "", "Enable or disable an effect instance.", json!({"type":"object","required":["effect"],"properties":{"comp":{},"layer":{},"effect":{},"enabled":{"type":"boolean"}}})),
        cmd("effect.setParam", "Set Effect Parameter", "Effect", "", "Set an effect parameter value (optionally keyframed at time).", json!({"type":"object","required":["effect","param","value"],"properties":{"comp":{},"layer":{},"effect":{},"param":{"type":"string"},"value":{},"time":{"type":"number"},"keyframe":{"type":"boolean"}}})),
        cmd("effect.getParam", "Get Effect Parameter", "Effect", "", "Read an effect parameter value at time.", json!({"type":"object","required":["effect","param"],"properties":{"comp":{},"layer":{},"effect":{},"param":{"type":"string"},"time":{"type":"number"}}})),
        cmd("effect.reset", "Reset Effect", "Effect", "", "Reset all parameters of an effect instance to their defaults.", json!({"type":"object","required":["effect"],"properties":{"comp":{},"layer":{},"effect":{}}})),
        cmd("effect.resetParam", "Reset Effect Parameter", "Effect", "", "Reset a single parameter of an effect instance to its default.", json!({"type":"object","required":["effect","param"],"properties":{"comp":{},"layer":{},"effect":{},"param":{"type":"string"}}})),
        cmd("effect.list", "List Layer Effects", "Effect", "", "List all effects on a layer with evaluated parameter values.", json!({"type":"object","properties":{"comp":{},"layer":{},"time":{"type":"number"}}})),
        cmd("effect.catalog", "Effect Catalog", "Effect", "", "Browse or search all 308 built-in effects.", json!({"type":"object","properties":{"category":{"type":"string"},"query":{"type":"string"},"audioOnly":{"type":"boolean"},"limit":{"type":"integer"}}})),
        cmd("effect.categories", "Effect Categories", "Effect", "", "List all 21 effect categories and their counts.", empty_schema()),
        cmd("effect.describe", "Describe Effect", "Effect", "", "Inspect full parameter schema and metadata for a built-in effect.", json!({"type":"object","required":["effect"],"properties":{"effect":{"type":"string"}}})),
        cmd("effect.copyAll", "Copy All Effects", "Effect", "", "Serialize all effects on a layer to clipboard JSON.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("effect.pasteAll", "Paste Effects", "Effect", "", "Paste serialized effects from clipboard or 'effects' array onto a layer.", json!({"type":"object","properties":{"comp":{},"layer":{},"effects":{"type":"array"}}})),
        cmd("effect.setLabel", "Set Effect Label", "Effect", "", "Set label color index on an effect instance.", json!({"type":"object","required":["effect","label"],"properties":{"comp":{},"layer":{},"effect":{},"label":{"type":"integer"}}})),

        // Animation Presets (8)
        cmd("preset.apply", "Apply Animation Preset", "Animation", "", "Apply any of the 84 built-in animation presets to a layer at CTI.", json!({"type":"object","required":["preset"],"properties":{"comp":{},"layer":{},"preset":{"type":"string"},"time":{"type":"number"}}})),
        cmd("preset.list", "List Animation Presets", "Animation", "", "List built-in animation presets with optional category/query filter.", json!({"type":"object","properties":{"category":{"type":"string"},"query":{"type":"string"}}})),
        cmd("preset.describe", "Describe Animation Preset", "Animation", "", "Return full details of a built-in animation preset.", json!({"type":"object","required":["preset"],"properties":{"preset":{"type":"string"}}})),
        cmd("preset.categories", "Preset Categories", "Animation", "", "List animation preset categories and counts.", empty_schema()),
        cmd("preset.search", "Search Animation Presets", "Animation", "", "Search animation presets by name, category, or description.", json!({"type":"object","required":["query"],"properties":{"query":{"type":"string"}}})),
        cmd("preset.count", "Preset Count", "Animation", "", "Return the number of built-in animation presets.", empty_schema()),
        cmd("preset.export", "Save Animation Preset (.ecpreset)", "Animation", "", "Export a layer's effects/expressions/keyframes as an .ecpreset JSON file or object.", json!({"type":"object","properties":{"comp":{},"layer":{},"name":{"type":"string"},"category":{"type":"string"},"path":{"type":"string"}}})),
        cmd("preset.import", "Import Animation Preset (.ecpreset)", "Animation", "", "Load an .ecpreset file or JSON object and apply it to a layer.", json!({"type":"object","properties":{"comp":{},"layer":{},"path":{"type":"string"},"presetJson":{"type":"object"},"time":{"type":"number"}}})),

        // Expressions (11)
        cmd("expr.set", "Add/Set Expression", "Animation", "Alt+Shift+=", "Attach and enable a JavaScript expression on a property.", json!({"type":"object","required":["path","code"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"code":{"type":"string"},"expression":{"type":"string"}}})),
        cmd("expr.remove", "Remove Expression", "Animation", "", "Remove the expression from a property.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("expr.toggle", "Toggle Expression Enabled", "Animation", "", "Enable or disable a property's expression.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"enabled":{"type":"boolean"}}})),
        cmd("expr.evaluate", "Evaluate Expression", "Animation", "", "Evaluate a property's expression (or inline code) at time without mutating the project.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"code":{"type":"string"},"time":{"type":"number"}}})),
        cmd("expr.validate", "Validate Expression", "Animation", "", "Parse and test-evaluate an expression, returning syntax/runtime diagnostics.", json!({"type":"object","required":["code"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"code":{"type":"string"},"time":{"type":"number"}}})),
        cmd("expr.bake", "Bake Expression to Keyframes", "Animation", "", "Sample a property's expression into keyframes and disable the expression.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"start":{"type":"number"},"end":{"type":"number"}}})),
        cmd("expr.languageMenu", "Expression Language Menu", "Animation", "", "Return the categorized AE-compatible Expression Language Menu reference.", empty_schema()),
        cmd("expr.copyExpressionOnly", "Copy Expression Only", "Animation", "", "Copy a property's expression to the session clipboard.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("expr.pasteExpression", "Paste Expression", "Animation", "", "Paste clipboard expression onto a target property.", json!({"type":"object","required":["path"],"properties":{"comp":{},"layer":{},"path":{"type":"string"}}})),
        cmd("expr.pickWhip", "Expression Pick Whip Link", "Animation", "", "Link target property to a source layer/property via an AE expression.", json!({"type":"object","required":["path","sourceLayer","sourcePath"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"sourceLayer":{},"sourcePath":{"type":"string"}}})),
        cmd("expr.list", "List Active Expressions", "Animation", "", "List all properties with expressions in the active comp or a specific layer.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
    ]
}

pub fn dispatch(
    session: &mut StudioSession,
    id: &str,
    p: &Map<String, Value>,
) -> Option<Result<Value, String>> {
    let res = match id {
        "effect.add" => cmd_effect_add(session, p),
        "effect.remove" => cmd_effect_remove(session, p),
        "effect.removeAll" => cmd_effect_remove_all(session, p),
        "effect.duplicate" => cmd_effect_duplicate(session, p),
        "effect.reorder" => cmd_effect_reorder(session, p),
        "effect.rename" => cmd_effect_rename(session, p),
        "effect.toggle" => cmd_effect_toggle(session, p),
        "effect.setParam" => cmd_effect_set_param(session, p),
        "effect.getParam" => cmd_effect_get_param(session, p),
        "effect.reset" => cmd_effect_reset(session, p),
        "effect.resetParam" => cmd_effect_reset_param(session, p),
        "effect.list" => cmd_effect_list(session, p),
        "effect.catalog" => cmd_effect_catalog(p),
        "effect.categories" => cmd_effect_categories(),
        "effect.describe" => cmd_effect_describe(p),
        "effect.copyAll" => cmd_effect_copy_all(session, p),
        "effect.pasteAll" => cmd_effect_paste_all(session, p),
        "effect.setLabel" => cmd_effect_set_label(session, p),

        "preset.apply" => cmd_preset_apply(session, p),
        "preset.list" => cmd_preset_list(p),
        "preset.describe" => cmd_preset_describe(p),
        "preset.categories" => cmd_preset_categories(),
        "preset.search" => cmd_preset_search(p),
        "preset.count" => Ok(json!({ "count": builtin_presets().len() })),
        "preset.export" => cmd_preset_export(session, p),
        "preset.import" => cmd_preset_import(session, p),

        "expr.set" => cmd_expr_set(session, p),
        "expr.remove" => cmd_expr_remove(session, p),
        "expr.toggle" => cmd_expr_toggle(session, p),
        "expr.evaluate" => cmd_expr_evaluate(session, p),
        "expr.validate" => cmd_expr_validate(session, p),
        "expr.bake" => cmd_expr_bake(session, p),
        "expr.languageMenu" => cmd_expr_language_menu(),
        "expr.copyExpressionOnly" => cmd_expr_copy(session, p),
        "expr.pasteExpression" => cmd_expr_paste(session, p),
        "expr.pickWhip" => cmd_expr_pick_whip(session, p),
        "expr.list" => cmd_expr_list(session, p),
        _ => return None,
    };
    Some(res)
}

fn resolve_effect_index(effects: &[EffectInstance], eff_ref: Option<&Value>) -> Result<usize, String> {
    let Some(r) = eff_ref else {
        return Err("Missing 'effect' reference (uid, index, or name)".to_string());
    };
    if let Some(n) = r.as_u64() {
        if let Some(idx) = effects.iter().position(|e| e.uid == n) {
            return Ok(idx);
        }
        if (n as usize) < effects.len() {
            return Ok(n as usize);
        }
        if n >= 1 && (n as usize) <= effects.len() {
            return Ok(n as usize - 1);
        }
        return Err(format!("Effect {n} not found"));
    }
    if let Some(s) = r.as_str() {
        if let Some(idx) = effects.iter().position(|e| e.name.eq_ignore_ascii_case(s) || e.effect_id.eq_ignore_ascii_case(s)) {
            return Ok(idx);
        }
        if let Ok(n) = s.parse::<u64>()
            && let Some(idx) = effects.iter().position(|e| e.uid == n)
        {
            return Ok(idx);
        }
        return Err(format!("Effect '{s}' not found on layer"));
    }
    Err("Invalid 'effect' reference".to_string())
}

fn effect_spec_to_json(s: &EffectSpec) -> Value {
    json!({
        "id": s.id,
        "name": s.name,
        "category": s.category,
        "supportsGpu": s.gpu_accelerated,
        "gpuAccelerated": s.gpu_accelerated,
        "aeSupportsGpu": s.ae_supports_gpu,
        "supports32bpc": s.supports_32bpc,
        "isAudio": s.is_audio,
        "params": s.params.iter().map(|p| json!({
            "id": p.id,
            "name": p.name,
            "kind": format!("{:?}", p.kind),
            "default": prop_value_to_json(&p.default),
            "min": p.min,
            "max": p.max,
            "unit": p.unit,
            "options": p.options,
            "legacyNames": p.legacy_names,
        })).collect::<Vec<_>>(),
    })
}

fn effect_instance_to_json(eff: &EffectInstance, time: f64) -> Value {
    let params: Vec<Value> = eff
        .params
        .iter()
        .map(|pr| {
            json!({
                "uid": pr.uid,
                "id": pr.match_name,
                "name": pr.name,
                "value": prop_value_to_json(&pr.eval_at(time)),
                "animated": pr.is_animated(),
                "keyframeCount": pr.keyframes.len(),
                "expression": pr.expression,
            })
        })
        .collect();
    json!({
        "uid": eff.uid,
        "effectId": eff.effect_id,
        "name": eff.name,
        "enabled": eff.enabled,
        "label": eff.label,
        "params": params,
    })
}

fn cmd_effect_add(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let query = get_str(p, "effectId")
        .or_else(|| get_str(p, "effect"))
        .or_else(|| get_str(p, "id"))
        .or_else(|| get_str(p, "name"))
        .ok_or("effect.add requires 'effectId' or 'effect'")?;

    let eff_uid = session.project.alloc_uid();
    let mut next_p = session.project.next_uid;
    let mut inst = instantiate_effect(eff_uid, &mut next_p, query)
        .ok_or_else(|| format!("Unknown built-in effect '{query}'"))?;
    session.project.next_uid = next_p;

    if let Some(custom_name) = get_str(p, "customName") {
        inst.name = custom_name.to_string();
    }
    if let Some(param_map) = p.get("params").and_then(|v| v.as_object()) {
        for (k, v) in param_map {
            if let Some(prop) = inst.param_by_name_mut(k) {
                prop.value = json_to_prop_value(v, &prop.value)?;
            }
        }
    }

    let out = effect_instance_to_json(&inst, session.current_time);
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    layer.effects.push(inst);
    Ok(json!({ "layer": layer_uid, "effect": out, "effectCount": layer.effects.len() }))
}

fn cmd_effect_remove(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let removed = layer.effects.remove(idx);
    Ok(json!({ "layer": layer_uid, "removedUid": removed.uid, "name": removed.name, "remaining": layer.effects.len() }))
}

fn cmd_effect_remove_all(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let count = layer.effects.len();
    layer.effects.clear();
    Ok(json!({ "layer": layer_uid, "removed": count }))
}

fn cmd_effect_duplicate(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let new_uid = session.project.alloc_uid();
    let mut next_p = session.project.next_uid;
    let cur_time = session.current_time;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let mut dup = layer.effects[idx].clone();
    dup.uid = new_uid;
    dup.name = format!("{} 2", dup.name);
    for pr in &mut dup.params {
        pr.uid = next_p;
        next_p += 1;
    }
    let out = effect_instance_to_json(&dup, cur_time);
    layer.effects.insert(idx + 1, dup);
    session.project.next_uid = next_p;
    Ok(json!({ "layer": layer_uid, "effect": out }))
}

fn cmd_effect_reorder(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let target_idx = get_usize(p, "index").ok_or("effect.reorder requires 'index'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let eff = layer.effects.remove(idx);
    let clamped = target_idx.min(layer.effects.len());
    let uid = eff.uid;
    layer.effects.insert(clamped, eff);
    Ok(json!({ "layer": layer_uid, "uid": uid, "index": clamped }))
}

fn cmd_effect_rename(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let new_name = get_str(p, "name").ok_or("effect.rename requires 'name'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    layer.effects[idx].name = new_name.to_string();
    Ok(json!({ "layer": layer_uid, "uid": layer.effects[idx].uid, "name": new_name }))
}

fn cmd_effect_toggle(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let explicit = get_bool(p, "enabled");
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let eff = &mut layer.effects[idx];
    eff.enabled = explicit.unwrap_or(!eff.enabled);
    Ok(json!({ "layer": layer_uid, "uid": eff.uid, "enabled": eff.enabled }))
}

fn cmd_effect_set_param(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let param_name = get_str(p, "param").ok_or("effect.setParam requires 'param'")?;
    let val_json = p.get("value").ok_or("effect.setParam requires 'value'")?;
    let explicit_time = get_f64(p, "time");
    let force_key = get_bool(p, "keyframe").unwrap_or(false);
    let cur_time = session.current_time;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let eff = &mut layer.effects[idx];
    let eff_uid = eff.uid;
    let eff_name = eff.name.clone();
    let prop = eff
        .param_by_name_mut(param_name)
        .ok_or_else(|| format!("Parameter '{param_name}' not found on effect '{eff_name}'"))?;
    let coerced = json_to_prop_value(val_json, &prop.value)?;

    let key_idx = if force_key || explicit_time.is_some() || prop.is_animated() {
        Some(prop.add_keyframe(explicit_time.unwrap_or(cur_time), coerced.clone()))
    } else {
        prop.value = coerced.clone();
        None
    };

    Ok(json!({
        "layer": layer_uid,
        "effectUid": eff_uid,
        "param": prop.name,
        "value": prop_value_to_json(&coerced),
        "keyframeIndex": key_idx,
    }))
}

fn cmd_effect_get_param(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let param_name = get_str(p, "param").ok_or("effect.getParam requires 'param'")?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);

    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let eff = &layer.effects[idx];
    let prop = eff
        .param_by_name(param_name)
        .ok_or_else(|| format!("Parameter '{param_name}' not found on effect '{}'", eff.name))?;
    Ok(json!({
        "layer": layer_uid,
        "effectUid": eff.uid,
        "param": prop.name,
        "value": prop_value_to_json(&prop.eval_at(time)),
        "animated": prop.is_animated(),
    }))
}

fn cmd_effect_reset(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let eff = &mut layer.effects[idx];
    let spec = find_effect(&eff.effect_id).ok_or("Effect spec not found")?;
    for pspec in &spec.params {
        if let Some(prop) = eff.param_by_name_mut(&pspec.id) {
            prop.value = pspec.default.clone();
            prop.keyframes.clear();
            prop.expression = None;
            prop.expression_enabled = false;
        }
    }
    Ok(json!({ "layer": layer_uid, "uid": eff.uid, "reset": true }))
}

fn cmd_effect_reset_param(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let param_name = get_str(p, "param").ok_or("effect.resetParam requires 'param'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    let eff = &mut layer.effects[idx];
    let spec = find_effect(&eff.effect_id).ok_or("Effect spec not found")?;
    let prop = eff
        .param_by_name_mut(param_name)
        .ok_or_else(|| format!("Parameter '{param_name}' not found"))?;
    let pspec = spec
        .params
        .iter()
        .find(|s| s.id == prop.match_name || s.name.eq_ignore_ascii_case(&prop.name))
        .ok_or("Parameter spec not found")?;
    prop.value = pspec.default.clone();
    prop.keyframes.clear();
    prop.expression = None;
    prop.expression_enabled = false;
    Ok(json!({ "layer": layer_uid, "param": prop.name, "value": prop_value_to_json(&prop.value) }))
}

fn cmd_effect_list(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let list: Vec<Value> = layer.effects.iter().map(|e| effect_instance_to_json(e, time)).collect();
    Ok(json!({ "layer": layer_uid, "count": list.len(), "effects": list }))
}

fn cmd_effect_catalog(p: &Map<String, Value>) -> Result<Value, String> {
    let cat_filter = get_str(p, "category").map(|s| s.to_ascii_lowercase());
    let query = get_str(p, "query").map(|s| s.to_ascii_lowercase());
    let audio_only = get_bool(p, "audioOnly").unwrap_or(false);
    let limit = get_usize(p, "limit").unwrap_or(500);

    let mut items = Vec::new();
    for spec in effect_catalog() {
        if audio_only && !spec.is_audio {
            continue;
        }
        if let Some(ref cf) = cat_filter
            && !spec.category.to_ascii_lowercase().contains(cf)
        {
            continue;
        }
        if let Some(ref q) = query
            && !spec.id.to_ascii_lowercase().contains(q)
            && !spec.name.to_ascii_lowercase().contains(q)
            && !spec.category.to_ascii_lowercase().contains(q)
        {
            continue;
        }
        items.push(json!({
            "id": spec.id,
            "name": spec.name,
            "category": spec.category,
            "isAudio": spec.is_audio,
            "supportsGpu": spec.gpu_accelerated,
            "gpuAccelerated": spec.gpu_accelerated,
            "aeSupportsGpu": spec.ae_supports_gpu,
            "supports32bpc": spec.supports_32bpc,
            "paramCount": spec.params.len(),
        }));
        if items.len() >= limit {
            break;
        }
    }
    Ok(json!({ "total": effect_catalog().len(), "count": items.len(), "effects": items }))
}

fn cmd_effect_categories() -> Result<Value, String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for spec in effect_catalog() {
        *counts.entry(spec.category.clone()).or_insert(0) += 1;
    }
    let cats: Vec<Value> = effect_categories()
        .into_iter()
        .map(|c| json!({ "category": c, "count": counts.get(c).copied().unwrap_or(0) }))
        .collect();
    Ok(json!({ "count": cats.len(), "categories": cats }))
}

fn cmd_effect_describe(p: &Map<String, Value>) -> Result<Value, String> {
    let q = get_str(p, "effect")
        .or_else(|| get_str(p, "id"))
        .ok_or("effect.describe requires 'effect'")?;
    let spec = find_effect(q).ok_or_else(|| format!("Unknown effect '{q}'"))?;
    Ok(effect_spec_to_json(spec))
}

fn cmd_effect_copy_all(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let json_str = serde_json::to_string(&layer.effects).map_err(|e| format!("Serialize effects error: {e}"))?;
    let count = layer.effects.len();
    session.clipboard_text = Some(json_str);
    Ok(json!({ "layer": layer_uid, "copied": count }))
}

fn cmd_effect_paste_all(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let mut effects: Vec<EffectInstance> = if let Some(arr) = p.get("effects") {
        serde_json::from_value(arr.clone()).map_err(|e| format!("Invalid effects array: {e}"))?
    } else {
        let raw = session.clipboard_text.as_deref().ok_or("Clipboard is empty")?;
        serde_json::from_str(raw).map_err(|_| "Clipboard does not contain effects".to_string())?
    };

    let mut next_uid = session.project.next_uid;
    for eff in &mut effects {
        eff.uid = next_uid;
        next_uid += 1;
        for pr in &mut eff.params {
            pr.uid = next_uid;
            next_uid += 1;
        }
    }
    session.project.next_uid = next_uid;
    let added = effects.len();
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    layer.effects.extend(effects);
    Ok(json!({ "layer": layer_uid, "pasted": added, "effectCount": layer.effects.len() }))
}

fn cmd_effect_set_label(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let label = p.get("label").and_then(|v| v.as_u64()).ok_or("effect.setLabel requires 'label'")? as u8;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let idx = resolve_effect_index(&layer.effects, p.get("effect"))?;
    layer.effects[idx].label = label.min(16);
    Ok(json!({ "layer": layer_uid, "uid": layer.effects[idx].uid, "label": layer.effects[idx].label }))
}

// ---------------------------------------------------------------------------
// Animation Presets
// ---------------------------------------------------------------------------

fn find_preset(query: &str) -> Option<AnimationPreset> {
    let q = query.trim();
    let all = builtin_presets();
    all.iter()
        .find(|pr| pr.id.eq_ignore_ascii_case(q) || pr.name.eq_ignore_ascii_case(q))
        .cloned()
}

fn apply_preset_to_layer(
    session: &mut StudioSession,
    comp_id: u64,
    layer_uid: u64,
    preset: &AnimationPreset,
    base_time: f64,
) -> Result<Value, String> {
    // 1. Instantiate all effects first (needs project.next_uid)
    let mut new_effects = Vec::with_capacity(preset.effects.len());
    for (eff_id, overrides) in &preset.effects {
        let uid = session.project.alloc_uid();
        let mut next_p = session.project.next_uid;
        if let Some(mut inst) = instantiate_effect(uid, &mut next_p, eff_id) {
            session.project.next_uid = next_p;
            for (k, v) in overrides {
                if let Some(pr) = inst.param_by_name_mut(k) {
                    pr.value = v.clone();
                }
            }
            new_effects.push(inst);
        }
    }

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let added_effects = new_effects.len();
    layer.effects.extend(new_effects);

    // 2. Attach expressions
    let mut added_exprs = 0usize;
    for (path, code) in &preset.expressions {
        if let Some(prop) = layer.property_by_path_mut(path) {
            prop.expression = Some(code.clone());
            prop.expression_enabled = true;
            added_exprs += 1;
        }
    }

    // 3. Apply keyframes offset by base_time (relative position offset handled cleanly)
    let mut added_keys = 0usize;
    for (path, kfs) in &preset.keyframes {
        if let Some(prop) = layer.property_by_path_mut(path) {
            let base_pos = if path.eq_ignore_ascii_case("Transform.Position") {
                prop.eval_at(base_time).as_vec3()
            } else {
                None
            };
            for (dt, val) in kfs {
                let effective_val = match (&prop.value, val, base_pos) {
                    (PropValue::Vec3(_), PropValue::Vec2([dx, dy]), Some([bx, by, bz])) => {
                        PropValue::Vec3([bx + dx, by + dy, bz])
                    }
                    (PropValue::Vec3(cur), PropValue::Vec2([x, y]), None) => PropValue::Vec3([*x, *y, cur[2]]),
                    _ => val.clone(),
                };
                let idx = prop.add_keyframe(base_time + *dt, effective_val);
                prop.easy_ease(idx);
                added_keys += 1;
            }
        }
    }

    Ok(json!({
        "layer": layer_uid,
        "presetId": preset.id,
        "presetName": preset.name,
        "effectsAdded": added_effects,
        "expressionsAdded": added_exprs,
        "keyframesAdded": added_keys,
    }))
}

fn cmd_preset_apply(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let q = get_str(p, "preset")
        .or_else(|| get_str(p, "id"))
        .or_else(|| get_str(p, "name"))
        .ok_or("preset.apply requires 'preset'")?;
    let preset = find_preset(q).ok_or_else(|| format!("Unknown animation preset '{q}'"))?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    apply_preset_to_layer(session, comp_id, layer_uid, &preset, time)
}

fn cmd_preset_list(p: &Map<String, Value>) -> Result<Value, String> {
    let cat = get_str(p, "category").map(|s| s.to_ascii_lowercase());
    let q = get_str(p, "query").map(|s| s.to_ascii_lowercase());
    let all = builtin_presets();
    let list: Vec<Value> = all
        .iter()
        .filter(|pr| {
            if let Some(ref c) = cat
                && !pr.category.to_ascii_lowercase().contains(c)
            {
                return false;
            }
            if let Some(ref qq) = q
                && !pr.id.to_ascii_lowercase().contains(qq)
                && !pr.name.to_ascii_lowercase().contains(qq)
                && !pr.description.to_ascii_lowercase().contains(qq)
            {
                return false;
            }
            true
        })
        .map(|pr| {
            json!({
                "id": pr.id,
                "name": pr.name,
                "category": pr.category,
                "description": pr.description,
                "effectCount": pr.effects.len(),
                "expressionCount": pr.expressions.len(),
                "keyframeTracks": pr.keyframes.len(),
            })
        })
        .collect();
    Ok(json!({ "total": all.len(), "count": list.len(), "presets": list }))
}

fn cmd_preset_describe(p: &Map<String, Value>) -> Result<Value, String> {
    let q = get_str(p, "preset").or_else(|| get_str(p, "id")).ok_or("preset.describe requires 'preset'")?;
    let pr = find_preset(q).ok_or_else(|| format!("Unknown animation preset '{q}'"))?;
    serde_json::to_value(&pr).map_err(|e| format!("Serialize preset error: {e}"))
}

fn cmd_preset_categories() -> Result<Value, String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for pr in builtin_presets() {
        *counts.entry(pr.category).or_insert(0) += 1;
    }
    let cats: Vec<Value> = counts.into_iter().map(|(c, n)| json!({ "category": c, "count": n })).collect();
    Ok(json!({ "count": cats.len(), "categories": cats }))
}

fn cmd_preset_search(p: &Map<String, Value>) -> Result<Value, String> {
    let mut mapped = Map::new();
    if let Some(q) = p.get("query") {
        mapped.insert("query".to_string(), q.clone());
    }
    cmd_preset_list(&mapped)
}

fn cmd_preset_export(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;

    let name = get_str(p, "name").unwrap_or(&layer.name).to_string();
    let category = get_str(p, "category").unwrap_or("User Presets").to_string();
    let effects: Vec<(String, std::collections::HashMap<String, PropValue>)> = layer
        .effects
        .iter()
        .map(|e| {
            let map = e.params.iter().map(|pr| (pr.match_name.clone(), pr.value.clone())).collect();
            (e.effect_id.clone(), map)
        })
        .collect();

    let mut expressions = Vec::new();
    let mut keyframes = Vec::new();
    for path in ["Transform.Anchor Point", "Transform.Position", "Transform.Scale", "Transform.Rotation", "Transform.Opacity"] {
        if let Some(prop) = layer.property_by_path(path) {
            if let Some(ref ex) = prop.expression {
                expressions.push((path.to_string(), ex.clone()));
            }
            if !prop.keyframes.is_empty() {
                let t0 = prop.keyframes[0].time;
                keyframes.push((path.to_string(), prop.keyframes.iter().map(|k| (k.time - t0, k.value.clone())).collect()));
            }
        }
    }

    let preset = AnimationPreset {
        id: format!("preset.user.{}", name.to_ascii_lowercase().replace(' ', "_")),
        name,
        category,
        description: format!("Exported from layer '{}'", layer.name),
        effects,
        expressions,
        keyframes,
    };
    let json_text = serde_json::to_string_pretty(&preset).map_err(|e| format!("Serialize preset error: {e}"))?;
    if let Some(path_str) = get_str(p, "path") {
        let written = session.io.write_string(path_str, &json_text)?;
        return Ok(json!({ "saved": written.display().to_string(), "preset": preset }));
    }
    Ok(json!({ "preset": preset }))
}

fn cmd_preset_import(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let preset: AnimationPreset = if let Some(obj) = p.get("presetJson") {
        serde_json::from_value(obj.clone()).map_err(|e| format!("Invalid presetJson: {e}"))?
    } else if let Some(path_str) = get_str(p, "path") {
        let raw = session.io.read_to_string(path_str)?;
        serde_json::from_str(&raw).map_err(|e| format!("Invalid .ecpreset file: {e}"))?
    } else {
        return Err("preset.import requires 'path' or 'presetJson'".to_string());
    };
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    apply_preset_to_layer(session, comp_id, layer_uid, &preset, time)
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

fn cmd_expr_set(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").ok_or("expr.set requires 'path'")?;
    let code = get_str(p, "code")
        .or_else(|| get_str(p, "expression"))
        .ok_or("expr.set requires 'code' or 'expression'")?;

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path_mut(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression = Some(code.to_string());
    prop.expression_enabled = true;

    // Immediately compute preview at current_time
    let comp_r = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer_r = comp_r.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop_r = layer_r.property_by_path(path).ok_or("Property not found")?;
    let eval_res = evaluate_expression(code, &session.project, comp_r, layer_r, prop_r, session.current_time);
    match eval_res {
        Ok(v) => Ok(json!({ "layer": layer_uid, "path": path, "enabled": true, "evaluated": prop_value_to_json(&v) })),
        Err(e) => Ok(json!({ "layer": layer_uid, "path": path, "enabled": true, "warning": e.to_string() })),
    }
}

fn cmd_expr_remove(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").ok_or("expr.remove requires 'path'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer.property_by_path_mut(path).ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression = None;
    prop.expression_enabled = false;
    Ok(json!({ "layer": layer_uid, "path": path, "removed": true }))
}

fn cmd_expr_toggle(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").ok_or("expr.toggle requires 'path'")?;
    let explicit = get_bool(p, "enabled");
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer.property_by_path_mut(path).ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression_enabled = explicit.unwrap_or(!prop.expression_enabled);
    Ok(json!({ "layer": layer_uid, "path": path, "enabled": prop.expression_enabled }))
}

fn cmd_expr_evaluate(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").unwrap_or("Transform.Opacity");
    let time = get_f64(p, "time").unwrap_or(session.current_time);

    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer
        .property_by_path(path)
        .ok_or_else(|| format!("Property '{path}' not found"))?;
    let code = get_str(p, "code")
        .or_else(|| get_str(p, "expression"))
        .or(prop.expression.as_deref())
        .ok_or("No expression provided or attached to property")?;
    let val = evaluate_expression(code, &session.project, comp, layer, prop, time)
        .map_err(|e| e.to_string())?;
    Ok(json!({ "layer": layer_uid, "path": path, "time": time, "value": prop_value_to_json(&val) }))
}

fn cmd_expr_validate(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let code = get_str(p, "code").ok_or("expr.validate requires 'code'")?;
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let path = get_str(p, "path").unwrap_or("Transform.Opacity");
    if let Ok(layer_uid) = session.resolve_layer_uid(comp_id, p.get("layer"))
        && let Some(layer) = comp.layer_by_id(layer_uid)
        && let Some(prop) = layer.property_by_path(path)
    {
        return match evaluate_expression(code, &session.project, comp, layer, prop, time) {
            Ok(v) => Ok(json!({ "valid": true, "preview": prop_value_to_json(&v) })),
            Err(e) => Ok(json!({ "valid": false, "error": e.to_string() })),
        };
    }
    match crate::expr::parser::parse_program(code) {
        Ok(_) => Ok(json!({ "valid": true })),
        Err(e) => Ok(json!({ "valid": false, "line": e.span.line, "col": e.span.col, "error": e.message })),
    }
}

fn cmd_expr_bake(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    super::key_cmds::dispatch(session, "key.bakeExpression", p)
        .unwrap_or_else(|| Err("key.bakeExpression unavailable".to_string()))
}

fn cmd_expr_language_menu() -> Result<Value, String> {
    let categories: Vec<Value> = expression_language_menu()
        .into_iter()
        .map(|(cat, items)| json!({ "category": cat, "items": items }))
        .collect();
    Ok(json!({ "categories": categories }))
}

fn cmd_expr_copy(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").ok_or("expr.copyExpressionOnly requires 'path'")?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer.property_by_path(path).ok_or_else(|| format!("Property '{path}' not found"))?;
    let code = prop.expression.clone().ok_or("Property has no expression")?;
    session.clipboard_expression = Some(code.clone());
    Ok(json!({ "copied": true, "expression": code }))
}

fn cmd_expr_paste(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let code = session
        .clipboard_expression
        .clone()
        .ok_or("No expression in clipboard")?;
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").ok_or("expr.pasteExpression requires 'path'")?;
    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(layer_uid).ok_or("Layer not found")?;
    let prop = layer.property_by_path_mut(path).ok_or_else(|| format!("Property '{path}' not found"))?;
    prop.expression = Some(code.clone());
    prop.expression_enabled = true;
    Ok(json!({ "layer": layer_uid, "path": path, "expression": code }))
}

fn cmd_expr_pick_whip(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let target_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let source_uid = session.resolve_layer_uid(comp_id, p.get("sourceLayer"))?;
    let target_path = get_str(p, "path").ok_or("expr.pickWhip requires 'path'")?;
    let source_path = get_str(p, "sourcePath").ok_or("expr.pickWhip requires 'sourcePath'")?;

    let source_name = {
        let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
        comp.layer_by_id(source_uid).ok_or("Source layer not found")?.name.clone()
    };
    let escaped = source_name.replace('\\', "\\\\").replace('"', "\\\"");
    let segments: Vec<String> = source_path
        .split('.')
        .map(|seg| format!(".property(\"{}\")", seg.replace('"', "\\\"")))
        .collect();
    let expr = format!("thisComp.layer(\"{escaped}\"){}", segments.join(""));

    let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id_mut(target_uid).ok_or("Target layer not found")?;
    let prop = layer.property_by_path_mut(target_path).ok_or_else(|| format!("Property '{target_path}' not found"))?;
    prop.expression = Some(expr.clone());
    prop.expression_enabled = true;
    Ok(json!({ "layer": target_uid, "path": target_path, "expression": expr }))
}

fn cmd_expr_list(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let filter_layer = if p.contains_key("layer") {
        Some(session.resolve_layer_uid(comp_id, p.get("layer"))?)
    } else {
        None
    };

    let mut entries = Vec::new();
    for layer in &comp.layers {
        if let Some(target) = filter_layer
            && layer.uid != target
        {
            continue;
        }
        let standard_paths = [
            "Transform.Anchor Point",
            "Transform.Position",
            "Transform.Scale",
            "Transform.Orientation",
            "Transform.X Rotation",
            "Transform.Y Rotation",
            "Transform.Rotation",
            "Transform.Opacity",
        ];
        for path in standard_paths {
            if let Some(prop) = layer.property_by_path(path)
                && let Some(ref code) = prop.expression
            {
                entries.push(json!({
                    "layerUid": layer.uid,
                    "layerName": layer.name,
                    "path": path,
                    "expression": code,
                    "enabled": prop.expression_enabled,
                }));
            }
        }
        for eff in &layer.effects {
            for pr in &eff.params {
                if let Some(ref code) = pr.expression {
                    entries.push(json!({
                        "layerUid": layer.uid,
                        "layerName": layer.name,
                        "path": format!("Effects.{}.{}", eff.name, pr.name),
                        "expression": code,
                        "enabled": pr.expression_enabled,
                    }));
                }
            }
        }
    }
    Ok(json!({ "count": entries.len(), "expressions": entries }))
}
