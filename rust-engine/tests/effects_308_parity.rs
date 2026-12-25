//! End-to-end parity test suite verifying all 308 built-in 32-bit float HDR visual & audio
//! effects, all 21 effect categories, all 84+ animation presets, and legacy parameter alias
//! resolution.

use std::collections::{HashMap, HashSet};

use rattlefx_engine::effects::{
    EffectContext, GPU_ACCELERATED_EFFECT_IDS, apply_audio_effect, apply_effect, builtin_presets,
    effect_catalog, effect_categories, effect_is_gpu_accelerated, find_effect, instantiate_effect,
};
use rattlefx_engine::model::{AudioClip, ImageF32, PropValue, RenderFrame};
use rattlefx_engine::session::StudioSession;
use serde_json::json;

/// Builds a rich 32x32 32-bit float HDR test image containing spatial gradients, varied alpha,
/// and overbright HDR (> 1.0) pixels.
fn make_hdr_32x32_image() -> ImageF32 {
    let w = 32u32;
    let h = 32u32;
    let mut img = ImageF32::new(w, h);
    for y in 0..h {
        let v = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let u = x as f32 / (w - 1) as f32;
            let dx = u - 0.5;
            let dy = v - 0.5;
            let dist = (dx * dx + dy * dy).sqrt();
            // Center hotspot goes well into HDR overbright (> 1.0)
            let hdr_boost = if dist < 0.25 { 2.8 } else { 0.0 };
            let r = u * 1.4 + hdr_boost;
            let g = v * 1.2 + hdr_boost * 0.65;
            let b = (1.0 - u) * 0.9 + hdr_boost * 0.35;
            let a = if x == 0 || y == 0 { 0.0 } else { (1.0 - dist * 0.4).clamp(0.2, 1.0) };
            img.set_pixel(x, y, [r, g, b, a]);
        }
    }
    img
}

fn make_stereo_test_audio() -> AudioClip {
    let sr = 48_000u32;
    let frames = 4_800usize; // 0.1s stereo
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / sr as f32;
        let l = (t * 440.0 * std::f32::consts::TAU).sin() * 0.65;
        let r = (t * 880.0 * std::f32::consts::TAU).sin() * 0.55;
        samples.push(l);
        samples.push(r);
    }
    AudioClip {
        sample_rate: sr,
        channels: 2,
        samples,
    }
}

#[test]
fn catalog_has_308_unique_effects_and_all_21_categories() {
    let catalog = effect_catalog();
    assert_eq!(catalog.len(), 308, "Expected exact 308 built-in EffectCraft-parity effects");

    let mut seen_ids: HashSet<&str> = HashSet::with_capacity(catalog.len());
    let mut audio_count = 0usize;
    let mut next_prop_uid = 1000u64;

    for (idx, spec) in catalog.iter().enumerate() {
        assert!(!spec.id.is_empty(), "Effect at index {idx} has empty id");
        assert!(spec.id.starts_with("ec."), "Effect '{}' id must start with 'ec.'", spec.id);
        assert!(
            seen_ids.insert(spec.id.as_str()),
            "Duplicate effect id detected: '{}'",
            spec.id
        );
        assert!(!spec.name.is_empty(), "Effect '{}' has empty display name", spec.id);
        assert!(!spec.category.is_empty(), "Effect '{}' has empty category", spec.id);
        assert!(spec.supports_32bpc, "Effect '{}' must support 32-bit float HDR", spec.id);

        if spec.is_audio {
            audio_count += 1;
            assert!(
                spec.id.starts_with("ec.audio."),
                "Audio effect '{}' must use ec.audio.* prefix",
                spec.id
            );
        }

        // Lookup by exact ID and display name
        let by_id = find_effect(&spec.id).unwrap_or_else(|| panic!("find_effect failed for id '{}'", spec.id));
        assert_eq!(by_id.id, spec.id);
        assert!(
            find_effect(&spec.name).is_some(),
            "find_effect failed for display name '{}'",
            spec.name
        );

        // Instantiation populates exact parameter list
        let inst = instantiate_effect((idx as u64) + 1, &mut next_prop_uid, &spec.id)
            .unwrap_or_else(|| panic!("instantiate_effect failed for '{}'", spec.id));
        assert_eq!(inst.effect_id, spec.id);
        assert_eq!(inst.params.len(), spec.params.len());
    }

    assert_eq!(seen_ids.len(), 308);
    assert_eq!(audio_count, 13, "Expected exactly 13 built-in ec.audio.* effects");

    let categories = effect_categories();
    assert_eq!(
        categories.len(),
        21,
        "Expected all 21 effect categories, got {}: {:?}",
        categories.len(),
        categories
    );

    let expected_categories = [
        "3D Channel",
        "Audio",
        "Blur & Sharpen",
        "Channel",
        "Color Correction",
        "Distort",
        "Expression Controls",
        "Generate",
        "Immersive Video",
        "Keying",
        "Matte",
        "Noise & Grain",
        "Obsolete",
        "Paint",
        "Perspective",
        "Simulation",
        "Stylize",
        "Text",
        "Time",
        "Transition",
        "Utility",
    ];
    for expected in expected_categories {
        assert!(
            categories.contains(&expected),
            "Missing expected effect category '{expected}' in {categories:?}"
        );
    }
}

