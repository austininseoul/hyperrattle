//! Catalog JSON for the studio: `EffectSpec` / `PresetSpec` / `CommandSpec` in
//! `web-studio/src/core/types.ts`.

use rattlefx_engine::commands::command_catalog_slice;
use rattlefx_engine::effects::effect_catalog;
use rattlefx_engine::effects::presets::builtin_presets;
use serde_json::{Value, json};

use crate::bridge::value::prop_to_json;

pub fn effects() -> Value {
    effect_catalog()
        .iter()
        .map(|spec| {
            let params: Vec<Value> = spec
                .params
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "name": p.name,
                        "kind": p.kind,
                        "default": prop_to_json(&p.default),
                        "min": p.min,
                        "max": p.max,
                        "unit": p.unit,
                        "options": p.options,
                    })
                })
                .collect();
            // The engine has no prose per effect; the parameter names say what it controls.
            let names: Vec<&str> = spec.params.iter().map(|p| p.name.as_str()).collect();
            json!({
                "id": spec.id,
                "name": spec.name,
                "category": spec.category,
                "description": names.join(", "),
                "params": params,
            })
        })
        .collect()
}

pub fn presets() -> Value {
    builtin_presets()
        .iter()
        .map(|p| json!({ "id": p.id, "name": p.name, "category": p.category, "description": p.description }))
        .collect()
}

pub fn commands() -> Value {
    command_catalog_slice()
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "label": c.label,
                "menu": c.menu,
                "shortcut": c.shortcut,
                "description": c.description,
                "params_schema": c.params_schema,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn effects_match_the_studio_contract() {
        let all = effects();
        let all = all.as_array().unwrap();
        assert_eq!(all.len(), 308);
        let categories: BTreeSet<&str> = all.iter().map(|e| e["category"].as_str().unwrap()).collect();
        assert_eq!(categories.len(), 21, "{categories:?}");
        let kinds = [
            "Scalar", "Slider", "Angle", "Point2D", "Point3D", "Color", "Checkbox", "Popup", "LayerRef", "Curves", "Text",
        ];
        for param in all.iter().flat_map(|e| e["params"].as_array().unwrap()) {
            let kind = param["kind"].as_str().unwrap();
            assert!(kinds.contains(&kind), "{kind}");
            let default = &param["default"];
            let plain = match kind {
                "Scalar" | "Slider" | "Angle" | "Popup" => default.is_number(),
                "Point2D" => default.as_array().is_some_and(|a| a.len() == 2),
                "Point3D" => default.as_array().is_some_and(|a| a.len() == 3),
                "Color" => default.as_array().is_some_and(|a| a.len() == 4),
                "Checkbox" => default.is_boolean(),
                _ => true,
            };
            assert!(plain, "{param}");
        }
    }

    #[test]
    fn presets_and_commands_are_complete_and_unique() {
        assert_eq!(presets().as_array().unwrap().len(), 84);
        let commands = commands();
        let ids: BTreeSet<&str> = commands.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), commands.as_array().unwrap().len());
        assert!(ids.len() >= 450);
    }
}
