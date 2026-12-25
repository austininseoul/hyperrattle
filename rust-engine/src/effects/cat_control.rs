//! Expression Controls (9 built-in pass-through rigging effects: `ec.control.*`).
//!
//! Expression Controls intentionally pass 32-bit HDR pixels through unchanged;
//! their parameters serve as animatable data holders read by expressions and rigs.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::effects::types::{EffectContext, EffectParamSpec, EffectSpec};
use crate::model::{ImageF32, PropValue};

const CAT: &str = "Expression Controls";

fn make_spec(id: &str, name: &str, params: Vec<EffectParamSpec>) -> EffectSpec {
    EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: CAT.to_string(),
        ae_supports_gpu: true,
        gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated(id),
        supports_32bpc: true,
        is_audio: false,
        params,
    }
}

/// Returns all 9 Expression Controls effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    vec![
        make_spec(
            "ec.control.point3d",
            "3D Point Control",
            vec![EffectParamSpec::point3d("point", "3D Point", 0.0, 0.0, 0.0)],
        ),
        make_spec(
            "ec.control.angle",
            "Angle Control",
            vec![EffectParamSpec::angle("angle", "Angle", 0.0)],
        ),
        make_spec(
            "ec.control.checkbox",
            "Checkbox Control",
            vec![EffectParamSpec::checkbox("checkbox", "Checkbox", false)],
        ),
        make_spec(
            "ec.control.color",
            "Color Control",
            vec![EffectParamSpec::color("color", "Color", [1.0, 0.0, 0.0, 1.0])],
        ),
        make_spec(
            "ec.control.dropdown",
            "Dropdown Menu Control",
            vec![EffectParamSpec::popup(
                "menu",
                "Menu",
                0,
                &["Item 1", "Item 2", "Item 3"],
            )],
        ),
        make_spec(
            "ec.control.layer",
            "Layer Control",
            vec![EffectParamSpec::layer_ref("layer", "Layer")],
        ),
        make_spec(
            "ec.control.point",
            "Point Control",
            vec![EffectParamSpec::point2d("point", "Point", 0.0, 0.0)],
        ),
        make_spec(
            "ec.control.slider",
            "Slider Control",
            vec![EffectParamSpec::slider(
                "slider",
                "Slider",
                0.0,
                -1_000_000.0,
                1_000_000.0,
                "",
            )],
        ),
        make_spec(
            "ec.control.stereo3d",
            "Stereo 3D Controls",
            vec![
                EffectParamSpec::slider("stereo_scene_depth", "Stereo Scene Depth", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::checkbox("converge_cameras", "Converge Cameras", false),
                EffectParamSpec::slider("convergence_offset", "Convergence Offset", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::popup("stereo_view", "Stereo View", 0, &["Left", "Right", "Anaglyph"]),
                EffectParamSpec::slider("interaxial_separation", "Interaxial Separation", 65.0, 0.0, 1000.0, "mm"),
            ],
        ),
    ]
}

/// Applies an Expression Controls effect (intentional HDR pass-through).
pub fn apply(
    effect_id: &str,
    _params: &HashMap<String, PropValue>,
    input: &ImageF32,
    _ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    match effect_id {
        "ec.control.point3d"
        | "ec.control.angle"
        | "ec.control.checkbox"
        | "ec.control.color"
        | "ec.control.dropdown"
        | "ec.control.layer"
        | "ec.control.point"
        | "ec.control.slider"
        | "ec.control.stereo3d" => Some(input.clone()),
        _ => None,
    }
}
