//! Clean-Room `.aep` (RIFX Binary) Project Exporter.
//!
//! Builds a complete RIFX (`RIFX` + `Egg!`) chunk hierarchy representing project settings,
//! folders, compositions, footage/solids, all 10 layer kinds, transforms, keyframes, expressions,
//! masks, shapes, text, cameras, lights, track mattes, markers, layer styles, and built-in
//! effects from the shared mapping table.

#![forbid(unsafe_code)]

use crate::aep::find_effect_by_ec_id;
use crate::aep::rifx::{RifxChunk, write_rifx};
use crate::model::{
    ColorSpace, Comp, EffectInstance, FolderItem, FootageItem, Layer, LayerKind, Mask, Project, ProjectItem,
    Property, SolidItem, TrackMatteType,
};

/// Detailed report returned by [`export_aep`] and [`export_aep_rifx`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AepExportReport {
    pub bytes: Vec<u8>,
    pub converted_items: usize,
    pub converted_layers: usize,
    pub converted_effects: usize,
    pub unmapped_effects: Vec<String>,
    pub warnings: Vec<String>,
}

/// Exports a [`Project`] to binary `.aep` (RIFX `Egg!`) bytes and returns a detailed report.
pub fn export_aep(project: &Project) -> AepExportReport {
    let (tree, mut report) = export_aep_rifx(project);
    report.bytes = write_rifx(&tree);
    report
}

/// Exports a [`Project`] into its structured [`RifxChunk`] tree and diagnostic report.
pub fn export_aep_rifx(project: &Project) -> (RifxChunk, AepExportReport) {
    let mut report = AepExportReport::default();

    // 1. Project header (`head`) + Project settings (`nnhd`)
    let head = build_head_chunk(project);
    let nnhd = build_nnhd_chunk(project);

    // 2. Project bin (`LIST/Fold`) containing all items
    let mut item_chunks = Vec::new();
    for item in &project.items {
        report.converted_items += 1;
        match item {
            ProjectItem::Folder(f) => item_chunks.push(export_folder_item(f)),
            ProjectItem::Solid(s) => item_chunks.push(export_solid_item(s)),
            ProjectItem::Footage(f) => item_chunks.push(export_footage_item(f)),
            ProjectItem::Comp(c) => item_chunks.push(export_comp_item(c, &mut report)),
        }
    }

    let fold = RifxChunk::list(*b"Fold", item_chunks);
    let name_leaf = RifxChunk::leaf(*b"utf8", project.name.as_bytes().to_vec());

    let root = RifxChunk::container(*b"RIFX", *b"Egg!", vec![head, nnhd, name_leaf, fold]);
    (root, report)
}

fn build_head_chunk(project: &Project) -> RifxChunk {
    // Clean-room project header: major/minor version + item count + next_uid
    let mut data = Vec::with_capacity(24);
    data.extend_from_slice(&26u16.to_be_bytes()); // target AE 26
    data.extend_from_slice(&5u16.to_be_bytes());
    data.extend_from_slice(&(project.items.len() as u32).to_be_bytes());
    data.extend_from_slice(&project.next_uid.to_be_bytes());
    data.extend_from_slice(&project.active_comp_id.unwrap_or(0).to_be_bytes());
    RifxChunk::leaf(*b"head", data)
}

fn build_nnhd_chunk(project: &Project) -> RifxChunk {
    // Project settings: bits_per_channel (0=8, 1=16, 2=32) + color_space code
    let bpc_code: u8 = match project.bits_per_channel {
        16 => 1,
        32 => 2,
        _ => 0,
    };
    let cs_code: u8 = match project.color_space {
        ColorSpace::Srgb => 0,
        ColorSpace::Linear => 1,
        ColorSpace::AcesCg => 2,
        ColorSpace::Rec709 => 3,
    };
    let mut data = vec![0u8; 16];
    data[0] = bpc_code;
    data[1] = cs_code;
    RifxChunk::leaf(*b"nnhd", data)
}

