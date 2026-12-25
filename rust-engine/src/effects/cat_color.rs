//! Color Correction effects (40 built-in 32-bit float HDR grading, tone, LUT, and OCIO effects: `ec.color.*`).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f32::consts::PI;

use crate::effects::types::{
    EffectContext, EffectParamKind, EffectParamSpec, EffectSpec, param_bool, param_color,
    param_f32, param_i32, param_str, param_vec2, param_vec3,
};
use crate::model::{ImageF32, PropValue, linear_to_srgb_channel, srgb_to_linear_channel};

const CAT: &str = "Color Correction";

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

fn curves_param(id: &str, name: &str, default_json: &str) -> EffectParamSpec {
    EffectParamSpec {
        id: id.to_string(),
        name: name.to_string(),
        legacy_names: Vec::new(),
        kind: EffectParamKind::Curves,
        default: PropValue::Text(default_json.to_string()),
        min: None,
        max: None,
        unit: String::new(),
        options: Vec::new(),
    }
}

/// Returns all 40 Color Correction effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    let ocio_spaces = &[
        "Linear sRGB / Rec.709",
        "sRGB",
        "Rec.709 (2.4)",
        "ACEScg",
        "ACES2065-1",
        "ACEScct",
        "Rec.2020 Linear",
        "DCI-P3 Linear",
        "LogC3",
    ];
    let selective_ranges = [
        ("reds", "Reds"),
        ("yellows", "Yellows"),
        ("greens", "Greens"),
        ("cyans", "Cyans"),
        ("blues", "Blues"),
        ("magentas", "Magentas"),
        ("whites", "Whites"),
        ("neutrals", "Neutrals"),
        ("blacks", "Blacks"),
    ];
    let mut selective_params = vec![EffectParamSpec::popup(
        "method",
        "Method",
        0,
        &["Relative", "Absolute"],
    )];
    for (prefix, label) in selective_ranges {
        selective_params.push(EffectParamSpec::slider(
            &format!("{prefix}_cyan"),
            &format!("{label} Cyan"),
            0.0,
            -100.0,
            100.0,
            "%",
        ));
        selective_params.push(EffectParamSpec::slider(
            &format!("{prefix}_magenta"),
            &format!("{label} Magenta"),
            0.0,
            -100.0,
            100.0,
            "%",
        ));
        selective_params.push(EffectParamSpec::slider(
            &format!("{prefix}_yellow"),
            &format!("{label} Yellow"),
            0.0,
            -100.0,
            100.0,
            "%",
        ));
        selective_params.push(EffectParamSpec::slider(
            &format!("{prefix}_black"),
            &format!("{label} Black"),
            0.0,
            -100.0,
            100.0,
            "%",
        ));
    }

    let mut hue_sat_params = vec![
        EffectParamSpec::popup(
            "channel_control",
            "Channel Control",
            0,
            &["Master", "Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas"],
        ),
        EffectParamSpec::angle("master_hue", "Master Hue", 0.0),
        EffectParamSpec::slider("master_saturation", "Master Saturation", 0.0, -100.0, 100.0, ""),
        EffectParamSpec::slider("master_lightness", "Master Lightness", 0.0, -100.0, 100.0, ""),
    ];
    for (prefix, label) in [
        ("reds", "Reds"),
        ("yellows", "Yellows"),
        ("greens", "Greens"),
        ("cyans", "Cyans"),
        ("blues", "Blues"),
        ("magentas", "Magentas"),
    ] {
        hue_sat_params.push(EffectParamSpec::angle(
            &format!("{prefix}_hue"),
            &format!("{label} Hue"),
            0.0,
        ));
        hue_sat_params.push(EffectParamSpec::slider(
            &format!("{prefix}_saturation"),
            &format!("{label} Saturation"),
            0.0,
            -100.0,
            100.0,
            "",
        ));
        hue_sat_params.push(EffectParamSpec::slider(
            &format!("{prefix}_lightness"),
            &format!("{label} Lightness"),
            0.0,
            -100.0,
            100.0,
            "",
        ));
    }
    hue_sat_params.push(EffectParamSpec::checkbox("colorize", "Colorize", false));
    hue_sat_params.push(EffectParamSpec::angle("colorize_hue", "Colorize Hue", 0.0));
    hue_sat_params.push(EffectParamSpec::slider(
        "colorize_saturation",
        "Colorize Saturation",
        25.0,
        0.0,
        100.0,
        "",
    ));
    hue_sat_params.push(EffectParamSpec::slider(
        "colorize_lightness",
        "Colorize Lightness",
        0.0,
        -100.0,
        100.0,
        "",
    ));

    let mut levels_ic_params = Vec::with_capacity(27);
    for (prefix, label) in [
        ("rgb", "RGB"),
        ("red", "Red"),
        ("green", "Green"),
        ("blue", "Blue"),
        ("alpha", "Alpha"),
    ] {
        levels_ic_params.push(EffectParamSpec::slider(
            &format!("{prefix}_input_black"),
            &format!("{label} Input Black"),
            0.0,
            0.0,
            1.0,
            "",
        ));
        levels_ic_params.push(EffectParamSpec::slider(
            &format!("{prefix}_input_white"),
            &format!("{label} Input White"),
            1.0,
            0.0,
            1.0,
            "",
        ));
        levels_ic_params.push(EffectParamSpec::slider(
            &format!("{prefix}_gamma"),
            &format!("{label} Gamma"),
            1.0,
            0.01,
            10.0,
            "",
        ));
        levels_ic_params.push(EffectParamSpec::slider(
            &format!("{prefix}_output_black"),
            &format!("{label} Output Black"),
            0.0,
            0.0,
            1.0,
            "",
        ));
        levels_ic_params.push(EffectParamSpec::slider(
            &format!("{prefix}_output_white"),
            &format!("{label} Output White"),
            1.0,
            0.0,
            1.0,
            "",
        ));
    }
    levels_ic_params.push(EffectParamSpec::checkbox(
        "clip_to_output_black",
        "Clip To Output Black",
        false,
    ));
    levels_ic_params.push(EffectParamSpec::checkbox(
        "clip_to_output_white",
        "Clip To Output White",
        false,
    ));

    vec![
        // 1. Auto Color
        make_spec(
            "ec.color.autocolor",
            "Auto Color",
            vec![
                EffectParamSpec::slider("temporal_smoothing", "Temporal Smoothing", 0.0, 0.0, 10.0, "s"),
                EffectParamSpec::checkbox("scene_detect", "Scene Detect", false),
                EffectParamSpec::slider("black_clip", "Black Clip", 0.1, 0.0, 50.0, "%"),
                EffectParamSpec::slider("white_clip", "White Clip", 0.1, 0.0, 50.0, "%"),
                EffectParamSpec::checkbox("snap_neutral_midtones", "Snap Neutral Midtones", true),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 2. Auto Contrast
        make_spec(
            "ec.color.autocontrast",
            "Auto Contrast",
            vec![
                EffectParamSpec::slider("temporal_smoothing", "Temporal Smoothing", 0.0, 0.0, 10.0, "s"),
                EffectParamSpec::checkbox("scene_detect", "Scene Detect", false),
                EffectParamSpec::slider("black_clip", "Black Clip", 0.1, 0.0, 50.0, "%"),
                EffectParamSpec::slider("white_clip", "White Clip", 0.1, 0.0, 50.0, "%"),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 3. Auto Levels
        make_spec(
            "ec.color.autolevels",
            "Auto Levels",
            vec![
                EffectParamSpec::slider("temporal_smoothing", "Temporal Smoothing", 0.0, 0.0, 10.0, "s"),
                EffectParamSpec::checkbox("scene_detect", "Scene Detect", false),
                EffectParamSpec::slider("black_clip", "Black Clip", 0.1, 0.0, 50.0, "%"),
                EffectParamSpec::slider("white_clip", "White Clip", 0.1, 0.0, 50.0, "%"),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 4. Black & White
        make_spec(
            "ec.color.blackwhite",
            "Black & White",
            vec![
                EffectParamSpec::slider("reds", "Reds", 40.0, -200.0, 300.0, "%"),
                EffectParamSpec::slider("yellows", "Yellows", 60.0, -200.0, 300.0, "%"),
                EffectParamSpec::slider("greens", "Greens", 40.0, -200.0, 300.0, "%"),
                EffectParamSpec::slider("cyans", "Cyans", 60.0, -200.0, 300.0, "%"),
                EffectParamSpec::slider("blues", "Blues", 20.0, -200.0, 300.0, "%"),
                EffectParamSpec::slider("magentas", "Magentas", 80.0, -200.0, 300.0, "%"),
                EffectParamSpec::checkbox("tint", "Tint", false),
                EffectParamSpec::color("tint_color", "Tint Color", [0.88, 0.78, 0.62, 1.0]),
            ],
        ),
        // 5. Brightness & Contrast
        make_spec(
            "ec.color.brightnesscontrast",
            "Brightness & Contrast",
            vec![
                EffectParamSpec::slider("brightness", "Brightness", 0.0, -150.0, 150.0, ""),
                EffectParamSpec::slider("contrast", "Contrast", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::checkbox("use_legacy", "Use Legacy", false),
            ],
        ),
        // 6. Broadcast Colors
        make_spec(
            "ec.color.broadcast",
            "Broadcast Colors",
            vec![
                EffectParamSpec::popup("color_television", "Color Television", 0, &["NTSC", "PAL"]),
                EffectParamSpec::popup(
                    "how_to_make_color_safe",
                    "How to Make Color Safe",
                    0,
                    &["Reduce Luminance", "Reduce Saturation", "Key Out Unsafe", "Key Out Safe"],
                ),
                EffectParamSpec::slider("maximum_signal_amplitude", "Maximum Signal Amplitude (IRE)", 110.0, 100.0, 120.0, "IRE"),
            ],
        ),
        // 7. Change Color
        make_spec(
            "ec.color.changecolor",
            "Change Color",
            vec![
                EffectParamSpec::popup("view", "View", 0, &["Corrected Layer", "Color Correction Mask"]),
                EffectParamSpec::angle("hue_transform", "Hue Transform", 0.0),
                EffectParamSpec::slider("lightness_transform", "Lightness Transform", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("saturation_transform", "Saturation Transform", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::color("color_to_change", "Color To Change", [0.0, 0.5, 1.0, 1.0]),
                EffectParamSpec::slider("matching_tolerance", "Matching Tolerance", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("matching_softness", "Matching Softness", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("match_colors", "Match Colors", 0, &["Using RGB", "Using Hue", "Using Chroma"]),
                EffectParamSpec::checkbox("invert_mask", "Invert Color Correction Mask", false),
            ],
        ),
        // 8. Change to Color
        make_spec(
            "ec.color.changetocolor",
            "Change to Color",
            vec![
                EffectParamSpec::color("from_color", "From", [0.0, 0.5, 1.0, 1.0]),
                EffectParamSpec::color("to_color", "To", [1.0, 0.2, 0.2, 1.0]),
                EffectParamSpec::popup(
                    "change",
                    "Change",
                    0,
                    &["Hue", "Hue & Lightness", "Hue & Saturation", "Hue, Lightness & Saturation"],
                ),
                EffectParamSpec::popup(
                    "change_by",
                    "Change By",
                    0,
                    &["Transforming to Color", "Setting to Color"],
                ),
                EffectParamSpec::slider("tolerance_hue", "Tolerance Hue", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("tolerance_lightness", "Tolerance Lightness", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("tolerance_saturation", "Tolerance Saturation", 20.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("softness", "Softness", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("view_correction_matte", "View Correction Matte", false),
            ],
        ),
        // 9. Channel Mixer
        make_spec(
            "ec.color.channelmixer",
            "Channel Mixer",
            vec![
                EffectParamSpec::slider("red_red", "Red-Red", 100.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("red_green", "Red-Green", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("red_blue", "Red-Blue", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("red_const", "Red-Const", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("green_red", "Green-Red", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("green_green", "Green-Green", 100.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("green_blue", "Green-Blue", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("green_const", "Green-Const", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("blue_red", "Blue-Red", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("blue_green", "Blue-Green", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("blue_blue", "Blue-Blue", 100.0, -200.0, 200.0, "%"),
                EffectParamSpec::slider("blue_const", "Blue-Const", 0.0, -200.0, 200.0, "%"),
                EffectParamSpec::checkbox("monochrome", "Monochrome", false),
            ],
        ),
        // 10. Channel Offset
        make_spec(
            "ec.color.cccoloroffset",
            "Channel Offset",
            vec![
                EffectParamSpec::slider("red_phase", "Red Phase", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("green_phase", "Green Phase", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("blue_phase", "Blue Phase", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("red_amplitude", "Red Amplitude", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("green_amplitude", "Green Amplitude", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("blue_amplitude", "Blue Amplitude", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::popup("overflow_mode", "Overflow Mode", 0, &["Wrap", "Mirror", "Clamp", "Unclamped (HDR)"]),
            ],
        ),
        // 11. Color Balance
        make_spec(
            "ec.color.colorbalance",
            "Color Balance",
            vec![
                EffectParamSpec::slider("shadow_red", "Shadow Red Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("shadow_green", "Shadow Green Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("shadow_blue", "Shadow Blue Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("midtone_red", "Midtone Red Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("midtone_green", "Midtone Green Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("midtone_blue", "Midtone Blue Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("highlight_red", "Highlight Red Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("highlight_green", "Highlight Green Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("highlight_blue", "Highlight Blue Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::checkbox("preserve_luminosity", "Preserve Luminosity", true),
            ],
        ),
        // 12. Color Balance (HLS)
        make_spec(
            "ec.color.colorbalancehls",
            "Color Balance (HLS)",
            vec![
                EffectParamSpec::angle("hue", "Hue", 0.0),
                EffectParamSpec::slider("lightness", "Lightness", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("saturation", "Saturation", 0.0, -100.0, 100.0, ""),
            ],
        ),
        // 13. Color Grading (Lumetri)
        make_spec(
            "ec.color.lumetri",
            "Color Grading",
            vec![
                EffectParamSpec::slider("temperature", "Temperature", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("tint", "Tint", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("exposure", "Exposure", 0.0, -5.0, 5.0, "EV"),
                EffectParamSpec::slider("contrast", "Contrast", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("highlights", "Highlights", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("shadows", "Shadows", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("whites", "Whites", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("blacks", "Blacks", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("faded_film", "Faded Film", 0.0, 0.0, 100.0, ""),
                EffectParamSpec::slider("vibrance", "Vibrance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("saturation", "Saturation", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::color("shadow_tint", "Shadow Tint", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::color("midtone_tint", "Midtone Tint", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::color("highlight_tint", "Highlight Tint", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::slider("tint_balance", "Tint Balance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("vignette_amount", "Vignette Amount", 0.0, -5.0, 5.0, ""),
                EffectParamSpec::slider("vignette_midpoint", "Vignette Midpoint", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("vignette_roundness", "Vignette Roundness", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("vignette_feather", "Vignette Feather", 50.0, 0.0, 100.0, "%"),
            ],
        ),
        // 14. Color Link
        make_spec(
            "ec.color.colorlink",
            "Color Link",
            vec![
                EffectParamSpec::layer_ref("source_layer", "Source Layer"),
                EffectParamSpec::popup(
                    "sample_op",
                    "Sample Op",
                    0,
                    &["Average", "Median", "Max", "Min", "Alpha Weighted Average"],
                ),
                EffectParamSpec::checkbox("stencil_original_alpha", "Stencil Original Alpha", true),
                EffectParamSpec::popup(
                    "blend_mode",
                    "Blending Mode",
                    0,
                    &["Fill", "Multiply", "Screen", "Overlay", "Color", "Add"],
                ),
                EffectParamSpec::slider("opacity", "Opacity", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        // 15. Color Neutralizer
        make_spec(
            "ec.color.cccolorneutralizer",
            "Color Neutralizer",
            vec![
                EffectParamSpec::color("shadows_color", "Shadows", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::color("midtones_color", "Midtones", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::color("highlights_color", "Highlights", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("shadows_amount", "Shadows Amount", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("midtones_amount", "Midtones Amount", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("highlights_amount", "Highlights Amount", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("rebuild_luminance", "Rebuild Luminance", true),
            ],
        ),
        // 16. Color Stabilizer
        make_spec(
            "ec.color.colorstabilizer",
            "Color Stabilizer",
            vec![
                EffectParamSpec::popup(
                    "stabilize",
                    "Stabilize",
                    2,
                    &["Brightness", "Brightness & Contrast", "Brightness, Contrast & Color"],
                ),
                EffectParamSpec::point2d("black_point", "Black Point", 0.0, 0.0),
                EffectParamSpec::point2d("mid_point", "Mid Point", 0.5, 0.5),
                EffectParamSpec::point2d("white_point", "White Point", 1.0, 1.0),
                EffectParamSpec::color("target_black", "Target Black", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::color("target_mid", "Target Mid", [0.5, 0.5, 0.5, 1.0]),
                EffectParamSpec::color("target_white", "Target White", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("sample_size", "Sample Size", 5.0, 1.0, 50.0, "px"),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 17. Colorama
        make_spec(
            "ec.color.colorama",
            "Colorama",
            vec![
                EffectParamSpec::popup(
                    "get_phase_from",
                    "Get Phase From",
                    0,
                    &["Intensity", "Red", "Green", "Blue", "Hue", "Saturation", "Lightness", "Alpha"],
                ),
                EffectParamSpec::angle("phase_shift", "Phase Shift", 0.0),
                EffectParamSpec::slider("cycle_repetitions", "Cycle Repetitions", 1.0, 0.01, 20.0, ""),
                EffectParamSpec::popup(
                    "output_cycle",
                    "Use Preset Palette",
                    0,
                    &["Hue Cycle", "Fire", "Ramp Gray", "Solarize", "Caribbean", "Sunset", "Neon", "Custom"],
                ),
                EffectParamSpec::color("custom_color_1", "Custom Color 1", [0.05, 0.02, 0.25, 1.0]),
                EffectParamSpec::color("custom_color_2", "Custom Color 2", [0.85, 0.20, 0.12, 1.0]),
                EffectParamSpec::color("custom_color_3", "Custom Color 3", [1.0, 0.92, 0.25, 1.0]),
                EffectParamSpec::checkbox("interpolate_palette", "Interpolate Palette", true),
                EffectParamSpec::checkbox("wrap_repetitions", "Wrap Repetitions", true),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 18. Convolution Kernel
        make_spec(
            "ec.color.cckernel",
            "Convolution Kernel",
            vec![
                EffectParamSpec::slider("k00", "Kernel (0,0)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k01", "Kernel (0,1)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k02", "Kernel (0,2)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k10", "Kernel (1,0)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k11", "Kernel (1,1)", 1.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k12", "Kernel (1,2)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k20", "Kernel (2,0)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k21", "Kernel (2,1)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("k22", "Kernel (2,2)", 0.0, -20.0, 20.0, ""),
                EffectParamSpec::slider("divisor", "Divisor", 1.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("offset", "Offset", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::checkbox("normalize", "Normalize", false),
                EffectParamSpec::checkbox("affect_alpha", "Affect Alpha", false),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 19. Curves
        make_spec(
            "ec.color.curves",
            "Curves",
            vec![
                EffectParamSpec::popup("channel", "Channel", 0, &["RGB", "Red", "Green", "Blue", "Alpha"]),
                curves_param("curve_points", "Curve Points", "[[0.0,0.0],[0.25,0.25],[0.5,0.5],[0.75,0.75],[1.0,1.0]]"),
                EffectParamSpec::slider("black_point", "Black Point", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("shadow_out", "Shadows Output", 0.25, 0.0, 1.0, ""),
                EffectParamSpec::slider("midtone_out", "Midtones Output", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("highlight_out", "Highlights Output", 0.75, 0.0, 1.0, ""),
                EffectParamSpec::slider("white_point", "White Point", 1.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("red_mid", "Red Midtone", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("green_mid", "Green Midtone", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("blue_mid", "Blue Midtone", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("alpha_mid", "Alpha Midtone", 0.5, 0.0, 1.0, ""),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 20. Equalize
        make_spec(
            "ec.color.equalize",
            "Equalize",
            vec![
                EffectParamSpec::popup("equalize", "Equalize", 0, &["RGB", "Brightness", "Photoshop Style"]),
                EffectParamSpec::slider("amount", "Amount to Equalize", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        // 21. Exposure
        make_spec(
            "ec.color.exposure",
            "Exposure",
            vec![
                EffectParamSpec::slider("master_exposure", "Exposure", 0.0, -20.0, 20.0, "EV"),
                EffectParamSpec::slider("master_offset", "Offset", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("master_gamma", "Gamma Correction", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("red_exposure", "Red Exposure", 0.0, -20.0, 20.0, "EV"),
                EffectParamSpec::slider("red_offset", "Red Offset", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("red_gamma", "Red Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("green_exposure", "Green Exposure", 0.0, -20.0, 20.0, "EV"),
                EffectParamSpec::slider("green_offset", "Green Offset", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("green_gamma", "Green Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("blue_exposure", "Blue Exposure", 0.0, -20.0, 20.0, "EV"),
                EffectParamSpec::slider("blue_offset", "Blue Offset", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("blue_gamma", "Blue Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::checkbox("bypass_linear_light", "Bypass Linear Light", false),
            ],
        ),
        // 22. Gamma/Pedestal/Gain
        make_spec(
            "ec.color.gammapedestalgain",
            "Gamma/Pedestal/Gain",
            vec![
                EffectParamSpec::slider("black_stretch", "Black Stretch", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("red_gamma", "Red Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("red_pedestal", "Red Pedestal", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("red_gain", "Red Gain", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("green_gamma", "Green Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("green_pedestal", "Green Pedestal", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("green_gain", "Green Gain", 1.0, 0.0, 10.0, ""),
                EffectParamSpec::slider("blue_gamma", "Blue Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("blue_pedestal", "Blue Pedestal", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("blue_gain", "Blue Gain", 1.0, 0.0, 10.0, ""),
            ],
        ),
        // 23. Hue/Saturation
        make_spec("ec.color.huesaturation", "Hue/Saturation", hue_sat_params),
        // 24. Leave Color
        make_spec(
            "ec.color.leavecolor",
            "Leave Color",
            vec![
                EffectParamSpec::slider("amount_to_decolor", "Amount to Decolor", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::color("color_to_leave", "Color to Leave", [1.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::slider("tolerance", "Tolerance", 15.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("edge_softness", "Edge Softness", 10.0, 0.0, 100.0, "%"),
                EffectParamSpec::popup("match_colors", "Match Colors", 0, &["Using RGB", "Using Hue"]),
            ],
        ),
        // 25. Levels
        make_spec(
            "ec.color.levels",
            "Levels",
            vec![
                EffectParamSpec::popup("channel", "Channel", 0, &["RGB", "Red", "Green", "Blue", "Alpha"]),
                EffectParamSpec::slider("input_black", "Input Black", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("input_white", "Input White", 1.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("gamma", "Gamma", 1.0, 0.01, 10.0, ""),
                EffectParamSpec::slider("output_black", "Output Black", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("output_white", "Output White", 1.0, 0.0, 1.0, ""),
                EffectParamSpec::checkbox("clip_to_output_black", "Clip To Output Black", false),
                EffectParamSpec::checkbox("clip_to_output_white", "Clip To Output White", false),
            ],
        ),
        // 26. Levels (Individual Controls)
        make_spec("ec.color.levelsic", "Levels (Individual Controls)", levels_ic_params),
        // 27. Multi-Tone Tint
        make_spec(
            "ec.color.cctoner",
            "Multi-Tone Tint",
            vec![
                EffectParamSpec::popup("tones", "Tones", 1, &["Duotone", "Tritone", "Pentone"]),
                EffectParamSpec::color("highlights", "Highlights", [1.0, 0.96, 0.88, 1.0]),
                EffectParamSpec::color("brights", "Brights", [0.85, 0.72, 0.55, 1.0]),
                EffectParamSpec::color("midtones", "Midtones", [0.55, 0.42, 0.30, 1.0]),
                EffectParamSpec::color("darktones", "Darktones", [0.25, 0.16, 0.12, 1.0]),
                EffectParamSpec::color("shadows", "Shadows", [0.04, 0.02, 0.02, 1.0]),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 28. OCIO CDL Transform
        make_spec(
            "ec.color.ociocdl",
            "OCIO CDL Transform",
            vec![
                EffectParamSpec::point3d("slope", "Slope (RGB)", 1.0, 1.0, 1.0),
                EffectParamSpec::point3d("offset", "Offset (RGB)", 0.0, 0.0, 0.0),
                EffectParamSpec::point3d("power", "Power (RGB)", 1.0, 1.0, 1.0),
                EffectParamSpec::slider("saturation", "Saturation", 1.0, 0.0, 4.0, ""),
                EffectParamSpec::popup("direction", "Direction", 0, &["Forward", "Inverse"]),
                EffectParamSpec::popup("style", "Style", 0, &["ASC CDL v1.2", "No Clamp (HDR)"]),
            ],
        ),
        // 29. OCIO Color Space Transform
        make_spec(
            "ec.color.ociocolorspace",
            "OCIO Color Space Transform",
            vec![
                EffectParamSpec::popup("input_space", "Input Color Space", 0, ocio_spaces),
                EffectParamSpec::popup("output_space", "Output Color Space", 1, ocio_spaces),
            ],
        ),
        // 30. OCIO Display Transform
        make_spec(
            "ec.color.ociodisplay",
            "OCIO Display Transform",
            vec![
                EffectParamSpec::popup(
                    "input_space",
                    "Input Color Space",
                    1,
                    &["ACEScg", "Linear sRGB / Rec.709", "ACEScct", "LogC3"],
                ),
                EffectParamSpec::popup("display", "Display", 0, &["sRGB", "Rec.709", "Display P3", "Rec.2020 PQ"]),
                EffectParamSpec::popup(
                    "view",
                    "View",
                    0,
                    &["ACES 1.0 SDR-video", "AgX", "Filmic", "Raw", "Un-tone-mapped"],
                ),
                EffectParamSpec::slider("exposure", "Exposure", 0.0, -6.0, 6.0, "EV"),
                EffectParamSpec::slider("gamma", "Gamma", 1.0, 0.1, 4.0, ""),
            ],
        ),
        // 31. OCIO File Transform
        make_spec(
            "ec.color.ociofile",
            "OCIO File Transform",
            vec![
                EffectParamSpec::text("file_path", "LUT File Path (.cube)", ""),
                EffectParamSpec::popup(
                    "lut_preset",
                    "Built-in LUT Preset",
                    0,
                    &["Identity", "Warm Film 2383", "Teal & Orange", "Bleach Bypass", "Noir High Contrast", "Pastel Fade"],
                ),
                EffectParamSpec::popup("interpolation", "Interpolation", 0, &["Tetrahedral", "Trilinear", "Nearest"]),
                EffectParamSpec::popup("direction", "Direction", 0, &["Forward", "Inverse"]),
                EffectParamSpec::slider("intensity", "Intensity", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        // 32. OCIO Look Transform
        make_spec(
            "ec.color.ociolook",
            "OCIO Look Transform",
            vec![
                EffectParamSpec::popup("working_space", "Working Space", 1, &["ACEScg", "Linear sRGB / Rec.709", "ACEScct"]),
                EffectParamSpec::popup(
                    "look",
                    "Look",
                    1,
                    &["None", "Punchy Contrast", "Warm Kodak Print", "Cool Fuji", "Golden Hour", "Cyan Shadows", "Monochrome Film"],
                ),
                EffectParamSpec::popup("direction", "Direction", 0, &["Forward", "Inverse"]),
                EffectParamSpec::slider("strength", "Strength", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        // 33. PS Arbitrary Map
        make_spec(
            "ec.color.psarbitrarymap",
            "PS Arbitrary Map",
            vec![
                EffectParamSpec::slider("phase", "Phase", 0.0, 0.0, 1.0, ""),
                EffectParamSpec::slider("frequency", "Frequency", 1.0, 0.25, 8.0, ""),
                EffectParamSpec::popup(
                    "waveform",
                    "Map Curve",
                    0,
                    &["Solarize", "Sine Wave", "Sawtooth", "Triangle", "Posterize Steps", "Invert Midtones"],
                ),
                EffectParamSpec::popup("apply_phase_to", "Apply Phase To", 0, &["RGB", "Luminance", "Red", "Green", "Blue"]),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 34. Photo Filter
        make_spec(
            "ec.color.photofilter",
            "Photo Filter",
            vec![
                EffectParamSpec::popup(
                    "filter",
                    "Filter",
                    0,
                    &[
                        "Warming Filter (85)",
                        "Warming Filter (LBA)",
                        "Warming Filter (81)",
                        "Cooling Filter (80)",
                        "Cooling Filter (LBB)",
                        "Cooling Filter (82)",
                        "Red",
                        "Orange",
                        "Yellow",
                        "Green",
                        "Cyan",
                        "Blue",
                        "Violet",
                        "Magenta",
                        "Sepia",
                        "Deep Red",
                        "Deep Blue",
                        "Deep Emerald",
                        "Deep Yellow",
                        "Underwater",
                        "Custom",
                    ],
                ),
                EffectParamSpec::color("color", "Color", [0.925, 0.541, 0.0, 1.0]),
                EffectParamSpec::slider("density", "Density", 25.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("preserve_luminosity", "Preserve Luminosity", true),
            ],
        ),
        // 35. Selective Color
        make_spec("ec.color.selectivecolor", "Selective Color", selective_params),
        // 36. Shadow/Highlight
        make_spec(
            "ec.color.shadowhighlight",
            "Shadow/Highlight",
            vec![
                EffectParamSpec::checkbox("auto_amounts", "Auto Amounts", false),
                EffectParamSpec::slider("shadow_amount", "Shadow Amount", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("highlight_amount", "Highlight Amount", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("shadow_tonal_width", "Shadow Tonal Width", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("shadow_radius", "Shadow Radius", 30.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("highlight_tonal_width", "Highlight Tonal Width", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("highlight_radius", "Highlight Radius", 30.0, 0.0, 200.0, "px"),
                EffectParamSpec::slider("color_correction", "Color Correction", 20.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("midtone_contrast", "Midtone Contrast", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("black_clip", "Black Clip", 0.01, 0.0, 50.0, "%"),
                EffectParamSpec::slider("white_clip", "White Clip", 0.01, 0.0, 50.0, "%"),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 37. Tint
        make_spec(
            "ec.color.tint",
            "Tint",
            vec![
                EffectParamSpec::color("map_black_to", "Map Black To", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::color("map_white_to", "Map White To", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::slider("amount_to_tint", "Amount to Tint", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        // 38. Tritone
        make_spec(
            "ec.color.tritone",
            "Tritone",
            vec![
                EffectParamSpec::color("highlights", "Highlights", [1.0, 1.0, 1.0, 1.0]),
                EffectParamSpec::color("midtones", "Midtones", [0.55, 0.38, 0.22, 1.0]),
                EffectParamSpec::color("shadows", "Shadows", [0.0, 0.0, 0.0, 1.0]),
                EffectParamSpec::slider("blend_with_original", "Blend With Original", 0.0, 0.0, 100.0, "%"),
            ],
        ),
        // 39. Vibrance
        make_spec(
            "ec.color.vibrance",
            "Vibrance",
            vec![
                EffectParamSpec::slider("vibrance", "Vibrance", 0.0, -100.0, 100.0, ""),
                EffectParamSpec::slider("saturation", "Saturation", 0.0, -100.0, 100.0, ""),
            ],
        ),
        // 40. Video Limiter
        make_spec(
            "ec.color.videolimiter",
            "Video Limiter",
            vec![
                EffectParamSpec::slider("clip_level", "Clip Level (IRE)", 103.0, 100.0, 115.0, "IRE"),
                EffectParamSpec::popup("compression_before_clip", "Compression Before Clip", 1, &["None", "3%", "5%", "10%", "20%"]),
                EffectParamSpec::popup("reduction_method", "Reduction Method", 0, &["Smart Limit", "Chroma", "Luma", "Chroma and Luma"]),
                EffectParamSpec::checkbox("gamut_warning", "Gamut Warning", false),
                EffectParamSpec::popup("color_space", "Color Space", 0, &["Rec.709", "Rec.601", "Rec.2020"]),
            ],
        ),
    ]
}

/// Evaluates one of the 40 Color Correction effects in 32-bit float HDR.
pub fn apply(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    if !is_color_effect(effect_id) {
        return None;
    }
    if input.is_empty() {
        return Some(input.clone());
    }
    let out = match effect_id {
        "ec.color.autocolor" => apply_auto_color(params, input),
        "ec.color.autocontrast" => apply_auto_contrast(params, input),
        "ec.color.autolevels" => apply_auto_levels(params, input),
        "ec.color.blackwhite" => apply_black_white(params, input),
        "ec.color.brightnesscontrast" => apply_brightness_contrast(params, input),
        "ec.color.broadcast" => apply_broadcast_colors(params, input),
        "ec.color.changecolor" => apply_change_color(params, input),
        "ec.color.changetocolor" => apply_change_to_color(params, input),
        "ec.color.channelmixer" => apply_channel_mixer(params, input),
        "ec.color.cccoloroffset" => apply_channel_offset(params, input),
        "ec.color.colorbalance" => apply_color_balance(params, input),
        "ec.color.colorbalancehls" => apply_color_balance_hls(params, input),
        "ec.color.lumetri" => apply_lumetri(params, input),
        "ec.color.colorlink" => apply_color_link(params, input, ctx),
        "ec.color.cccolorneutralizer" => apply_color_neutralizer(params, input),
        "ec.color.colorstabilizer" => apply_color_stabilizer(params, input),
        "ec.color.colorama" => apply_colorama(params, input),
        "ec.color.cckernel" => apply_convolution_kernel(params, input),
        "ec.color.curves" => apply_curves(params, input),
        "ec.color.equalize" => apply_equalize(params, input),
        "ec.color.exposure" => apply_exposure(params, input),
        "ec.color.gammapedestalgain" => apply_gamma_pedestal_gain(params, input),
        "ec.color.huesaturation" => apply_hue_saturation(params, input),
        "ec.color.leavecolor" => apply_leave_color(params, input),
        "ec.color.levels" => apply_levels(params, input),
        "ec.color.levelsic" => apply_levels_ic(params, input),
        "ec.color.cctoner" => apply_multi_tone_tint(params, input),
        "ec.color.ociocdl" => apply_ocio_cdl(params, input),
        "ec.color.ociocolorspace" => apply_ocio_color_space(params, input),
        "ec.color.ociodisplay" => apply_ocio_display(params, input),
        "ec.color.ociofile" => apply_ocio_file(params, input),
        "ec.color.ociolook" => apply_ocio_look(params, input),
        "ec.color.psarbitrarymap" => apply_ps_arbitrary_map(params, input),
        "ec.color.photofilter" => apply_photo_filter(params, input),
        "ec.color.selectivecolor" => apply_selective_color(params, input),
        "ec.color.shadowhighlight" => apply_shadow_highlight(params, input),
        "ec.color.tint" => apply_tint(params, input),
        "ec.color.tritone" => apply_tritone(params, input),
        "ec.color.vibrance" => apply_vibrance(params, input),
        "ec.color.videolimiter" => apply_video_limiter(params, input),
        _ => return None,
    };
    Some(out)
}

fn is_color_effect(id: &str) -> bool {
    matches!(
        id,
        "ec.color.autocolor"
            | "ec.color.autocontrast"
            | "ec.color.autolevels"
            | "ec.color.blackwhite"
            | "ec.color.brightnesscontrast"
            | "ec.color.broadcast"
            | "ec.color.changecolor"
            | "ec.color.changetocolor"
            | "ec.color.channelmixer"
            | "ec.color.cccoloroffset"
            | "ec.color.colorbalance"
            | "ec.color.colorbalancehls"
            | "ec.color.lumetri"
            | "ec.color.colorlink"
            | "ec.color.cccolorneutralizer"
            | "ec.color.colorstabilizer"
            | "ec.color.colorama"
            | "ec.color.cckernel"
            | "ec.color.curves"
            | "ec.color.equalize"
            | "ec.color.exposure"
            | "ec.color.gammapedestalgain"
            | "ec.color.huesaturation"
            | "ec.color.leavecolor"
            | "ec.color.levels"
            | "ec.color.levelsic"
            | "ec.color.cctoner"
            | "ec.color.ociocdl"
            | "ec.color.ociocolorspace"
            | "ec.color.ociodisplay"
            | "ec.color.ociofile"
            | "ec.color.ociolook"
            | "ec.color.psarbitrarymap"
            | "ec.color.photofilter"
            | "ec.color.selectivecolor"
            | "ec.color.shadowhighlight"
            | "ec.color.tint"
            | "ec.color.tritone"
            | "ec.color.vibrance"
            | "ec.color.videolimiter"
    )
}

// ---------------------------------------------------------------------------
// Core HDR color math utilities
// ---------------------------------------------------------------------------

#[inline]
fn luma709(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[inline]
fn sanitize(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn signed_pow(v: f32, exp: f32) -> f32 {
    if !v.is_finite() || !exp.is_finite() {
        return 0.0;
    }
    if v == 0.0 {
        0.0
    } else {
        v.signum() * v.abs().powf(exp)
    }
}

#[inline]
fn blend_with_orig_rgb(orig: [f32; 3], proc_rgb: [f32; 3], blend_orig: f32) -> [f32; 3] {
    let b = blend_orig.clamp(0.0, 1.0);
    [
        lerp(proc_rgb[0], orig[0], b),
        lerp(proc_rgb[1], orig[1], b),
        lerp(proc_rgb[2], orig[2], b),
    ]
}

#[inline]
fn map_pixels(input: &ImageF32, mut f: impl FnMut([f32; 4]) -> [f32; 4]) -> ImageF32 {
    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(4) {
        let res = f([px[0], px[1], px[2], px[3]]);
        px[0] = sanitize(res[0]);
        px[1] = sanitize(res[1]);
        px[2] = sanitize(res[2]);
        px[3] = sanitize(res[3]);
    }
    out
}

/// Converts SDR `[0..1]` RGB to HSL `(hue_deg in [0,360), sat in [0,1], light in [0,1])`.
#[inline]
fn rgb_to_hsl_sdr(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let l = 0.5 * (max_c + min_c);
    let d = max_c - min_c;
    if d <= 1e-7 {
        return (0.0, 0.0, l);
    }
    let denom = 1.0 - (2.0 * l - 1.0).abs();
    let s = if denom > 1e-7 { (d / denom).clamp(0.0, 1.0) } else { 0.0 };
    let mut h = if (max_c - r).abs() <= 1e-7 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max_c - g).abs() <= 1e-7 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h = (h * 60.0).rem_euclid(360.0);
    (h, s, l)
}

/// Converts HSL `(hue_deg, sat, light)` to SDR RGB.
#[inline]
fn hsl_to_rgb_sdr(h_deg: f32, s: f32, l: f32) -> [f32; 3] {
    let h = h_deg.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - 0.5 * c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r1 + m, g1 + m, b1 + m]
}

/// HDR-preserving RGB -> `(h_deg, s, l, hdr_scale, neg_floor)` decomposition.
#[inline]
fn rgb_to_hsl_hdr(r: f32, g: f32, b: f32) -> (f32, f32, f32, f32, f32) {
    let floor = r.min(g).min(b).min(0.0);
    let rr = r - floor;
    let gg = g - floor;
    let bb = b - floor;
    let scale = rr.max(gg).max(bb).max(1.0);
    let (h, s, l) = rgb_to_hsl_sdr(rr / scale, gg / scale, bb / scale);
    (h, s, l, scale, floor)
}

#[inline]
fn hsl_to_rgb_hdr(h_deg: f32, s: f32, l: f32, scale: f32, floor: f32) -> [f32; 3] {
    let rgb = hsl_to_rgb_sdr(h_deg, s, l);
    [rgb[0] * scale + floor, rgb[1] * scale + floor, rgb[2] * scale + floor]
}

#[inline]
fn hue_distance_deg(h1: f32, h2: f32) -> f32 {
    let d = (h1 - h2).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Computes `(low, high)` percentiles (`lo_pct`, `hi_pct` in `0..=50`) in O(N) average time.
fn compute_percentiles(values: &mut [f32], lo_pct: f32, hi_pct: f32) -> (f32, f32) {
    if values.is_empty() {
        return (0.0, 1.0);
    }
    let n = values.len();
    let lo_idx = ((lo_pct.clamp(0.0, 49.9) / 100.0) * (n.saturating_sub(1)) as f32).round() as usize;
    let hi_idx = (((100.0 - hi_pct.clamp(0.0, 49.9)) / 100.0) * (n.saturating_sub(1)) as f32).round() as usize;
    let lo_idx = lo_idx.min(n - 1);
    let hi_idx = hi_idx.max(lo_idx).min(n - 1);

    let (_, lo_val, _) = values.select_nth_unstable_by(lo_idx, f32::total_cmp);
    let lo = *lo_val;
    let (_, hi_val, _) = values.select_nth_unstable_by(hi_idx, f32::total_cmp);
    let hi = *hi_val;
    (lo, hi)
}

fn param_layer_ref(params: &HashMap<String, PropValue>, key: &str) -> Option<u64> {
    params.get(key).and_then(|v| v.as_layer_ref())
}

// ---------------------------------------------------------------------------
// 1, 2, 3. Auto Color, Auto Contrast, Auto Levels
// ---------------------------------------------------------------------------

fn apply_auto_color(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let black_clip = param_f32(params, "black_clip", 0.1).clamp(0.0, 49.0);
    let white_clip = param_f32(params, "white_clip", 0.1).clamp(0.0, 49.0);
    let snap_mid = param_bool(params, "snap_neutral_midtones", true);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let count = input.pixel_count();
    let mut rs = Vec::with_capacity(count);
    let mut gs = Vec::with_capacity(count);
    let mut bs = Vec::with_capacity(count);
    for px in input.data.chunks_exact(4) {
        if px[0].is_finite() {
            rs.push(px[0]);
        }
        if px[1].is_finite() {
            gs.push(px[1]);
        }
        if px[2].is_finite() {
            bs.push(px[2]);
        }
    }
    let (r_lo, r_hi) = compute_percentiles(&mut rs, black_clip, white_clip);
    let (g_lo, g_hi) = compute_percentiles(&mut gs, black_clip, white_clip);
    let (b_lo, b_hi) = compute_percentiles(&mut bs, black_clip, white_clip);

    let r_span = (r_hi - r_lo).max(1e-5);
    let g_span = (g_hi - g_lo).max(1e-5);
    let b_span = (b_hi - b_lo).max(1e-5);

    // Optional neutral midtone snapping via per-channel gamma power.
    let mut gamma = [1.0_f32; 3];
    if snap_mid && count > 0 {
        let mut sum = [0.0_f64; 3];
        for px in input.data.chunks_exact(4) {
            sum[0] += (((px[0] - r_lo) / r_span).clamp(0.0, 1.0)) as f64;
            sum[1] += (((px[1] - g_lo) / g_span).clamp(0.0, 1.0)) as f64;
            sum[2] += (((px[2] - b_lo) / b_span).clamp(0.0, 1.0)) as f64;
        }
        let inv_n = 1.0 / count as f64;
        let mr = (sum[0] * inv_n).clamp(0.05, 0.95);
        let mg = (sum[1] * inv_n).clamp(0.05, 0.95);
        let mb = (sum[2] * inv_n).clamp(0.05, 0.95);
        let target = (0.2126 * mr + 0.7152 * mg + 0.0722 * mb).clamp(0.05, 0.95);
        let ln_t = target.ln();
        gamma[0] = (ln_t / mr.ln()).clamp(0.4, 2.5) as f32;
        gamma[1] = (ln_t / mg.ln()).clamp(0.4, 2.5) as f32;
        gamma[2] = (ln_t / mb.ln()).clamp(0.4, 2.5) as f32;
    }

    map_pixels(input, |px| {
        let nr = signed_pow((px[0] - r_lo) / r_span, gamma[0]);
        let ng = signed_pow((px[1] - g_lo) / g_span, gamma[1]);
        let nb = signed_pow((px[2] - b_lo) / b_span, gamma[2]);
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], [nr, ng, nb], blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

fn apply_auto_contrast(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let black_clip = param_f32(params, "black_clip", 0.1).clamp(0.0, 49.0);
    let white_clip = param_f32(params, "white_clip", 0.1).clamp(0.0, 49.0);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let mut lumas = Vec::with_capacity(input.pixel_count());
    for px in input.data.chunks_exact(4) {
        let l = luma709(px[0], px[1], px[2]);
        if l.is_finite() {
            lumas.push(l);
        }
    }
    let (lo, hi) = compute_percentiles(&mut lumas, black_clip, white_clip);
    let span = (hi - lo).max(1e-5);

    map_pixels(input, |px| {
        let nr = (px[0] - lo) / span;
        let ng = (px[1] - lo) / span;
        let nb = (px[2] - lo) / span;
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], [nr, ng, nb], blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

fn apply_auto_levels(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let black_clip = param_f32(params, "black_clip", 0.1).clamp(0.0, 49.0);
    let white_clip = param_f32(params, "white_clip", 0.1).clamp(0.0, 49.0);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let count = input.pixel_count();
    let mut rs = Vec::with_capacity(count);
    let mut gs = Vec::with_capacity(count);
    let mut bs = Vec::with_capacity(count);
    for px in input.data.chunks_exact(4) {
        if px[0].is_finite() {
            rs.push(px[0]);
        }
        if px[1].is_finite() {
            gs.push(px[1]);
        }
        if px[2].is_finite() {
            bs.push(px[2]);
        }
    }
    let (r_lo, r_hi) = compute_percentiles(&mut rs, black_clip, white_clip);
    let (g_lo, g_hi) = compute_percentiles(&mut gs, black_clip, white_clip);
    let (b_lo, b_hi) = compute_percentiles(&mut bs, black_clip, white_clip);

    let r_span = (r_hi - r_lo).max(1e-5);
    let g_span = (g_hi - g_lo).max(1e-5);
    let b_span = (b_hi - b_lo).max(1e-5);

    map_pixels(input, |px| {
        let nr = (px[0] - r_lo) / r_span;
        let ng = (px[1] - g_lo) / g_span;
        let nb = (px[2] - b_lo) / b_span;
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], [nr, ng, nb], blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 4. Black & White
// ---------------------------------------------------------------------------

fn apply_black_white(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let w_red = param_f32(params, "reds", 40.0) / 100.0;
    let w_yel = param_f32(params, "yellows", 60.0) / 100.0;
    let w_grn = param_f32(params, "greens", 40.0) / 100.0;
    let w_cyn = param_f32(params, "cyans", 60.0) / 100.0;
    let w_blu = param_f32(params, "blues", 20.0) / 100.0;
    let w_mag = param_f32(params, "magentas", 80.0) / 100.0;
    let tint = param_bool(params, "tint", false);
    let tint_color = param_color(params, "tint_color", [0.88, 0.78, 0.62, 1.0]);
    let (tint_h, tint_s, _) = rgb_to_hsl_sdr(
        tint_color[0].clamp(0.0, 1.0),
        tint_color[1].clamp(0.0, 1.0),
        tint_color[2].clamp(0.0, 1.0),
    );

    map_pixels(input, |px| {
        let (r, g, b) = (px[0], px[1], px[2]);
        // Sort channels to decompose pixel into neutral + secondary hue + primary hue.
        let (gray, _) = if r >= g && r >= b {
            if g >= b {
                // r >= g >= b: primary=Red, secondary=Yellow
                (b + (g - b) * w_yel + (r - g) * w_red, 0)
            } else {
                // r >= b > g: primary=Red, secondary=Magenta
                (g + (b - g) * w_mag + (r - b) * w_red, 0)
            }
        } else if g >= r && g >= b {
            if r >= b {
                // g >= r >= b: primary=Green, secondary=Yellow
                (b + (r - b) * w_yel + (g - r) * w_grn, 0)
            } else {
                // g >= b > r: primary=Green, secondary=Cyan
                (r + (b - r) * w_cyn + (g - b) * w_grn, 0)
            }
        } else if r >= g {
            // b >= r >= g: primary=Blue, secondary=Magenta
            (g + (r - g) * w_mag + (b - r) * w_blu, 0)
        } else {
            // b >= g > r: primary=Blue, secondary=Cyan
            (r + (g - r) * w_cyn + (b - g) * w_blu, 0)
        };

        if tint {
            let scale = gray.max(1.0);
            let floor = gray.min(0.0);
            let l = ((gray - floor) / scale).clamp(0.0, 1.0);
            let rgb = hsl_to_rgb_hdr(tint_h, tint_s, l, scale, floor);
            [rgb[0], rgb[1], rgb[2], px[3]]
        } else {
            [gray, gray, gray, px[3]]
        }
    })
}

// ---------------------------------------------------------------------------
// 5. Brightness & Contrast
// ---------------------------------------------------------------------------

fn apply_brightness_contrast(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let brightness = param_f32(params, "brightness", 0.0);
    let contrast = param_f32(params, "contrast", 0.0);
    let legacy = param_bool(params, "use_legacy", false);

    if legacy {
        let b_off = brightness / 255.0;
        let c_norm = (contrast / 100.0).clamp(-0.999, 0.999);
        let slope = ((c_norm + 1.0) * PI * 0.25).tan().clamp(0.01, 20.0);
        return map_pixels(input, |px| {
            [
                (px[0] + b_off - 0.5) * slope + 0.5,
                (px[1] + b_off - 0.5) * slope + 0.5,
                (px[2] + b_off - 0.5) * slope + 0.5,
                px[3],
            ]
        });
    }

    // Modern non-legacy mode: midtone-anchored brightness curve + S-curve contrast with HDR tail.
    let b = (brightness / 150.0).clamp(-1.0, 1.0);
    let c = (contrast / 100.0).clamp(-1.0, 1.0);
    let gamma_b = 2.0_f32.powf(-b * 1.15);
    let contrast_slope = 1.0 + c * 1.5;

    let adjust = |v: f32| -> f32 {
        // Brightness via smooth gamma lift on [0,1] with linear gain continuation in HDR.
        let vb = if v >= 0.0 && v <= 1.0 {
            v.powf(gamma_b)
        } else if v > 1.0 {
            1.0 + (v - 1.0) * (1.0 + b * 0.5).max(0.25)
        } else {
            v
        };
        // Smooth S-curve contrast around 0.5 pivot.
        if vb >= 0.0 && vb <= 1.0 {
            let s_curve = vb * vb * (3.0 - 2.0 * vb);
            if c >= 0.0 {
                lerp(vb, s_curve, c)
            } else {
                lerp(vb, 0.5, -c * 0.65)
            }
        } else {
            0.5 + (vb - 0.5) * contrast_slope.max(0.25)
        }
    };

    map_pixels(input, |px| [adjust(px[0]), adjust(px[1]), adjust(px[2]), px[3]])
}

// ---------------------------------------------------------------------------
// 6. Broadcast Colors
// ---------------------------------------------------------------------------

fn apply_broadcast_colors(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let tv_std = param_i32(params, "color_television", 0); // 0=NTSC, 1=PAL
    let method = param_i32(params, "how_to_make_color_safe", 0);
    let max_ire = param_f32(params, "maximum_signal_amplitude", 110.0).clamp(100.0, 120.0);
    let ped_ire = if tv_std == 0 { 7.5_f32 } else { 0.0_f32 };
    let y_scale = 100.0 - ped_ire;

    map_pixels(input, |px| {
        let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        let u = 0.492_111 * (b - y);
        let v = 0.877_283 * (r - y);
        let chroma = (u * u + v * v).sqrt();

        let y_ire = ped_ire + y * y_scale;
        let c_ire = chroma * 100.0;
        let peak_ire = y_ire + c_ire;
        let trough_ire = y_ire - c_ire;
        let is_unsafe = peak_ire > max_ire || trough_ire < -20.0 || y > 1.0 || y < 0.0;

        match method {
            0 => {
                // Reduce Luminance
                if !is_unsafe {
                    return px;
                }
                let target_y = if peak_ire > max_ire {
                    ((max_ire - c_ire - ped_ire) / y_scale).clamp(0.0, 1.0)
                } else {
                    y.clamp(0.0, 1.0)
                };
                let scale = if y.abs() > 1e-5 { (target_y / y).clamp(0.0, 1.0) } else { 0.0 };
                [r * scale, g * scale, b * scale, a]
            }
            1 => {
                // Reduce Saturation
                if !is_unsafe {
                    return px;
                }
                let y_clamped = y.clamp(0.0, 1.0);
                let y_ire_c = ped_ire + y_clamped * y_scale;
                let max_c_ire = (max_ire - y_ire_c).min(y_ire_c + 20.0).max(0.0);
                let c_scale = if c_ire > 1e-5 { (max_c_ire / c_ire).clamp(0.0, 1.0) } else { 1.0 };
                let u2 = u * c_scale;
                let v2 = v * c_scale;
                let nr = y_clamped + v2 / 0.877_283;
                let nb = y_clamped + u2 / 0.492_111;
                let ng = (y_clamped - 0.299 * nr - 0.114 * nb) / 0.587;
                [nr, ng, nb, a]
            }
            2 => {
                // Key Out Unsafe
                if is_unsafe { [r, g, b, 0.0] } else { px }
            }
            _ => {
                // Key Out Safe
                if is_unsafe { px } else { [r, g, b, 0.0] }
            }
        }
    })
}

// ---------------------------------------------------------------------------
// 7. Change Color
// ---------------------------------------------------------------------------

fn apply_change_color(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let view = param_i32(params, "view", 0);
    let hue_shift = param_f32(params, "hue_transform", 0.0);
    let light_shift = param_f32(params, "lightness_transform", 0.0) / 100.0;
    let sat_shift = param_f32(params, "saturation_transform", 0.0) / 100.0;
    let target = param_color(params, "color_to_change", [0.0, 0.5, 1.0, 1.0]);
    let tol = (param_f32(params, "matching_tolerance", 15.0) / 100.0).clamp(0.0, 1.0);
    let soft = (param_f32(params, "matching_softness", 10.0) / 100.0).clamp(0.0, 1.0);
    let match_mode = param_i32(params, "match_colors", 0);
    let invert = param_bool(params, "invert_mask", false);

    let (th, ts, _tl) = rgb_to_hsl_sdr(
        target[0].clamp(0.0, 1.0),
        target[1].clamp(0.0, 1.0),
        target[2].clamp(0.0, 1.0),
    );
    let ty = luma709(target[0], target[1], target[2]);
    let tcb = target[2] - ty;
    let tcr = target[0] - ty;

    map_pixels(input, |px| {
        let (h, s, l, scale, floor) = rgb_to_hsl_hdr(px[0], px[1], px[2]);
        let dist = match match_mode {
            1 => {
                // Using Hue
                let dh = hue_distance_deg(h, th) / 180.0;
                if s < 0.02 && ts >= 0.02 { 1.0 } else { dh }
            }
            2 => {
                // Using Chroma
                let py = luma709(px[0], px[1], px[2]);
                let pcb = px[2] - py;
                let pcr = px[0] - py;
                ((pcb - tcb).powi(2) + (pcr - tcr).powi(2)).sqrt() / 1.414_213_5
            }
            _ => {
                // Using RGB
                let dr = px[0] - target[0];
                let dg = px[1] - target[1];
                let db = px[2] - target[2];
                (dr * dr + dg * dg + db * db).sqrt() / 1.732_050_8
            }
        };

        let mut mask = 1.0 - smoothstep(tol, (tol + soft).max(tol + 1e-4), dist);
        if invert {
            mask = 1.0 - mask;
        }
        if view == 1 {
            return [mask, mask, mask, px[3]];
        }
        if mask <= 1e-6 {
            return px;
        }
        let nh = (h + hue_shift * mask).rem_euclid(360.0);
        let ns = (s * (1.0 + sat_shift * mask)).clamp(0.0, 1.0);
        let nl = (l + light_shift * mask * (if light_shift >= 0.0 { 1.0 - l } else { l })).clamp(0.0, 1.0);
        let rgb = hsl_to_rgb_hdr(nh, ns, nl, scale, floor);
        [rgb[0], rgb[1], rgb[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 8. Change to Color
// ---------------------------------------------------------------------------

fn apply_change_to_color(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let from = param_color(params, "from_color", [0.0, 0.5, 1.0, 1.0]);
    let to = param_color(params, "to_color", [1.0, 0.2, 0.2, 1.0]);
    let change_mode = param_i32(params, "change", 0);
    let change_by = param_i32(params, "change_by", 0);
    let tol_h = (param_f32(params, "tolerance_hue", 15.0) / 100.0).clamp(0.0, 1.0);
    let tol_l = (param_f32(params, "tolerance_lightness", 20.0) / 100.0).clamp(0.0, 1.0);
    let tol_s = (param_f32(params, "tolerance_saturation", 20.0) / 100.0).clamp(0.0, 1.0);
    let soft = (param_f32(params, "softness", 10.0) / 100.0).clamp(0.0, 1.0);
    let view_matte = param_bool(params, "view_correction_matte", false);

    let (fh, fs, fl) = rgb_to_hsl_sdr(from[0].clamp(0.0, 1.0), from[1].clamp(0.0, 1.0), from[2].clamp(0.0, 1.0));
    let (th, ts, tl) = rgb_to_hsl_sdr(to[0].clamp(0.0, 1.0), to[1].clamp(0.0, 1.0), to[2].clamp(0.0, 1.0));

    let mut dh_delta = (th - fh).rem_euclid(360.0);
    if dh_delta > 180.0 {
        dh_delta -= 360.0;
    }
    let dl_delta = tl - fl;
    let ds_delta = ts - fs;

    map_pixels(input, |px| {
        let (h, s, l, scale, floor) = rgb_to_hsl_hdr(px[0], px[1], px[2]);
        let dh = hue_distance_deg(h, fh) / 180.0;
        let dl = (l - fl).abs();
        let ds = (s - fs).abs();

        let mh = 1.0 - smoothstep(tol_h, (tol_h + soft).max(tol_h + 1e-4), dh);
        let ml = 1.0 - smoothstep(tol_l, (tol_l + soft).max(tol_l + 1e-4), dl);
        let ms = 1.0 - smoothstep(tol_s, (tol_s + soft).max(tol_s + 1e-4), ds);
        let matte = (mh * ml * ms).clamp(0.0, 1.0);

        if view_matte {
            return [matte, matte, matte, px[3]];
        }
        if matte <= 1e-6 {
            return px;
        }

        let (target_h, target_s, target_l) = if change_by == 0 {
            // Transforming to Color (relative shift)
            (
                (h + dh_delta).rem_euclid(360.0),
                (s + ds_delta).clamp(0.0, 1.0),
                (l + dl_delta).clamp(0.0, 1.0),
            )
        } else {
            // Setting to Color (direct replacement)
            (th, ts, tl)
        };

        let do_l = matches!(change_mode, 1 | 3);
        let do_s = matches!(change_mode, 2 | 3);

        let out_h = {
            let mut d = (target_h - h).rem_euclid(360.0);
            if d > 180.0 {
                d -= 360.0;
            }
            (h + d * matte).rem_euclid(360.0)
        };
        let out_s = if do_s { lerp(s, target_s, matte) } else { s };
        let out_l = if do_l { lerp(l, target_l, matte) } else { l };
        let rgb = hsl_to_rgb_hdr(out_h, out_s, out_l, scale, floor);
        [rgb[0], rgb[1], rgb[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 9. Channel Mixer
// ---------------------------------------------------------------------------

fn apply_channel_mixer(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let rr = param_f32(params, "red_red", 100.0) / 100.0;
    let rg = param_f32(params, "red_green", 0.0) / 100.0;
    let rb = param_f32(params, "red_blue", 0.0) / 100.0;
    let rc = param_f32(params, "red_const", 0.0) / 100.0;

    let gr = param_f32(params, "green_red", 0.0) / 100.0;
    let gg = param_f32(params, "green_green", 100.0) / 100.0;
    let gb = param_f32(params, "green_blue", 0.0) / 100.0;
    let gc = param_f32(params, "green_const", 0.0) / 100.0;

    let br = param_f32(params, "blue_red", 0.0) / 100.0;
    let bg = param_f32(params, "blue_green", 0.0) / 100.0;
    let bb = param_f32(params, "blue_blue", 100.0) / 100.0;
    let bc = param_f32(params, "blue_const", 0.0) / 100.0;

    let mono = param_bool(params, "monochrome", false);

    map_pixels(input, |px| {
        let nr = rr * px[0] + rg * px[1] + rb * px[2] + rc;
        if mono {
            [nr, nr, nr, px[3]]
        } else {
            let ng = gr * px[0] + gg * px[1] + gb * px[2] + gc;
            let nb = br * px[0] + bg * px[1] + bb * px[2] + bc;
            [nr, ng, nb, px[3]]
        }
    })
}

// ---------------------------------------------------------------------------
// 10. Channel Offset (CC Color Offset)
// ---------------------------------------------------------------------------

fn apply_channel_offset(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let rp = param_f32(params, "red_phase", 0.0) / 100.0;
    let gp = param_f32(params, "green_phase", 0.0) / 100.0;
    let bp = param_f32(params, "blue_phase", 0.0) / 100.0;
    let ra = param_f32(params, "red_amplitude", 100.0) / 100.0;
    let ga = param_f32(params, "green_amplitude", 100.0) / 100.0;
    let ba = param_f32(params, "blue_amplitude", 100.0) / 100.0;
    let mode = param_i32(params, "overflow_mode", 0);

    let fold = |v: f32| -> f32 {
        match mode {
            0 => v.rem_euclid(1.0),
            1 => {
                let t = v.rem_euclid(2.0);
                if t <= 1.0 { t } else { 2.0 - t }
            }
            2 => v.clamp(0.0, 1.0),
            _ => v,
        }
    };

    map_pixels(input, |px| {
        [
            fold(px[0] * ra + rp),
            fold(px[1] * ga + gp),
            fold(px[2] * ba + bp),
            px[3],
        ]
    })
}

// ---------------------------------------------------------------------------
// 11. Color Balance
// ---------------------------------------------------------------------------

fn apply_color_balance(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let sr = param_f32(params, "shadow_red", 0.0) / 100.0;
    let sg = param_f32(params, "shadow_green", 0.0) / 100.0;
    let sb = param_f32(params, "shadow_blue", 0.0) / 100.0;

    let mr = param_f32(params, "midtone_red", 0.0) / 100.0;
    let mg = param_f32(params, "midtone_green", 0.0) / 100.0;
    let mb = param_f32(params, "midtone_blue", 0.0) / 100.0;

    let hr = param_f32(params, "highlight_red", 0.0) / 100.0;
    let hg = param_f32(params, "highlight_green", 0.0) / 100.0;
    let hb = param_f32(params, "highlight_blue", 0.0) / 100.0;

    let preserve_luma = param_bool(params, "preserve_luminosity", true);

    map_pixels(input, |px| {
        let orig_l = luma709(px[0], px[1], px[2]);
        let l = orig_l.clamp(0.0, 1.0);
        let ws = (1.0 - smoothstep(0.0, 0.65, l)) * 0.5;
        let wm = (4.0 * l * (1.0 - l)) * 0.5;
        let wh = smoothstep(0.35, 1.0, l) * 0.5;

        let mut r = px[0] + sr * ws + mr * wm + hr * wh;
        let mut g = px[1] + sg * ws + mg * wm + hg * wh;
        let mut b = px[2] + sb * ws + mb * wm + hb * wh;

        if preserve_luma {
            let new_l = luma709(r, g, b);
            if new_l.abs() > 1e-5 && orig_l > 0.0 {
                let ratio = (orig_l / new_l).clamp(0.2, 5.0);
                r *= ratio;
                g *= ratio;
                b *= ratio;
            }
        }
        [r, g, b, px[3]]
    })
}

// ---------------------------------------------------------------------------
// 12. Color Balance (HLS)
// ---------------------------------------------------------------------------

fn apply_color_balance_hls(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let hue = param_f32(params, "hue", 0.0);
    let lightness = param_f32(params, "lightness", 0.0) / 100.0;
    let saturation = param_f32(params, "saturation", 0.0) / 100.0;

    map_pixels(input, |px| {
        let (h, s, l, scale, floor) = rgb_to_hsl_hdr(px[0], px[1], px[2]);
        let nh = (h + hue).rem_euclid(360.0);
        let ns = (s * (1.0 + saturation)).clamp(0.0, 1.0);
        let nl = if lightness >= 0.0 {
            l + (1.0 - l) * lightness
        } else {
            l * (1.0 + lightness)
        }
        .clamp(0.0, 1.0);
        let rgb = hsl_to_rgb_hdr(nh, ns, nl, scale, floor);
        [rgb[0], rgb[1], rgb[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 13. Color Grading (Lumetri)
// ---------------------------------------------------------------------------

fn apply_lumetri(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let temp = param_f32(params, "temperature", 0.0) / 100.0;
    let tint = param_f32(params, "tint", 0.0) / 100.0;
    let exposure = param_f32(params, "exposure", 0.0);
    let contrast = param_f32(params, "contrast", 0.0) / 100.0;
    let highlights = param_f32(params, "highlights", 0.0) / 100.0;
    let shadows = param_f32(params, "shadows", 0.0) / 100.0;
    let whites = param_f32(params, "whites", 0.0) / 100.0;
    let blacks = param_f32(params, "blacks", 0.0) / 100.0;
    let faded = param_f32(params, "faded_film", 0.0) / 100.0;
    let vibrance = param_f32(params, "vibrance", 0.0) / 100.0;
    let saturation = (param_f32(params, "saturation", 100.0) / 100.0).max(0.0);

    let sh_tint = param_color(params, "shadow_tint", [0.5, 0.5, 0.5, 1.0]);
    let md_tint = param_color(params, "midtone_tint", [0.5, 0.5, 0.5, 1.0]);
    let hi_tint = param_color(params, "highlight_tint", [0.5, 0.5, 0.5, 1.0]);
    let tint_bal = param_f32(params, "tint_balance", 0.0) / 100.0;

    let vig_amt = param_f32(params, "vignette_amount", 0.0);
    let vig_mid = (param_f32(params, "vignette_midpoint", 50.0) / 100.0).clamp(0.05, 1.0);
    let vig_round = (param_f32(params, "vignette_roundness", 0.0) / 100.0).clamp(-1.0, 1.0);
    let vig_feather = (param_f32(params, "vignette_feather", 50.0) / 100.0).clamp(0.01, 1.0);

    let ev_gain = 2.0_f32.powf(exposure);
    let wb_r = 1.0 + temp * 0.25 + tint * 0.12;
    let wb_g = 1.0 - tint * 0.18;
    let wb_b = 1.0 - temp * 0.25 + tint * 0.12;

    let sh_delta = [sh_tint[0] - 0.5, sh_tint[1] - 0.5, sh_tint[2] - 0.5];
    let md_delta = [md_tint[0] - 0.5, md_tint[1] - 0.5, md_tint[2] - 0.5];
    let hi_delta = [hi_tint[0] - 0.5, hi_tint[1] - 0.5, hi_tint[2] - 0.5];

    let w = input.width.max(1) as f32;
    let h = input.height.max(1) as f32;
    let aspect = w / h;

    let mut out = input.clone();
    for y in 0..input.height {
        let ny = (y as f32 + 0.5) / h * 2.0 - 1.0;
        for x in 0..input.width {
            let nx = (x as f32 + 0.5) / w * 2.0 - 1.0;
            let idx = ((y as usize) * (input.width as usize) + (x as usize)) * 4;
            let mut r = out.data[idx] * wb_r * ev_gain;
            let mut g = out.data[idx + 1] * wb_g * ev_gain;
            let mut b = out.data[idx + 2] * wb_b * ev_gain;

            // Tonal zone controls (blacks, shadows, highlights, whites, contrast).
            let l = luma709(r, g, b).clamp(0.0, 1.0);
            let w_blacks = (1.0 - smoothstep(0.0, 0.28, l)) * 0.25;
            let w_shadows = (1.0 - smoothstep(0.0, 0.55, l)) * 0.40;
            let w_highlights = smoothstep(0.45, 1.0, l) * 0.40;
            let w_whites = smoothstep(0.72, 1.0, l) * 0.25;

            let tone_shift = blacks * w_blacks + shadows * w_shadows + highlights * w_highlights + whites * w_whites;
            r += tone_shift;
            g += tone_shift;
            b += tone_shift;

            // S-curve contrast around 0.5 pivot.
            if contrast.abs() > 1e-5 {
                let apply_c = |v: f32| -> f32 {
                    if (0.0..=1.0).contains(&v) {
                        let sc = v * v * (3.0 - 2.0 * v);
                        if contrast >= 0.0 {
                            lerp(v, sc, contrast * 0.85)
                        } else {
                            lerp(v, 0.5, -contrast * 0.55)
                        }
                    } else {
                        0.5 + (v - 0.5) * (1.0 + contrast * 0.85).max(0.25)
                    }
                };
                r = apply_c(r);
                g = apply_c(g);
                b = apply_c(b);
            }

            // Faded film black lift.
            if faded > 0.0 {
                let lift = faded * 0.20;
                r = r * (1.0 - lift) + lift;
                g = g * (1.0 - lift) + lift;
                b = b * (1.0 - lift) + lift;
            }

            // 3-way color wheels.
            let l2 = luma709(r, g, b).clamp(0.0, 1.0);
            let sh_w = (1.0 - smoothstep(0.0, 0.55 - tint_bal * 0.2, l2)) * 0.6;
            let hi_w = smoothstep(0.45 - tint_bal * 0.2, 1.0, l2) * 0.6;
            let md_w = (4.0 * l2 * (1.0 - l2)) * 0.5;
            r += sh_delta[0] * sh_w + md_delta[0] * md_w + hi_delta[0] * hi_w;
            g += sh_delta[1] * sh_w + md_delta[1] * md_w + hi_delta[1] * hi_w;
            b += sh_delta[2] * sh_w + md_delta[2] * md_w + hi_delta[2] * hi_w;

            // Vibrance + Saturation.
            let [vr, vg, vb] = apply_vibrance_sat_pixel(r, g, b, vibrance, saturation - 1.0);
            r = vr;
            g = vg;
            b = vb;

            // Vignette.
            if vig_amt.abs() > 1e-5 {
                let rx = if vig_round > 0.0 { nx * lerp(1.0, aspect.max(1.0), vig_round) } else { nx };
                let ry = if vig_round > 0.0 { ny * lerp(1.0, (1.0 / aspect).max(1.0), vig_round) } else { ny };
                let dist = if vig_round < 0.0 {
                    let sq = rx.abs().max(ry.abs());
                    lerp((rx * rx + ry * ry).sqrt(), sq, -vig_round)
                } else {
                    (rx * rx + ry * ry).sqrt()
                };
                let edge0 = vig_mid * 0.8;
                let edge1 = edge0 + vig_feather * 1.2 + 0.05;
                let mask = smoothstep(edge0, edge1, dist);
                let gain = 2.0_f32.powf(vig_amt * 0.5 * mask);
                r *= gain;
                g *= gain;
                b *= gain;
            }

            out.data[idx] = sanitize(r);
            out.data[idx + 1] = sanitize(g);
            out.data[idx + 2] = sanitize(b);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 14. Color Link
// ---------------------------------------------------------------------------

fn apply_color_link(
    params: &HashMap<String, PropValue>,
    input: &ImageF32,
    ctx: &EffectContext<'_>,
) -> ImageF32 {
    let src_id = param_layer_ref(params, "source_layer");
    let src = src_id.and_then(|id| ctx.aux_layers.get(&id)).unwrap_or(input);
    let sample_op = param_i32(params, "sample_op", 0);
    let stencil_alpha = param_bool(params, "stencil_original_alpha", true);
    let blend_mode = param_i32(params, "blend_mode", 0);
    let opacity = (param_f32(params, "opacity", 100.0) / 100.0).clamp(0.0, 1.0);

    let linked = sample_image_aggregate(src, sample_op);

    map_pixels(input, |px| {
        let blended = match blend_mode {
            1 => [px[0] * linked[0], px[1] * linked[1], px[2] * linked[2]],
            2 => [
                1.0 - (1.0 - px[0]) * (1.0 - linked[0]),
                1.0 - (1.0 - px[1]) * (1.0 - linked[1]),
                1.0 - (1.0 - px[2]) * (1.0 - linked[2]),
            ],
            3 => [
                overlay_ch(px[0], linked[0]),
                overlay_ch(px[1], linked[1]),
                overlay_ch(px[2], linked[2]),
            ],
            4 => {
                let (lh, ls, _) = rgb_to_hsl_sdr(
                    linked[0].clamp(0.0, 1.0),
                    linked[1].clamp(0.0, 1.0),
                    linked[2].clamp(0.0, 1.0),
                );
                let (_, _, pl, scale, floor) = rgb_to_hsl_hdr(px[0], px[1], px[2]);
                hsl_to_rgb_hdr(lh, ls, pl, scale, floor)
            }
            5 => [px[0] + linked[0], px[1] + linked[1], px[2] + linked[2]],
            _ => [linked[0], linked[1], linked[2]],
        };
        let out_a = if stencil_alpha { px[3] } else { lerp(px[3], linked[3], opacity) };
        [
            lerp(px[0], blended[0], opacity),
            lerp(px[1], blended[1], opacity),
            lerp(px[2], blended[2], opacity),
            out_a,
        ]
    })
}

fn sample_image_aggregate(src: &ImageF32, op: i32) -> [f32; 4] {
    if src.is_empty() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    match op {
        1 => {
            // Median
            let n = src.pixel_count();
            let mut ch = [Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n)];
            for px in src.data.chunks_exact(4) {
                for c in 0..4 {
                    if px[c].is_finite() {
                        ch[c].push(px[c]);
                    }
                }
            }
            let mut res = [0.0_f32; 4];
            for c in 0..4 {
                if !ch[c].is_empty() {
                    let mid = ch[c].len() / 2;
                    let (_, m, _) = ch[c].select_nth_unstable_by(mid, f32::total_cmp);
                    res[c] = *m;
                }
            }
            res
        }
        2 => {
            // Max
            let mut res = [f32::NEG_INFINITY; 4];
            for px in src.data.chunks_exact(4) {
                for c in 0..4 {
                    if px[c].is_finite() && px[c] > res[c] {
                        res[c] = px[c];
                    }
                }
            }
            for v in &mut res {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            res
        }
        3 => {
            // Min
            let mut res = [f32::INFINITY; 4];
            for px in src.data.chunks_exact(4) {
                for c in 0..4 {
                    if px[c].is_finite() && px[c] < res[c] {
                        res[c] = px[c];
                    }
                }
            }
            for v in &mut res {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            res
        }
        4 => {
            // Alpha Weighted Average
            let mut sum = [0.0_f64; 3];
            let mut w_sum = 0.0_f64;
            let mut a_sum = 0.0_f64;
            let mut count = 0.0_f64;
            for px in src.data.chunks_exact(4) {
                let w = px[3].clamp(0.0, 1.0) as f64;
                sum[0] += px[0] as f64 * w;
                sum[1] += px[1] as f64 * w;
                sum[2] += px[2] as f64 * w;
                w_sum += w;
                a_sum += px[3] as f64;
                count += 1.0;
            }
            if w_sum > 1e-7 {
                [(sum[0] / w_sum) as f32, (sum[1] / w_sum) as f32, (sum[2] / w_sum) as f32, (a_sum / count.max(1.0)) as f32]
            } else {
                [0.0, 0.0, 0.0, 0.0]
            }
        }
        _ => {
            // Average
            let mut sum = [0.0_f64; 4];
            let mut count = 0.0_f64;
            for px in src.data.chunks_exact(4) {
                for c in 0..4 {
                    if px[c].is_finite() {
                        sum[c] += px[c] as f64;
                    }
                }
                count += 1.0;
            }
            let inv = 1.0 / count.max(1.0);
            [(sum[0] * inv) as f32, (sum[1] * inv) as f32, (sum[2] * inv) as f32, (sum[3] * inv) as f32]
        }
    }
}

#[inline]
fn overlay_ch(base: f32, blend: f32) -> f32 {
    if base < 0.5 { 2.0 * base * blend } else { 1.0 - 2.0 * (1.0 - base) * (1.0 - blend) }
}

// ---------------------------------------------------------------------------
// 15. Color Neutralizer
// ---------------------------------------------------------------------------

fn apply_color_neutralizer(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let sh_c = param_color(params, "shadows_color", [0.0, 0.0, 0.0, 1.0]);
    let md_c = param_color(params, "midtones_color", [0.5, 0.5, 0.5, 1.0]);
    let hi_c = param_color(params, "highlights_color", [1.0, 1.0, 1.0, 1.0]);
    let sh_amt = (param_f32(params, "shadows_amount", 100.0) / 100.0).clamp(0.0, 1.0);
    let md_amt = (param_f32(params, "midtones_amount", 100.0) / 100.0).clamp(0.0, 1.0);
    let hi_amt = (param_f32(params, "highlights_amount", 100.0) / 100.0).clamp(0.0, 1.0);
    let rebuild_luma = param_bool(params, "rebuild_luminance", true);

    let sh_l = luma709(sh_c[0], sh_c[1], sh_c[2]);
    let md_l = luma709(md_c[0], md_c[1], md_c[2]).clamp(0.02, 0.98);
    let hi_l = luma709(hi_c[0], hi_c[1], hi_c[2]).max(0.05);

    let sh_off = [(sh_l - sh_c[0]) * sh_amt, (sh_l - sh_c[1]) * sh_amt, (sh_l - sh_c[2]) * sh_amt];
    let hi_gain = [
        lerp(1.0, (hi_l / hi_c[0].max(0.05)).clamp(0.25, 4.0), hi_amt),
        lerp(1.0, (hi_l / hi_c[1].max(0.05)).clamp(0.25, 4.0), hi_amt),
        lerp(1.0, (hi_l / hi_c[2].max(0.05)).clamp(0.25, 4.0), hi_amt),
    ];
    let md_gamma = [
        lerp(1.0, (md_l.ln() / md_c[0].clamp(0.02, 0.98).ln()).clamp(0.35, 3.0), md_amt),
        lerp(1.0, (md_l.ln() / md_c[1].clamp(0.02, 0.98).ln()).clamp(0.35, 3.0), md_amt),
        lerp(1.0, (md_l.ln() / md_c[2].clamp(0.02, 0.98).ln()).clamp(0.35, 3.0), md_amt),
    ];

    map_pixels(input, |px| {
        let orig_l = luma709(px[0], px[1], px[2]);
        let l = orig_l.clamp(0.0, 1.0);
        let ws = 1.0 - smoothstep(0.0, 0.55, l);
        let wh = smoothstep(0.35, 1.0, l);

        let mut c = [px[0], px[1], px[2]];
        for i in 0..3 {
            let v = c[i] + sh_off[i] * ws;
            let v = signed_pow(v, md_gamma[i]);
            c[i] = v * lerp(1.0, hi_gain[i], wh);
        }
        if rebuild_luma {
            let new_l = luma709(c[0], c[1], c[2]);
            if new_l.abs() > 1e-5 && orig_l > 0.0 {
                let s = (orig_l / new_l).clamp(0.2, 5.0);
                c[0] *= s;
                c[1] *= s;
                c[2] *= s;
            }
        }
        [c[0], c[1], c[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 16. Color Stabilizer
// ---------------------------------------------------------------------------

fn sample_patch(img: &ImageF32, pt: [f32; 2], size: i32) -> [f32; 3] {
    let cx = if pt[0] <= 1.0 && pt[1] <= 1.0 && pt[0] >= 0.0 && pt[1] >= 0.0 {
        (pt[0] * (img.width.saturating_sub(1)) as f32).round() as i32
    } else {
        pt[0].round() as i32
    };
    let cy = if pt[0] <= 1.0 && pt[1] <= 1.0 && pt[0] >= 0.0 && pt[1] >= 0.0 {
        (pt[1] * (img.height.saturating_sub(1)) as f32).round() as i32
    } else {
        pt[1].round() as i32
    };
    let r = (size / 2).max(0);
    let mut sum = [0.0_f32; 3];
    let mut n = 0.0_f32;
    for dy in -r..=r {
        for dx in -r..=r {
            let p = img.get_pixel_clamped(cx + dx, cy + dy);
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
            n += 1.0;
        }
    }
    let inv = 1.0 / n.max(1.0);
    [sum[0] * inv, sum[1] * inv, sum[2] * inv]
}

fn apply_color_stabilizer(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let mode = param_i32(params, "stabilize", 2);
    let bp = param_vec2(params, "black_point", [0.0, 0.0]);
    let mp = param_vec2(params, "mid_point", [0.5, 0.5]);
    let wp = param_vec2(params, "white_point", [1.0, 1.0]);
    let tb = param_color(params, "target_black", [0.0, 0.0, 0.0, 1.0]);
    let tm = param_color(params, "target_mid", [0.5, 0.5, 0.5, 1.0]);
    let tw = param_color(params, "target_white", [1.0, 1.0, 1.0, 1.0]);
    let size = param_f32(params, "sample_size", 5.0).round() as i32;
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let sb = sample_patch(input, bp, size);
    let sm = sample_patch(input, mp, size);
    let sw = sample_patch(input, wp, size);

    match mode {
        0 => {
            // Brightness only
            let dl = luma709(tm[0], tm[1], tm[2]) - luma709(sm[0], sm[1], sm[2]);
            map_pixels(input, |px| {
                let out = blend_with_orig_rgb([px[0], px[1], px[2]], [px[0] + dl, px[1] + dl, px[2] + dl], blend_orig);
                [out[0], out[1], out[2], px[3]]
            })
        }
        1 => {
            // Brightness & Contrast (luma curve)
            let s_bl = luma709(sb[0], sb[1], sb[2]);
            let s_ml = luma709(sm[0], sm[1], sm[2]);
            let s_wl = luma709(sw[0], sw[1], sw[2]);
            let t_bl = luma709(tb[0], tb[1], tb[2]);
            let t_ml = luma709(tm[0], tm[1], tm[2]);
            let t_wl = luma709(tw[0], tw[1], tw[2]);

            let in_span = (s_wl - s_bl).max(1e-4);
            let out_span = t_wl - t_bl;
            let sm_norm = ((s_ml - s_bl) / in_span).clamp(0.05, 0.95);
            let tm_norm = ((t_ml - t_bl) / out_span.abs().max(1e-4)).clamp(0.05, 0.95);
            let gamma = (tm_norm.ln() / sm_norm.ln()).clamp(0.25, 4.0);

            map_pixels(input, |px| {
                let proc_rgb = [
                    t_bl + signed_pow((px[0] - s_bl) / in_span, gamma) * out_span,
                    t_bl + signed_pow((px[1] - s_bl) / in_span, gamma) * out_span,
                    t_bl + signed_pow((px[2] - s_bl) / in_span, gamma) * out_span,
                ];
                let out = blend_with_orig_rgb([px[0], px[1], px[2]], proc_rgb, blend_orig);
                [out[0], out[1], out[2], px[3]]
            })
        }
        _ => {
            // Brightness, Contrast & Color (per-channel)
            let mut in_span = [1.0_f32; 3];
            let mut out_span = [1.0_f32; 3];
            let mut gamma = [1.0_f32; 3];
            for c in 0..3 {
                in_span[c] = (sw[c] - sb[c]).max(1e-4);
                out_span[c] = tw[c] - tb[c];
                let sm_n = ((sm[c] - sb[c]) / in_span[c]).clamp(0.05, 0.95);
                let tm_n = ((tm[c] - tb[c]) / out_span[c].abs().max(1e-4)).clamp(0.05, 0.95);
                gamma[c] = (tm_n.ln() / sm_n.ln()).clamp(0.25, 4.0);
            }
            map_pixels(input, |px| {
                let proc_rgb = [
                    tb[0] + signed_pow((px[0] - sb[0]) / in_span[0], gamma[0]) * out_span[0],
                    tb[1] + signed_pow((px[1] - sb[1]) / in_span[1], gamma[1]) * out_span[1],
                    tb[2] + signed_pow((px[2] - sb[2]) / in_span[2], gamma[2]) * out_span[2],
                ];
                let out = blend_with_orig_rgb([px[0], px[1], px[2]], proc_rgb, blend_orig);
                [out[0], out[1], out[2], px[3]]
            })
        }
    }
}

// ---------------------------------------------------------------------------
// 17. Colorama
// ---------------------------------------------------------------------------

fn sample_colorama_palette(preset: i32, t: f32, custom: [[f32; 3]; 3], interp: bool) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    let stops: &[[f32; 3]] = match preset {
        1 => &[
            [0.0, 0.0, 0.0],
            [0.55, 0.05, 0.0],
            [0.95, 0.35, 0.0],
            [1.0, 0.85, 0.15],
            [1.0, 1.0, 0.95],
        ], // Fire
        2 => &[[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]], // Ramp Gray
        3 => &[
            [0.05, 0.05, 0.25],
            [0.9, 0.15, 0.1],
            [1.0, 0.95, 0.2],
            [0.1, 0.8, 0.75],
            [0.05, 0.05, 0.25],
        ], // Solarize
        4 => &[
            [0.02, 0.08, 0.30],
            [0.0, 0.45, 0.72],
            [0.10, 0.82, 0.78],
            [0.95, 0.92, 0.70],
        ], // Caribbean
        5 => &[
            [0.10, 0.04, 0.22],
            [0.62, 0.12, 0.38],
            [0.95, 0.42, 0.18],
            [1.0, 0.88, 0.42],
        ], // Sunset
        6 => &[
            [0.05, 0.0, 0.15],
            [1.0, 0.05, 0.65],
            [0.0, 0.95, 1.0],
            [0.75, 1.0, 0.1],
        ], // Neon
        7 => return sample_stops(&custom, t, interp), // Custom
        _ => {
            // Hue Cycle (rainbow)
            if interp {
                return hsl_to_rgb_sdr(t * 360.0, 1.0, 0.5);
            } else {
                let stepped = (t * 6.0).floor() / 6.0;
                return hsl_to_rgb_sdr(stepped * 360.0, 1.0, 0.5);
            }
        }
    };
    sample_stops(stops, t, interp)
}

fn sample_stops(stops: &[[f32; 3]], t: f32, interp: bool) -> [f32; 3] {
    if stops.is_empty() {
        return [0.0; 3];
    }
    if stops.len() == 1 {
        return stops[0];
    }
    let scaled = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i0 = (scaled.floor() as usize).min(stops.len() - 1);
    if !interp {
        return stops[i0];
    }
    let i1 = (i0 + 1).min(stops.len() - 1);
    let f = scaled - i0 as f32;
    [
        lerp(stops[i0][0], stops[i1][0], f),
        lerp(stops[i0][1], stops[i1][1], f),
        lerp(stops[i0][2], stops[i1][2], f),
    ]
}

fn apply_colorama(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let phase_src = param_i32(params, "get_phase_from", 0);
    let phase_shift = param_f32(params, "phase_shift", 0.0) / 360.0;
    let reps = param_f32(params, "cycle_repetitions", 1.0).max(0.001);
    let preset = param_i32(params, "output_cycle", 0);
    let c1 = param_color(params, "custom_color_1", [0.05, 0.02, 0.25, 1.0]);
    let c2 = param_color(params, "custom_color_2", [0.85, 0.20, 0.12, 1.0]);
    let c3 = param_color(params, "custom_color_3", [1.0, 0.92, 0.25, 1.0]);
    let interp = param_bool(params, "interpolate_palette", true);
    let wrap = param_bool(params, "wrap_repetitions", true);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;
    let custom = [[c1[0], c1[1], c1[2]], [c2[0], c2[1], c2[2]], [c3[0], c3[1], c3[2]]];

    map_pixels(input, |px| {
        let p = match phase_src {
            1 => px[0],
            2 => px[1],
            3 => px[2],
            4 => rgb_to_hsl_sdr(px[0].clamp(0.0, 1.0), px[1].clamp(0.0, 1.0), px[2].clamp(0.0, 1.0)).0 / 360.0,
            5 => rgb_to_hsl_sdr(px[0].clamp(0.0, 1.0), px[1].clamp(0.0, 1.0), px[2].clamp(0.0, 1.0)).1,
            6 => rgb_to_hsl_sdr(px[0].clamp(0.0, 1.0), px[1].clamp(0.0, 1.0), px[2].clamp(0.0, 1.0)).2,
            7 => px[3],
            _ => luma709(px[0], px[1], px[2]),
        };
        let raw_t = p * reps + phase_shift;
        let t = if wrap { raw_t.rem_euclid(1.0) } else { raw_t.clamp(0.0, 1.0) };
        let mapped = sample_colorama_palette(preset, t, custom, interp);
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], mapped, blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 18. Convolution Kernel (CC Kernel)
// ---------------------------------------------------------------------------

fn apply_convolution_kernel(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let k = [
        [param_f32(params, "k00", 0.0), param_f32(params, "k01", 0.0), param_f32(params, "k02", 0.0)],
        [param_f32(params, "k10", 0.0), param_f32(params, "k11", 1.0), param_f32(params, "k12", 0.0)],
        [param_f32(params, "k20", 0.0), param_f32(params, "k21", 0.0), param_f32(params, "k22", 0.0)],
    ];
    let mut divisor = param_f32(params, "divisor", 1.0);
    let offset = param_f32(params, "offset", 0.0);
    let normalize = param_bool(params, "normalize", false);
    let affect_alpha = param_bool(params, "affect_alpha", false);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    if normalize {
        let sum: f32 = k.iter().flatten().sum();
        if sum.abs() > 1e-6 {
            divisor = sum;
        }
    }
    let inv_div = if divisor.abs() > 1e-6 { 1.0 / divisor } else { 1.0 };

    let mut out = ImageF32::new(input.width, input.height);
    for y in 0..input.height as i32 {
        for x in 0..input.width as i32 {
            let mut acc = [0.0_f32; 4];
            for ky in 0..3 {
                for kx in 0..3 {
                    let w = k[ky][kx];
                    if w == 0.0 {
                        continue;
                    }
                    let p = input.get_pixel_clamped(x + kx as i32 - 1, y + ky as i32 - 1);
                    acc[0] += p[0] * w;
                    acc[1] += p[1] * w;
                    acc[2] += p[2] * w;
                    acc[3] += p[3] * w;
                }
            }
            let orig = input.get_pixel(x, y);
            let proc_rgb = [
                acc[0] * inv_div + offset,
                acc[1] * inv_div + offset,
                acc[2] * inv_div + offset,
            ];
            let blended = blend_with_orig_rgb([orig[0], orig[1], orig[2]], proc_rgb, blend_orig);
            let out_a = if affect_alpha {
                lerp(acc[3] * inv_div + offset, orig[3], blend_orig.clamp(0.0, 1.0))
            } else {
                orig[3]
            };
            out.set_pixel(x as u32, y as u32, [sanitize(blended[0]), sanitize(blended[1]), sanitize(blended[2]), sanitize(out_a)]);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 19. Curves (Fritsch-Carlson Monotone Cubic Hermite Spline + LUT)
// ---------------------------------------------------------------------------

struct CurveLut {
    table: Vec<f32>,
    slope_lo: f32,
    slope_hi: f32,
}

impl CurveLut {
    fn from_points(raw_pts: &[(f32, f32)]) -> Self {
        let mut pts: Vec<(f32, f32)> = raw_pts
            .iter()
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .copied()
            .collect();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Deduplicate near-identical x values.
        let mut clean: Vec<(f32, f32)> = Vec::with_capacity(pts.len());
        for p in pts {
            if let Some(last) = clean.last_mut() {
                if (p.0 - last.0).abs() < 1e-4 {
                    last.1 = p.1;
                    continue;
                }
            }
            clean.push(p);
        }
        if clean.len() < 2 {
            clean = vec![(0.0, 0.0), (1.0, 1.0)];
        }

        let n = clean.len();
        let mut d = vec![0.0_f32; n - 1];
        for i in 0..n - 1 {
            d[i] = (clean[i + 1].1 - clean[i].1) / (clean[i + 1].0 - clean[i].0).max(1e-5);
        }

        let mut m = vec![0.0_f32; n];
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for i in 1..n - 1 {
            if d[i - 1] * d[i] <= 0.0 {
                m[i] = 0.0;
            } else {
                m[i] = 0.5 * (d[i - 1] + d[i]);
            }
        }
        // Fritsch-Carlson monotonicity clamp.
        for i in 0..n - 1 {
            if d[i].abs() < 1e-6 {
                m[i] = 0.0;
                m[i + 1] = 0.0;
            } else {
                let a = m[i] / d[i];
                let b = m[i + 1] / d[i];
                let r2 = a * a + b * b;
                if r2 > 9.0 {
                    let tau = 3.0 / r2.sqrt();
                    m[i] = tau * a * d[i];
                    m[i + 1] = tau * b * d[i];
                }
            }
        }

        const SIZE: usize = 1024;
        let mut table = Vec::with_capacity(SIZE);
        for i in 0..SIZE {
            let x = i as f32 / (SIZE - 1) as f32;
            let y = if x <= clean[0].0 {
                clean[0].1 + (x - clean[0].0) * m[0]
            } else if x >= clean[n - 1].0 {
                clean[n - 1].1 + (x - clean[n - 1].0) * m[n - 1]
            } else {
                let mut seg = 0;
                for j in 0..n - 1 {
                    if x >= clean[j].0 && x <= clean[j + 1].0 {
                        seg = j;
                        break;
                    }
                }
                let h = (clean[seg + 1].0 - clean[seg].0).max(1e-5);
                let t = ((x - clean[seg].0) / h).clamp(0.0, 1.0);
                let t2 = t * t;
                let t3 = t2 * t;
                let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
                let h10 = t3 - 2.0 * t2 + t;
                let h01 = -2.0 * t3 + 3.0 * t2;
                let h11 = t3 - t2;
                h00 * clean[seg].1 + h10 * h * m[seg] + h01 * clean[seg + 1].1 + h11 * h * m[seg + 1]
            };
            table.push(y);
        }
        Self { table, slope_lo: m[0].clamp(0.0, 4.0), slope_hi: m[n - 1].clamp(0.0, 4.0) }
    }

    #[inline]
    fn eval(&self, x: f32) -> f32 {
        let last = self.table.len() - 1;
        if x <= 0.0 {
            self.table[0] + x * self.slope_lo
        } else if x >= 1.0 {
            self.table[last] + (x - 1.0) * self.slope_hi
        } else {
            let pos = x * last as f32;
            let i0 = (pos.floor() as usize).min(last - 1);
            let f = pos - i0 as f32;
            lerp(self.table[i0], self.table[i0 + 1], f)
        }
    }
}

fn parse_curve_points(params: &HashMap<String, PropValue>) -> Option<Vec<(f32, f32)>> {
    let val = params.get("curve_points")?;
    let json_val = match val {
        PropValue::Text(s) => {
            if s.trim().is_empty() {
                return None;
            }
            serde_json::from_str::<serde_json::Value>(s).ok()?
        }
        PropValue::Custom(v) => v.clone(),
        _ => return None,
    };
    let arr = json_val.as_array()?;
    let mut pts = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(pair) = item.as_array() {
            if pair.len() >= 2 {
                if let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64()) {
                    pts.push((x as f32, y as f32));
                }
            }
        }
    }
    if pts.len() >= 2 { Some(pts) } else { None }
}

fn apply_curves(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let channel = param_i32(params, "channel", 0);
    let bp = param_f32(params, "black_point", 0.0);
    let sh = param_f32(params, "shadow_out", 0.25);
    let md = param_f32(params, "midtone_out", 0.5);
    let hi = param_f32(params, "highlight_out", 0.75);
    let wp = param_f32(params, "white_point", 1.0);
    let r_mid = param_f32(params, "red_mid", 0.5);
    let g_mid = param_f32(params, "green_mid", 0.5);
    let b_mid = param_f32(params, "blue_mid", 0.5);
    let a_mid = param_f32(params, "alpha_mid", 0.5);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let slider_pts = vec![(0.0, bp), (0.25, sh), (0.5, md), (0.75, hi), (1.0, wp)];
    let sliders_modified = (bp - 0.0).abs() > 1e-4
        || (sh - 0.25).abs() > 1e-4
        || (md - 0.5).abs() > 1e-4
        || (hi - 0.75).abs() > 1e-4
        || (wp - 1.0).abs() > 1e-4;

    let primary_pts = if sliders_modified {
        slider_pts
    } else {
        parse_curve_points(params).unwrap_or(slider_pts)
    };
    let primary_lut = CurveLut::from_points(&primary_pts);

    let r_lut = if (r_mid - 0.5).abs() > 1e-4 {
        Some(CurveLut::from_points(&[(0.0, 0.0), (0.5, r_mid), (1.0, 1.0)]))
    } else {
        None
    };
    let g_lut = if (g_mid - 0.5).abs() > 1e-4 {
        Some(CurveLut::from_points(&[(0.0, 0.0), (0.5, g_mid), (1.0, 1.0)]))
    } else {
        None
    };
    let b_lut = if (b_mid - 0.5).abs() > 1e-4 {
        Some(CurveLut::from_points(&[(0.0, 0.0), (0.5, b_mid), (1.0, 1.0)]))
    } else {
        None
    };
    let a_lut = if (a_mid - 0.5).abs() > 1e-4 {
        Some(CurveLut::from_points(&[(0.0, 0.0), (0.5, a_mid), (1.0, 1.0)]))
    } else {
        None
    };

    map_pixels(input, |px| {
        let mut c = px;
        match channel {
            0 => {
                c[0] = primary_lut.eval(c[0]);
                c[1] = primary_lut.eval(c[1]);
                c[2] = primary_lut.eval(c[2]);
            }
            1 => c[0] = primary_lut.eval(c[0]),
            2 => c[1] = primary_lut.eval(c[1]),
            3 => c[2] = primary_lut.eval(c[2]),
            _ => c[3] = primary_lut.eval(c[3]),
        }
        if let Some(ref l) = r_lut {
            c[0] = l.eval(c[0]);
        }
        if let Some(ref l) = g_lut {
            c[1] = l.eval(c[1]);
        }
        if let Some(ref l) = b_lut {
            c[2] = l.eval(c[2]);
        }
        if let Some(ref l) = a_lut {
            c[3] = l.eval(c[3]);
        }
        let rgb = blend_with_orig_rgb([px[0], px[1], px[2]], [c[0], c[1], c[2]], blend_orig);
        let a = lerp(c[3], px[3], blend_orig.clamp(0.0, 1.0));
        [rgb[0], rgb[1], rgb[2], a]
    })
}

// ---------------------------------------------------------------------------
// 20. Equalize (CDF Histogram Equalization)
// ---------------------------------------------------------------------------

fn build_cdf(hist: &[u64; 1024]) -> [f32; 1024] {
    let total: u64 = hist.iter().sum();
    let mut cdf = [0.0_f32; 1024];
    if total == 0 {
        for (i, v) in cdf.iter_mut().enumerate() {
            *v = i as f32 / 1023.0;
        }
        return cdf;
    }
    let mut running = 0_u64;
    let mut first_nonzero = None;
    for i in 0..1024 {
        running += hist[i];
        if first_nonzero.is_none() && running > 0 {
            first_nonzero = Some(running);
        }
        let cdf_min = first_nonzero.unwrap_or(0);
        let denom = total.saturating_sub(cdf_min).max(1);
        cdf[i] = (running.saturating_sub(cdf_min) as f64 / denom as f64) as f32;
    }
    cdf
}

#[inline]
fn lookup_cdf(cdf: &[f32; 1024], v: f32) -> f32 {
    if v <= 0.0 {
        return v;
    }
    if v >= 1.0 {
        return cdf[1023] + (v - 1.0);
    }
    let pos = v * 1023.0;
    let i0 = (pos.floor() as usize).min(1022);
    let f = pos - i0 as f32;
    lerp(cdf[i0], cdf[i0 + 1], f)
}

fn apply_equalize(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let mode = param_i32(params, "equalize", 0);
    let amount = (param_f32(params, "amount", 100.0) / 100.0).clamp(0.0, 1.0);

    match mode {
        1 => {
            // Brightness CDF
            let mut hist = [0_u64; 1024];
            for px in input.data.chunks_exact(4) {
                let l = luma709(px[0], px[1], px[2]).clamp(0.0, 1.0);
                hist[(l * 1023.0).round() as usize] += 1;
            }
            let cdf = build_cdf(&hist);
            map_pixels(input, |px| {
                let l = luma709(px[0], px[1], px[2]);
                let eq_l = lookup_cdf(&cdf, l);
                let scale = if l > 1e-5 { (eq_l / l).clamp(0.0, 10.0) } else { 1.0 };
                let eq_rgb = if l > 1e-5 {
                    [px[0] * scale, px[1] * scale, px[2] * scale]
                } else {
                    [eq_l, eq_l, eq_l]
                };
                [
                    lerp(px[0], eq_rgb[0], amount),
                    lerp(px[1], eq_rgb[1], amount),
                    lerp(px[2], eq_rgb[2], amount),
                    px[3],
                ]
            })
        }
        2 => {
            // Photoshop Style (pooled RGB histogram)
            let mut hist = [0_u64; 1024];
            for px in input.data.chunks_exact(4) {
                for c in 0..3 {
                    let b = (px[c].clamp(0.0, 1.0) * 1023.0).round() as usize;
                    hist[b] += 1;
                }
            }
            let cdf = build_cdf(&hist);
            map_pixels(input, |px| {
                [
                    lerp(px[0], lookup_cdf(&cdf, px[0]), amount),
                    lerp(px[1], lookup_cdf(&cdf, px[1]), amount),
                    lerp(px[2], lookup_cdf(&cdf, px[2]), amount),
                    px[3],
                ]
            })
        }
        _ => {
            // Independent per-channel RGB CDF
            let mut hr = [0_u64; 1024];
            let mut hg = [0_u64; 1024];
            let mut hb = [0_u64; 1024];
            for px in input.data.chunks_exact(4) {
                hr[(px[0].clamp(0.0, 1.0) * 1023.0).round() as usize] += 1;
                hg[(px[1].clamp(0.0, 1.0) * 1023.0).round() as usize] += 1;
                hb[(px[2].clamp(0.0, 1.0) * 1023.0).round() as usize] += 1;
            }
            let cr = build_cdf(&hr);
            let cg = build_cdf(&hg);
            let cb = build_cdf(&hb);
            map_pixels(input, |px| {
                [
                    lerp(px[0], lookup_cdf(&cr, px[0]), amount),
                    lerp(px[1], lookup_cdf(&cg, px[1]), amount),
                    lerp(px[2], lookup_cdf(&cb, px[2]), amount),
                    px[3],
                ]
            })
        }
    }
}

// ---------------------------------------------------------------------------
// 21. Exposure
// ---------------------------------------------------------------------------

fn apply_exposure(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let m_ev = param_f32(params, "master_exposure", 0.0);
    let m_off = param_f32(params, "master_offset", 0.0);
    let m_gam = param_f32(params, "master_gamma", 1.0).max(0.01);

    let gain = [
        2.0_f32.powf(m_ev + param_f32(params, "red_exposure", 0.0)),
        2.0_f32.powf(m_ev + param_f32(params, "green_exposure", 0.0)),
        2.0_f32.powf(m_ev + param_f32(params, "blue_exposure", 0.0)),
    ];
    let offset = [
        m_off + param_f32(params, "red_offset", 0.0),
        m_off + param_f32(params, "green_offset", 0.0),
        m_off + param_f32(params, "blue_offset", 0.0),
    ];
    let inv_gamma = [
        1.0 / (m_gam * param_f32(params, "red_gamma", 1.0).max(0.01)),
        1.0 / (m_gam * param_f32(params, "green_gamma", 1.0).max(0.01)),
        1.0 / (m_gam * param_f32(params, "blue_gamma", 1.0).max(0.01)),
    ];
    let bypass_linear = param_bool(params, "bypass_linear_light", false);

    map_pixels(input, |px| {
        let mut out = [0.0_f32; 3];
        for c in 0..3 {
            let v = if bypass_linear {
                let g_v = linear_to_srgb_channel(px[c]);
                let adj = signed_pow(g_v * gain[c] + offset[c], inv_gamma[c]);
                srgb_to_linear_channel(adj)
            } else {
                signed_pow(px[c] * gain[c] + offset[c], inv_gamma[c])
            };
            out[c] = v;
        }
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 22. Gamma/Pedestal/Gain
// ---------------------------------------------------------------------------

fn apply_gamma_pedestal_gain(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let black_stretch = param_f32(params, "black_stretch", 0.0).clamp(-0.99, 0.99);
    let inv_stretch = 1.0 / (1.0 - black_stretch).max(1e-4);

    let inv_g = [
        1.0 / param_f32(params, "red_gamma", 1.0).max(0.01),
        1.0 / param_f32(params, "green_gamma", 1.0).max(0.01),
        1.0 / param_f32(params, "blue_gamma", 1.0).max(0.01),
    ];
    let ped = [
        param_f32(params, "red_pedestal", 0.0),
        param_f32(params, "green_pedestal", 0.0),
        param_f32(params, "blue_pedestal", 0.0),
    ];
    let gain = [
        param_f32(params, "red_gain", 1.0),
        param_f32(params, "green_gain", 1.0),
        param_f32(params, "blue_gain", 1.0),
    ];

    map_pixels(input, |px| {
        let mut out = [0.0_f32; 3];
        for c in 0..3 {
            let stretched = (px[c] - black_stretch) * inv_stretch;
            let gamma_ed = signed_pow(stretched, inv_g[c]);
            out[c] = gamma_ed * gain[c] + ped[c];
        }
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 23. Hue/Saturation (Master + 6 Hue Ranges + Colorize)
// ---------------------------------------------------------------------------

fn apply_hue_saturation(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let colorize = param_bool(params, "colorize", false);
    if colorize {
        let ch = param_f32(params, "colorize_hue", 0.0);
        let cs = (param_f32(params, "colorize_saturation", 25.0) / 100.0).clamp(0.0, 1.0);
        let cl = param_f32(params, "colorize_lightness", 0.0) / 100.0;
        return map_pixels(input, |px| {
            let l_raw = luma709(px[0], px[1], px[2]);
            let scale = l_raw.max(1.0);
            let floor = l_raw.min(0.0);
            let l0 = ((l_raw - floor) / scale).clamp(0.0, 1.0);
            let nl = if cl >= 0.0 { l0 + (1.0 - l0) * cl } else { l0 * (1.0 + cl) }.clamp(0.0, 1.0);
            let rgb = hsl_to_rgb_hdr(ch, cs, nl, scale, floor);
            [rgb[0], rgb[1], rgb[2], px[3]]
        });
    }

    let m_h = param_f32(params, "master_hue", 0.0);
    let m_s = param_f32(params, "master_saturation", 0.0) / 100.0;
    let m_l = param_f32(params, "master_lightness", 0.0) / 100.0;

    // 6 hue range centers (degrees): Red=0, Yellow=60, Green=120, Cyan=180, Blue=240, Magenta=300
    let centers = [0.0_f32, 60.0, 120.0, 180.0, 240.0, 300.0];
    let prefixes = ["reds", "yellows", "greens", "cyans", "blues", "magentas"];
    let mut r_h = [0.0_f32; 6];
    let mut r_s = [0.0_f32; 6];
    let mut r_l = [0.0_f32; 6];
    let mut any_range = false;
    for i in 0..6 {
        r_h[i] = param_f32(params, &format!("{}_hue", prefixes[i]), 0.0);
        r_s[i] = param_f32(params, &format!("{}_saturation", prefixes[i]), 0.0) / 100.0;
        r_l[i] = param_f32(params, &format!("{}_lightness", prefixes[i]), 0.0) / 100.0;
        if r_h[i].abs() > 1e-4 || r_s[i].abs() > 1e-4 || r_l[i].abs() > 1e-4 {
            any_range = true;
        }
    }

    map_pixels(input, |px| {
        let (h, s, l, scale, floor) = rgb_to_hsl_hdr(px[0], px[1], px[2]);
        let mut dh = m_h;
        let mut ds = m_s;
        let mut dl = m_l;

        if any_range && s > 1e-4 {
            for i in 0..6 {
                let dist = hue_distance_deg(h, centers[i]);
                // Trapezoid: full weight within 15 deg, smooth falloff to 0 at 45 deg.
                let w = 1.0 - smoothstep(15.0, 45.0, dist);
                if w > 0.0 {
                    dh += r_h[i] * w;
                    ds += r_s[i] * w;
                    dl += r_l[i] * w;
                }
            }
        }

        let nh = (h + dh).rem_euclid(360.0);
        let ns = if ds >= 0.0 {
            (s + (1.0 - s) * ds * s.sqrt()).min(1.0).max(s * (1.0 + ds)).min(1.0)
        } else {
            (s * (1.0 + ds)).clamp(0.0, 1.0)
        };
        let nl = if dl >= 0.0 {
            l + (1.0 - l) * dl.min(1.0)
        } else {
            l * (1.0 + dl.max(-1.0))
        }
        .clamp(0.0, 1.0);

        let rgb = hsl_to_rgb_hdr(nh, ns, nl, scale, floor);
        [rgb[0], rgb[1], rgb[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 24. Leave Color
// ---------------------------------------------------------------------------

fn apply_leave_color(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let decolor = (param_f32(params, "amount_to_decolor", 100.0) / 100.0).clamp(0.0, 1.0);
    let leave = param_color(params, "color_to_leave", [1.0, 0.0, 0.0, 1.0]);
    let tol = (param_f32(params, "tolerance", 15.0) / 100.0).clamp(0.0, 1.0);
    let soft = (param_f32(params, "edge_softness", 10.0) / 100.0).clamp(0.0, 1.0);
    let mode = param_i32(params, "match_colors", 0);

    let (lh, ls, _) = rgb_to_hsl_sdr(leave[0].clamp(0.0, 1.0), leave[1].clamp(0.0, 1.0), leave[2].clamp(0.0, 1.0));

    map_pixels(input, |px| {
        let dist = if mode == 1 {
            let (h, s, _, _, _) = rgb_to_hsl_hdr(px[0], px[1], px[2]);
            let dh = hue_distance_deg(h, lh) / 180.0;
            if s < 0.03 && ls >= 0.03 { 1.0 } else { dh }
        } else {
            let dr = px[0] - leave[0];
            let dg = px[1] - leave[1];
            let db = px[2] - leave[2];
            (dr * dr + dg * dg + db * db).sqrt() / 1.732_050_8
        };

        let keep = 1.0 - smoothstep(tol, (tol + soft).max(tol + 1e-4), dist);
        let gray_amount = (1.0 - keep) * decolor;
        let y = luma709(px[0], px[1], px[2]);
        [
            lerp(px[0], y, gray_amount),
            lerp(px[1], y, gray_amount),
            lerp(px[2], y, gray_amount),
            px[3],
        ]
    })
}

// ---------------------------------------------------------------------------
// 25 & 26. Levels & Levels (Individual Controls)
// ---------------------------------------------------------------------------

#[inline]
fn levels_channel(
    v: f32,
    in_b: f32,
    in_w: f32,
    gamma: f32,
    out_b: f32,
    out_w: f32,
    clip_b: bool,
    clip_w: bool,
) -> f32 {
    let span = (in_w - in_b).max(1e-6);
    let norm = (v - in_b) / span;
    let g = signed_pow(norm, 1.0 / gamma.max(0.01));
    let mut res = out_b + g * (out_w - out_b);
    let lo = out_b.min(out_w);
    let hi = out_b.max(out_w);
    if clip_b && res < lo {
        res = lo;
    }
    if clip_w && res > hi {
        res = hi;
    }
    res
}

fn apply_levels(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let ch = param_i32(params, "channel", 0);
    let in_b = param_f32(params, "input_black", 0.0);
    let in_w = param_f32(params, "input_white", 1.0);
    let gamma = param_f32(params, "gamma", 1.0).max(0.01);
    let out_b = param_f32(params, "output_black", 0.0);
    let out_w = param_f32(params, "output_white", 1.0);
    let clip_b = param_bool(params, "clip_to_output_black", false);
    let clip_w = param_bool(params, "clip_to_output_white", false);

    map_pixels(input, |px| match ch {
        1 => [levels_channel(px[0], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w), px[1], px[2], px[3]],
        2 => [px[0], levels_channel(px[1], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w), px[2], px[3]],
        3 => [px[0], px[1], levels_channel(px[2], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w), px[3]],
        4 => [px[0], px[1], px[2], levels_channel(px[3], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w)],
        _ => [
            levels_channel(px[0], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w),
            levels_channel(px[1], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w),
            levels_channel(px[2], in_b, in_w, gamma, out_b, out_w, clip_b, clip_w),
            px[3],
        ],
    })
}

fn apply_levels_ic(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let get = |prefix: &str| {
        (
            param_f32(params, &format!("{prefix}_input_black"), 0.0),
            param_f32(params, &format!("{prefix}_input_white"), 1.0),
            param_f32(params, &format!("{prefix}_gamma"), 1.0).max(0.01),
            param_f32(params, &format!("{prefix}_output_black"), 0.0),
            param_f32(params, &format!("{prefix}_output_white"), 1.0),
        )
    };
    let m = get("rgb");
    let r = get("red");
    let g = get("green");
    let b = get("blue");
    let a = get("alpha");
    let clip_b = param_bool(params, "clip_to_output_black", false);
    let clip_w = param_bool(params, "clip_to_output_white", false);

    map_pixels(input, |px| {
        let mr = levels_channel(px[0], m.0, m.1, m.2, m.3, m.4, clip_b, clip_w);
        let mg = levels_channel(px[1], m.0, m.1, m.2, m.3, m.4, clip_b, clip_w);
        let mb = levels_channel(px[2], m.0, m.1, m.2, m.3, m.4, clip_b, clip_w);
        [
            levels_channel(mr, r.0, r.1, r.2, r.3, r.4, clip_b, clip_w),
            levels_channel(mg, g.0, g.1, g.2, g.3, g.4, clip_b, clip_w),
            levels_channel(mb, b.0, b.1, b.2, b.3, b.4, clip_b, clip_w),
            levels_channel(px[3], a.0, a.1, a.2, a.3, a.4, clip_b, clip_w),
        ]
    })
}

// ---------------------------------------------------------------------------
// 27. Multi-Tone Tint (CC Toner)
// ---------------------------------------------------------------------------

fn apply_multi_tone_tint(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let tones = param_i32(params, "tones", 1); // 0=Duotone, 1=Tritone, 2=Pentone
    let hi = param_color(params, "highlights", [1.0, 0.96, 0.88, 1.0]);
    let br = param_color(params, "brights", [0.85, 0.72, 0.55, 1.0]);
    let md = param_color(params, "midtones", [0.55, 0.42, 0.30, 1.0]);
    let dk = param_color(params, "darktones", [0.25, 0.16, 0.12, 1.0]);
    let sh = param_color(params, "shadows", [0.04, 0.02, 0.02, 1.0]);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let stops2 = [[sh[0], sh[1], sh[2]], [hi[0], hi[1], hi[2]]];
    let stops3 = [[sh[0], sh[1], sh[2]], [md[0], md[1], md[2]], [hi[0], hi[1], hi[2]]];
    let stops5 = [
        [sh[0], sh[1], sh[2]],
        [dk[0], dk[1], dk[2]],
        [md[0], md[1], md[2]],
        [br[0], br[1], br[2]],
        [hi[0], hi[1], hi[2]],
    ];

    map_pixels(input, |px| {
        let l = luma709(px[0], px[1], px[2]);
        let hdr_scale = l.max(1.0);
        let t = (l / hdr_scale).clamp(0.0, 1.0);
        let mut mapped = match tones {
            0 => sample_stops(&stops2, t, true),
            2 => sample_stops(&stops5, t, true),
            _ => sample_stops(&stops3, t, true),
        };
        if hdr_scale > 1.0 {
            mapped[0] *= hdr_scale;
            mapped[1] *= hdr_scale;
            mapped[2] *= hdr_scale;
        }
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], mapped, blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 28. OCIO CDL Transform (ASC CDL v1.2 Forward & Inverse)
// ---------------------------------------------------------------------------

fn apply_ocio_cdl(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let slope = param_vec3(params, "slope", [1.0, 1.0, 1.0]);
    let offset = param_vec3(params, "offset", [0.0, 0.0, 0.0]);
    let power = param_vec3(params, "power", [1.0, 1.0, 1.0]);
    let sat = param_f32(params, "saturation", 1.0).max(0.0);
    let direction = param_i32(params, "direction", 0); // 0=Forward, 1=Inverse
    let style = param_i32(params, "style", 0); // 0=ASC CDL v1.2, 1=No Clamp HDR

    map_pixels(input, |px| {
        if direction == 0 {
            let mut c = [0.0_f32; 3];
            for i in 0..3 {
                let lin = px[i] * slope[i] + offset[i];
                let p = power[i].max(1e-4);
                c[i] = if style == 0 {
                    lin.max(0.0).powf(p)
                } else {
                    signed_pow(lin, p)
                };
            }
            let l = luma709(c[0], c[1], c[2]);
            let mut out = [l + sat * (c[0] - l), l + sat * (c[1] - l), l + sat * (c[2] - l)];
            if style == 0 {
                out[0] = out[0].max(0.0);
                out[1] = out[1].max(0.0);
                out[2] = out[2].max(0.0);
            }
            [out[0], out[1], out[2], px[3]]
        } else {
            // Exact Inverse ASC CDL: undo saturation -> undo power -> undo offset & slope.
            let inv_sat = if sat > 1e-5 { 1.0 / sat } else { 1.0 };
            let l = luma709(px[0], px[1], px[2]);
            let unsat = [l + inv_sat * (px[0] - l), l + inv_sat * (px[1] - l), l + inv_sat * (px[2] - l)];
            let mut out = [0.0_f32; 3];
            for i in 0..3 {
                let p = power[i].max(1e-4);
                let unpow = if style == 0 {
                    unsat[i].max(0.0).powf(1.0 / p)
                } else {
                    signed_pow(unsat[i], 1.0 / p)
                };
                let s = if slope[i].abs() > 1e-6 { slope[i] } else { 1e-6 };
                out[i] = (unpow - offset[i]) / s;
            }
            [out[0], out[1], out[2], px[3]]
        }
    })
}

// ---------------------------------------------------------------------------
// 29. OCIO Color Space Transform (Matrices + Transfer Functions)
// ---------------------------------------------------------------------------

#[inline]
fn mul_mat3(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

// Exact D65 / Bradford-adapted 3x3 linear gamut matrices via Linear Rec.709/sRGB connection space.
const AP1_TO_REC709: [[f32; 3]; 3] = [
    [1.705051, -0.621792, -0.083259],
    [-0.130256, 1.140805, -0.010549],
    [-0.024003, -0.128969, 1.152972],
];
const REC709_TO_AP1: [[f32; 3]; 3] = [
    [0.613097, 0.339523, 0.047379],
    [0.070194, 0.916354, 0.013452],
    [0.020616, 0.109570, 0.869815],
];
const AP0_TO_REC709: [[f32; 3]; 3] = [
    [2.521686, -1.134131, -0.387555],
    [-0.276480, 1.372719, -0.096239],
    [-0.015378, -0.152975, 1.168353],
];
const REC709_TO_AP0: [[f32; 3]; 3] = [
    [0.439701, 0.382978, 0.177335],
    [0.089792, 0.813423, 0.096762],
    [0.017544, 0.111545, 0.870705],
];
const REC2020_TO_REC709: [[f32; 3]; 3] = [
    [1.660491, -0.587641, -0.072850],
    [-0.124550, 1.132900, -0.008349],
    [-0.018151, -0.100579, 1.118730],
];
const REC709_TO_REC2020: [[f32; 3]; 3] = [
    [0.627404, 0.329283, 0.043313],
    [0.069097, 0.919540, 0.011362],
    [0.016391, 0.088013, 0.895595],
];
const P3_TO_REC709: [[f32; 3]; 3] = [
    [1.224940, -0.224940, 0.0],
    [-0.042057, 1.042057, 0.0],
    [-0.019638, -0.078636, 1.098274],
];
const REC709_TO_P3: [[f32; 3]; 3] = [
    [0.822462, 0.177538, 0.0],
    [0.033194, 0.966806, 0.0],
    [0.017083, 0.072397, 0.910520],
];

// Official ACEScct transfer curve (S-2016-001).
#[inline]
fn acescct_to_linear(v: f32) -> f32 {
    if v <= 0.155_251_14 {
        (v - 0.072_905_534) / 10.540_238
    } else {
        2.0_f32.powf((v * 17.52 - 9.72).min(20.0))
    }
}

#[inline]
fn linear_to_acescct(v: f32) -> f32 {
    if v <= 0.007_812_5 {
        10.540_238 * v + 0.072_905_534
    } else {
        (v.log2() + 9.72) / 17.52
    }
}

// Official ARRI LogC3 (EI 800) transfer curve.
#[inline]
fn logc3_to_linear(v: f32) -> f32 {
    const CUT: f32 = 0.010_591;
    const A: f32 = 5.555_556;
    const B: f32 = 0.052_272;
    const C: f32 = 0.247_190;
    const D: f32 = 0.385_537;
    const E: f32 = 5.367_655;
    const F: f32 = 0.092_809;
    let e_cut = E * CUT + F;
    if v > e_cut {
        (10.0_f32.powf(((v - D) / C).min(10.0)) - B) / A
    } else {
        (v - F) / E
    }
}

#[inline]
fn linear_to_logc3(v: f32) -> f32 {
    const CUT: f32 = 0.010_591;
    const A: f32 = 5.555_556;
    const B: f32 = 0.052_272;
    const C: f32 = 0.247_190;
    const D: f32 = 0.385_537;
    const E: f32 = 5.367_655;
    const F: f32 = 0.092_809;
    if v > CUT {
        C * (A * v + B).log10() + D
    } else {
        E * v + F
    }
}

// SMPTE ST 2084 PQ inverse EOTF (linear nits normalized where 1.0 = 100 nits -> 10000 nits peak).
#[inline]
fn linear_to_pq(v: f32) -> f32 {
    const M1: f32 = 0.159_301_76;
    const M2: f32 = 78.843_75;
    const C1: f32 = 0.835_937_5;
    const C2: f32 = 18.851_563;
    const C3: f32 = 18.687_5;
    let y = (v.max(0.0) * 0.01).clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

fn color_space_to_lin709(space: i32, rgb: [f32; 3]) -> [f32; 3] {
    match space {
        0 => rgb, // Linear sRGB / Rec.709
        1 => [srgb_to_linear_channel(rgb[0]), srgb_to_linear_channel(rgb[1]), srgb_to_linear_channel(rgb[2])],
        2 => [signed_pow(rgb[0], 2.4), signed_pow(rgb[1], 2.4), signed_pow(rgb[2], 2.4)],
        3 => mul_mat3(&AP1_TO_REC709, rgb), // ACEScg
        4 => mul_mat3(&AP0_TO_REC709, rgb), // ACES2065-1
        5 => {
            // ACEScct (log AP1)
            let ap1 = [acescct_to_linear(rgb[0]), acescct_to_linear(rgb[1]), acescct_to_linear(rgb[2])];
            mul_mat3(&AP1_TO_REC709, ap1)
        }
        6 => mul_mat3(&REC2020_TO_REC709, rgb),
        7 => mul_mat3(&P3_TO_REC709, rgb),
        8 => {
            // LogC3 (approx wide gamut -> Rec.709 via linear LogC3)
            [logc3_to_linear(rgb[0]), logc3_to_linear(rgb[1]), logc3_to_linear(rgb[2])]
        }
        _ => rgb,
    }
}

fn lin709_to_color_space(space: i32, rgb: [f32; 3]) -> [f32; 3] {
    match space {
        0 => rgb,
        1 => [linear_to_srgb_channel(rgb[0]), linear_to_srgb_channel(rgb[1]), linear_to_srgb_channel(rgb[2])],
        2 => [signed_pow(rgb[0], 1.0 / 2.4), signed_pow(rgb[1], 1.0 / 2.4), signed_pow(rgb[2], 1.0 / 2.4)],
        3 => mul_mat3(&REC709_TO_AP1, rgb),
        4 => mul_mat3(&REC709_TO_AP0, rgb),
        5 => {
            let ap1 = mul_mat3(&REC709_TO_AP1, rgb);
            [linear_to_acescct(ap1[0]), linear_to_acescct(ap1[1]), linear_to_acescct(ap1[2])]
        }
        6 => mul_mat3(&REC709_TO_REC2020, rgb),
        7 => mul_mat3(&REC709_TO_P3, rgb),
        8 => [linear_to_logc3(rgb[0]), linear_to_logc3(rgb[1]), linear_to_logc3(rgb[2])],
        _ => rgb,
    }
}

fn apply_ocio_color_space(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let in_sp = param_i32(params, "input_space", 0);
    let out_sp = param_i32(params, "output_space", 1);
    if in_sp == out_sp {
        return input.clone();
    }
    map_pixels(input, |px| {
        let lin = color_space_to_lin709(in_sp, [px[0], px[1], px[2]]);
        let dst = lin709_to_color_space(out_sp, lin);
        [dst[0], dst[1], dst[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 30. OCIO Display Transform (ACES / AgX / Filmic / Raw + Display Gamut/EOTF)
// ---------------------------------------------------------------------------

#[inline]
fn tonemap_aces(rgb: [f32; 3]) -> [f32; 3] {
    // Narkowicz ACES RRT+ODT rational polynomial in AP1.
    let ap1 = mul_mat3(&REC709_TO_AP1, rgb);
    let f = |x: f32| -> f32 {
        let x = x.max(0.0);
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
    };
    let tm_ap1 = [f(ap1[0]), f(ap1[1]), f(ap1[2])];
    let back = mul_mat3(&AP1_TO_REC709, tm_ap1);
    [back[0].clamp(0.0, 1.0), back[1].clamp(0.0, 1.0), back[2].clamp(0.0, 1.0)]
}

#[inline]
fn tonemap_agx(rgb: [f32; 3]) -> [f32; 3] {
    // Authentic Troy Sobotka AgX inset -> log2 sigmoid -> outset highlight desaturation.
    const INSET: [[f32; 3]; 3] = [
        [0.842479, 0.078434, 0.079224],
        [0.042328, 0.878469, 0.079166],
        [0.042376, 0.078434, 0.879143],
    ];
    const OUTSET: [[f32; 3]; 3] = [
        [1.196879, -0.098021, -0.099030],
        [-0.052897, 1.151903, -0.098961],
        [-0.052972, -0.098043, 1.151074],
    ];
    let v = mul_mat3(&INSET, [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]);
    let mut out = [0.0_f32; 3];
    for i in 0..3 {
        let log_v = ((v[i].max(1e-6).log2() + 12.473_93) / 16.5).clamp(0.0, 1.0);
        // 6th-order AgX default contrast approximation polynomial.
        let x = log_v;
        let x2 = x * x;
        let x4 = x2 * x2;
        out[i] = (15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232)
            .clamp(0.0, 1.0);
    }
    let res = mul_mat3(&OUTSET, out);
    // Outset output is in display-referred ~2.2 space; return linear for display EOTF stage.
    [
        res[0].clamp(0.0, 1.0).powf(2.2),
        res[1].clamp(0.0, 1.0).powf(2.2),
        res[2].clamp(0.0, 1.0).powf(2.2),
    ]
}

#[inline]
fn tonemap_filmic(rgb: [f32; 3]) -> [f32; 3] {
    let hable = |x: f32| -> f32 {
        let x = x.max(0.0);
        ((x * (0.15 * x + 0.05) + 0.004) / (x * (0.15 * x + 0.50) + 0.06)) - 0.02 / 0.30
    };
    let white_scale = 1.0 / hable(11.2);
    [
        (hable(rgb[0] * 2.0) * white_scale).clamp(0.0, 1.0),
        (hable(rgb[1] * 2.0) * white_scale).clamp(0.0, 1.0),
        (hable(rgb[2] * 2.0) * white_scale).clamp(0.0, 1.0),
    ]
}

fn apply_ocio_display(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let in_sp = match param_i32(params, "input_space", 1) {
        0 => 3, // ACEScg
        2 => 5, // ACEScct
        3 => 8, // LogC3
        _ => 0, // Linear sRGB / Rec.709
    };
    let display = param_i32(params, "display", 0); // 0=sRGB, 1=Rec.709, 2=Display P3, 3=Rec.2020 PQ
    let view = param_i32(params, "view", 0); // 0=ACES, 1=AgX, 2=Filmic, 3=Raw, 4=Un-tone-mapped
    let ev = param_f32(params, "exposure", 0.0);
    let gamma = param_f32(params, "gamma", 1.0).max(0.05);
    let gain = 2.0_f32.powf(ev);
    let inv_g = 1.0 / gamma;

    map_pixels(input, |px| {
        if view == 3 {
            // Raw bypasses tone mapping and display EOTF, applying only exposure/gamma.
            return [
                signed_pow(px[0] * gain, inv_g),
                signed_pow(px[1] * gain, inv_g),
                signed_pow(px[2] * gain, inv_g),
                px[3],
            ];
        }
        let mut lin = color_space_to_lin709(in_sp, [px[0], px[1], px[2]]);
        lin[0] *= gain;
        lin[1] *= gain;
        lin[2] *= gain;

        let tm = match view {
            0 => tonemap_aces(lin),
            1 => tonemap_agx(lin),
            2 => tonemap_filmic(lin),
            _ => lin,
        };

        let disp_rgb = match display {
            1 => {
                // Rec.709 BT.1886 (2.4)
                [signed_pow(tm[0], 1.0 / 2.4), signed_pow(tm[1], 1.0 / 2.4), signed_pow(tm[2], 1.0 / 2.4)]
            }
            2 => {
                // Display P3 (P3 primaries + sRGB transfer)
                let p3 = mul_mat3(&REC709_TO_P3, tm);
                [linear_to_srgb_channel(p3[0]), linear_to_srgb_channel(p3[1]), linear_to_srgb_channel(p3[2])]
            }
            3 => {
                // Rec.2020 PQ
                let r2020 = mul_mat3(&REC709_TO_REC2020, tm);
                [linear_to_pq(r2020[0]), linear_to_pq(r2020[1]), linear_to_pq(r2020[2])]
            }
            _ => {
                // sRGB
                [linear_to_srgb_channel(tm[0]), linear_to_srgb_channel(tm[1]), linear_to_srgb_channel(tm[2])]
            }
        };

        [
            signed_pow(disp_rgb[0], inv_g),
            signed_pow(disp_rgb[1], inv_g),
            signed_pow(disp_rgb[2], inv_g),
            px[3],
        ]
    })
}

// ---------------------------------------------------------------------------
// 31. OCIO File Transform (.cube 3D/1D LUT parser + Tetrahedral/Trilinear/Nearest)
// ---------------------------------------------------------------------------

struct Lut3D {
    size: usize,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
    /// Row order per .cube specification: R varies fastest, then G, then B.
    data: Vec<[f32; 3]>,
}

impl Lut3D {
    fn from_cube_file(path: &str) -> Option<Self> {
        if path.trim().is_empty() {
            return None;
        }
        let text = std::fs::read_to_string(path).ok()?;
        let mut size_3d: Option<usize> = None;
        let mut domain_min = [0.0_f32; 3];
        let mut domain_max = [1.0_f32; 3];
        let mut data = Vec::new();
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.is_empty() {
                continue;
            }
            match parts[0] {
                "TITLE" => {}
                "LUT_3D_SIZE" if parts.len() >= 2 => {
                    size_3d = parts[1].parse::<usize>().ok();
                }
                "DOMAIN_MIN" if parts.len() >= 4 => {
                    if let (Ok(r), Ok(g), Ok(b)) = (parts[1].parse(), parts[2].parse(), parts[3].parse()) {
                        domain_min = [r, g, b];
                    }
                }
                "DOMAIN_MAX" if parts.len() >= 4 => {
                    if let (Ok(r), Ok(g), Ok(b)) = (parts[1].parse(), parts[2].parse(), parts[3].parse()) {
                        domain_max = [r, g, b];
                    }
                }
                _ if parts.len() >= 3 => {
                    if let (Ok(r), Ok(g), Ok(b)) = (parts[0].parse(), parts[1].parse(), parts[2].parse()) {
                        data.push([r, g, b]);
                    }
                }
                _ => {}
            }
        }
        let size = size_3d?;
        if size >= 2 && data.len() == size * size * size {
            Some(Self { size, domain_min, domain_max, data })
        } else {
            None
        }
    }

    fn from_preset(preset: i32) -> Self {
        const N: usize = 17;
        let mut data = Vec::with_capacity(N * N * N);
        for bi in 0..N {
            let b = bi as f32 / (N - 1) as f32;
            for gi in 0..N {
                let g = gi as f32 / (N - 1) as f32;
                for ri in 0..N {
                    let r = ri as f32 / (N - 1) as f32;
                    let rgb = match preset {
                        1 => {
                            // Warm Film 2383
                            let sc = |v: f32| lerp(v, v * v * (3.0 - 2.0 * v), 0.35);
                            let (rr, gg, bb) = (sc(r), sc(g), sc(b));
                            let l = luma709(rr, gg, bb);
                            [
                                (rr * 1.06 + (1.0 - l) * 0.015).clamp(0.0, 1.0),
                                (gg * 1.01 + l * 0.015).clamp(0.0, 1.0),
                                (bb * 0.90 + (1.0 - l) * 0.03).clamp(0.0, 1.0),
                            ]
                        }
                        2 => {
                            // Teal & Orange
                            let l = luma709(r, g, b);
                            let sh = 1.0 - smoothstep(0.0, 0.55, l);
                            let hi = smoothstep(0.45, 1.0, l);
                            [
                                (r - sh * 0.08 + hi * 0.12).clamp(0.0, 1.0),
                                (g + sh * 0.04 + hi * 0.03).clamp(0.0, 1.0),
                                (b + sh * 0.12 - hi * 0.10).clamp(0.0, 1.0),
                            ]
                        }
                        3 => {
                            // Bleach Bypass
                            let l = luma709(r, g, b);
                            let desat = [lerp(r, l, 0.55), lerp(g, l, 0.55), lerp(b, l, 0.55)];
                            let ov = |v: f32| overlay_ch(v, l);
                            [
                                lerp(desat[0], ov(desat[0]), 0.65).clamp(0.0, 1.0),
                                lerp(desat[1], ov(desat[1]), 0.65).clamp(0.0, 1.0),
                                lerp(desat[2], ov(desat[2]), 0.65).clamp(0.0, 1.0),
                            ]
                        }
                        4 => {
                            // Noir High Contrast
                            let l = luma709(r, g, b);
                            let c = (l * l * (3.0 - 2.0 * l)).powf(1.15);
                            [c * 0.96, c * 0.98, c * 1.04]
                        }
                        5 => {
                            // Pastel Fade
                            let l = luma709(r, g, b);
                            [
                                (lerp(r, l, 0.25) * 0.85 + 0.11).clamp(0.0, 1.0),
                                (lerp(g, l, 0.25) * 0.85 + 0.10).clamp(0.0, 1.0),
                                (lerp(b, l, 0.25) * 0.85 + 0.12).clamp(0.0, 1.0),
                            ]
                        }
                        _ => [r, g, b], // Identity
                    };
                    data.push(rgb);
                }
            }
        }
        Self { size: N, domain_min: [0.0; 3], domain_max: [1.0; 3], data }
    }

    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.data[(b * self.size + g) * self.size + r]
    }

    fn sample(&self, rgb: [f32; 3], interp: i32) -> [f32; 3] {
        let max_i = (self.size - 1) as f32;
        let norm = |v: f32, lo: f32, hi: f32| -> f32 {
            let span = (hi - lo).max(1e-6);
            ((v - lo) / span).clamp(0.0, 1.0)
        };
        let u = norm(rgb[0], self.domain_min[0], self.domain_max[0]) * max_i;
        let v = norm(rgb[1], self.domain_min[1], self.domain_max[1]) * max_i;
        let w = norm(rgb[2], self.domain_min[2], self.domain_max[2]) * max_i;

        if interp == 2 {
            // Nearest
            let ri = (u.round() as usize).min(self.size - 1);
            let gi = (v.round() as usize).min(self.size - 1);
            let bi = (w.round() as usize).min(self.size - 1);
            return self.at(ri, gi, bi);
        }

        let r0 = (u.floor() as usize).min(self.size - 1);
        let g0 = (v.floor() as usize).min(self.size - 1);
        let b0 = (w.floor() as usize).min(self.size - 1);
        let r1 = (r0 + 1).min(self.size - 1);
        let g1 = (g0 + 1).min(self.size - 1);
        let b1 = (b0 + 1).min(self.size - 1);
        let dr = u - r0 as f32;
        let dg = v - g0 as f32;
        let db = w - b0 as f32;

        if interp == 1 {
            // Trilinear
            let c000 = self.at(r0, g0, b0);
            let c100 = self.at(r1, g0, b0);
            let c010 = self.at(r0, g1, b0);
            let c110 = self.at(r1, g1, b0);
            let c001 = self.at(r0, g0, b1);
            let c101 = self.at(r1, g0, b1);
            let c011 = self.at(r0, g1, b1);
            let c111 = self.at(r1, g1, b1);
            let mut out = [0.0_f32; 3];
            for i in 0..3 {
                let c00 = lerp(c000[i], c100[i], dr);
                let c10 = lerp(c010[i], c110[i], dr);
                let c01 = lerp(c001[i], c101[i], dr);
                let c11 = lerp(c011[i], c111[i], dr);
                let c0 = lerp(c00, c10, dg);
                let c1 = lerp(c01, c11, dg);
                out[i] = lerp(c0, c1, db);
            }
            return out;
        }

        // Exact 6-simplex Tetrahedral interpolation
        let c000 = self.at(r0, g0, b0);
        let c111 = self.at(r1, g1, b1);
        let (c_a, c_b, f1, f2, f3) = if dr >= dg {
            if dg >= db {
                (self.at(r1, g0, b0), self.at(r1, g1, b0), dr, dg, db)
            } else if dr >= db {
                (self.at(r1, g0, b0), self.at(r1, g0, b1), dr, db, dg)
            } else {
                (self.at(r0, g0, b1), self.at(r1, g0, b1), db, dr, dg)
            }
        } else if db > dg {
            (self.at(r0, g0, b1), self.at(r0, g1, b1), db, dg, dr)
        } else if db > dr {
            (self.at(r0, g1, b0), self.at(r0, g1, b1), dg, db, dr)
        } else {
            (self.at(r0, g1, b0), self.at(r1, g1, b0), dg, dr, db)
        };
        let mut out = [0.0_f32; 3];
        for i in 0..3 {
            out[i] = c000[i] + (c_a[i] - c000[i]) * f1 + (c_b[i] - c_a[i]) * f2 + (c111[i] - c_b[i]) * f3;
        }
        out
    }

    /// Approximate inverse of a 3D LUT using fixed-point iteration `x_{k+1} = x_k + (y - F(x_k))`.
    fn sample_inverse(&self, target: [f32; 3], interp: i32) -> [f32; 3] {
        let mut x = target;
        for _ in 0..6 {
            let fx = self.sample(x, interp);
            x[0] = (x[0] + (target[0] - fx[0]) * 0.75).clamp(0.0, 1.0);
            x[1] = (x[1] + (target[1] - fx[1]) * 0.75).clamp(0.0, 1.0);
            x[2] = (x[2] + (target[2] - fx[2]) * 0.75).clamp(0.0, 1.0);
        }
        x
    }
}

fn apply_ocio_file(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let path = param_str(params, "file_path", "");
    let preset = param_i32(params, "lut_preset", 0);
    let interp = param_i32(params, "interpolation", 0);
    let dir = param_i32(params, "direction", 0);
    let intensity = (param_f32(params, "intensity", 100.0) / 100.0).clamp(0.0, 1.0);

    let lut = Lut3D::from_cube_file(path).unwrap_or_else(|| Lut3D::from_preset(preset));

    map_pixels(input, |px| {
        let rgb = [px[0], px[1], px[2]];
        let mapped = if dir == 0 {
            lut.sample(rgb, interp)
        } else {
            lut.sample_inverse(rgb, interp)
        };
        [
            lerp(px[0], mapped[0], intensity),
            lerp(px[1], mapped[1], intensity),
            lerp(px[2], mapped[2], intensity),
            px[3],
        ]
    })
}

// ---------------------------------------------------------------------------
// 32. OCIO Look Transform
// ---------------------------------------------------------------------------

fn apply_ocio_look(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let work_sp = match param_i32(params, "working_space", 1) {
        0 => 3, // ACEScg
        2 => 5, // ACEScct
        _ => 0, // Linear sRGB / Rec.709
    };
    let look = param_i32(params, "look", 1);
    let dir = param_i32(params, "direction", 0); // 0=Forward, 1=Inverse
    let strength = (param_f32(params, "strength", 100.0) / 100.0).clamp(0.0, 1.0);

    if look == 0 || strength <= 1e-6 {
        return input.clone();
    }

    // Parameterize each look as an invertible CDL-style slope/offset/power/saturation tuple in working space.
    let (slope, offset, power, sat): ([f32; 3], [f32; 3], [f32; 3], f32) = match look {
        1 => ([1.08, 1.08, 1.08], [-0.03, -0.03, -0.03], [1.12, 1.12, 1.12], 1.15), // Punchy Contrast
        2 => ([1.08, 1.02, 0.90], [0.015, 0.005, -0.01], [1.05, 1.02, 0.98], 1.08), // Warm Kodak Print
        3 => ([0.93, 1.03, 1.08], [-0.005, 0.008, 0.015], [1.02, 1.0, 0.96], 1.04), // Cool Fuji
        4 => ([1.15, 1.04, 0.84], [0.02, 0.01, -0.01], [0.95, 0.98, 1.05], 1.18), // Golden Hour
        5 => ([0.92, 1.02, 1.06], [-0.015, 0.015, 0.025], [1.05, 1.0, 0.96], 0.95), // Cyan Shadows
        _ => ([1.05, 1.05, 1.05], [-0.02, -0.02, -0.02], [1.10, 1.10, 1.10], 0.0), // Monochrome Film
    };

    map_pixels(input, |px| {
        let ws = lin709_to_color_space(work_sp, [px[0], px[1], px[2]]);
        let graded = if dir == 0 {
            let c = [
                signed_pow(ws[0] * slope[0] + offset[0], power[0]),
                signed_pow(ws[1] * slope[1] + offset[1], power[1]),
                signed_pow(ws[2] * slope[2] + offset[2], power[2]),
            ];
            let l = luma709(c[0], c[1], c[2]);
            [l + sat * (c[0] - l), l + sat * (c[1] - l), l + sat * (c[2] - l)]
        } else {
            let inv_sat = if sat > 1e-4 { 1.0 / sat } else { 1.0 };
            let l = luma709(ws[0], ws[1], ws[2]);
            let unsat = [l + inv_sat * (ws[0] - l), l + inv_sat * (ws[1] - l), l + inv_sat * (ws[2] - l)];
            [
                (signed_pow(unsat[0], 1.0 / power[0]) - offset[0]) / slope[0],
                (signed_pow(unsat[1], 1.0 / power[1]) - offset[1]) / slope[1],
                (signed_pow(unsat[2], 1.0 / power[2]) - offset[2]) / slope[2],
            ]
        };
        let back = color_space_to_lin709(work_sp, graded);
        [
            lerp(px[0], back[0], strength),
            lerp(px[1], back[1], strength),
            lerp(px[2], back[2], strength),
            px[3],
        ]
    })
}

// ---------------------------------------------------------------------------
// 33. PS Arbitrary Map
// ---------------------------------------------------------------------------

fn apply_ps_arbitrary_map(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let phase = param_f32(params, "phase", 0.0);
    let freq = param_f32(params, "frequency", 1.0).max(0.05);
    let waveform = param_i32(params, "waveform", 0);
    let apply_to = param_i32(params, "apply_phase_to", 0);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let x = i as f32 / 255.0;
        let t = (x * freq + phase).rem_euclid(1.0);
        *slot = match waveform {
            0 => {
                // Solarize tent: rises 0->1 then falls 1->0
                if t <= 0.5 { t * 2.0 } else { (1.0 - t) * 2.0 }
            }
            1 => 0.5 + 0.5 * (2.0 * PI * t).sin(), // Sine Wave
            2 => t, // Sawtooth
            3 => 1.0 - (2.0 * t - 1.0).abs(), // Triangle
            4 => ((t * 6.0).floor() / 5.0).clamp(0.0, 1.0), // Posterize Steps
            _ => {
                // Invert Midtones
                let inv = 1.0 - x;
                let mid = (4.0 * x * (1.0 - x)).clamp(0.0, 1.0);
                lerp(x, inv, mid)
            }
        };
    }

    let lookup = |v: f32| -> f32 {
        let vc = v.clamp(0.0, 1.0);
        let pos = vc * 255.0;
        let i0 = (pos.floor() as usize).min(254);
        let f = pos - i0 as f32;
        lerp(lut[i0], lut[i0 + 1], f)
    };

    map_pixels(input, |px| {
        let mapped = match apply_to {
            1 => {
                let l = luma709(px[0], px[1], px[2]);
                let ml = lookup(l);
                let s = if l > 1e-5 { (ml / l).clamp(0.0, 10.0) } else { 1.0 };
                if l > 1e-5 { [px[0] * s, px[1] * s, px[2] * s] } else { [ml, ml, ml] }
            }
            2 => [lookup(px[0]), px[1], px[2]],
            3 => [px[0], lookup(px[1]), px[2]],
            4 => [px[0], px[1], lookup(px[2])],
            _ => [lookup(px[0]), lookup(px[1]), lookup(px[2])],
        };
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], mapped, blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 34. Photo Filter
// ---------------------------------------------------------------------------

fn photo_filter_preset_rgb(index: i32, custom: [f32; 4]) -> [f32; 3] {
    match index {
        0 => [0.925, 0.541, 0.000], // Warming Filter (85)
        1 => [0.980, 0.588, 0.000], // Warming Filter (LBA)
        2 => [0.922, 0.694, 0.075], // Warming Filter (81)
        3 => [0.000, 0.427, 1.000], // Cooling Filter (80)
        4 => [0.000, 0.365, 1.000], // Cooling Filter (LBB)
        5 => [0.000, 0.710, 1.000], // Cooling Filter (82)
        6 => [0.918, 0.102, 0.102], // Red
        7 => [0.953, 0.518, 0.090], // Orange
        8 => [0.976, 0.890, 0.110], // Yellow
        9 => [0.098, 0.788, 0.098], // Green
        10 => [0.114, 0.796, 0.918], // Cyan
        11 => [0.114, 0.208, 0.918], // Blue
        12 => [0.608, 0.114, 0.918], // Violet
        13 => [0.890, 0.094, 0.890], // Magenta
        14 => [0.675, 0.478, 0.200], // Sepia
        15 => [1.000, 0.000, 0.000], // Deep Red
        16 => [0.000, 0.133, 0.804], // Deep Blue
        17 => [0.000, 0.553, 0.000], // Deep Emerald
        18 => [1.000, 0.835, 0.000], // Deep Yellow
        19 => [0.000, 0.761, 0.694], // Underwater
        _ => [custom[0], custom[1], custom[2]],
    }
}

fn apply_photo_filter(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let filter_idx = param_i32(params, "filter", 0);
    let custom = param_color(params, "color", [0.925, 0.541, 0.0, 1.0]);
    let density = (param_f32(params, "density", 25.0) / 100.0).clamp(0.0, 1.0);
    let preserve_luma = param_bool(params, "preserve_luminosity", true);
    let fc = photo_filter_preset_rgb(filter_idx, custom);

    map_pixels(input, |px| {
        let orig_l = luma709(px[0], px[1], px[2]);
        let mut r = lerp(px[0], px[0] * fc[0], density);
        let mut g = lerp(px[1], px[1] * fc[1], density);
        let mut b = lerp(px[2], px[2] * fc[2], density);
        if preserve_luma {
            let new_l = luma709(r, g, b);
            if new_l.abs() > 1e-5 && orig_l > 0.0 {
                let s = (orig_l / new_l).clamp(0.2, 5.0);
                r *= s;
                g *= s;
                b *= s;
            }
        }
        [r, g, b, px[3]]
    })
}

// ---------------------------------------------------------------------------
// 35. Selective Color (9 Ranges x CMYK Relative / Absolute)
// ---------------------------------------------------------------------------

fn apply_selective_color(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let method = param_i32(params, "method", 0); // 0=Relative, 1=Absolute
    let names = [
        "reds", "yellows", "greens", "cyans", "blues", "magentas", "whites", "neutrals", "blacks",
    ];
    let mut adj = [[0.0_f32; 4]; 9];
    for (i, name) in names.iter().enumerate() {
        adj[i] = [
            param_f32(params, &format!("{name}_cyan"), 0.0) / 100.0,
            param_f32(params, &format!("{name}_magenta"), 0.0) / 100.0,
            param_f32(params, &format!("{name}_yellow"), 0.0) / 100.0,
            param_f32(params, &format!("{name}_black"), 0.0) / 100.0,
        ];
    }

    map_pixels(input, |px| {
        let (r, g, b) = (px[0], px[1], px[2]);
        let rc = r.clamp(0.0, 1.0);
        let gc = g.clamp(0.0, 1.0);
        let bc = b.clamp(0.0, 1.0);
        let max_c = rc.max(gc).max(bc);
        let min_c = rc.min(gc).min(bc);

        // Authentic Photoshop Selective Color membership weights for all 9 tonal/hue classes.
        let weights = [
            (rc - gc.max(bc)).max(0.0), // Reds
            (rc.min(gc) - bc).max(0.0), // Yellows
            (gc - rc.max(bc)).max(0.0), // Greens
            (gc.min(bc) - rc).max(0.0), // Cyans
            (bc - rc.max(gc)).max(0.0), // Blues
            (rc.min(bc) - gc).max(0.0), // Magentas
            ((min_c - 0.5) * 2.0).max(0.0), // Whites
            (1.0 - ((max_c - 0.5).abs() + (min_c - 0.5).abs())).clamp(0.0, 1.0), // Neutrals
            ((0.5 - max_c) * 2.0).max(0.0), // Blacks
        ];

        let mut dr = 0.0_f32;
        let mut dg = 0.0_f32;
        let mut db = 0.0_f32;

        for i in 0..9 {
            let w = weights[i];
            if w <= 1e-6 {
                continue;
            }
            let [c_adj, m_adj, y_adj, k_adj] = adj[i];
            if c_adj == 0.0 && m_adj == 0.0 && y_adj == 0.0 && k_adj == 0.0 {
                continue;
            }
            let calc_delta = |ch_val: f32, ink_adj: f32| -> f32 {
                // Increasing cyan decreases red; increasing black darkens all channels.
                let total = (ink_adj + k_adj).clamp(-1.0, 1.0);
                if method == 0 {
                    // Relative: proportional to available ink (1 - ch_val) for positive or ch_val for negative.
                    if total >= 0.0 {
                        -total * ch_val
                    } else {
                        -total * (1.0 - ch_val)
                    }
                } else {
                    // Absolute
                    -total
                }
            };
            dr += w * calc_delta(rc, c_adj);
            dg += w * calc_delta(gc, m_adj);
            db += w * calc_delta(bc, y_adj);
        }

        [r + dr, g + dg, b + db, px[3]]
    })
}

// ---------------------------------------------------------------------------
// 36. Shadow/Highlight (Local-Luminance Halo-Free Recovery)
// ---------------------------------------------------------------------------

fn separable_box_blur_1d(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0.0_f32; w * h];
    let mut dst = vec![0.0_f32; w * h];
    let diam = (2 * radius + 1) as f32;

    // Horizontal pass with O(W) sliding window.
    for y in 0..h {
        let row = y * w;
        let mut sum = src[row] * (radius as f32);
        for x in 0..=radius {
            sum += src[row + x.min(w - 1)];
        }
        for x in 0..w {
            tmp[row + x] = sum / diam;
            let remove_x = x.saturating_sub(radius);
            let add_x = (x + radius + 1).min(w - 1);
            sum += src[row + add_x] - src[row + remove_x];
        }
    }

    // Vertical pass with O(H) sliding window.
    for x in 0..w {
        let mut sum = tmp[x] * (radius as f32);
        for y in 0..=radius {
            sum += tmp[y.min(h - 1) * w + x];
        }
        for y in 0..h {
            dst[y * w + x] = sum / diam;
            let remove_y = y.saturating_sub(radius);
            let add_y = (y + radius + 1).min(h - 1);
            sum += tmp[add_y * w + x] - tmp[remove_y * w + x];
        }
    }
    dst
}

fn apply_shadow_highlight(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let auto_amt = param_bool(params, "auto_amounts", false);
    let mut sh_amt = (param_f32(params, "shadow_amount", 50.0) / 100.0).clamp(0.0, 1.0);
    let mut hi_amt = (param_f32(params, "highlight_amount", 0.0) / 100.0).clamp(0.0, 1.0);
    let sh_width = (param_f32(params, "shadow_tonal_width", 50.0) / 100.0).clamp(0.05, 1.0);
    let hi_width = (param_f32(params, "highlight_tonal_width", 50.0) / 100.0).clamp(0.05, 1.0);
    let sh_rad = (param_f32(params, "shadow_radius", 30.0).round() as usize).min(64);
    let hi_rad = (param_f32(params, "highlight_radius", 30.0).round() as usize).min(64);
    let color_corr = param_f32(params, "color_correction", 20.0) / 100.0;
    let mid_contrast = param_f32(params, "midtone_contrast", 0.0) / 100.0;
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    let w = input.width as usize;
    let h = input.height as usize;
    let mut luma = Vec::with_capacity(w * h);
    let mut sum_l = 0.0_f64;
    for px in input.data.chunks_exact(4) {
        let l = luma709(px[0], px[1], px[2]).max(0.0);
        luma.push(l);
        sum_l += l.min(1.0) as f64;
    }

    if auto_amt && !luma.is_empty() {
        let mean_l = (sum_l / luma.len() as f64) as f32;
        sh_amt = ((0.5 - mean_l) * 1.4).clamp(0.0, 0.85);
        hi_amt = ((mean_l - 0.5) * 1.4).clamp(0.0, 0.85);
    }

    // Two-pass box blur approximates a Gaussian local luminance field without halos.
    let sh_blur = if sh_amt > 1e-4 && sh_rad > 0 {
        let p1 = separable_box_blur_1d(&luma, w, h, sh_rad);
        separable_box_blur_1d(&p1, w, h, sh_rad)
    } else {
        luma.clone()
    };
    let hi_blur = if hi_amt > 1e-4 && hi_rad > 0 {
        if hi_rad == sh_rad && sh_amt > 1e-4 {
            sh_blur.clone()
        } else {
            let p1 = separable_box_blur_1d(&luma, w, h, hi_rad);
            separable_box_blur_1d(&p1, w, h, hi_rad)
        }
    } else {
        luma.clone()
    };

    let mut out = input.clone();
    for i in 0..(w * h) {
        let idx = i * 4;
        let orig = [out.data[idx], out.data[idx + 1], out.data[idx + 2]];
        let l = luma[i];
        let lb_s = sh_blur[i].clamp(0.0, 1.0);
        let lb_h = hi_blur[i].clamp(0.0, 1.0);

        let m_s = 1.0 - smoothstep(0.0, sh_width, lb_s);
        let m_h = smoothstep(1.0 - hi_width, 1.0, lb_h);

        let mut l_new = l;
        if sh_amt > 0.0 && m_s > 0.0 {
            let lifted = l.max(0.0).powf(0.45);
            l_new += (lifted - l).max(0.0) * sh_amt * m_s;
        }
        if hi_amt > 0.0 && m_h > 0.0 {
            let compressed = if l <= 1.0 { l * l * 0.75 + l * 0.25 } else { 1.0 + (l - 1.0) * 0.35 };
            l_new -= (l - compressed).max(0.0) * hi_amt * m_h;
        }
        if mid_contrast.abs() > 1e-4 && (0.0..=1.0).contains(&l_new) {
            let sc = l_new * l_new * (3.0 - 2.0 * l_new);
            l_new = if mid_contrast >= 0.0 {
                lerp(l_new, sc, mid_contrast)
            } else {
                lerp(l_new, 0.5, -mid_contrast * 0.5)
            };
        }

        let gain = if l > 1e-5 { (l_new / l).clamp(0.0, 8.0) } else { 1.0 };
        let mut rgb = if l > 1e-5 {
            [orig[0] * gain, orig[1] * gain, orig[2] * gain]
        } else {
            [orig[0] + l_new, orig[1] + l_new, orig[2] + l_new]
        };

        // Color correction restores/adjusts saturation in recovered shadow/highlight zones.
        let recov_w = (m_s * sh_amt + m_h * hi_amt).clamp(0.0, 1.0);
        if color_corr.abs() > 1e-4 && recov_w > 1e-4 {
            let cur_l = luma709(rgb[0], rgb[1], rgb[2]);
            let sat_factor = (1.0 + color_corr * recov_w * 0.6).max(0.0);
            rgb = [
                cur_l + (rgb[0] - cur_l) * sat_factor,
                cur_l + (rgb[1] - cur_l) * sat_factor,
                cur_l + (rgb[2] - cur_l) * sat_factor,
            ];
        }

        let blended = blend_with_orig_rgb(orig, rgb, blend_orig);
        out.data[idx] = sanitize(blended[0]);
        out.data[idx + 1] = sanitize(blended[1]);
        out.data[idx + 2] = sanitize(blended[2]);
    }
    out
}

// ---------------------------------------------------------------------------
// 37. Tint
// ---------------------------------------------------------------------------

fn apply_tint(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let black = param_color(params, "map_black_to", [0.0, 0.0, 0.0, 1.0]);
    let white = param_color(params, "map_white_to", [1.0, 1.0, 1.0, 1.0]);
    let amt = (param_f32(params, "amount_to_tint", 100.0) / 100.0).clamp(0.0, 1.0);

    map_pixels(input, |px| {
        let l = luma709(px[0], px[1], px[2]);
        let tr = lerp(black[0], white[0], l);
        let tg = lerp(black[1], white[1], l);
        let tb = lerp(black[2], white[2], l);
        [lerp(px[0], tr, amt), lerp(px[1], tg, amt), lerp(px[2], tb, amt), px[3]]
    })
}

// ---------------------------------------------------------------------------
// 38. Tritone
// ---------------------------------------------------------------------------

fn apply_tritone(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let hi = param_color(params, "highlights", [1.0, 1.0, 1.0, 1.0]);
    let md = param_color(params, "midtones", [0.55, 0.38, 0.22, 1.0]);
    let sh = param_color(params, "shadows", [0.0, 0.0, 0.0, 1.0]);
    let blend_orig = param_f32(params, "blend_with_original", 0.0) / 100.0;

    map_pixels(input, |px| {
        let l = luma709(px[0], px[1], px[2]);
        let hdr_scale = l.max(1.0);
        let t = (l / hdr_scale).clamp(0.0, 1.0);
        let mut mapped = if t <= 0.5 {
            let f = t * 2.0;
            [lerp(sh[0], md[0], f), lerp(sh[1], md[1], f), lerp(sh[2], md[2], f)]
        } else {
            let f = (t - 0.5) * 2.0;
            [lerp(md[0], hi[0], f), lerp(md[1], hi[1], f), lerp(md[2], hi[2], f)]
        };
        if hdr_scale > 1.0 {
            mapped[0] *= hdr_scale;
            mapped[1] *= hdr_scale;
            mapped[2] *= hdr_scale;
        }
        let out = blend_with_orig_rgb([px[0], px[1], px[2]], mapped, blend_orig);
        [out[0], out[1], out[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 39. Vibrance (Smart Adaptive Saturation with Skin-Tone Protection)
// ---------------------------------------------------------------------------

#[inline]
fn apply_vibrance_sat_pixel(r: f32, g: f32, b: f32, vib: f32, sat: f32) -> [f32; 3] {
    let mut rgb = [r, g, b];
    if vib.abs() > 1e-5 {
        let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
        let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
        let avg = (rgb[0] + rgb[1] + rgb[2]) / 3.0;
        let sat_est = if max_c > 1e-5 { ((max_c - min_c) / max_c).clamp(0.0, 1.0) } else { 0.0 };
        // Gentle skin-tone protection when boosting vibrance near warm orange-red hues (R > G > B).
        let skin_guard = if vib > 0.0 && rgb[0] > rgb[1] && rgb[1] > rgb[2] {
            let (h, _, _) = rgb_to_hsl_sdr(
                (rgb[0] / max_c.max(1.0)).clamp(0.0, 1.0),
                (rgb[1] / max_c.max(1.0)).clamp(0.0, 1.0),
                (rgb[2] / max_c.max(1.0)).clamp(0.0, 1.0),
            );
            let skin_d = hue_distance_deg(h, 28.0);
            1.0 - 0.45 * (1.0 - smoothstep(10.0, 35.0, skin_d))
        } else {
            1.0
        };
        let boost = vib * (1.0 - sat_est) * skin_guard * 1.35;
        let factor = (1.0 + boost).max(0.0);
        rgb = [
            avg + (rgb[0] - avg) * factor,
            avg + (rgb[1] - avg) * factor,
            avg + (rgb[2] - avg) * factor,
        ];
    }
    if sat.abs() > 1e-5 {
        let l = luma709(rgb[0], rgb[1], rgb[2]);
        let factor = (1.0 + sat).max(0.0);
        rgb = [
            l + (rgb[0] - l) * factor,
            l + (rgb[1] - l) * factor,
            l + (rgb[2] - l) * factor,
        ];
    }
    rgb
}

fn apply_vibrance(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let vib = (param_f32(params, "vibrance", 0.0) / 100.0).clamp(-1.0, 1.0);
    let sat = (param_f32(params, "saturation", 0.0) / 100.0).clamp(-1.0, 1.0);

    map_pixels(input, |px| {
        let rgb = apply_vibrance_sat_pixel(px[0], px[1], px[2], vib, sat);
        [rgb[0], rgb[1], rgb[2], px[3]]
    })
}

// ---------------------------------------------------------------------------
// 40. Video Limiter (Soft-Knee Broadcast Legal Gamut Limiter)
// ---------------------------------------------------------------------------

#[inline]
fn soft_knee_limit(v: f32, knee: f32, ceil: f32) -> f32 {
    if v <= knee {
        return v;
    }
    if ceil <= knee + 1e-6 {
        return v.min(ceil);
    }
    let span = ceil - knee;
    let excess = v - knee;
    knee + span * (excess / (excess + span))
}

fn apply_video_limiter(params: &HashMap<String, PropValue>, input: &ImageF32) -> ImageF32 {
    let clip_ire = param_f32(params, "clip_level", 103.0).clamp(100.0, 115.0);
    let comp_idx = param_i32(params, "compression_before_clip", 1);
    let method = param_i32(params, "reduction_method", 0); // 0=Smart, 1=Chroma, 2=Luma, 3=Chroma+Luma
    let gamut_warn = param_bool(params, "gamut_warning", false);
    let cs = param_i32(params, "color_space", 0); // 0=Rec.709, 1=Rec.601, 2=Rec.2020

    let (kr, kb) = match cs {
        1 => (0.299_f32, 0.114_f32), // Rec.601
        2 => (0.2627_f32, 0.0593_f32), // Rec.2020
        _ => (0.2126_f32, 0.0722_f32), // Rec.709
    };
    let kg = 1.0 - kr - kb;

    let ceil = clip_ire / 100.0;
    let comp_frac = match comp_idx {
        0 => 0.0,
        1 => 0.03,
        2 => 0.05,
        3 => 0.10,
        _ => 0.20,
    };
    let knee = ceil * (1.0 - comp_frac);

    map_pixels(input, |px| {
        let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
        let out_of_gamut = r > ceil || g > ceil || b > ceil || r < 0.0 || g < 0.0 || b < 0.0;
        if gamut_warn && out_of_gamut {
            return [1.0, 0.0, 1.0, a];
        }

        let mut y = kr * r + kg * g + kb * b;
        let mut cb = b - y;
        let mut cr = r - y;

        let limit_luma = |yv: f32| -> f32 { soft_knee_limit(yv.max(0.0), knee, ceil).min(ceil) };

        match method {
            1 => {
                // Chroma only: shrink (Cb, Cr) until RGB fits in [0, ceil]
                let scale = chroma_legal_scale(y, cb, cr, kr, kg, kb, ceil);
                cb *= scale;
                cr *= scale;
            }
            2 => {
                // Luma only
                y = limit_luma(y);
            }
            3 => {
                // Chroma and Luma
                y = limit_luma(y);
                let scale = chroma_legal_scale(y, cb, cr, kr, kg, kb, ceil);
                cb *= scale;
                cr *= scale;
            }
            _ => {
                // Smart Limit: soft-knee Y, then minimal chroma desaturation + soft-knee per channel
                y = limit_luma(y);
                let scale = chroma_legal_scale(y, cb, cr, kr, kg, kb, ceil);
                cb *= scale;
                cr *= scale;
            }
        }

        let nr = y + cr;
        let nb = y + cb;
        let ng = y - (kr * cr + kb * cb) / kg;

        if method == 2 {
            [
                soft_knee_limit(nr.max(0.0), knee, ceil).min(ceil),
                soft_knee_limit(ng.max(0.0), knee, ceil).min(ceil),
                soft_knee_limit(nb.max(0.0), knee, ceil).min(ceil),
                a,
            ]
        } else {
            [nr.clamp(0.0, ceil), ng.clamp(0.0, ceil), nb.clamp(0.0, ceil), a]
        }
    })
}

#[inline]
fn chroma_legal_scale(y: f32, cb: f32, cr: f32, kr: f32, kg: f32, kb: f32, ceil: f32) -> f32 {
    let cg = -(kr * cr + kb * cb) / kg;
    let mut scale = 1.0_f32;
    for d in [cr, cg, cb] {
        if d > 1e-6 && y + d > ceil {
            scale = scale.min(((ceil - y) / d).clamp(0.0, 1.0));
        } else if d < -1e-6 && y + d < 0.0 {
            scale = scale.min((-y / d).clamp(0.0, 1.0));
        }
    }
    scale
}

// ---------------------------------------------------------------------------
// Comprehensive unit tests for all 40 Color Correction effects
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;
    use crate::model::RenderFrame;

    fn test_image() -> ImageF32 {
        let mut img = ImageF32::new(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                let fx = x as f32 / 7.0;
                let fy = y as f32 / 7.0;
                img.set_pixel(x, y, [0.15 + 0.7 * fx, 0.2 + 0.6 * fy, 0.85 - 0.65 * fx, 1.0]);
            }
        }
        img
    }

    #[test]
    fn specs_contains_all_40_exact_color_effects() {
        let all = specs();
        assert_eq!(all.len(), 40);
        let expected = [
            ("ec.color.autocolor", "Auto Color"),
            ("ec.color.autocontrast", "Auto Contrast"),
            ("ec.color.autolevels", "Auto Levels"),
            ("ec.color.blackwhite", "Black & White"),
            ("ec.color.brightnesscontrast", "Brightness & Contrast"),
            ("ec.color.broadcast", "Broadcast Colors"),
            ("ec.color.changecolor", "Change Color"),
            ("ec.color.changetocolor", "Change to Color"),
            ("ec.color.channelmixer", "Channel Mixer"),
            ("ec.color.cccoloroffset", "Channel Offset"),
            ("ec.color.colorbalance", "Color Balance"),
            ("ec.color.colorbalancehls", "Color Balance (HLS)"),
            ("ec.color.lumetri", "Color Grading"),
            ("ec.color.colorlink", "Color Link"),
            ("ec.color.cccolorneutralizer", "Color Neutralizer"),
            ("ec.color.colorstabilizer", "Color Stabilizer"),
            ("ec.color.colorama", "Colorama"),
            ("ec.color.cckernel", "Convolution Kernel"),
            ("ec.color.curves", "Curves"),
            ("ec.color.equalize", "Equalize"),
            ("ec.color.exposure", "Exposure"),
            ("ec.color.gammapedestalgain", "Gamma/Pedestal/Gain"),
            ("ec.color.huesaturation", "Hue/Saturation"),
            ("ec.color.leavecolor", "Leave Color"),
            ("ec.color.levels", "Levels"),
            ("ec.color.levelsic", "Levels (Individual Controls)"),
            ("ec.color.cctoner", "Multi-Tone Tint"),
            ("ec.color.ociocdl", "OCIO CDL Transform"),
            ("ec.color.ociocolorspace", "OCIO Color Space Transform"),
            ("ec.color.ociodisplay", "OCIO Display Transform"),
            ("ec.color.ociofile", "OCIO File Transform"),
            ("ec.color.ociolook", "OCIO Look Transform"),
            ("ec.color.psarbitrarymap", "PS Arbitrary Map"),
            ("ec.color.photofilter", "Photo Filter"),
            ("ec.color.selectivecolor", "Selective Color"),
            ("ec.color.shadowhighlight", "Shadow/Highlight"),
            ("ec.color.tint", "Tint"),
            ("ec.color.tritone", "Tritone"),
            ("ec.color.vibrance", "Vibrance"),
            ("ec.color.videolimiter", "Video Limiter"),
        ];
        let mut seen_ids = HashSet::new();
        for (spec, (exp_id, exp_name)) in all.iter().zip(expected.iter()) {
            assert_eq!(spec.id, *exp_id);
            assert_eq!(spec.name, *exp_name);
            assert_eq!(spec.category, "Color Correction");
            assert!(spec.ae_supports_gpu);
            assert!(!spec.gpu_accelerated);
            assert!(spec.supports_32bpc);
            assert!(!spec.is_audio);
            assert!(!spec.params.is_empty());
            assert!(seen_ids.insert(spec.id.clone()));
            let mut param_ids = HashSet::new();
            for p in &spec.params {
                assert!(param_ids.insert(p.id.clone()), "duplicate param {} in {}", p.id, spec.id);
            }
        }
    }

    #[test]
    fn all_40_effects_apply_cleanly_and_unknown_returns_none() {
        let img = test_image();
        let frame = RenderFrame::from_image(img.clone());
        let aux = HashMap::new();
        let ctx = EffectContext::simple(0.0, 24.0, &frame, &aux);
        let empty = HashMap::new();

        assert!(apply("ec.color.nonexistent", &empty, &img, &ctx).is_none());

        for spec in specs() {
            let out = apply(&spec.id, &empty, &img, &ctx)
                .unwrap_or_else(|| panic!("expected Some for {}", spec.id));
            assert_eq!(out.width, img.width);
            assert_eq!(out.height, img.height);
            assert!(out.data.iter().all(|v| v.is_finite()), "non-finite output for {}", spec.id);
        }
    }

    #[test]
    fn hdr_exposure_channel_mixer_cdl_and_ocio_math() {
        let hdr = ImageF32::filled(4, 4, [2.0, 0.5, 0.25, 1.0]);
        let frame = RenderFrame::from_image(hdr.clone());
        let aux = HashMap::new();
        let ctx = EffectContext::simple(0.0, 24.0, &frame, &aux);

        // Exposure +1 EV doubles linear HDR values without clamping.
        let mut p = HashMap::new();
        p.insert("master_exposure".into(), PropValue::Scalar(1.0));
        let exp = apply("ec.color.exposure", &p, &hdr, &ctx).unwrap();
        let px = exp.get_pixel(0, 0);
        assert!((px[0] - 4.0).abs() < 1e-4);
        assert!((px[1] - 1.0).abs() < 1e-4);

        // Channel Mixer swaps Red and Blue.
        let mut cm = HashMap::new();
        cm.insert("red_red".into(), PropValue::Scalar(0.0));
        cm.insert("red_blue".into(), PropValue::Scalar(100.0));
        cm.insert("blue_blue".into(), PropValue::Scalar(0.0));
        cm.insert("blue_red".into(), PropValue::Scalar(100.0));
        let mixed = apply("ec.color.channelmixer", &cm, &hdr, &ctx).unwrap();
        let mpx = mixed.get_pixel(0, 0);
        assert!((mpx[0] - 0.25).abs() < 1e-5);
        assert!((mpx[2] - 2.0).abs() < 1e-5);

        // OCIO CDL Forward -> Inverse roundtrip.
        let mut cdl_f = HashMap::new();
        cdl_f.insert("slope".into(), PropValue::Vec3([1.2, 0.9, 1.1]));
        cdl_f.insert("offset".into(), PropValue::Vec3([0.05, -0.02, 0.03]));
        cdl_f.insert("power".into(), PropValue::Vec3([1.15, 0.95, 1.05]));
        cdl_f.insert("saturation".into(), PropValue::Scalar(1.25));
        cdl_f.insert("direction".into(), PropValue::Enum(0));
        cdl_f.insert("style".into(), PropValue::Enum(1));
        let fwd = apply("ec.color.ociocdl", &cdl_f, &hdr, &ctx).unwrap();
        let mut cdl_i = cdl_f.clone();
        cdl_i.insert("direction".into(), PropValue::Enum(1));
        let back = apply("ec.color.ociocdl", &cdl_i, &fwd, &ctx).unwrap();
        let bpx = back.get_pixel(0, 0);
        assert!((bpx[0] - 2.0).abs() < 1e-3);
        assert!((bpx[1] - 0.5).abs() < 1e-3);
        assert!((bpx[2] - 0.25).abs() < 1e-3);

        // OCIO Color Space Linear Rec.709 -> ACEScg -> Linear Rec.709 roundtrip.
        let mut cs1 = HashMap::new();
        cs1.insert("input_space".into(), PropValue::Enum(0));
        cs1.insert("output_space".into(), PropValue::Enum(3));
        let ap1 = apply("ec.color.ociocolorspace", &cs1, &hdr, &ctx).unwrap();
        let mut cs2 = HashMap::new();
        cs2.insert("input_space".into(), PropValue::Enum(3));
        cs2.insert("output_space".into(), PropValue::Enum(0));
        let rt = apply("ec.color.ociocolorspace", &cs2, &ap1, &ctx).unwrap();
        let rpx = rt.get_pixel(0, 0);
        assert!((rpx[0] - 2.0).abs() < 1e-3);
        assert!((rpx[1] - 0.5).abs() < 1e-3);
        assert!((rpx[2] - 0.25).abs() < 1e-3);
    }

    #[test]
    fn video_limiter_black_white_curves_and_equalize() {
        let hot = ImageF32::filled(4, 4, [2.5, 1.8, 0.2, 1.0]);
        let frame = RenderFrame::from_image(hot.clone());
        let aux = HashMap::new();
        let ctx = EffectContext::simple(0.0, 24.0, &frame, &aux);

        // Video Limiter brings hot HDR into <= 1.03 IRE.
        let lim = apply("ec.color.videolimiter", &HashMap::new(), &hot, &ctx).unwrap();
        let lpx = lim.get_pixel(0, 0);
        assert!(lpx[0] <= 1.031 && lpx[1] <= 1.031 && lpx[2] <= 1.031);

        // Black & White outputs neutral grayscale when tint=false.
        let bw = apply("ec.color.blackwhite", &HashMap::new(), &hot, &ctx).unwrap();
        let bpx = bw.get_pixel(0, 0);
        assert!((bpx[0] - bpx[1]).abs() < 1e-5 && (bpx[1] - bpx[2]).abs() < 1e-5);

        // Curves midtone lift raises 0.5 to 0.75.
        let mid = ImageF32::filled(4, 4, [0.5, 0.5, 0.5, 1.0]);
        let mut cp = HashMap::new();
        cp.insert("midtone_out".into(), PropValue::Scalar(0.75));
        let cv = apply("ec.color.curves", &cp, &mid, &ctx).unwrap();
        assert!((cv.get_pixel(0, 0)[0] - 0.75).abs() < 0.01);

        // Auto Contrast stretches compressed image to [0, 1].
        let mut comp = ImageF32::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                let v = 0.4 + 0.2 * ((y * 4 + x) as f32 / 15.0);
                comp.set_pixel(x, y, [v, v, v, 1.0]);
            }
        }
        let mut acp = HashMap::new();
        acp.insert("black_clip".into(), PropValue::Scalar(0.0));
        acp.insert("white_clip".into(), PropValue::Scalar(0.0));
        let ac = apply("ec.color.autocontrast", &acp, &comp, &ctx).unwrap();
        assert!(ac.get_pixel(0, 0)[0].abs() < 1e-4);
        assert!((ac.get_pixel(3, 3)[0] - 1.0).abs() < 1e-4);
    }
}
