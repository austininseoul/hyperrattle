//! Clean-Room `.aep` (RIFX Binary) & `.aepx` (XML) Project Importer.
//!
//! Reads RIFX chunk trees from either binary `.aep` (`read_rifx`) or XML `.aepx` (`read_aepx`)
//! into a full editable RattleFX [`Project`] and returns an [`AepImportReport`] listing all
//! converted items, layers, effects, and any unmapped effects or warnings.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use crate::aep::find_effect_by_ae_match_name;
use crate::aep::rifx::{RifxChunk, read_aepx, read_rifx};
use crate::model::{
    BezierPath, BlendMode, CameraOptions, ColorSpace, Comp, EffectInstance, FolderItem, FootageItem, FootageKind,
    FrameRate, Keyframe, Layer, LayerKind, LayerStyle, LightOptions, Marker, Mask, MaskMode, Project, ProjectItem,
    PropValue, Property, ShapeItem, SolidItem, TextDocument, TrackMatteType,
};

/// Detailed report returned by [`import_aep`], [`import_aepx`], and [`import_aep_rifx`].
#[derive(Clone, Debug)]
pub struct AepImportReport {
    pub project: Project,
    pub converted_items: usize,
    pub converted_layers: usize,
    pub converted_effects: usize,
    pub unmapped_effects: Vec<String>,
    pub warnings: Vec<String>,
}

/// Imports a binary `.aep` (RIFX `Egg!`) file into a [`Project`] with a detailed report.
pub fn import_aep(bytes: &[u8]) -> Result<AepImportReport, String> {
    let root = read_rifx(bytes)?;
    import_aep_rifx(&root)
}

/// Imports an XML `.aepx` project file into a [`Project`] with the exact same coverage as `.aep`.
pub fn import_aepx(xml: &str) -> Result<AepImportReport, String> {
    let root = read_aepx(xml)?;
    import_aep_rifx(&root)
}

/// Imports a parsed [`RifxChunk`] tree (`RIFX`/`Egg!`) into a [`Project`].
pub fn import_aep_rifx(root: &RifxChunk) -> Result<AepImportReport, String> {
    let proj_name = root
        .find_leaf(b"utf8")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Imported AEP Project".to_string());

    let mut project = Project::new(proj_name);
    let mut converted_items = 0usize;
    let mut converted_layers = 0usize;
    let mut converted_effects = 0usize;
    let mut unmapped_effects = Vec::new();
    let mut warnings = Vec::new();

    if let Some(head) = root.find_leaf(b"head")
        && head.len() >= 24
    {
        let active_id = u64::from_be_bytes(head[16..24].try_into().unwrap());
        if active_id != 0 {
            project.active_comp_id = Some(active_id);
        }
    }

    if let Some(nnhd) = root.find_leaf(b"nnhd")
        && nnhd.len() >= 2
    {
        project.bits_per_channel = match nnhd[0] {
            1 => 16,
            2 => 32,
            _ => 8,
        };
        project.color_space = match nnhd[1] {
            1 => ColorSpace::Linear,
            2 => ColorSpace::AcesCg,
            3 => ColorSpace::Rec709,
            _ => ColorSpace::Srgb,
        };
    }

    if let Some(fold) = root.find_list(b"Fold") {
        for item_chunk in fold.lists_of_type(b"Item") {
            match import_item(
                item_chunk,
                &mut converted_layers,
                &mut converted_effects,
                &mut unmapped_effects,
                &mut warnings,
            ) {
                Some(item) => {
                    converted_items += 1;
                    project.add_item(item);
                }
                None => warnings.push("Skipped unrecognized Item chunk in Fold".to_string()),
            }
        }
    } else {
        warnings.push("RIFX tree contained no Fold (project bin) chunk".to_string());
    }

    Ok(AepImportReport {
        project,
        converted_items,
        converted_layers,
        converted_effects,
        unmapped_effects,
        warnings,
    })
}