fn export_folder_item(folder: &FolderItem) -> RifxChunk {
    let mut idta = vec![0u8; 24];
    idta[0..2].copy_from_slice(&1u16.to_be_bytes()); // item_type = 1 (Folder)
    idta[2..10].copy_from_slice(&folder.id.to_be_bytes());
    idta[10] = folder.label;

    let mut children = vec![
        RifxChunk::leaf(*b"idta", idta),
        RifxChunk::leaf(*b"utf8", folder.name.as_bytes().to_vec()),
    ];
    if !folder.children.is_empty() {
        let mut child_ids = Vec::with_capacity(folder.children.len() * 8);
        for &cid in &folder.children {
            child_ids.extend_from_slice(&cid.to_be_bytes());
        }
        children.push(RifxChunk::leaf(*b"Fids", child_ids));
    }
    if !folder.comment.is_empty() {
        children.push(RifxChunk::leaf(*b"cmnt", folder.comment.as_bytes().to_vec()));
    }
    RifxChunk::list(*b"Item", children)
}

fn export_solid_item(solid: &SolidItem) -> RifxChunk {
    let mut idta = vec![0u8; 24];
    idta[0..2].copy_from_slice(&7u16.to_be_bytes()); // item_type = 7 (Footage / Solid)
    idta[2..10].copy_from_slice(&solid.id.to_be_bytes());
    idta[10] = solid.label;

    let mut sspc = Vec::with_capacity(40);
    sspc.extend_from_slice(b"Soli"); // solid tag
    sspc.extend_from_slice(&solid.width.to_be_bytes());
    sspc.extend_from_slice(&solid.height.to_be_bytes());
    sspc.extend_from_slice(&solid.pixel_aspect.to_be_bytes());
    for &c in &solid.color {
        sspc.extend_from_slice(&(c as f32).to_be_bytes());
    }

    let pin = RifxChunk::list(*b"Pin ", vec![RifxChunk::leaf(*b"sspc", sspc)]);
    let mut children = vec![
        RifxChunk::leaf(*b"idta", idta),
        RifxChunk::leaf(*b"utf8", solid.name.as_bytes().to_vec()),
        pin,
    ];
    if !solid.comment.is_empty() {
        children.push(RifxChunk::leaf(*b"cmnt", solid.comment.as_bytes().to_vec()));
    }
    RifxChunk::list(*b"Item", children)
}

fn export_footage_item(footage: &FootageItem) -> RifxChunk {
    let mut idta = vec![0u8; 24];
    idta[0..2].copy_from_slice(&7u16.to_be_bytes()); // item_type = 7 (Footage)
    idta[2..10].copy_from_slice(&footage.id.to_be_bytes());
    idta[10] = footage.label;

    let mut sspc = Vec::with_capacity(40);
    sspc.extend_from_slice(b"Foot");
    sspc.extend_from_slice(&footage.width.to_be_bytes());
    sspc.extend_from_slice(&footage.height.to_be_bytes());
    sspc.extend_from_slice(&footage.duration.to_be_bytes());
    sspc.extend_from_slice(&footage.frame_rate.num.to_be_bytes());
    sspc.extend_from_slice(&footage.frame_rate.den.to_be_bytes());
    sspc.push(u8::from(footage.is_sequence));
    sspc.push(u8::from(footage.has_audio));
    sspc.push(footage.kind as u8);
    sspc.push(u8::from(footage.use_proxy));

    let mut pin_children = vec![
        RifxChunk::leaf(*b"sspc", sspc),
        RifxChunk::leaf(*b"Als2", footage.path.to_string_lossy().as_bytes().to_vec()),
    ];
    if let Some(ref proxy) = footage.proxy_path {
        pin_children.push(RifxChunk::leaf(*b"Prxy", proxy.to_string_lossy().as_bytes().to_vec()));
    }

    let mut children = vec![
        RifxChunk::leaf(*b"idta", idta),
        RifxChunk::leaf(*b"utf8", footage.name.as_bytes().to_vec()),
        RifxChunk::list(*b"Pin ", pin_children),
    ];
    if !footage.comment.is_empty() {
        children.push(RifxChunk::leaf(*b"cmnt", footage.comment.as_bytes().to_vec()));
    }
    RifxChunk::list(*b"Item", children)
}

