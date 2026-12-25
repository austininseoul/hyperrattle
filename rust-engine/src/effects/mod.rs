//! RattleFX 308 built-in 32-bit float HDR visual & audio effects registry and dispatcher,
//! plus 84 built-in animation presets.

#![forbid(unsafe_code)]

pub mod cat_3d;
pub mod cat_audio;
pub mod cat_blur;
pub mod cat_channel;
pub mod cat_color;
pub mod cat_control;
pub mod cat_distort;
pub mod cat_generate;
pub mod cat_keying;
pub mod cat_matte;
pub mod cat_noise;
pub mod cat_obsolete;
pub mod cat_paint;
pub mod cat_perspective;
pub mod cat_sim;
pub mod cat_stylize;
pub mod cat_text;
pub mod cat_time;
pub mod cat_transition;
pub mod cat_utility;
pub mod cat_vr;
pub mod presets;
pub mod types;

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::model::{AudioClip, EffectInstance, ImageF32, PropValue, Property};
pub use presets::builtin_presets;
pub use types::{
    AnimationPreset, AudioEffectFn, EffectContext, EffectParamKind, EffectParamSpec, EffectSpec,
    GPU_ACCELERATED_EFFECT_IDS, effect_is_gpu_accelerated,
    param_bool, param_color, param_f32, param_f64, param_i32, param_str, param_vec2, param_vec3,
};

static CATALOG: OnceLock<Vec<EffectSpec>> = OnceLock::new();

/// Returns all 308 built-in EffectCraft-parity effects in canonical category order.
pub fn effect_catalog() -> &'static [EffectSpec] {
    CATALOG.get_or_init(|| {
        let mut all = Vec::with_capacity(308);
        all.extend(cat_3d::specs());
        all.extend(cat_audio::specs());
        all.extend(cat_blur::specs());
        all.extend(cat_channel::specs());
        all.extend(cat_color::specs());
        all.extend(cat_distort::specs());
        all.extend(cat_control::specs());
        all.extend(cat_generate::specs());
        all.extend(cat_vr::specs());
        all.extend(cat_keying::specs());
        all.extend(cat_matte::specs());
        all.extend(cat_noise::specs());
        all.extend(cat_obsolete::specs());
        all.extend(cat_paint::specs());
        all.extend(cat_perspective::specs());
        all.extend(cat_sim::specs());
        all.extend(cat_stylize::specs());
        all.extend(cat_text::specs());
        all.extend(cat_time::specs());
        all.extend(cat_transition::specs());
        all.extend(cat_utility::specs());
        all
    })
}

/// Lists all unique effect category display names in sorted order.
pub fn effect_categories() -> Vec<&'static str> {
    let mut cats: Vec<&'static str> = Vec::new();
    for spec in effect_catalog() {
        let c: &'static str = spec.category.as_str();
        if !cats.contains(&c) {
            cats.push(c);
        }
    }
    cats
}

/// Finds an effect specification by exact id (`ec.blur.gaussian`), display name (`Gaussian Blur`),
/// or case-insensitive / stripped-whitespace match.
pub fn find_effect(id_or_name: &str) -> Option<&'static EffectSpec> {
    let q = id_or_name.trim();
    let catalog = effect_catalog();
    if let Some(s) = catalog.iter().find(|s| s.id == q) {
        return Some(s);
    }
    if let Some(s) = catalog.iter().find(|s| s.name.eq_ignore_ascii_case(q)) {
        return Some(s);
    }
    let ql = q.to_ascii_lowercase();
    catalog.iter().find(|s| {
        s.id.to_ascii_lowercase() == ql
            || s.name.to_ascii_lowercase() == ql
            || (ql.starts_with("cc ") && s.id.to_ascii_lowercase().contains(&ql[3..].replace(' ', "")))
    })
}

/// Instantiates a fresh `EffectInstance` populated with all default parameter properties.
pub fn instantiate_effect(uid: u64, next_prop_uid: &mut u64, id_or_name: &str) -> Option<EffectInstance> {
    let spec = find_effect(id_or_name)?;
    let mut params = Vec::with_capacity(spec.params.len());
    for p in &spec.params {
        let puid = *next_prop_uid;
        *next_prop_uid += 1;
        params.push(Property::new(puid, p.name.clone(), p.id.clone(), p.default.clone()));
    }
    Some(EffectInstance {
        uid,
        effect_id: spec.id.clone(),
        name: spec.name.clone(),
        enabled: true,
        label: 0,
        params,
    })
}

