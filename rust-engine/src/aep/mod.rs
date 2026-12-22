//! Clean-Room `.aep` (RIFX Binary) & `.aepx` (XML) Container, Importer, and Exporter.
//!
//! Includes the shared built-in After Effects <-> RattleFX effect mapping table used by both
//! the importer and exporter; effects outside this table are reported in the conversion report.

#![forbid(unsafe_code)]

pub mod export;
pub mod import;
pub mod rifx;

pub use export::{AepExportReport, export_aep, export_aep_rifx};
pub use import::{AepImportReport, import_aep, import_aep_rifx, import_aepx};
pub use rifx::{RifxChunk, read_aepx, read_rifx, write_aepx, write_rifx};

/// Shared bidirectional mapping between an After Effects match name and a RattleFX effect ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AepEffectMapping {
    pub ae_match_name: &'static str,
    pub ec_effect_id: &'static str,
    pub display_name: &'static str,
}

/// Built-in effects supported across `.aep` / `.aepx` import and export.
pub const BUILTIN_AEP_EFFECTS: &[AepEffectMapping] = &[
    // Color Correction
    AepEffectMapping { ae_match_name: "ADBE Lumetri", ec_effect_id: "ec.color.lumetri", display_name: "Lumetri Color" },
    AepEffectMapping { ae_match_name: "ADBE CurvesCustom", ec_effect_id: "ec.color.curves", display_name: "Curves" },
    AepEffectMapping { ae_match_name: "ADBE Easy Levels2", ec_effect_id: "ec.color.levels", display_name: "Levels" },
    AepEffectMapping { ae_match_name: "ADBE HUE SATURATION", ec_effect_id: "ec.color.hue_saturation", display_name: "Hue/Saturation" },
    AepEffectMapping { ae_match_name: "ADBE Brightness & Contrast 2", ec_effect_id: "ec.color.brightness_contrast", display_name: "Brightness & Contrast" },
    AepEffectMapping { ae_match_name: "ADBE Exposure2", ec_effect_id: "ec.color.exposure", display_name: "Exposure" },
    AepEffectMapping { ae_match_name: "ADBE Tint", ec_effect_id: "ec.color.tint", display_name: "Tint" },
    AepEffectMapping { ae_match_name: "ADBE Tritone", ec_effect_id: "ec.color.tritone", display_name: "Tritone" },
    AepEffectMapping { ae_match_name: "ADBE Vibrance", ec_effect_id: "ec.color.vibrance", display_name: "Vibrance" },
    // Blur & Sharpen
    AepEffectMapping { ae_match_name: "ADBE Gaussian Blur 2", ec_effect_id: "ec.blur.gaussian", display_name: "Gaussian Blur" },
    AepEffectMapping { ae_match_name: "ADBE Box Blur2", ec_effect_id: "ec.blur.box", display_name: "Fast Box Blur" },
    AepEffectMapping { ae_match_name: "ADBE Motion Blur", ec_effect_id: "ec.blur.directional", display_name: "Directional Blur" },
    AepEffectMapping { ae_match_name: "ADBE Radial Blur", ec_effect_id: "ec.blur.radial", display_name: "Radial Blur" },
    AepEffectMapping { ae_match_name: "ADBE Sharpen", ec_effect_id: "ec.blur.sharpen", display_name: "Sharpen" },
    AepEffectMapping { ae_match_name: "ADBE Unsharp Mask2", ec_effect_id: "ec.blur.unsharp_mask", display_name: "Unsharp Mask" },
    // Stylize & Generate & Noise
    AepEffectMapping { ae_match_name: "ADBE Glo2", ec_effect_id: "ec.stylize.glow", display_name: "Glow" },
    AepEffectMapping { ae_match_name: "ADBE Fractal Noise", ec_effect_id: "ec.noise.fractal", display_name: "Fractal Noise" },
    AepEffectMapping { ae_match_name: "ADBE Ramp", ec_effect_id: "ec.generate.ramp", display_name: "Gradient Ramp" },
    AepEffectMapping { ae_match_name: "ADBE Fill", ec_effect_id: "ec.generate.fill", display_name: "Fill" },
    AepEffectMapping { ae_match_name: "ADBE Mosaic", ec_effect_id: "ec.stylize.mosaic", display_name: "Mosaic" },
    AepEffectMapping { ae_match_name: "ADBE Posterize", ec_effect_id: "ec.stylize.posterize", display_name: "Posterize" },
    AepEffectMapping { ae_match_name: "ADBE Find Edges", ec_effect_id: "ec.stylize.find_edges", display_name: "Find Edges" },
    // Perspective, Distort, Channel, Matte, Keying
    AepEffectMapping { ae_match_name: "ADBE Drop Shadow", ec_effect_id: "ec.perspective.drop_shadow", display_name: "Drop Shadow" },
    AepEffectMapping { ae_match_name: "ADBE Geometry2", ec_effect_id: "ec.distort.transform", display_name: "Transform" },
    AepEffectMapping { ae_match_name: "ADBE Turbulent Displace", ec_effect_id: "ec.distort.turbulent_displace", display_name: "Turbulent Displace" },
    AepEffectMapping { ae_match_name: "ADBE Displacement Map", ec_effect_id: "ec.distort.displacement_map", display_name: "Displacement Map" },
    AepEffectMapping { ae_match_name: "ADBE Corner Pin", ec_effect_id: "ec.distort.corner_pin", display_name: "Corner Pin" },
    AepEffectMapping { ae_match_name: "ADBE Invert", ec_effect_id: "ec.channel.invert", display_name: "Invert" },
    AepEffectMapping { ae_match_name: "ADBE Set Matte3", ec_effect_id: "ec.channel.set_matte", display_name: "Set Matte" },
    AepEffectMapping { ae_match_name: "ADBE Shift Channels", ec_effect_id: "ec.channel.shift_channels", display_name: "Shift Channels" },
    AepEffectMapping { ae_match_name: "ADBE Linear Color Key2", ec_effect_id: "ec.keying.linear_color_key", display_name: "Linear Color Key" },
    AepEffectMapping { ae_match_name: "ADBE Simple Choker", ec_effect_id: "ec.matte.simple_choker", display_name: "Simple Choker" },
    // Expression Controls
    AepEffectMapping { ae_match_name: "ADBE Slider Control", ec_effect_id: "ec.expr.slider", display_name: "Slider Control" },
    AepEffectMapping { ae_match_name: "ADBE Angle Control", ec_effect_id: "ec.expr.angle", display_name: "Angle Control" },
    AepEffectMapping { ae_match_name: "ADBE Checkbox Control", ec_effect_id: "ec.expr.checkbox", display_name: "Checkbox Control" },
    AepEffectMapping { ae_match_name: "ADBE Color Control", ec_effect_id: "ec.expr.color", display_name: "Color Control" },
    AepEffectMapping { ae_match_name: "ADBE Point Control", ec_effect_id: "ec.expr.point", display_name: "Point Control" },
    AepEffectMapping { ae_match_name: "ADBE Point3D Control", ec_effect_id: "ec.expr.point3d", display_name: "3D Point Control" },
    AepEffectMapping { ae_match_name: "ADBE Layer Control", ec_effect_id: "ec.expr.layer", display_name: "Layer Control" },
    AepEffectMapping { ae_match_name: "ADBE Dropdown Control", ec_effect_id: "ec.expr.dropdown", display_name: "Dropdown Menu Control" },
];

pub fn find_effect_by_ae_match_name(match_name: &str) -> Option<&'static AepEffectMapping> {
    BUILTIN_AEP_EFFECTS.iter().find(|m| m.ae_match_name.eq_ignore_ascii_case(match_name))
}

pub fn find_effect_by_ec_id(effect_id: &str) -> Option<&'static AepEffectMapping> {
    let norm = |s: &str| -> String { s.chars().filter(|&c| c != '_').map(|c| c.to_ascii_lowercase()).collect() };
    let target = norm(effect_id);
    BUILTIN_AEP_EFFECTS.iter().find(|m| norm(m.ec_effect_id) == target)
}