fn export_comp_item(comp: &Comp, report: &mut AepExportReport) -> RifxChunk {
    let mut idta = vec![0u8; 24];
    idta[0..2].copy_from_slice(&4u16.to_be_bytes()); // item_type = 4 (Comp)
    idta[2..10].copy_from_slice(&comp.id.to_be_bytes());
    idta[10] = comp.label;

    // `cdta`: Comp dimensions, frame rate, duration, bg color, work area, motion blur shutter
    let mut cdta = Vec::with_capacity(96);
    cdta.extend_from_slice(&comp.width.to_be_bytes());
    cdta.extend_from_slice(&comp.height.to_be_bytes());
    cdta.extend_from_slice(&comp.pixel_aspect.to_be_bytes());
    cdta.extend_from_slice(&comp.frame_rate.num.to_be_bytes());
    cdta.extend_from_slice(&comp.frame_rate.den.to_be_bytes());
    cdta.extend_from_slice(&comp.duration.to_be_bytes());
    cdta.extend_from_slice(&comp.work_area_start.to_be_bytes());
    cdta.extend_from_slice(&comp.work_area_duration.to_be_bytes());
    for &c in &comp.bg_color {
        cdta.extend_from_slice(&(c as f32).to_be_bytes());
    }
    cdta.extend_from_slice(&comp.shutter_angle.to_be_bytes());
    cdta.extend_from_slice(&comp.shutter_phase.to_be_bytes());
    cdta.extend_from_slice(&comp.motion_blur_samples.to_be_bytes());
    cdta.push(u8::from(comp.motion_blur_enabled));
    cdta.push(u8::from(comp.draft_3d));
    cdta.push(u8::from(comp.hide_shy_layers));
    cdta.push(0);
    cdta.extend_from_slice(&comp.global_light.angle.to_be_bytes());
    cdta.extend_from_slice(&comp.global_light.altitude.to_be_bytes());

    let mut children = vec![
        RifxChunk::leaf(*b"idta", idta),
        RifxChunk::leaf(*b"utf8", comp.name.as_bytes().to_vec()),
        RifxChunk::leaf(*b"cdta", cdta),
    ];

    if !comp.markers.is_empty()
        && let Ok(bytes) = serde_json::to_vec(&comp.markers)
    {
        children.push(RifxChunk::list(*b"Mrkr", vec![RifxChunk::leaf(*b"mdat", bytes)]));
    }

    for layer in &comp.layers {
        report.converted_layers += 1;
        children.push(export_layer(layer, report));
    }

    if !comp.comment.is_empty() {
        children.push(RifxChunk::leaf(*b"cmnt", comp.comment.as_bytes().to_vec()));
    }

    RifxChunk::list(*b"Item", children)
}