/// Scales pixel-denominated parameters (`unit == "px"`) and absolute-pixel `Point2D`/`Point3D`
/// coordinates in `params` by `scale` for native reduced-resolution preview evaluation.
///
/// Normalized points (`|x| <= 2.0 && |y| <= 2.0`) are left unchanged because effects resolve them
/// against the already-scaled input dimensions `(w, h)`.
pub fn scale_effect_params_for_resolution(
    effect_id: &str,
    params: &mut HashMap<String, PropValue>,
    scale: f32,
) {
    if (scale - 1.0).abs() <= 1e-4 {
        return;
    }
    let sf = scale as f64;
    let Some(spec) = find_effect(effect_id) else {
        return;
    };
    for pspec in &spec.params {
        let is_px_scalar = pspec.unit == "px"
            && matches!(pspec.kind, EffectParamKind::Slider | EffectParamKind::Scalar);
        let is_pt2 = pspec.kind == EffectParamKind::Point2D;
        let is_pt3 = pspec.kind == EffectParamKind::Point3D;
        if !is_px_scalar && !is_pt2 && !is_pt3 {
            continue;
        }
        let mut keys: Vec<&str> = Vec::with_capacity(2 + pspec.legacy_names.len());
        keys.push(pspec.id.as_str());
        keys.push(pspec.name.as_str());
        for leg in &pspec.legacy_names {
            keys.push(leg.as_str());
        }
        for key in keys {
            if let Some(val) = params.get_mut(key) {
                match val {
                    PropValue::Scalar(v) if is_px_scalar => *v *= sf,
                    PropValue::Vec2(v) if is_pt2 => {
                        if v[0].abs() > 2.0 || v[1].abs() > 2.0 {
                            v[0] *= sf;
                            v[1] *= sf;
                        }
                    }
                    PropValue::Vec3(v) if is_pt3 => {
                        if v[0].abs() > 2.0 || v[1].abs() > 2.0 {
                            v[0] *= sf;
                            v[1] *= sf;
                            v[2] *= sf;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Applies any of the 308 built-in effects (by id or display name) to a 32-bit float HDR image.
pub fn apply_effect(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let canonical = find_effect(effect_id).map(|s| s.id.as_str()).unwrap_or(effect_id);

    // Resolve legacy parameter aliases if present so older project expressions/params work seamlessly.
    let mut resolved_params: Option<HashMap<String, PropValue>> = None;
    if let Some(spec) = find_effect(canonical) {
        for pspec in &spec.params {
            if !params.contains_key(&pspec.id) {
                for alias in &pspec.legacy_names {
                    if let Some(val) = params.get(alias) {
                        resolved_params
                            .get_or_insert_with(|| params.clone())
                            .insert(pspec.id.clone(), val.clone());
                        break;
                    }
                }
                if !resolved_params.as_ref().unwrap_or(params).contains_key(&pspec.id)
                    && let Some(val) = params.get(&pspec.name)
                {
                    resolved_params
                        .get_or_insert_with(|| params.clone())
                        .insert(pspec.id.clone(), val.clone());
                }
            }
        }
    }
    let eff_params = resolved_params.as_ref().unwrap_or(params);

    if let Some(out) = cat_3d::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_audio::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_blur::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_channel::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_color::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_distort::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_control::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_generate::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_vr::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_keying::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_matte::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_noise::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_obsolete::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_paint::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_perspective::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_sim::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_stylize::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_text::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_time::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_transition::apply(canonical, eff_params, input, ctx) { return out; }
    if let Some(out) = cat_utility::apply(canonical, eff_params, input, ctx) { return out; }
    input.clone()
}

/// Applies any of the 13 built-in audio DSP effects (`ec.audio.*`) to an `AudioClip`.
pub fn apply_audio_effect(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &AudioClip,
    time: f64,
) -> AudioClip {
    let canonical = find_effect(effect_id).map(|s| s.id.as_str()).unwrap_or(effect_id);
    cat_audio::apply_audio(canonical, params, input, time).unwrap_or_else(|| input.clone())
}
