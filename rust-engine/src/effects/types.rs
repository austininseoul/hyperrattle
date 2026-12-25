//! Shared types for RattleFX's 308 built-in 32-bit float HDR visual & audio effects
//! and 76+ animation presets.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::model::{AudioClip, ImageF32, PropValue, RenderFrame};

/// Parameter widget / value classification for Effect Controls & MCP schema introspection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectParamKind {
    Scalar,
    Slider,
    Angle,
    Point2D,
    Point3D,
    Color,
    Checkbox,
    Popup,
    LayerRef,
    Curves,
    Text,
}

/// Specification of a single effect parameter (name, order, legacy aliases, defaults, bounds).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EffectParamSpec {
    pub id: String,
    pub name: String,
    pub legacy_names: Vec<String>,
    pub kind: EffectParamKind,
    pub default: PropValue,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: String,
    pub options: Vec<String>,
}

impl EffectParamSpec {
    pub fn slider(id: &str, name: &str, default: f64, min: f64, max: f64, unit: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Slider,
            default: PropValue::Scalar(default),
            min: Some(min),
            max: Some(max),
            unit: unit.to_string(),
            options: Vec::new(),
        }
    }

    pub fn angle(id: &str, name: &str, default_deg: f64) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Angle,
            default: PropValue::Scalar(default_deg),
            min: None,
            max: None,
            unit: "deg".to_string(),
            options: Vec::new(),
        }
    }

    pub fn point2d(id: &str, name: &str, x: f64, y: f64) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Point2D,
            default: PropValue::Vec2([x, y]),
            min: None,
            max: None,
            unit: "px".to_string(),
            options: Vec::new(),
        }
    }

    pub fn point3d(id: &str, name: &str, x: f64, y: f64, z: f64) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Point3D,
            default: PropValue::Vec3([x, y, z]),
            min: None,
            max: None,
            unit: "px".to_string(),
            options: Vec::new(),
        }
    }

    pub fn color(id: &str, name: &str, rgba: [f64; 4]) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Color,
            default: PropValue::Color(rgba),
            min: None,
            max: None,
            unit: String::new(),
            options: Vec::new(),
        }
    }

    pub fn checkbox(id: &str, name: &str, default: bool) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Checkbox,
            default: PropValue::Bool(default),
            min: None,
            max: None,
            unit: String::new(),
            options: Vec::new(),
        }
    }

    pub fn popup(id: &str, name: &str, default: i32, options: &[&str]) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Popup,
            default: PropValue::Enum(default),
            min: Some(0.0),
            max: Some(options.len().saturating_sub(1) as f64),
            unit: String::new(),
            options: options.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    pub fn layer_ref(id: &str, name: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::LayerRef,
            default: PropValue::LayerRef(None),
            min: None,
            max: None,
            unit: String::new(),
            options: Vec::new(),
        }
    }

    pub fn text(id: &str, name: &str, default: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            legacy_names: Vec::new(),
            kind: EffectParamKind::Text,
            default: PropValue::Text(default.to_string()),
            min: None,
            max: None,
            unit: String::new(),
            options: Vec::new(),
        }
    }

    pub fn with_legacy(mut self, aliases: &[&str]) -> Self {
        self.legacy_names = aliases.iter().map(|s| (*s).to_string()).collect();
        self
    }
}

/// Canonical IDs of built-in effects whose execution path dispatches compute work to
/// `crate::gpu` (either directly via a dedicated WGSL pipeline or via
/// `crate::model::kernels::convolve_separable`). Kept strictly sorted for binary search.
pub const GPU_ACCELERATED_EFFECT_IDS: &[&str] = &[
    "ec.3d.cryptomatte",
    "ec.3d.idmatte",
    "ec.blur.cccross",
    "ec.blur.ccvector",
    "ec.blur.channel",
    "ec.blur.compound",
    "ec.blur.gaussian",
    "ec.blur.reduceflicker",
    "ec.blur.unsharp",
    "ec.generate.cclightburst",
    "ec.generate.cclightrays",
    "ec.generate.gradientramp",
    "ec.key.differencematte",
    "ec.key.innerouter",
    "ec.key.keycleaner",
    "ec.key.screen",
    "ec.keying.keylight",
    "ec.matte.mattechoker",
    "ec.matte.objectmatte",
    "ec.matte.refinehard",
    "ec.matte.refinesoft",
    "ec.matte.rotobrush",
    "ec.obsolete.gaussianlegacy",
    "ec.perspective.bevelalpha",
    "ec.perspective.dropshadow",
    "ec.perspective.radialshadow",
    "ec.stylize.cartoon",
    "ec.stylize.ccglass",
    "ec.stylize.ccplastic",
    "ec.stylize.glow",
    "ec.stylize.roughenedges",
];

