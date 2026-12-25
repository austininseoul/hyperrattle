//! JSON views of a composition and of the engine catalogs, shared by the CLI, MCP and HTTP APIs.

use std::collections::BTreeMap;
use std::path::Path;

use hyperframes_bridge::{CompositionDocument, HfElement};
use rattlefx_engine::commands::command_catalog_slice;
use rattlefx_engine::effects::{EffectSpec, builtin_presets, effect_catalog};
use rattlefx_engine::model::PropValue;
use serde_json::{Map, Value, json};

use crate::store::{UNREAD_HTML, bridge_can_patch};

/// What a client must know before it trusts facts about a document.
fn document_warnings() -> Vec<&'static str> {
    if bridge_can_patch() { Vec::new() } else { vec![UNREAD_HTML] }
}

pub fn orientation(width: u32, height: u32) -> &'static str {
    match width.cmp(&height) {
        std::cmp::Ordering::Greater => "landscape",
        std::cmp::Ordering::Less => "portrait",
        std::cmp::Ordering::Equal => "square",
    }
}

/// Dimensions, timing, counts, variables and effects of a composition.
pub fn info_json(doc: &CompositionDocument, path: Option<&Path>) -> Value {
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let mut effects: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &doc.elements {
        *types.entry(kind_name(e)).or_default() += 1;
        for fx in &e.vfx_effects {
            *effects.entry(&fx.effect_id).or_default() += 1;
        }
    }
    let tracks: std::collections::BTreeSet<i32> = doc.elements.iter().map(|e| e.track_index).collect();
    let expressions: usize = doc.elements.iter().map(|e| e.expressions.len()).sum();
    let keyframes: usize = doc.elements.iter().map(|e| e.keyframes.len()).sum();
    json!({
        "name": doc.composition_id,
        "path": path.map(|p| p.display().to_string()),
        "resolution": orientation(doc.width, doc.height),
        "width": doc.width,
        "height": doc.height,
        "fps": doc.fps,
        "duration": doc.duration,
        "background": doc.background,
        "elements": doc.elements.len(),
        "tracks": tracks.len(),
        "types": types,
        "variables": doc.variables,
        "effects": effects,
        "expressions": expressions,
        "keyframes": keyframes,
        "warnings": document_warnings(),
    })
}

/// Track lanes in index order, each with its clips in start order.
pub fn timeline_json(doc: &CompositionDocument) -> Value {
    let mut lanes: BTreeMap<i32, Vec<&HfElement>> = BTreeMap::new();
    for e in &doc.elements {
        lanes.entry(e.track_index).or_default().push(e);
    }
    let tracks: Vec<Value> = lanes
        .into_iter()
        .map(|(index, mut clips)| {
            clips.sort_by(|a, b| a.start.total_cmp(&b.start));
            json!({
                "index": index,
                "kind": clips.iter().find_map(|e| e.track_kind.as_deref()),
                "clips": clips.into_iter().map(clip_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "compositionId": doc.composition_id,
        "width": doc.width,
        "height": doc.height,
        "fps": doc.fps,
        "duration": doc.duration,
        "tracks": tracks,
        "warnings": document_warnings(),
    })
}

fn clip_json(e: &HfElement) -> Value {
    json!({
        "id": e.id,
        "name": e.name,
        "kind": kind_name(e),
        "start": e.start,
        "duration": e.duration,
        "end": e.start + e.duration,
        "trackIndex": e.track_index,
        "text": e.text,
        "src": e.src,
        "is3d": e.is_3d,
        "effects": e.vfx_effects,
        "keyframes": e.keyframes,
        "expressions": e.expressions,
    })
}

fn kind_name(e: &HfElement) -> String {
    match serde_json::to_value(e.kind) {
        Ok(Value::String(s)) => s,
        _ => e.tag.clone(),
    }
}

/// Effects whose category and id, name or category match, with parameter schemas and a snippet.
pub fn effects_json(category: Option<&str>, search: Option<&str>) -> Value {
    let hits: Vec<Value> = effect_catalog()
        .iter()
        .filter(|s| matches(category, &[&s.category]) && matches(search, &[&s.id, &s.name, &s.category]))
        .map(effect_json)
        .collect();
    json!({ "total": effect_catalog().len(), "count": hits.len(), "effects": hits })
}

pub fn presets_json(category: Option<&str>, search: Option<&str>) -> Value {
    let all = builtin_presets();
    let hits: Vec<Value> = all
        .iter()
        .filter(|p| {
            matches(category, &[&p.category]) && matches(search, &[&p.id, &p.name, &p.category, &p.description])
        })
        .map(|p| {
            let fx: Vec<Value> = p
                .effects
                .iter()
                .map(|(id, params)| {
                    let params: Map<String, Value> =
                        params.iter().map(|(k, v)| (k.clone(), plain_value(v))).collect();
                    json!({ "effect_id": id, "params": params })
                })
                .collect();
            json!({
                "id": p.id,
                "name": p.name,
                "category": p.category,
                "description": p.description,
                "expressions": p.expressions,
                "snippet": data_fx(&Value::Array(fx.clone())),
                "effects": fx,
            })
        })
        .collect();
    json!({ "total": all.len(), "count": hits.len(), "presets": hits })
}

pub fn commands_json(menu: Option<&str>, search: Option<&str>) -> Value {
    let hits: Vec<Value> = command_catalog_slice()
        .iter()
        .filter(|c| matches(menu, &[&c.menu]) && matches(search, &[&c.id, &c.label, &c.description]))
        .map(|c| {
            json!({
                "id": c.id,
                "label": c.label,
                "menu": c.menu,
                "shortcut": c.shortcut,
                "description": c.description,
                "params": c.params_schema,
            })
        })
        .collect();
    json!({ "total": command_catalog_slice().len(), "count": hits.len(), "commands": hits })
}

fn effect_json(s: &EffectSpec) -> Value {
    let params: Vec<Value> = s
        .params
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "kind": p.kind,
                "default": plain_value(&p.default),
                "min": p.min,
                "max": p.max,
                "unit": p.unit,
                "options": p.options,
            })
        })
        .collect();
    let defaults: Map<String, Value> = s
        .params
        .iter()
        .filter(|p| !matches!(p.default, PropValue::LayerRef(_)))
        .map(|p| (p.id.clone(), plain_value(&p.default)))
        .collect();
    json!({
        "id": s.id,
        "name": s.name,
        "category": s.category,
        "isAudio": s.is_audio,
        "supportsGpu": s.gpu_accelerated,
        "gpuAccelerated": s.gpu_accelerated,
        "aeSupportsGpu": s.ae_supports_gpu,
        "params": params,
        "snippet": data_fx(&json!([{ "effect_id": s.id, "params": defaults }])),
    })
}

/// `data-fx` holds a JSON array of the bridge's `HfEffectSpec`.
pub fn data_fx(effects: &Value) -> String {
    format!("data-fx='{}'", effects.to_string().replace('&', "&amp;").replace('\'', "&#39;"))
}

/// The bare JSON form of an engine value, without serde's variant tag.
fn plain_value(v: &PropValue) -> Value {
    match serde_json::to_value(v) {
        Ok(Value::Object(m)) if m.len() == 1 => m.into_iter().next().map_or(Value::Null, |(_, v)| v),
        Ok(v) => v,
        Err(_) => Value::Null,
    }
}

fn matches(needle: Option<&str>, fields: &[&str]) -> bool {
    needle.is_none_or(|n| {
        let n = n.to_ascii_lowercase();
        fields.iter().any(|f| f.to_ascii_lowercase().contains(&n))
    })
}