#[test]
fn all_308_visual_effects_execute_on_32x32_hdr_image_with_finite_pixels() {
    let input = make_hdr_32x32_image();
    // Confirm input genuinely contains overbright HDR (> 1.0) pixels
    assert!(
        input.data.iter().any(|&v| v > 2.5),
        "Test input must include HDR overbright (> 1.0) pixels"
    );

    let mut frame = RenderFrame::from_image(input.clone());
    let _px_count = input.pixel_count();
    {
        let depth = frame.ensure_depth();
        for (i, d) in depth.iter_mut().enumerate() {
            *d = 100.0 + (i % 32) as f32 * 10.0;
        }
    }
    {
        let ids = frame.ensure_object_ids();
        for (i, oid) in ids.iter_mut().enumerate() {
            *oid = if i % 2 == 0 { 101 } else { 202 };
        }
    }
    frame.ensure_normals();

    let mut aux_layers = HashMap::new();
    aux_layers.insert(1u64, ImageF32::filled(32, 32, [0.4, 0.7, 1.3, 1.0]));

    let prev_frames = vec![
        ImageF32::filled(32, 32, [0.3, 0.5, 0.7, 1.0]),
        ImageF32::filled(32, 32, [0.6, 0.2, 0.9, 1.0]),
    ];

    let ctx = EffectContext {
        time: 1.25,
        fps: 30.0,
        comp_width: 32,
        comp_height: 32,
        layer_index: 1,
        frame: &frame,
        aux_layers: &aux_layers,
        prev_frames: &prev_frames,
        seed: 0x517C_C1B7_2722_0A95,
    };

    let catalog = effect_catalog();
    assert_eq!(catalog.len(), 308);

    for spec in catalog {
        let mut params: HashMap<String, PropValue> = HashMap::with_capacity(spec.params.len());
        for p in &spec.params {
            params.insert(p.id.clone(), p.default.clone());
        }

        let out = apply_effect(&spec.id, &params, &input, &ctx);
        if spec.id == "ec.utility.growbounds" || spec.id == "ec.distort.upscale" {
            assert!(
                out.width >= input.width && out.height >= input.height,
                "Effect '{}' should preserve or expand bounds (got {}x{})",
                spec.id, out.width, out.height
            );
        } else {
            assert_eq!(
                out.width, input.width,
                "Effect '{}' changed width from {} to {}",
                spec.id, input.width, out.width
            );
            assert_eq!(
                out.height, input.height,
                "Effect '{}' changed height from {} to {}",
                spec.id, input.height, out.height
            );
        }
        assert_eq!(out.data.len(), (out.width as usize) * (out.height as usize) * 4);

        for (i, &ch) in out.data.iter().enumerate() {
            assert!(
                ch.is_finite(),
                "Effect '{}' produced non-finite float ({ch}) at channel index {i}",
                spec.id
            );
        }
    }
}