fn import_item(
    chunk: &RifxChunk,
    converted_layers: &mut usize,
    converted_effects: &mut usize,
    unmapped_effects: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Option<ProjectItem> {
    let idta = chunk.find_leaf(b"idta")?;
    if idta.len() < 11 {
        return None;
    }
    let item_type = u16::from_be_bytes([idta[0], idta[1]]);
    let id = u64::from_be_bytes(idta[2..10].try_into().unwrap());
    let label = idta[10];
    let name = chunk
        .find_leaf(b"utf8")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_else(|| format!("Item {id}"));
    let comment = chunk
        .find_leaf(b"cmnt")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();

    match item_type {
        1 => {
            // Folder
            let mut children = Vec::new();
            if let Some(fids) = chunk.find_leaf(b"Fids") {
                for c in fids.chunks_exact(8) {
                    children.push(u64::from_be_bytes(c.try_into().unwrap()));
                }
            }
            Some(ProjectItem::Folder(FolderItem { id, name, children, comment, label }))
        }
        4 => {
            // Comp
            let cdta = chunk.find_leaf(b"cdta")?;
            if cdta.len() < 84 {
                return None;
            }
            let width = u32::from_be_bytes(cdta[0..4].try_into().unwrap());
            let height = u32::from_be_bytes(cdta[4..8].try_into().unwrap());
            let pixel_aspect = f64::from_be_bytes(cdta[8..16].try_into().unwrap());
            let fps_num = u32::from_be_bytes(cdta[16..20].try_into().unwrap());
            let fps_den = u32::from_be_bytes(cdta[20..24].try_into().unwrap());
            let duration = f64::from_be_bytes(cdta[24..32].try_into().unwrap());
            let work_area_start = f64::from_be_bytes(cdta[32..40].try_into().unwrap());
            let work_area_duration = f64::from_be_bytes(cdta[40..48].try_into().unwrap());
            let bg_color = [
                f32::from_be_bytes(cdta[48..52].try_into().unwrap()) as f64,
                f32::from_be_bytes(cdta[52..56].try_into().unwrap()) as f64,
                f32::from_be_bytes(cdta[56..60].try_into().unwrap()) as f64,
                f32::from_be_bytes(cdta[60..64].try_into().unwrap()) as f64,
            ];
            let shutter_angle = f64::from_be_bytes(cdta[64..72].try_into().unwrap());
            let shutter_phase = f64::from_be_bytes(cdta[72..80].try_into().unwrap());
            let motion_blur_samples = u32::from_be_bytes(cdta[80..84].try_into().unwrap());

            let mut comp = Comp::new(id, name, width, height, FrameRate::new(fps_num, fps_den), duration);
            comp.pixel_aspect = pixel_aspect;
            comp.work_area_start = work_area_start;
            comp.work_area_duration = work_area_duration;
            comp.bg_color = bg_color;
            comp.shutter_angle = shutter_angle;
            comp.shutter_phase = shutter_phase;
            comp.motion_blur_samples = motion_blur_samples;
            comp.comment = comment;
            comp.label = label;
            if cdta.len() >= 104 {
                comp.motion_blur_enabled = cdta[84] != 0;
                comp.draft_3d = cdta[85] != 0;
                comp.hide_shy_layers = cdta[86] != 0;
                comp.global_light.angle = f64::from_be_bytes(cdta[88..96].try_into().unwrap());
                comp.global_light.altitude = f64::from_be_bytes(cdta[96..104].try_into().unwrap());
            }

            if let Some(mrkr) = chunk.find_list(b"Mrkr")
                && let Some(mdat) = mrkr.find_leaf(b"mdat")
                && let Ok(markers) = serde_json::from_slice::<Vec<Marker>>(mdat)
            {
                comp.markers = markers;
            }

            for layr in chunk.lists_of_type(b"Layr") {
                if let Some(layer) = import_layer(
                    layr,
                    width,
                    height,
                    duration,
                    converted_effects,
                    unmapped_effects,
                    warnings,
                ) {
                    *converted_layers += 1;
                    comp.layers.push(layer);
                }
            }
            Some(ProjectItem::Comp(comp))
        }
        7 => {
            // Footage or Solid
            let pin = chunk.find_list(b"Pin ")?;
            let sspc = pin.find_leaf(b"sspc")?;
            if sspc.len() < 36 {
                return None;
            }
            if &sspc[0..4] == b"Soli" {
                let width = u32::from_be_bytes(sspc[4..8].try_into().unwrap());
                let height = u32::from_be_bytes(sspc[8..12].try_into().unwrap());
                let pixel_aspect = f64::from_be_bytes(sspc[12..20].try_into().unwrap());
                let color = [
                    f32::from_be_bytes(sspc[20..24].try_into().unwrap()) as f64,
                    f32::from_be_bytes(sspc[24..28].try_into().unwrap()) as f64,
                    f32::from_be_bytes(sspc[28..32].try_into().unwrap()) as f64,
                    f32::from_be_bytes(sspc[32..36].try_into().unwrap()) as f64,
                ];
                let mut solid = SolidItem::new(id, name, width, height, color);
                solid.pixel_aspect = pixel_aspect;
                solid.comment = comment;
                solid.label = label;
                Some(ProjectItem::Solid(solid))
            } else {
                let width = u32::from_be_bytes(sspc[4..8].try_into().unwrap());
                let height = u32::from_be_bytes(sspc[8..12].try_into().unwrap());
                let duration = f64::from_be_bytes(sspc[12..20].try_into().unwrap());
                let fps_num = u32::from_be_bytes(sspc[20..24].try_into().unwrap());
                let fps_den = u32::from_be_bytes(sspc[24..28].try_into().unwrap());
                let is_sequence = sspc[28] != 0;
                let has_audio = sspc[29] != 0;
                let kind = footage_kind_from_u8(sspc[30]);
                let use_proxy = sspc[31] != 0;
                let path = pin
                    .find_leaf(b"Als2")
                    .map(|b| PathBuf::from(String::from_utf8_lossy(b).into_owned()))
                    .unwrap_or_default();
                let proxy_path = pin
                    .find_leaf(b"Prxy")
                    .map(|b| PathBuf::from(String::from_utf8_lossy(b).into_owned()));
                let mut item = FootageItem::new(id, name, path, kind);
                item.proxy_path = proxy_path;
                item.use_proxy = use_proxy;
                item.width = width;
                item.height = height;
                item.duration = duration;
                item.frame_rate = FrameRate::new(fps_num, fps_den);
                item.is_sequence = is_sequence;
                item.has_audio = has_audio;
                item.comment = comment;
                item.label = label;
                Some(ProjectItem::Footage(item))
            }
        }
        other => {
            warnings.push(format!("Unsupported AEP item_type={other} for '{name}'"));
            None
        }
    }
}

fn import_layer(
    chunk: &RifxChunk,
    comp_w: u32,
    comp_h: u32,
    comp_dur: f64,
    converted_effects: &mut usize,
    unmapped_effects: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Option<Layer> {
    let ldta = chunk.find_leaf(b"ldta")?;
    if ldta.len() < 72 {
        return None;
    }
    let uid = u64::from_be_bytes(ldta[0..8].try_into().unwrap());
    let kind = layer_kind_from_u8(ldta[8]);
    let flags = u32::from_be_bytes(ldta[9..13].try_into().unwrap());
    let label = ldta[13];
    let track_matte = track_matte_from_u8(ldta[14]);
    let blend_mode = BlendMode::ALL.get(ldta[15] as usize).copied().unwrap_or(BlendMode::Normal);
    let parent_raw = u64::from_be_bytes(ldta[16..24].try_into().unwrap());
    let matte_raw = u64::from_be_bytes(ldta[24..32].try_into().unwrap());
    let source_raw = u64::from_be_bytes(ldta[32..40].try_into().unwrap());
    let in_point = f64::from_be_bytes(ldta[40..48].try_into().unwrap());
    let out_point = f64::from_be_bytes(ldta[48..56].try_into().unwrap());
    let start_time = f64::from_be_bytes(ldta[56..64].try_into().unwrap());
    let time_stretch = f64::from_be_bytes(ldta[64..72].try_into().unwrap());

    let name = chunk
        .find_leaf(b"utf8")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_else(|| format!("Layer {uid}"));

    let mut layer = Layer::new(uid, name, kind, comp_w, comp_h, comp_dur);
    layer.enabled = (flags & (1 << 0)) != 0;
    layer.audio_enabled = (flags & (1 << 1)) != 0;
    layer.solo = (flags & (1 << 2)) != 0;
    layer.locked = (flags & (1 << 3)) != 0;
    layer.shy = (flags & (1 << 4)) != 0;
    layer.collapse_transform = (flags & (1 << 5)) != 0;
    layer.quality_best = (flags & (1 << 6)) != 0;
    layer.effects_active = (flags & (1 << 7)) != 0;
    layer.frame_blending = (flags & (1 << 8)) != 0;
    layer.motion_blur = (flags & (1 << 9)) != 0;
    layer.adjustment_layer = (flags & (1 << 10)) != 0;
    layer.is_3d = (flags & (1 << 11)) != 0;
    layer.guide_layer = (flags & (1 << 12)) != 0;
    layer.time_reversed = (flags & (1 << 13)) != 0;
    layer.label = label;
    layer.track_matte = track_matte;
    layer.blend_mode = blend_mode;
    layer.parent_id = if parent_raw != 0 { Some(parent_raw) } else { None };
    layer.track_matte_layer_id = if matte_raw != 0 { Some(matte_raw) } else { None };
    layer.source_id = if source_raw != 0 { Some(source_raw) } else { None };
    layer.in_point = in_point;
    layer.out_point = out_point;
    layer.start_time = start_time;
    layer.time_stretch = time_stretch;

    if let Some(sdat) = chunk.find_leaf(b"Sld ")
        && sdat.len() >= 24
    {
        let sw = u32::from_be_bytes(sdat[0..4].try_into().unwrap());
        let sh = u32::from_be_bytes(sdat[4..8].try_into().unwrap());
        let col = [
            f32::from_be_bytes(sdat[8..12].try_into().unwrap()) as f64,
            f32::from_be_bytes(sdat[12..16].try_into().unwrap()) as f64,
            f32::from_be_bytes(sdat[16..20].try_into().unwrap()) as f64,
            f32::from_be_bytes(sdat[20..24].try_into().unwrap()) as f64,
        ];
        layer.solid_size = Some([sw, sh]);
        layer.solid_color = Some(col);
    }

    if let Some(mrkr) = chunk.find_list(b"Mrkr")
        && let Some(mdat) = mrkr.find_leaf(b"mdat")
        && let Ok(markers) = serde_json::from_slice::<Vec<Marker>>(mdat)
    {
        layer.markers = markers;
    }

    for tdgp in chunk.lists_of_type(b"tdgp") {
        let match_name = tdgp
            .find_leaf(b"tdmn")
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        match match_name.as_str() {
            "ADBE Transform Group" => {
                for tdbs in tdgp.lists_of_type(b"tdbs") {
                    if let Some(prop) = import_property_tdbs(tdbs) {
                        match prop.match_name.as_str() {
                            "ADBE Anchor Point" => layer.transform.anchor_point = prop,
                            "ADBE Position" => layer.transform.position = prop,
                            "ADBE Position_0" => layer.transform.position_x = Some(prop),
                            "ADBE Position_1" => layer.transform.position_y = Some(prop),
                            "ADBE Position_2" => layer.transform.position_z = Some(prop),
                            "ADBE Scale" => layer.transform.scale = prop,
                            "ADBE Orientation" => layer.transform.orientation = prop,
                            "ADBE Rotate X" => layer.transform.x_rotation = prop,
                            "ADBE Rotate Y" => layer.transform.y_rotation = prop,
                            "ADBE Rotate Z" => layer.transform.z_rotation = prop,
                            "ADBE Opacity" => layer.transform.opacity = prop,
                            _ => {}
                        }
                    }
                }
            }
            "ADBE Time Remapping" => {
                if let Some(tdbs) = tdgp.lists_of_type(b"tdbs").next() {
                    layer.time_remap = import_property_tdbs(tdbs);
                }
            }
            "ADBE Mask Parade" => {
                for mask_gp in tdgp.lists_of_type(b"tdgp") {
                    if let Some(mask) = import_mask_tdgp(mask_gp) {
                        layer.masks.push(mask);
                    }
                }
            }
            "ADBE Root Vectors Group" => {
                if let Some(vdat) = tdgp.find_leaf(b"vdat")
                    && let Ok(shapes) = serde_json::from_slice::<Vec<ShapeItem>>(vdat)
                {
                    layer.shapes = shapes;
                }
            }
            "ADBE Text Properties" => {
                if let Some(btdk) = tdgp.find_leaf(b"btdk")
                    && let Ok(doc) = serde_json::from_slice::<TextDocument>(btdk)
                {
                    layer.text = Some(doc);
                }
            }
            "ADBE Camera Options Group" => {
                if let Some(camd) = tdgp.find_leaf(b"camd")
                    && let Ok(cam) = serde_json::from_slice::<CameraOptions>(camd)
                {
                    layer.camera = Some(cam);
                }
            }
            "ADBE Light Options Group" => {
                if let Some(lgtd) = tdgp.find_leaf(b"lgtd")
                    && let Ok(light) = serde_json::from_slice::<LightOptions>(lgtd)
                {
                    layer.light = Some(light);
                }
            }
            "ADBE Layer Styles" => {
                if let Some(lsdt) = tdgp.find_leaf(b"lsdt")
                    && let Ok(styles) = serde_json::from_slice::<Vec<LayerStyle>>(lsdt)
                {
                    layer.layer_styles = styles;
                }
            }
            "ADBE Effect Parade" => {
                for eff_gp in tdgp.lists_of_type(b"tdgp") {
                    let ae_mn = eff_gp
                        .find_leaf(b"tdmn")
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .unwrap_or_default();
                    let disp = eff_gp
                        .find_leaf(b"tdsn")
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .unwrap_or_else(|| ae_mn.clone());
                    if let Some(mapped) = find_effect_by_ae_match_name(&ae_mn) {
                        let (euid, enabled, elabel) = eff_gp
                            .find_leaf(b"edta")
                            .filter(|d| d.len() >= 10)
                            .map(|d| (u64::from_be_bytes(d[0..8].try_into().unwrap()), d[8] != 0, d[9]))
                            .unwrap_or((uid.wrapping_add(500), true, 0));
                        let params: Vec<Property> = eff_gp.lists_of_type(b"tdbs").filter_map(import_property_tdbs).collect();
                        let mut inst = EffectInstance::new(euid, mapped.ec_effect_id, disp, params);
                        inst.enabled = enabled;
                        inst.label = elabel;
                        layer.effects.push(inst);
                        *converted_effects += 1;
                    } else {
                        unmapped_effects.push(format!("{}: {} ({ae_mn})", layer.name, disp));
                        warnings.push(format!("Layer '{}': unmapped AEP effect '{}' ({ae_mn}) skipped", layer.name, disp));
                    }
                }
            }
            _ => {}
        }
    }

    Some(layer)
}

fn import_property_tdbs(tdbs: &RifxChunk) -> Option<Property> {
    let match_name = tdbs.find_leaf(b"tdmn").map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    let name = tdbs
        .find_leaf(b"tdsn")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_else(|| match_name.clone());
    let (uid, separated) = tdbs
        .find_leaf(b"tdb4")
        .filter(|d| d.len() >= 10)
        .map(|d| (u64::from_be_bytes(d[0..8].try_into().unwrap()), d[9] != 0))
        .unwrap_or((1, false));
    let value = tdbs
        .find_leaf(b"cdat")
        .and_then(|b| serde_json::from_slice::<PropValue>(b).ok())
        .unwrap_or_default();
    let keyframes = tdbs
        .find_leaf(b"ldat")
        .and_then(|b| serde_json::from_slice::<Vec<Keyframe>>(b).ok())
        .unwrap_or_default();
    let expression = tdbs.find_leaf(b"utf8").map(|b| String::from_utf8_lossy(b).into_owned());
    let expression_enabled = expression.is_some();

    Some(Property {
        uid,
        name,
        match_name,
        value,
        keyframes,
        expression,
        expression_enabled,
        dimensions_separated: separated,
    })
}

fn import_mask_tdgp(gp: &RifxChunk) -> Option<Mask> {
    let name = gp
        .find_leaf(b"tdsn")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_else(|| "Mask".to_string());
    let mkdt = gp.find_leaf(b"mkdt")?;
    if mkdt.len() < 27 {
        return None;
    }
    let uid = u64::from_be_bytes(mkdt[0..8].try_into().unwrap());
    let mode = match mkdt[8] {
        0 => MaskMode::None,
        2 => MaskMode::Subtract,
        3 => MaskMode::Intersect,
        4 => MaskMode::Lighten,
        5 => MaskMode::Darken,
        6 => MaskMode::Difference,
        _ => MaskMode::Add,
    };
    let inverted = mkdt[9] != 0;
    let locked = mkdt[10] != 0;
    let color = [
        f32::from_be_bytes(mkdt[11..15].try_into().unwrap()),
        f32::from_be_bytes(mkdt[15..19].try_into().unwrap()),
        f32::from_be_bytes(mkdt[19..23].try_into().unwrap()),
        f32::from_be_bytes(mkdt[23..27].try_into().unwrap()),
    ];
    let mut mask = Mask::new(uid, name, BezierPath::default());
    mask.mode = mode;
    mask.inverted = inverted;
    mask.locked = locked;
    mask.color = color;

    for tdbs in gp.lists_of_type(b"tdbs") {
        if let Some(p) = import_property_tdbs(tdbs) {
            match p.match_name.as_str() {
                "ADBE Mask Shape" => mask.path = p,
                "ADBE Mask Feather" => mask.feather = p,
                "ADBE Mask Opacity" => mask.opacity = p,
                "ADBE Mask Offset" => mask.expansion = p,
                _ => {}
            }
        }
    }
    Some(mask)
}

fn layer_kind_from_u8(v: u8) -> LayerKind {
    match v {
        0 => LayerKind::Solid,
        1 => LayerKind::Shape,
        2 => LayerKind::Text,
        3 => LayerKind::Footage,
        4 => LayerKind::Precomp,
        5 => LayerKind::Null,
        6 => LayerKind::Adjustment,
        7 => LayerKind::Camera,
        8 => LayerKind::Light,
        _ => LayerKind::Guide,
    }
}

fn track_matte_from_u8(v: u8) -> TrackMatteType {
    match v {
        1 => TrackMatteType::Alpha,
        2 => TrackMatteType::AlphaInverted,
        3 => TrackMatteType::Luma,
        4 => TrackMatteType::LumaInverted,
        _ => TrackMatteType::None,
    }
}

fn footage_kind_from_u8(v: u8) -> FootageKind {
    match v {
        1 => FootageKind::Video,
        2 => FootageKind::Audio,
        3 => FootageKind::Vector,
        4 => FootageKind::Data,
        5 => FootageKind::Model3D,
        _ => FootageKind::Still,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aep::{export_aep, export_aep_rifx, write_aepx};
    use crate::model::LightKind;

    #[test]
    fn aep_and_aepx_full_project_roundtrip_with_effects_report() {
        let mut proj = Project::new("Broadcast Package");
        proj.set_bits_per_channel(32).unwrap();
        proj.color_space = ColorSpace::AcesCg;

        let comp_id = proj.create_comp("Main Title", 1920, 1080, FrameRate::FPS_24, 5.0);
        let mut solid = Layer::new_solid(10, "BG Solid", 1920, 1080, [0.1, 0.2, 0.3, 1.0], 5.0);
        solid.transform.opacity.add_keyframe(0.0, PropValue::Scalar(0.0));
        solid.transform.opacity.add_keyframe(1.0, PropValue::Scalar(100.0));
        solid.transform.opacity.expression = Some("linear(time, 0, 1, 0, 100)".to_string());
        solid.transform.opacity.expression_enabled = true;
        solid.masks.push(Mask::new(20, "Vignette", BezierPath::ellipse(960.0, 540.0, 800.0, 400.0)));
        solid.effects.push(EffectInstance::new(
            30,
            "ec.stylize.glow",
            "Glow",
            vec![Property::new(31, "Glow Radius", "radius", PropValue::Scalar(25.0))],
        ));
        solid.effects.push(EffectInstance::new(32, "thirdparty.unknown.fx", "ThirdParty FX", vec![]));

        let text = Layer::new_text(11, "Title", "RattleFX 2026", 1920, 1080, 5.0);
        let cam = Layer::new_camera(12, "Main Camera", 1920, 1080, 5.0);
        let light = Layer::new_light(13, "Key Spot", LightKind::Spot, 1920, 1080, 5.0);

        let comp = proj.comp_by_id_mut(comp_id).unwrap();
        comp.markers.push(Marker::new(1.0, "Beat Drop"));
        comp.layers.extend([solid, text, cam, light]);

        // Binary .aep export & import
        let exp = export_aep(&proj);
        assert_eq!(exp.converted_layers, 4);
        assert_eq!(exp.converted_effects, 1);
        assert_eq!(exp.unmapped_effects.len(), 1);
        assert_eq!(&exp.bytes[0..4], b"RIFX");

        let imp = import_aep(&exp.bytes).unwrap();
        assert_eq!(imp.project.bits_per_channel, 32);
        assert_eq!(imp.project.color_space, ColorSpace::AcesCg);
        let imp_comp = imp.project.comp_by_id(comp_id).unwrap();
        assert_eq!(imp_comp.layers.len(), 4);
        assert_eq!(imp_comp.markers.len(), 1);
        assert_eq!(imp_comp.layers[0].effects.len(), 1);
        assert_eq!(imp_comp.layers[0].effects[0].effect_id, "ec.stylize.glow");
        assert_eq!(imp_comp.layers[0].transform.opacity.keyframes.len(), 2);
        assert_eq!(imp_comp.layers[1].text.as_ref().unwrap().text, "RattleFX 2026");

        // .aepx XML import into identical Project
        let (tree, _) = export_aep_rifx(&proj);
        let xml = write_aepx(&tree);
        let imp_xml = import_aepx(&xml).unwrap();
        assert_eq!(imp_xml.project.comp_by_id(comp_id).unwrap().layers.len(), 4);
    }
}