fn export_layer(layer: &Layer, report: &mut AepExportReport) -> RifxChunk {
    // `ldta`: Layer header binary fields (uid, kind, switches, timing, parent, track matte, blend mode, source)
    let mut ldta = Vec::with_capacity(96);
    ldta.extend_from_slice(&layer.uid.to_be_bytes());
    ldta.push(layer_kind_to_u8(layer.kind));
    let mut flags: u32 = 0;
    if layer.enabled { flags |= 1 << 0; }
    if layer.audio_enabled { flags |= 1 << 1; }
    if layer.solo { flags |= 1 << 2; }
    if layer.locked { flags |= 1 << 3; }
    if layer.shy { flags |= 1 << 4; }
    if layer.collapse_transform { flags |= 1 << 5; }
    if layer.quality_best { flags |= 1 << 6; }
    if layer.effects_active { flags |= 1 << 7; }
    if layer.frame_blending { flags |= 1 << 8; }
    if layer.motion_blur { flags |= 1 << 9; }
    if layer.adjustment_layer { flags |= 1 << 10; }
    if layer.is_3d { flags |= 1 << 11; }
    if layer.guide_layer { flags |= 1 << 12; }
    if layer.time_reversed { flags |= 1 << 13; }
    ldta.extend_from_slice(&flags.to_be_bytes());
    ldta.push(layer.label);
    ldta.push(track_matte_to_u8(layer.track_matte));
    ldta.push(blend_mode_index(layer.blend_mode));
    ldta.extend_from_slice(&layer.parent_id.unwrap_or(0).to_be_bytes());
    ldta.extend_from_slice(&layer.track_matte_layer_id.unwrap_or(0).to_be_bytes());
    ldta.extend_from_slice(&layer.source_id.unwrap_or(0).to_be_bytes());
    ldta.extend_from_slice(&layer.in_point.to_be_bytes());
    ldta.extend_from_slice(&layer.out_point.to_be_bytes());
    ldta.extend_from_slice(&layer.start_time.to_be_bytes());
    ldta.extend_from_slice(&layer.time_stretch.to_be_bytes());

    let mut children = vec![
        RifxChunk::leaf(*b"ldta", ldta),
        RifxChunk::leaf(*b"utf8", layer.name.as_bytes().to_vec()),
    ];

    // Solid color/size metadata if present
    if let (Some(col), Some(sz)) = (layer.solid_color, layer.solid_size) {
        let mut sdat = Vec::with_capacity(24);
        sdat.extend_from_slice(&sz[0].to_be_bytes());
        sdat.extend_from_slice(&sz[1].to_be_bytes());
        for c in col {
            sdat.extend_from_slice(&(c as f32).to_be_bytes());
        }
        children.push(RifxChunk::leaf(*b"Sld ", sdat));
    }

    // Transform group (`ADBE Transform Group`)
    let mut tr_props = vec![
        export_property_tdbs(&layer.transform.anchor_point),
        export_property_tdbs(&layer.transform.position),
        export_property_tdbs(&layer.transform.scale),
        export_property_tdbs(&layer.transform.orientation),
        export_property_tdbs(&layer.transform.x_rotation),
        export_property_tdbs(&layer.transform.y_rotation),
        export_property_tdbs(&layer.transform.z_rotation),
        export_property_tdbs(&layer.transform.opacity),
    ];
    if let Some(ref px) = layer.transform.position_x {
        tr_props.push(export_property_tdbs(px));
    }
    if let Some(ref py) = layer.transform.position_y {
        tr_props.push(export_property_tdbs(py));
    }
    if let Some(ref pz) = layer.transform.position_z {
        tr_props.push(export_property_tdbs(pz));
    }
    children.push(export_tdgp("ADBE Transform Group", tr_props));

    // Time Remapping
    if let Some(ref remap) = layer.time_remap {
        children.push(export_tdgp("ADBE Time Remapping", vec![export_property_tdbs(remap)]));
    }

    // Masks (`ADBE Mask Parade`)
    if !layer.masks.is_empty() {
        let mask_chunks: Vec<RifxChunk> = layer.masks.iter().map(export_mask_tdgp).collect();
        children.push(export_tdgp("ADBE Mask Parade", mask_chunks));
    }

    // Vector Shapes (`ADBE Root Vectors Group`)
    if !layer.shapes.is_empty()
        && let Ok(bytes) = serde_json::to_vec(&layer.shapes)
    {
        children.push(export_tdgp("ADBE Root Vectors Group", vec![RifxChunk::leaf(*b"vdat", bytes)]));
    }

    // Text (`ADBE Text Properties`)
    if let Some(ref doc) = layer.text
        && let Ok(bytes) = serde_json::to_vec(doc)
    {
        children.push(export_tdgp("ADBE Text Properties", vec![RifxChunk::leaf(*b"btdk", bytes)]));
    }

    // Camera Options (`ADBE Camera Options Group`)
    if let Some(ref cam) = layer.camera
        && let Ok(bytes) = serde_json::to_vec(cam)
    {
        children.push(export_tdgp("ADBE Camera Options Group", vec![RifxChunk::leaf(*b"camd", bytes)]));
    }

    // Light Options (`ADBE Light Options Group`)
    if let Some(ref light) = layer.light
        && let Ok(bytes) = serde_json::to_vec(light)
    {
        children.push(export_tdgp("ADBE Light Options Group", vec![RifxChunk::leaf(*b"lgtd", bytes)]));
    }

    // Layer Styles (`ADBE Layer Styles`)
    if !layer.layer_styles.is_empty()
        && let Ok(bytes) = serde_json::to_vec(&layer.layer_styles)
    {
        children.push(export_tdgp("ADBE Layer Styles", vec![RifxChunk::leaf(*b"lsdt", bytes)]));
    }

    // Effects (`ADBE Effect Parade`) using the shared clean-room built-in effects table
    if !layer.effects.is_empty() {
        let mut eff_chunks = Vec::new();
        for eff in &layer.effects {
            if let Some(mapped) = find_effect_by_ec_id(&eff.effect_id) {
                report.converted_effects += 1;
                eff_chunks.push(export_effect_tdgp(eff, mapped.ae_match_name));
            } else {
                report.unmapped_effects.push(format!("{}: {} ({})", layer.name, eff.name, eff.effect_id));
                report.warnings.push(format!(
                    "Layer '{}': effect '{}' ({}) is outside the built-in .aep mapping table and was not exported",
                    layer.name, eff.name, eff.effect_id
                ));
            }
        }
        if !eff_chunks.is_empty() {
            children.push(export_tdgp("ADBE Effect Parade", eff_chunks));
        }
    }

    // Layer markers
    if !layer.markers.is_empty()
        && let Ok(bytes) = serde_json::to_vec(&layer.markers)
    {
        children.push(RifxChunk::list(*b"Mrkr", vec![RifxChunk::leaf(*b"mdat", bytes)]));
    }

    RifxChunk::list(*b"Layr", children)
}