#[test]
fn all_13_audio_effects_execute_on_stereo_audio_clip_with_finite_samples() {
    let clip = make_stereo_test_audio();
    let audio_specs: Vec<_> = effect_catalog().iter().filter(|s| s.is_audio).collect();
    assert_eq!(audio_specs.len(), 13, "Expected exactly 13 ec.audio.* effects");

    for spec in audio_specs {
        assert!(spec.id.starts_with("ec.audio."));
        let mut params: HashMap<String, PropValue> = HashMap::with_capacity(spec.params.len());
        for p in &spec.params {
            params.insert(p.id.clone(), p.default.clone());
        }

        let out = apply_audio_effect(&spec.id, &params, &clip, 0.5);
        assert_eq!(out.sample_rate, clip.sample_rate, "Audio effect '{}' altered sample rate", spec.id);
        assert_eq!(out.channels, clip.channels, "Audio effect '{}' altered channel count", spec.id);
        assert!(!out.samples.is_empty(), "Audio effect '{}' returned empty sample buffer", spec.id);
        for (i, &s) in out.samples.iter().enumerate() {
            assert!(
                s.is_finite(),
                "Audio effect '{}' produced non-finite sample ({s}) at index {i}",
                spec.id
            );
        }
    }
}

#[test]
fn all_84_plus_builtin_presets_exist_and_apply_cleanly() {
    let presets = builtin_presets();
    assert!(
        presets.len() >= 84,
        "Expected at least 84 built-in presets, found {}",
        presets.len()
    );

    let mut seen_ids = HashSet::with_capacity(presets.len());
    for pr in &presets {
        assert!(!pr.id.is_empty());
        assert!(seen_ids.insert(pr.id.as_str()), "Duplicate preset id '{}'", pr.id);
        assert!(!pr.name.is_empty());
        assert!(!pr.category.is_empty());

        // Every effect referenced by the preset must exist in the 308-effect catalog
        for (eff_id, _) in &pr.effects {
            assert!(
                find_effect(eff_id).is_some(),
                "Preset '{}' references unknown effect '{}'",
                pr.id,
                eff_id
            );
        }

        // Apply preset cleanly via StudioSession command dispatch
        let mut session = StudioSession::new();
        session.resolution_scale = 0.05; // fast 96x54 render check
        let layer_res = session
            .dispatch(
                "layer.newSolid",
                json!({ "name": "Preset Target", "width": 1920, "height": 1080, "color": [0.4, 0.6, 0.9, 1.0] }),
            )
            .expect("layer.newSolid failed");
        let layer_uid = layer_res["uid"].as_u64().expect("layer uid missing");

        let apply_res = session
            .dispatch("preset.apply", json!({ "layer": layer_uid, "preset": pr.id, "time": 0.5 }))
            .unwrap_or_else(|e| panic!("preset.apply failed for '{}': {e}", pr.id));
        assert_eq!(apply_res["presetId"].as_str(), Some(pr.id.as_str()));

        // Verify the layer still composites cleanly with finite pixels after applying the preset
        session.current_time = 0.5;
        let frame = session
            .render_current_frame()
            .unwrap_or_else(|e| panic!("render failed after preset '{}': {e}", pr.id));
        assert!(
            frame.color.data.iter().all(|v| v.is_finite()),
            "Non-finite pixel rendered after applying preset '{}'",
            pr.id
        );
    }
}