/// Returns `true` iff HyperRattle's `GpuEngine` dispatches compute work for `effect_id`.
pub fn effect_is_gpu_accelerated(effect_id: &str) -> bool {
    GPU_ACCELERATED_EFFECT_IDS.binary_search(&effect_id).is_ok()
}

/// Complete specification for one built-in effect.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EffectSpec {
    pub id: String,
    pub name: String,
    pub category: String,
    /// Adobe After Effects compatibility flag (whether AE marks this effect GPU-accelerated).
    pub ae_supports_gpu: bool,
    /// Whether HyperRattle's `GpuEngine` actually dispatches compute work for this effect.
    pub gpu_accelerated: bool,
    pub supports_32bpc: bool,
    pub is_audio: bool,
    pub params: Vec<EffectParamSpec>,
}

/// Runtime evaluation context passed to every visual effect.
pub struct EffectContext<'a> {
    pub time: f64,
    pub fps: f64,
    pub comp_width: u32,
    pub comp_height: u32,
    pub layer_index: usize,
    pub frame: &'a RenderFrame,
    pub aux_layers: &'a HashMap<u64, ImageF32>,
    pub prev_frames: &'a [ImageF32],
    pub seed: u64,
}

impl<'a> EffectContext<'a> {
    pub fn simple(time: f64, fps: f64, frame: &'a RenderFrame, empty_aux: &'a HashMap<u64, ImageF32>) -> Self {
        Self {
            time,
            fps,
            comp_width: frame.color.width,
            comp_height: frame.color.height,
            layer_index: 0,
            frame,
            aux_layers: empty_aux,
            prev_frames: &[],
            seed: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

/// Parameter lookup helpers for effect implementations.
pub fn param_f32(params: &HashMap<String, PropValue>, key: &str, default: f32) -> f32 {
    params.get(key).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(default)
}

pub fn param_f64(params: &HashMap<String, PropValue>, key: &str, default: f64) -> f64 {
    params.get(key).and_then(|v| v.as_f64()).unwrap_or(default)
}

pub fn param_i32(params: &HashMap<String, PropValue>, key: &str, default: i32) -> i32 {
    params.get(key).and_then(|v| v.as_i32()).unwrap_or(default)
}

pub fn param_bool(params: &HashMap<String, PropValue>, key: &str, default: bool) -> bool {
    params.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

pub fn param_vec2(params: &HashMap<String, PropValue>, key: &str, default: [f32; 2]) -> [f32; 2] {
    params
        .get(key)
        .and_then(|v| v.as_vec2())
        .map(|a| [a[0] as f32, a[1] as f32])
        .unwrap_or(default)
}

pub fn param_vec3(params: &HashMap<String, PropValue>, key: &str, default: [f32; 3]) -> [f32; 3] {
    params
        .get(key)
        .and_then(|v| v.as_vec3())
        .map(|a| [a[0] as f32, a[1] as f32, a[2] as f32])
        .unwrap_or(default)
}

pub fn param_color(params: &HashMap<String, PropValue>, key: &str, default: [f32; 4]) -> [f32; 4] {
    params
        .get(key)
        .and_then(|v| v.as_color())
        .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32])
        .unwrap_or(default)
}

pub fn param_str<'a>(params: &'a HashMap<String, PropValue>, key: &str, default: &'a str) -> &'a str {
    params.get(key).and_then(|v| v.as_str()).unwrap_or(default)
}

/// Built-in animation preset (.ecpreset equivalent).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnimationPreset {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    /// Effects added when preset is applied: `(effect_id, param_overrides)`
    pub effects: Vec<(String, HashMap<String, PropValue>)>,
    /// Optional expression bindings: `(property_path, expression_code)`
    pub expressions: Vec<(String, String)>,
    /// Optional keyframe templates: `(property_path, vec![(rel_time_secs, value)])`
    pub keyframes: Vec<(String, Vec<(f64, PropValue)>)>,
}

/// Audio effect processor signature helper.
pub type AudioEffectFn = fn(&HashMap<String, PropValue>, &AudioClip, f64) -> AudioClip;