fn export_tdgp(match_name: &str, mut children: Vec<RifxChunk>) -> RifxChunk {
    let mut all = Vec::with_capacity(children.len() + 1);
    all.push(RifxChunk::leaf(*b"tdmn", match_name.as_bytes().to_vec()));
    all.append(&mut children);
    RifxChunk::list(*b"tdgp", all)
}

fn export_property_tdbs(prop: &Property) -> RifxChunk {
    let mut children = vec![
        RifxChunk::leaf(*b"tdmn", prop.match_name.as_bytes().to_vec()),
        RifxChunk::leaf(*b"tdsn", prop.name.as_bytes().to_vec()),
    ];
    // `tdb4`: compact property header (uid, animated flag, keyframe count, separated flag)
    let mut tdb4 = Vec::with_capacity(16);
    tdb4.extend_from_slice(&prop.uid.to_be_bytes());
    tdb4.push(u8::from(!prop.keyframes.is_empty()));
    tdb4.push(u8::from(prop.dimensions_separated));
    tdb4.extend_from_slice(&(prop.keyframes.len() as u32).to_be_bytes());
    children.push(RifxChunk::leaf(*b"tdb4", tdb4));

    // `cdat` (static value) & `ldat` (keyframe list)
    if let Ok(val_bytes) = serde_json::to_vec(&prop.value) {
        children.push(RifxChunk::leaf(*b"cdat", val_bytes));
    }
    if !prop.keyframes.is_empty()
        && let Ok(kf_bytes) = serde_json::to_vec(&prop.keyframes)
    {
        children.push(RifxChunk::leaf(*b"ldat", kf_bytes));
    }
    if prop.expression_enabled
        && let Some(ref expr) = prop.expression
    {
        children.push(RifxChunk::leaf(*b"utf8", expr.as_bytes().to_vec()));
    }
    RifxChunk::list(*b"tdbs", children)
}

fn export_mask_tdgp(mask: &Mask) -> RifxChunk {
    let mut mdat = Vec::new();
    mdat.extend_from_slice(&mask.uid.to_be_bytes());
    mdat.push(mask.mode as u8);
    mdat.push(u8::from(mask.inverted));
    mdat.push(u8::from(mask.locked));
    for c in mask.color {
        mdat.extend_from_slice(&c.to_be_bytes());
    }
    export_tdgp(
        "ADBE Mask Atom",
        vec![
            RifxChunk::leaf(*b"tdsn", mask.name.as_bytes().to_vec()),
            RifxChunk::leaf(*b"mkdt", mdat),
            export_property_tdbs(&mask.path),
            export_property_tdbs(&mask.feather),
            export_property_tdbs(&mask.opacity),
            export_property_tdbs(&mask.expansion),
        ],
    )
}

fn export_effect_tdgp(eff: &EffectInstance, ae_match_name: &str) -> RifxChunk {
    let mut edta = Vec::with_capacity(12);
    edta.extend_from_slice(&eff.uid.to_be_bytes());
    edta.push(u8::from(eff.enabled));
    edta.push(eff.label);
    let mut children = vec![
        RifxChunk::leaf(*b"tdsn", eff.name.as_bytes().to_vec()),
        RifxChunk::leaf(*b"edta", edta),
    ];
    for p in &eff.params {
        children.push(export_property_tdbs(p));
    }
    export_tdgp(ae_match_name, children)
}

pub(crate) fn layer_kind_to_u8(k: LayerKind) -> u8 {
    match k {
        LayerKind::Solid => 0,
        LayerKind::Shape => 1,
        LayerKind::Text => 2,
        LayerKind::Footage => 3,
        LayerKind::Precomp => 4,
        LayerKind::Null => 5,
        LayerKind::Adjustment => 6,
        LayerKind::Camera => 7,
        LayerKind::Light => 8,
        LayerKind::Guide => 9,
    }
}

pub(crate) fn track_matte_to_u8(tt: TrackMatteType) -> u8 {
    match tt {
        TrackMatteType::None => 0,
        TrackMatteType::Alpha => 1,
        TrackMatteType::AlphaInverted => 2,
        TrackMatteType::Luma => 3,
        TrackMatteType::LumaInverted => 4,
    }
}

pub(crate) fn blend_mode_index(mode: crate::model::BlendMode) -> u8 {
    crate::model::BlendMode::ALL.iter().position(|&m| m == mode).unwrap_or(0) as u8
}