#[test]
fn legacy_parameter_alias_resolution_works_for_ccballaction() {
    let spec = find_effect("ec.sim.ccballaction").expect("ec.sim.ccballaction must exist");
    assert!(
        spec.params
            .iter()
            .any(|p| p.legacy_names.iter().any(|a| a == "Instability State")),
        "ec.sim.ccballaction must declare legacy parameter alias 'Instability State'"
    );

    let input = make_hdr_32x32_image();
    let frame = RenderFrame::from_image(input.clone());
    let empty_aux = HashMap::new();
    let ctx = EffectContext::simple(1.0, 30.0, &frame, &empty_aux);

    // Baseline with instability = 0
    let mut base_params = HashMap::new();
    base_params.insert("scatter".to_string(), PropValue::Scalar(20.0));
    base_params.insert("instability".to_string(), PropValue::Scalar(0.0));
    let out_zero = apply_effect("ec.sim.ccballaction", &base_params, &input, &ctx);

    // Canonical parameter id
    let mut canonical_params = HashMap::new();
    canonical_params.insert("scatter".to_string(), PropValue::Scalar(20.0));
    canonical_params.insert("instability".to_string(), PropValue::Scalar(85.0));
    let out_canonical = apply_effect("ec.sim.ccballaction", &canonical_params, &input, &ctx);

    // Legacy parameter alias "Instability State"
    let mut legacy_params = HashMap::new();
    legacy_params.insert("scatter".to_string(), PropValue::Scalar(20.0));
    legacy_params.insert("Instability State".to_string(), PropValue::Scalar(85.0));
    let out_legacy = apply_effect("ec.sim.ccballaction", &legacy_params, &input, &ctx);

    assert_eq!(
        out_legacy.data, out_canonical.data,
        "Legacy alias 'Instability State' must resolve identically to canonical 'instability'"
    );
    assert_ne!(
        out_legacy.data, out_zero.data,
        "Legacy alias 'Instability State' must actively affect rendered pixels"
    );
}


#[test]
fn effect_catalog_gpu_accelerated_metadata_is_truthful_and_exposed_in_commands() {
    assert!(
        GPU_ACCELERATED_EFFECT_IDS.windows(2).all(|w| w[0] < w[1]),
        "GPU_ACCELERATED_EFFECT_IDS must stay strictly sorted for binary search"
    );

    let catalog = effect_catalog();
    let catalog_ids: HashSet<&str> = catalog.iter().map(|s| s.id.as_str()).collect();
    for &id in GPU_ACCELERATED_EFFECT_IDS {
        assert!(catalog_ids.contains(id), "GPU_ACCELERATED_EFFECT_IDS entry '{id}' missing from catalog");
    }

    let gpu_acc_ids: Vec<&str> = catalog.iter().filter(|s| s.gpu_accelerated).map(|s| s.id.as_str()).collect();
    let expected: HashSet<&str> = GPU_ACCELERATED_EFFECT_IDS.iter().copied().collect();
    let actual: HashSet<&str> = gpu_acc_ids.iter().copied().collect();
    assert_eq!(actual, expected, "EffectSpec::gpu_accelerated must match GPU_ACCELERATED_EFFECT_IDS exactly");
    for s in catalog {
        assert_eq!(s.gpu_accelerated, effect_is_gpu_accelerated(&s.id));
    }
    assert!(
        catalog.iter().filter(|s| s.ae_supports_gpu).count() > gpu_acc_ids.len(),
        "AE compatibility metadata must remain distinct from actual GpuEngine coverage"
    );

    let mut session = StudioSession::new();
    let glow = session
        .dispatch("effect.describe", json!({ "effect": "ec.stylize.glow" }))
        .expect("effect.describe glow");
    assert_eq!(glow["supportsGpu"].as_bool(), Some(true));
    assert_eq!(glow["gpuAccelerated"].as_bool(), Some(true));
    assert_eq!(glow["aeSupportsGpu"].as_bool(), Some(true));

    let tint = session
        .dispatch("effect.describe", json!({ "effect": "ec.color.tint" }))
        .expect("effect.describe tint");
    assert_eq!(tint["supportsGpu"].as_bool(), Some(false));
    assert_eq!(tint["gpuAccelerated"].as_bool(), Some(false));
    assert_eq!(tint["aeSupportsGpu"].as_bool(), Some(true));

    let list = session.dispatch("effect.catalog", json!({})).expect("effect.catalog");
    let listed_gpu = list["effects"]
        .as_array()
        .expect("effects array")
        .iter()
        .filter(|e| e["gpuAccelerated"].as_bool() == Some(true))
        .count();
    assert_eq!(listed_gpu, GPU_ACCELERATED_EFFECT_IDS.len());
}
