//! Native EffectCraft `0.27.0` (`schema: 2`) `.ecproj` importer.
//!
//! Converts EffectCraft property-tree JSON documents into RattleFX [`Project`] models at the
//! deserialization boundary, converting rational ticks (`254_016_000_000` ticks/second),
//! resolving relative footage paths against `base_dir`, and preloading referenced video/still
//! footage in parallel via Rayon (`decode_mp4_media_native` once per `FootageItem`).

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use serde_json::Value;

use crate::io_policy::IoPolicy;
use crate::model::{
    AudioClip, BevelStyle, BevelTechnique, BezierPath, BezierVertex, BlendMode, ColorSpace, Comp,
    DecodedVideo, EffectInstance, FillRule, FolderItem, FootageItem, FootageKind, FrameRate,
    GlobalLight, GlowSource, GlowTechnique, GradientKind, GradientStop, ImageF32, KeyInterp,
    Keyframe, KeyframeEase, Layer, LayerKind, LayerStyle, LineCap, LineJoin, Mask, MaskMode,
    MergePathsMode, PolystarKind, Project, ProjectItem, PropValue, Property, RepeaterComposite,
    ShapeItem, ShapeTransform, SolidItem, StrokePosition, TextAlign, TextDocument, TrackMatteType,
    Transform, TrimMultipleShapes,
};

/// EffectCraft / Adobe Premiere rational timebase: `254_016_000_000` ticks per second.
pub const TICKS_PER_SECOND: f64 = 254_016_000_000.0;

#[inline]
fn ticks_to_secs(ticks: f64) -> f64 {
    ticks / TICKS_PER_SECOND
}

fn ticks_field(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).map(ticks_to_secs).unwrap_or(0.0)
}

/// Parses an EffectCraft `schema: 2` `.ecproj` JSON value into a native [`Project`].
///
/// When `comp_selector` is `Some`, selects that composition (by exact name, case-insensitive
/// name, or numeric ID) before preloading footage so only media reachable from the active
/// composition is decoded.
pub fn parse_ecproj_v2(
    root: &Value,
    base_dir: Option<&Path>,
    comp_selector: Option<&str>,
) -> Result<Project, String> {
    parse_ecproj_v2_with_io(root, base_dir, comp_selector, &IoPolicy::unrestricted())
}

/// Parses an EffectCraft `schema: 2` `.ecproj` JSON value while enforcing [`IoPolicy`] on all
/// footage resolution and preloading.
pub fn parse_ecproj_v2_with_io(
    root: &Value,
    base_dir: Option<&Path>,
    comp_selector: Option<&str>,
    io: &IoPolicy,
) -> Result<Project, String> {
    let schema = root.get("schema").and_then(Value::as_u64).unwrap_or(0);
    if schema != 2 {
        return Err(format!("Unsupported EffectCraft schema {schema}: expected schema 2"));
    }

    let mut project = Project::new("EffectCraft Project");
    if let Some(dir) = base_dir
        && let Some(stem) = dir.file_name().and_then(|s| s.to_str())
    {
        project.name = stem.to_string();
    }

    if let Some(settings) = root.get("settings") {
        project.bits_per_channel = match settings.get("bit_depth").and_then(Value::as_str) {
            Some("Bpc16") => 16,
            Some("Bpc32") => 32,
            _ => 8,
        };
        if settings.get("linearize").and_then(Value::as_bool).unwrap_or(false) {
            project.color_space = ColorSpace::Linear;
        }
    }

    if let Some(next_id) = root.get("next_id").and_then(Value::as_u64) {
        project.next_uid = next_id.max(1);
    }

    let items_obj = root
        .get("items")
        .and_then(Value::as_object)
        .ok_or_else(|| "Invalid schema 2 .ecproj: missing `items` object".to_string())?;

    let mut raw_items: Vec<(u64, &Value)> = items_obj
        .iter()
        .filter_map(|(k, v)| {
            let id = v.get("id").and_then(Value::as_u64).or_else(|| k.parse::<u64>().ok())?;
            Some((id, v))
        })
        .collect();
    raw_items.sort_by_key(|(id, _)| *id);

    let mut solids_by_id: HashMap<u64, SolidItem> = HashMap::new();
    let mut folder_children: HashMap<u64, Vec<u64>> = HashMap::new();
    for &(id, item) in &raw_items {
        if let Some(parent_id) = item.get("parent").and_then(Value::as_u64) {
            folder_children.entry(parent_id).or_default().push(id);
        }
    }

    for &(id, item) in &raw_items {
        let Some(kind) = item.get("kind") else {
            continue;
        };
        let kind_type = kind.get("type").and_then(Value::as_str).unwrap_or("");
        let name = item.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let comment = item.get("comment").and_then(Value::as_str).unwrap_or("").to_string();
        let label = parse_label(item.get("label"));

        match kind_type {
            "Folder" => {
                let mut folder = FolderItem {
                    id,
                    name,
                    children: folder_children.remove(&id).unwrap_or_default(),
                    comment,
                    label,
                };
                folder.children.sort_unstable();
                project.add_item(ProjectItem::Folder(folder));
            }
            "Solid" => {
                let width = kind.get("width").and_then(Value::as_u64).unwrap_or(1920).clamp(1, 16_384) as u32;
                let height = kind.get("height").and_then(Value::as_u64).unwrap_or(1080).clamp(1, 16_384) as u32;
                let color = parse_rgb_or_rgba(kind.get("color"), [0.0, 0.0, 0.0, 1.0]);
                let mut solid = SolidItem::new(id, name, width, height, color);
                solid.pixel_aspect = kind.get("pixel_aspect").and_then(Value::as_f64).unwrap_or(1.0);
                solid.comment = comment;
                solid.label = label;
                solids_by_id.insert(id, solid.clone());
                project.add_item(ProjectItem::Solid(solid));
            }
            "Footage" => {
                let raw_path = kind.get("path").and_then(Value::as_str).unwrap_or("");
                let resolved_path = resolve_footage_path(raw_path, base_dir, io);
                let fkind = match kind.get("kind").and_then(Value::as_str) {
                    Some("Video") => FootageKind::Video,
                    Some("Still") => FootageKind::Still,
                    Some("Audio") => FootageKind::Audio,
                    Some("Vector") => FootageKind::Vector,
                    Some("Data") => FootageKind::Data,
                    Some("Model3D") => FootageKind::Model3D,
                    _ => infer_footage_kind(&resolved_path),
                };
                let mut footage = FootageItem::new(id, name, resolved_path, fkind);
                footage.width = kind.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                footage.height = kind.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                footage.duration = ticks_field(kind, "duration");
                footage.frame_rate = parse_frame_rate(kind.get("frame_rate"));
                footage.has_audio = kind.get("has_audio").and_then(Value::as_bool).unwrap_or(false);
                footage.comment = comment;
                footage.label = label;
                project.add_item(ProjectItem::Footage(footage));
            }
            _ => {}
        }
    }

    for &(id, item) in &raw_items {
        let Some(kind) = item.get("kind") else {
            continue;
        };
        if kind.get("type").and_then(Value::as_str) != Some("Comp") {
            continue;
        }
        let comp = parse_comp(id, item, kind, &solids_by_id);
        project.add_comp(comp);
    }

    if let Some(active) = root.get("activeComp").and_then(Value::as_u64)
        && project.comp_by_id(active).is_some()
    {
        project.active_comp_id = Some(active);
    }

    if let Some(selector) = comp_selector {
        project.select_comp(selector)?;
    }

    if let Some(active_id) = project.active_comp_id {
        preload_footage_for_comp_with_io(&mut project, active_id, io);
    }

    Ok(project)
}

/// Preloads all video and still footage items transitively referenced by `comp_id` in parallel
/// using Rayon. Each referenced MP4 is decoded once via `decode_mp4_media_native`, sharing its
/// `Arc<DecodedVideo>` and `Option<AudioClip>` across all layers and precomps.
pub fn preload_footage_for_comp(project: &mut Project, comp_id: u64) {
    preload_footage_for_comp_with_io(project, comp_id, &IoPolicy::unrestricted());
}

/// Preloads all video and still footage transitively referenced by `comp_id` while enforcing `io`.
pub fn preload_footage_for_comp_with_io(project: &mut Project, comp_id: u64, io: &IoPolicy) {
    let mut needed_footage: HashSet<u64> = HashSet::new();
    let mut visited_comps: HashSet<u64> = HashSet::new();
    let mut stack = vec![comp_id];

    while let Some(cid) = stack.pop() {
        if !visited_comps.insert(cid) {
            continue;
        }
        let Some(comp) = project.comp_by_id(cid) else {
            continue;
        };
        for layer in &comp.layers {
            let Some(sid) = layer.source_id else {
                continue;
            };
            match layer.kind {
                LayerKind::Footage => {
                    needed_footage.insert(sid);
                }
                LayerKind::Precomp => {
                    stack.push(sid);
                }
                _ => {}
            }
        }
    }

    if needed_footage.is_empty() {
        return;
    }

    let jobs: Vec<(u64, FootageKind, PathBuf)> = project
        .items
        .iter()
        .filter_map(|it| match it {
            ProjectItem::Footage(f)
                if needed_footage.contains(&f.id)
                    && f.cached_video.is_none()
                    && f.cached_image.is_none() =>
            {
                let p = f.active_path();
                if p.as_os_str().is_empty() {
                    return None;
                }
                let checked = io.check_read(p).ok()?;
                if checked.is_file() {
                    Some((f.id, f.kind, checked))
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect();

    if jobs.is_empty() {
        return;
    }

    enum DecodedAsset {
        Video(Arc<DecodedVideo>, Option<AudioClip>),
        Still(ImageF32),
    }

    let decoded: Vec<(u64, DecodedAsset)> = jobs
        .par_iter()
        .filter_map(|(id, kind, path)| match kind {
            FootageKind::Video => {
                let bytes = std::fs::read(path).ok()?;
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_webm = matches!(ext.as_str(), "webm" | "mkv")
                    || bytes.starts_with(b"\x1a\x45\xdf\xa3");
                let (video, audio) = if is_webm {
                    crate::export::decode_webm_media_native(&bytes).ok()?
                } else {
                    crate::export::craft_codecs::decode_mp4_media_native(&bytes).ok()?
                };
                Some((*id, DecodedAsset::Video(Arc::new(video), audio)))
            }
            FootageKind::Still => {
                let dyn_img = image::open(path).ok()?;
                let rgba = dyn_img.to_rgba8();
                let img = ImageF32::from_rgba8(rgba.width(), rgba.height(), rgba.as_raw());
                Some((*id, DecodedAsset::Still(img)))
            }
            _ => None,
        })
        .collect();

    for (id, asset) in decoded {
        if let Some(footage) = project.footage_by_id_mut(id) {
            match asset {
                DecodedAsset::Video(video, audio) => {
                    if footage.width == 0 {
                        footage.width = video.width;
                    }
                    if footage.height == 0 {
                        footage.height = video.height;
                    }
                    if footage.duration <= 0.0 && video.duration > 0.0 {
                        footage.duration = video.duration;
                    }
                    footage.has_audio = footage.has_audio || audio.is_some();
                    footage.cached_video = Some(video);
                    footage.cached_audio = audio;
                }
                DecodedAsset::Still(img) => {
                    if footage.width == 0 {
                        footage.width = img.width;
                    }
                    if footage.height == 0 {
                        footage.height = img.height;
                    }
                    footage.cached_image = Some(img);
                }
            }
        }
    }
}

fn resolve_footage_path(raw: &str, base_dir: Option<&Path>, io: &IoPolicy) -> PathBuf {
    if raw.is_empty() || raw.contains('\0') {
        return PathBuf::new();
    }
    let p = PathBuf::from(raw);
    let candidate = if p.is_absolute() {
        p
    } else if let Some(dir) = base_dir {
        let joined = dir.join(&p);
        if joined.exists() {
            joined
        } else if let Some(fname) = p.file_name() {
            let alt = dir.join("(Footage)").join(fname);
            if alt.exists() { alt } else { joined }
        } else {
            joined
        }
    } else {
        p
    };
    if io.is_confined() {
        return io.check_read(&candidate).unwrap_or_default();
    }
    candidate
}

fn infer_footage_kind(path: &Path) -> FootageKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" => FootageKind::Video,
        "wav" | "aif" | "aiff" | "mp3" | "m4a" | "aac" | "ogg" | "flac" => FootageKind::Audio,
        "svg" | "ai" | "eps" => FootageKind::Vector,
        "json" | "csv" => FootageKind::Data,
        "obj" | "stl" | "gltf" | "glb" => FootageKind::Model3D,
        _ => FootageKind::Still,
    }
}

fn parse_frame_rate(val: Option<&Value>) -> FrameRate {
    let Some(v) = val else {
        return FrameRate::FPS_24;
    };
    if let Some(obj) = v.as_object() {
        let num = obj.get("num").and_then(Value::as_u64).unwrap_or(24) as u32;
        let den = obj.get("den").and_then(Value::as_u64).unwrap_or(1) as u32;
        return FrameRate::new(num, den);
    }
    if let Some(fps) = v.as_f64() {
        return FrameRate::from_f64(fps);
    }
    FrameRate::FPS_24
}

fn parse_rgb_or_rgba(val: Option<&Value>, default: [f64; 4]) -> [f64; 4] {
    let Some(arr) = val.and_then(Value::as_array) else {
        return default;
    };
    let r = arr.first().and_then(Value::as_f64).unwrap_or(default[0]);
    let g = arr.get(1).and_then(Value::as_f64).unwrap_or(default[1]);
    let b = arr.get(2).and_then(Value::as_f64).unwrap_or(default[2]);
    let a = arr.get(3).and_then(Value::as_f64).unwrap_or(1.0);
    [r, g, b, a]
}

fn parse_label(val: Option<&Value>) -> u8 {
    if let Some(n) = val.and_then(Value::as_u64) {
        return n.min(16) as u8;
    }
    match val.and_then(Value::as_str).unwrap_or("") {
        "None" => 0,
        "Red" => 1,
        "Yellow" => 2,
        "Aqua" => 3,
        "Pink" => 4,
        "Lavender" => 5,
        "Peach" => 6,
        "SeaFoam" | "Sea Foam" => 7,
        "Blue" => 8,
        "Green" => 9,
        "Purple" => 10,
        "Orange" => 11,
        "Brown" => 12,
        "Fuchsia" => 13,
        "Cyan" => 14,
        "Sandstone" => 15,
        "DarkGreen" | "Dark Green" => 16,
        _ => 1,
    }
}

fn parse_comp(id: u64, item: &Value, kind: &Value, solids: &HashMap<u64, SolidItem>) -> Comp {
    let name = item.get("name").and_then(Value::as_str).unwrap_or("Comp").to_string();
    let width = kind.get("width").and_then(Value::as_u64).unwrap_or(1920).clamp(1, 16_384) as u32;
    let height = kind.get("height").and_then(Value::as_u64).unwrap_or(1080).clamp(1, 16_384) as u32;
    let frame_rate = parse_frame_rate(kind.get("frame_rate"));
    let duration = ticks_field(kind, "duration").max(frame_rate.frame_duration());

    let mut comp = Comp::new(id, name, width, height, frame_rate, duration);
    comp.pixel_aspect = kind.get("pixel_aspect").and_then(Value::as_f64).unwrap_or(1.0);
    comp.bg_color = parse_rgb_or_rgba(kind.get("background"), [0.0, 0.0, 0.0, 1.0]);
    if let Some(wa) = kind.get("work_area").and_then(Value::as_array)
        && wa.len() >= 2
    {
        let s = wa[0].as_f64().map(ticks_to_secs).unwrap_or(0.0);
        let d = wa[1].as_f64().map(ticks_to_secs).unwrap_or(duration);
        comp.work_area_start = s;
        comp.work_area_duration = d.max(frame_rate.frame_duration());
    }
    comp.shutter_angle = kind.get("shutter_angle").and_then(Value::as_f64).unwrap_or(180.0);
    comp.shutter_phase = kind.get("shutter_phase").and_then(Value::as_f64).unwrap_or(-90.0);
    comp.motion_blur_samples = kind
        .get("motion_blur_samples")
        .and_then(Value::as_u64)
        .unwrap_or(16)
        .clamp(1, 64) as u32;
    comp.motion_blur_enabled = kind
        .get("enable_motion_blur")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    comp.draft_3d = kind.get("draft_3d").and_then(Value::as_bool).unwrap_or(false);
    comp.hide_shy_layers = kind.get("hide_shy").and_then(Value::as_bool).unwrap_or(false);
    if let Some(gl) = kind.get("global_light") {
        let angle = gl
            .get("angle")
            .and_then(Value::as_f64)
            .or_else(|| gl.as_array().and_then(|a| a.first()).and_then(Value::as_f64))
            .unwrap_or(120.0);
        let altitude = gl
            .get("altitude")
            .and_then(Value::as_f64)
            .or_else(|| gl.as_array().and_then(|a| a.get(1)).and_then(Value::as_f64))
            .unwrap_or(30.0);
        comp.global_light = GlobalLight { angle, altitude };
    }
    comp.comment = item.get("comment").and_then(Value::as_str).unwrap_or("").to_string();
    comp.label = parse_label(item.get("label"));

    if let Some(layers) = kind.get("layers").and_then(Value::as_array) {
        comp.layers = layers
            .iter()
            .map(|l| parse_layer(l, width, height, duration, solids))
            .collect();
    }

    comp
}

fn parse_layer(
    v: &Value,
    comp_w: u32,
    comp_h: u32,
    comp_duration: f64,
    solids: &HashMap<u64, SolidItem>,
) -> Layer {
    let uid = v.get("id").and_then(Value::as_u64).unwrap_or(1);
    let name = v.get("name").and_then(Value::as_str).unwrap_or("Layer").to_string();
    let src = v.get("source");
    let src_type = src.and_then(|s| s.get("type")).and_then(Value::as_str).unwrap_or("Null");
    let src_item = src.and_then(|s| s.get("item")).and_then(Value::as_u64);

    let kind = match src_type {
        "Solid" => LayerKind::Solid,
        "Shape" => LayerKind::Shape,
        "Text" => LayerKind::Text,
        "Footage" => LayerKind::Footage,
        "Comp" => LayerKind::Precomp,
        "Null" => LayerKind::Null,
        "Camera" => LayerKind::Camera,
        "Light" => LayerKind::Light,
        "Adjustment" => LayerKind::Adjustment,
        _ => LayerKind::Null,
    };

    let mut layer = Layer::new(uid, name, kind, comp_w, comp_h, comp_duration);
    layer.source_id = src_item;
    if kind == LayerKind::Solid
        && let Some(sid) = src_item.and_then(|id| solids.get(&id))
    {
        layer.solid_color = Some(sid.color);
        layer.solid_size = Some([sid.width, sid.height]);
    }

    layer.label = parse_label(v.get("label"));
    layer.comment = v.get("comment").and_then(Value::as_str).unwrap_or("").to_string();
    layer.start_time = ticks_field(v, "start_time");
    layer.in_point = ticks_field(v, "in_point");
    layer.out_point = ticks_field(v, "out_point");
    layer.time_stretch = v.get("stretch").and_then(Value::as_f64).unwrap_or(100.0);
    layer.parent_id = v.get("parent").and_then(Value::as_u64);

    if let Some(bm) = v.get("blend_mode").and_then(Value::as_str)
        && let Some(mode) = BlendMode::from_name(bm)
    {
        layer.blend_mode = mode;
    }

    if let Some(tm) = v.get("track_matte").and_then(Value::as_object) {
        layer.track_matte = match tm.get("kind").and_then(Value::as_str) {
            Some("Alpha") => TrackMatteType::Alpha,
            Some("AlphaInverted") => TrackMatteType::AlphaInverted,
            Some("Luma") => TrackMatteType::Luma,
            Some("LumaInverted") => TrackMatteType::LumaInverted,
            _ => TrackMatteType::None,
        };
        layer.track_matte_layer_id = tm.get("layer").and_then(Value::as_u64);
    }

    if let Some(sw) = v.get("switches").and_then(Value::as_object) {
        layer.enabled = sw.get("video").and_then(Value::as_bool).unwrap_or(true);
        layer.audio_enabled = sw.get("audio").and_then(Value::as_bool).unwrap_or(true);
        layer.solo = sw.get("solo").and_then(Value::as_bool).unwrap_or(false);
        layer.locked = sw.get("locked").and_then(Value::as_bool).unwrap_or(false);
        layer.shy = sw.get("shy").and_then(Value::as_bool).unwrap_or(false);
        layer.collapse_transform = sw.get("collapse").and_then(Value::as_bool).unwrap_or(false);
        layer.quality_best = sw.get("quality").and_then(Value::as_str).unwrap_or("Best") != "Draft";
        layer.effects_active = sw.get("effects").and_then(Value::as_bool).unwrap_or(true);
        layer.frame_blending = sw.get("frame_blend").and_then(Value::as_str).unwrap_or("Off") != "Off";
        layer.motion_blur = sw.get("motion_blur").and_then(Value::as_bool).unwrap_or(false);
        layer.adjustment_layer = sw.get("adjustment").and_then(Value::as_bool).unwrap_or(false);
        layer.is_3d = sw.get("three_d").and_then(Value::as_bool).unwrap_or(false);
        layer.guide_layer = sw.get("guide").and_then(Value::as_bool).unwrap_or(false);
    }

    if let Some(children) = v
        .get("props")
        .and_then(|p| p.get("children"))
        .and_then(Value::as_array)
    {
        for child in children {
            let m = child.get("match").and_then(Value::as_str).unwrap_or("");
            match m {
                "transform" => layer.transform = parse_transform(child, comp_w, comp_h),
                "masks" => layer.masks = parse_masks(child),
                "effects" => layer.effects = parse_effects(child),
                "layerStyles" => layer.layer_styles = parse_layer_styles(child),
                "contents" => layer.shapes = parse_shape_group_children(child),
                "text" => layer.text = parse_text_group(child),
                "audio" => {
                    if let Some(levels_node) = find_child(child, "levels") {
                        layer.audio_levels = parse_property(levels_node, "levels");
                    }
                }
                "timeRemap" => {
                    if child.get("node").and_then(Value::as_str) == Some("Prop") {
                        let prop = parse_property(child, "timeRemap");
                        if prop.is_animated() || prop.expression.is_some() {
                            layer.time_remap = Some(prop);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    layer
}

fn find_child<'a>(group: &'a Value, match_name: &str) -> Option<&'a Value> {
    group
        .get("children")
        .and_then(Value::as_array)?
        .iter()
        .find(|c| c.get("match").and_then(Value::as_str) == Some(match_name))
}

fn parse_transform(group: &Value, comp_w: u32, comp_h: u32) -> Transform {
    let mut tr = Transform::new_centered(comp_w as f64 * 0.5, comp_h as f64 * 0.5);
    let Some(children) = group.get("children").and_then(Value::as_array) else {
        return tr;
    };
    for child in children {
        if child.get("node").and_then(Value::as_str) != Some("Prop") {
            continue;
        }
        let m = child.get("match").and_then(Value::as_str).unwrap_or("");
        match m {
            "anchor" => tr.anchor_point = parse_property(child, "ADBE Anchor Point"),
            "position" => tr.position = parse_property(child, "ADBE Position"),
            "positionX" => tr.position_x = Some(parse_property(child, "ADBE Position_0")),
            "positionY" => tr.position_y = Some(parse_property(child, "ADBE Position_1")),
            "positionZ" => tr.position_z = Some(parse_property(child, "ADBE Position_2")),
            "scale" => tr.scale = parse_property(child, "ADBE Scale"),
            "orientation" => tr.orientation = parse_property(child, "ADBE Orientation"),
            "rotationX" => tr.x_rotation = parse_property(child, "ADBE Rotate X"),
            "rotationY" => tr.y_rotation = parse_property(child, "ADBE Rotate Y"),
            "rotation" | "rotationZ" => tr.z_rotation = parse_property(child, "ADBE Rotate Z"),
            "opacity" => tr.opacity = parse_property(child, "ADBE Opacity"),
            _ => {}
        }
    }
    if tr.position_x.is_some() || tr.position_y.is_some() {
        tr.position.dimensions_separated = true;
    }
    tr
}

fn parse_prop_value(val: Option<&Value>) -> PropValue {
    let Some(obj) = val.and_then(Value::as_object) else {
        return PropValue::Scalar(0.0);
    };
    let t = obj.get("t").and_then(Value::as_str).unwrap_or("");
    let v = obj.get("v");
    match t {
        "Scalar" => PropValue::Scalar(v.and_then(Value::as_f64).unwrap_or(0.0)),
        "Vec2" => {
            let a = v.and_then(Value::as_array);
            let x = a.and_then(|s| s.first()).and_then(Value::as_f64).unwrap_or(0.0);
            let y = a.and_then(|s| s.get(1)).and_then(Value::as_f64).unwrap_or(0.0);
            PropValue::Vec2([x, y])
        }
        "Vec3" => {
            let a = v.and_then(Value::as_array);
            let x = a.and_then(|s| s.first()).and_then(Value::as_f64).unwrap_or(0.0);
            let y = a.and_then(|s| s.get(1)).and_then(Value::as_f64).unwrap_or(0.0);
            let z = a.and_then(|s| s.get(2)).and_then(Value::as_f64).unwrap_or(0.0);
            PropValue::Vec3([x, y, z])
        }
        "Color" => PropValue::Color(parse_rgb_or_rgba(v, [0.0, 0.0, 0.0, 1.0])),
        "Bool" => PropValue::Bool(v.and_then(Value::as_bool).unwrap_or(false)),
        "Enum" => PropValue::Enum(v.and_then(Value::as_i64).unwrap_or(0) as i32),
        "Text" => {
            let s = v
                .and_then(|tv| tv.get("text").and_then(Value::as_str).or_else(|| tv.as_str()))
                .unwrap_or("")
                .to_string();
            PropValue::Text(s)
        }
        "Path" => PropValue::Path(parse_bezier_path(v)),
        _ => PropValue::Custom(val.cloned().unwrap_or(Value::Null)),
    }
}

fn parse_bezier_path(val: Option<&Value>) -> BezierPath {
    let Some(obj) = val.and_then(Value::as_object) else {
        return BezierPath::default();
    };
    let verts = obj.get("vertices").and_then(Value::as_array);
    let in_t = obj.get("in_tangents").and_then(Value::as_array);
    let out_t = obj.get("out_tangents").and_then(Value::as_array);
    let closed = obj.get("closed").and_then(Value::as_bool).unwrap_or(true);

    let Some(verts) = verts else {
        return BezierPath { vertices: Vec::new(), closed };
    };
    let read_pair = |v: Option<&Value>| -> [f64; 2] {
        let Some(a) = v.and_then(Value::as_array) else {
            return [0.0, 0.0];
        };
        [
            a.first().and_then(Value::as_f64).unwrap_or(0.0),
            a.get(1).and_then(Value::as_f64).unwrap_or(0.0),
        ]
    };

    let mut vertices = Vec::with_capacity(verts.len());
    for i in 0..verts.len() {
        vertices.push(BezierVertex {
            pos: read_pair(verts.get(i)),
            in_tangent: read_pair(in_t.and_then(|t| t.get(i))),
            out_tangent: read_pair(out_t.and_then(|t| t.get(i))),
        });
    }
    BezierPath { vertices, closed }
}

fn parse_interp(s: Option<&str>, hold_only: bool) -> KeyInterp {
    if hold_only {
        return KeyInterp::Hold;
    }
    match s {
        Some("Bezier") => KeyInterp::Bezier,
        Some("Hold") => KeyInterp::Hold,
        Some("AutoBezier") => KeyInterp::AutoBezier,
        Some("ContinuousBezier") => KeyInterp::ContinuousBezier,
        _ => KeyInterp::Linear,
    }
}

fn parse_eases(val: Option<&Value>, dims: usize) -> Vec<KeyframeEase> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return vec![KeyframeEase::linear(); dims.max(1)];
    };
    if arr.is_empty() {
        return vec![KeyframeEase::linear(); dims.max(1)];
    }
    arr.iter()
        .map(|e| {
            let speed = e.get("speed").and_then(Value::as_f64).unwrap_or(0.0);
            let raw_inf = e.get("influence").and_then(Value::as_f64).unwrap_or(0.333333);
            let inf_pct = if raw_inf <= 1.0 { raw_inf * 100.0 } else { raw_inf };
            KeyframeEase::new(speed, inf_pct.clamp(0.1, 100.0))
        })
        .collect()
}

fn parse_vec3_array(val: Option<&Value>) -> [f64; 3] {
    let Some(a) = val.and_then(Value::as_array) else {
        return [0.0; 3];
    };
    [
        a.first().and_then(Value::as_f64).unwrap_or(0.0),
        a.get(1).and_then(Value::as_f64).unwrap_or(0.0),
        a.get(2).and_then(Value::as_f64).unwrap_or(0.0),
    ]
}

fn parse_property(node: &Value, match_override: &str) -> Property {
    let uid = node.get("uid").and_then(Value::as_u64).unwrap_or(0);
    let name = node.get("name").and_then(Value::as_str).unwrap_or(match_override).to_string();
    let match_name = if match_override.is_empty() {
        node.get("match").and_then(Value::as_str).unwrap_or("").to_string()
    } else {
        match_override.to_string()
    };
    let value = parse_prop_value(node.get("value"));
    let hold_only = node.get("hold_only").and_then(Value::as_bool).unwrap_or(false)
        || matches!(value, PropValue::Text(_) | PropValue::Bool(_) | PropValue::Enum(_));

    let mut prop = Property::new(uid, name, match_name, value);

    if let Some(expr) = node.get("expr").and_then(Value::as_object)
        && let Some(code) = expr.get("text").and_then(Value::as_str)
        && !code.trim().is_empty()
    {
        prop.expression = Some(code.to_string());
        prop.expression_enabled = expr.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    }

    if let Some(keys) = node.get("keys").and_then(Value::as_array) {
        let mut parsed: Vec<Keyframe> = keys
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let time = ticks_field(k, "time");
                let kv = parse_prop_value(k.get("value"));
                let dims = kv.dimension_count().max(1);
                let mut kf = Keyframe::new((i + 1) as u64, time, kv);
                kf.in_interp = parse_interp(k.get("in_interp").and_then(Value::as_str), hold_only);
                kf.out_interp = parse_interp(k.get("out_interp").and_then(Value::as_str), hold_only);
                kf.in_ease = parse_eases(k.get("in_ease"), dims);
                kf.out_ease = parse_eases(k.get("out_ease"), dims);
                kf.spatial_in_tangent = parse_vec3_array(k.get("spatial_in"));
                kf.spatial_out_tangent = parse_vec3_array(k.get("spatial_out"));
                kf.roving = k.get("roving").and_then(Value::as_bool).unwrap_or(false);
                kf
            })
            .collect();
        parsed.sort_by(|a, b| a.time.total_cmp(&b.time));
        prop.keyframes = parsed;
    }

    prop
}

fn parse_masks(group: &Value) -> Vec<Mask> {
    let Some(children) = group.get("children").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut masks = Vec::with_capacity(children.len());
    for mk in children {
        if !mk.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
            continue;
        }
        let uid = mk.get("uid").and_then(Value::as_u64).unwrap_or(0);
        let name = mk.get("name").and_then(Value::as_str).unwrap_or("Mask").to_string();
        let kind = mk.get("kind");
        let mode = match kind.and_then(|k| k.get("mode")).and_then(Value::as_str) {
            Some("None") => MaskMode::None,
            Some("Subtract") => MaskMode::Subtract,
            Some("Intersect") => MaskMode::Intersect,
            Some("Lighten") => MaskMode::Lighten,
            Some("Darken") => MaskMode::Darken,
            Some("Difference") => MaskMode::Difference,
            _ => MaskMode::Add,
        };
        let inverted = kind.and_then(|k| k.get("inverted")).and_then(Value::as_bool).unwrap_or(false);
        let locked = kind.and_then(|k| k.get("locked")).and_then(Value::as_bool).unwrap_or(false);
        let color = kind
            .and_then(|k| k.get("color"))
            .and_then(Value::as_array)
            .map(|a| {
                [
                    a.first().and_then(Value::as_f64).unwrap_or(240.0) as f32 / 255.0,
                    a.get(1).and_then(Value::as_f64).unwrap_or(200.0) as f32 / 255.0,
                    a.get(2).and_then(Value::as_f64).unwrap_or(50.0) as f32 / 255.0,
                    1.0,
                ]
            })
            .unwrap_or([0.95, 0.78, 0.2, 1.0]);

        let mut mask = Mask::new(uid, name, BezierPath::default());
        mask.mode = mode;
        mask.inverted = inverted;
        mask.locked = locked;
        mask.color = color;

        if let Some(p) = find_child(mk, "path") {
            mask.path = parse_property(p, "ADBE Mask Shape");
        }
        if let Some(p) = find_child(mk, "feather") {
            mask.feather = parse_property(p, "ADBE Mask Feather");
        }
        if let Some(p) = find_child(mk, "opacity") {
            mask.opacity = parse_property(p, "ADBE Mask Opacity");
        }
        if let Some(p) = find_child(mk, "expansion") {
            mask.expansion = parse_property(p, "ADBE Mask Offset");
        }
        masks.push(mask);
    }
    masks
}

fn parse_shape_group_children(group: &Value) -> Vec<ShapeItem> {
    let Some(children) = group.get("children").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ch in children {
        if let Some(item) = parse_shape_item(ch) {
            out.push(item);
        }
    }
    out
}

fn parse_shape_transform(group: &Value) -> ShapeTransform {
    let mut tr = ShapeTransform::default();
    if let Some(p) = find_child(group, "anchor") {
        tr.anchor_point = parse_property(p, "ADBE Vector Anchor");
    }
    if let Some(p) = find_child(group, "position") {
        tr.position = parse_property(p, "ADBE Vector Position");
    }
    if let Some(p) = find_child(group, "scale") {
        tr.scale = parse_property(p, "ADBE Vector Scale");
    }
    if let Some(p) = find_child(group, "skew") {
        tr.skew = parse_property(p, "ADBE Vector Skew");
    }
    if let Some(p) = find_child(group, "skewAxis") {
        tr.skew_axis = parse_property(p, "ADBE Vector Skew Axis");
    }
    if let Some(p) = find_child(group, "rotation") {
        tr.rotation = parse_property(p, "ADBE Vector Rotation");
    }
    if let Some(p) = find_child(group, "opacity") {
        tr.opacity = parse_property(p, "ADBE Vector Group Opacity");
    }
    tr
}

fn parse_shape_blend(node: &Value) -> BlendMode {
    let idx = find_child(node, "blend")
        .and_then(|p| parse_prop_value(p.get("value")).as_i32())
        .unwrap_or(0);
    ps_blend_mode_from_index(idx)
}

fn parse_shape_item(node: &Value) -> Option<ShapeItem> {
    if node.get("node").and_then(Value::as_str) != Some("Group") {
        return None;
    }
    let uid = node.get("uid").and_then(Value::as_u64).unwrap_or(0);
    let name = node.get("name").and_then(Value::as_str).unwrap_or("Shape").to_string();
    let enabled = node.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let m = node.get("match").and_then(Value::as_str).unwrap_or("");

    match m {
        "group" => {
            let blend_mode = parse_shape_blend(node);
            let items = find_child(node, "contents")
                .map(parse_shape_group_children)
                .unwrap_or_default();
            let transform = find_child(node, "transform")
                .map(parse_shape_transform)
                .unwrap_or_default();
            Some(ShapeItem::Group {
                uid,
                name,
                enabled,
                blend_mode,
                items,
                transform,
            })
        }
        "path" => {
            let path = find_child(node, "path")
                .map(|p| parse_property(p, "path"))
                .unwrap_or_else(|| Property::new(uid, "Path", "path", PropValue::Path(BezierPath::default())));
            let reversed = find_child(node, "direction")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
                == 2;
            Some(ShapeItem::Path { uid, name, enabled, path, reversed })
        }
        "rect" => {
            let size = find_child(node, "size")
                .map(|p| parse_property(p, "size"))
                .unwrap_or_else(|| Property::new(uid, "Size", "size", PropValue::Vec2([100.0, 100.0])));
            let position = find_child(node, "position")
                .map(|p| parse_property(p, "position"))
                .unwrap_or_else(|| Property::new(uid, "Position", "position", PropValue::Vec2([0.0, 0.0])));
            let roundness = find_child(node, "roundness")
                .map(|p| parse_property(p, "roundness"))
                .unwrap_or_else(|| Property::new(uid, "Roundness", "roundness", PropValue::Scalar(0.0)));
            let reversed = find_child(node, "direction")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
                == 2;
            let per_corner = find_child(node, "perCorner")
                .and_then(|p| parse_prop_value(p.get("value")).as_bool())
                .unwrap_or(false);
            if per_corner && !size.is_animated() && !position.is_animated() {
                let sz = size.value.as_vec2().unwrap_or([100.0, 100.0]);
                let pos = position.value.as_vec2().unwrap_or([0.0, 0.0]);
                let tl = find_child(node, "topLeftRoundness")
                    .and_then(|p| parse_prop_value(p.get("value")).as_f64())
                    .unwrap_or(0.0);
                let tr = find_child(node, "topRightRoundness")
                    .and_then(|p| parse_prop_value(p.get("value")).as_f64())
                    .unwrap_or(0.0);
                let br = find_child(node, "bottomRightRoundness")
                    .and_then(|p| parse_prop_value(p.get("value")).as_f64())
                    .unwrap_or(0.0);
                let bl = find_child(node, "bottomLeftRoundness")
                    .and_then(|p| parse_prop_value(p.get("value")).as_f64())
                    .unwrap_or(0.0);
                let bez = build_per_corner_rounded_rect(pos, sz, [tl, tr, br, bl]);
                return Some(ShapeItem::Path {
                    uid,
                    name,
                    enabled,
                    path: Property::new(uid, "Path", "path", PropValue::Path(bez)),
                    reversed,
                });
            }
            Some(ShapeItem::Rect {
                uid,
                name,
                enabled,
                size,
                position,
                roundness,
                reversed,
            })
        }
        "ellipse" => {
            let size = find_child(node, "size")
                .map(|p| parse_property(p, "size"))
                .unwrap_or_else(|| Property::new(uid, "Size", "size", PropValue::Vec2([100.0, 100.0])));
            let position = find_child(node, "position")
                .map(|p| parse_property(p, "position"))
                .unwrap_or_else(|| Property::new(uid, "Position", "position", PropValue::Vec2([0.0, 0.0])));
            let reversed = find_child(node, "direction")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
                == 2;
            Some(ShapeItem::Ellipse { uid, name, enabled, size, position, reversed })
        }
        "star" | "polystar" => {
            let kind = match find_child(node, "type")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => PolystarKind::Polygon,
                _ => PolystarKind::Star,
            };
            let prop_or = |key: &str, def: PropValue| {
                find_child(node, key)
                    .map(|p| parse_property(p, key))
                    .unwrap_or_else(|| Property::new(uid, key, key, def))
            };
            Some(ShapeItem::Polystar {
                uid,
                name,
                enabled,
                kind,
                points: prop_or("points", PropValue::Scalar(5.0)),
                position: prop_or("position", PropValue::Vec2([0.0, 0.0])),
                rotation: prop_or("rotation", PropValue::Scalar(0.0)),
                inner_radius: prop_or("innerRadius", PropValue::Scalar(50.0)),
                outer_radius: prop_or("outerRadius", PropValue::Scalar(100.0)),
                inner_roundness: prop_or("innerRoundness", PropValue::Scalar(0.0)),
                outer_roundness: prop_or("outerRoundness", PropValue::Scalar(0.0)),
                reversed: false,
            })
        }
        "fill" => {
            let blend_mode = parse_shape_blend(node);
            let color = find_child(node, "color")
                .map(|p| parse_property(p, "color"))
                .unwrap_or_else(|| Property::new(uid, "Color", "color", PropValue::Color([1.0; 4])));
            let opacity = find_child(node, "opacity")
                .map(|p| parse_property(p, "opacity"))
                .unwrap_or_else(|| Property::new(uid, "Opacity", "opacity", PropValue::Scalar(100.0)));
            let fill_rule = match find_child(node, "rule")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => FillRule::EvenOdd,
                _ => FillRule::NonZero,
            };
            Some(ShapeItem::Fill {
                uid,
                name,
                enabled,
                blend_mode,
                color,
                opacity,
                fill_rule,
            })
        }
        "gfill" => {
            let blend_mode = parse_shape_blend(node);
            let kind = match find_child(node, "type")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => GradientKind::Radial,
                _ => GradientKind::Linear,
            };
            let start_point = find_child(node, "start")
                .map(|p| parse_property(p, "startPoint"))
                .unwrap_or_else(|| Property::new(uid, "Start Point", "startPoint", PropValue::Vec2([0.0, 0.0])));
            let end_point = find_child(node, "end")
                .map(|p| parse_property(p, "endPoint"))
                .unwrap_or_else(|| Property::new(uid, "End Point", "endPoint", PropValue::Vec2([100.0, 0.0])));
            let highlight_length = find_child(node, "highlightLength")
                .map(|p| parse_property(p, "highlightLength"))
                .unwrap_or_else(|| Property::new(uid, "Highlight Length", "highlightLength", PropValue::Scalar(0.0)));
            let highlight_angle = find_child(node, "highlightAngle")
                .map(|p| parse_property(p, "highlightAngle"))
                .unwrap_or_else(|| Property::new(uid, "Highlight Angle", "highlightAngle", PropValue::Scalar(0.0)));
            let opacity = find_child(node, "opacity")
                .map(|p| parse_property(p, "opacity"))
                .unwrap_or_else(|| Property::new(uid, "Opacity", "opacity", PropValue::Scalar(100.0)));
            let fill_rule = match find_child(node, "rule")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => FillRule::EvenOdd,
                _ => FillRule::NonZero,
            };
            let stops = find_child(node, "colors")
                .and_then(|p| p.get("value"))
                .and_then(|v| v.get("v"))
                .map(parse_gradient_stops)
                .unwrap_or_default();
            Some(ShapeItem::GradientFill {
                uid,
                name,
                enabled,
                blend_mode,
                kind,
                start_point,
                end_point,
                highlight_length,
                highlight_angle,
                stops,
                opacity,
                fill_rule,
            })
        }
        "stroke" => {
            let blend_mode = parse_shape_blend(node);
            let color = find_child(node, "color")
                .map(|p| parse_property(p, "color"))
                .unwrap_or_else(|| Property::new(uid, "Color", "color", PropValue::Color([1.0; 4])));
            let opacity = find_child(node, "opacity")
                .map(|p| parse_property(p, "opacity"))
                .unwrap_or_else(|| Property::new(uid, "Opacity", "opacity", PropValue::Scalar(100.0)));
            let width = find_child(node, "width")
                .map(|p| parse_property(p, "width"))
                .unwrap_or_else(|| Property::new(uid, "Stroke Width", "width", PropValue::Scalar(2.0)));
            let line_cap = match find_child(node, "cap")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => LineCap::Round,
                2 => LineCap::Projecting,
                _ => LineCap::Butt,
            };
            let line_join = match find_child(node, "join")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => LineJoin::Round,
                2 => LineJoin::Bevel,
                _ => LineJoin::Miter,
            };
            let miter_limit = find_child(node, "miter")
                .map(|p| parse_property(p, "miterLimit"))
                .unwrap_or_else(|| Property::new(uid, "Miter Limit", "miterLimit", PropValue::Scalar(4.0)));
            let mut dashes = Vec::new();
            let mut dash_offset = Property::new(uid, "Dash Offset", "dashOffset", PropValue::Scalar(0.0));
            if let Some(dg) = find_child(node, "dashes") {
                if let Some(dp) = find_child(dg, "dash") {
                    let p = parse_property(dp, "dash");
                    if p.is_animated() || p.value.as_f64().unwrap_or(0.0) > 0.0 {
                        dashes.push(p);
                        if let Some(gp) = find_child(dg, "gap") {
                            let gp_prop = parse_property(gp, "gap");
                            if gp_prop.is_animated() || gp_prop.value.as_f64().unwrap_or(0.0) > 0.0 {
                                dashes.push(gp_prop);
                            }
                        }
                    }
                }
                if let Some(op) = find_child(dg, "offset") {
                    dash_offset = parse_property(op, "dashOffset");
                }
            }
            Some(ShapeItem::Stroke {
                uid,
                name,
                enabled,
                blend_mode,
                color,
                opacity,
                width,
                line_cap,
                line_join,
                miter_limit,
                dashes,
                dash_offset,
            })
        }
        "trim" => {
            let start = find_child(node, "start")
                .map(|p| parse_property(p, "start"))
                .unwrap_or_else(|| Property::new(uid, "Start", "start", PropValue::Scalar(0.0)));
            let end = find_child(node, "end")
                .map(|p| parse_property(p, "end"))
                .unwrap_or_else(|| Property::new(uid, "End", "end", PropValue::Scalar(100.0)));
            let offset = find_child(node, "offset")
                .map(|p| parse_property(p, "offset"))
                .unwrap_or_else(|| Property::new(uid, "Offset", "offset", PropValue::Scalar(0.0)));
            let mode = match find_child(node, "mode")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => TrimMultipleShapes::Individually,
                _ => TrimMultipleShapes::Simultaneously,
            };
            Some(ShapeItem::TrimPaths { uid, name, enabled, start, end, offset, mode })
        }
        "repeater" => {
            let copies = find_child(node, "copies")
                .map(|p| parse_property(p, "copies"))
                .unwrap_or_else(|| Property::new(uid, "Copies", "copies", PropValue::Scalar(3.0)));
            let offset = find_child(node, "offset")
                .map(|p| parse_property(p, "offset"))
                .unwrap_or_else(|| Property::new(uid, "Offset", "offset", PropValue::Scalar(0.0)));
            let composite = match find_child(node, "composite")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => RepeaterComposite::Above,
                _ => RepeaterComposite::Below,
            };
            let transform = find_child(node, "transform")
                .map(parse_shape_transform)
                .unwrap_or_default();
            let start_opacity = find_child(node, "startOpacity")
                .map(|p| parse_property(p, "startOpacity"))
                .unwrap_or_else(|| Property::new(uid, "Start Opacity", "startOpacity", PropValue::Scalar(100.0)));
            let end_opacity = find_child(node, "endOpacity")
                .map(|p| parse_property(p, "endOpacity"))
                .unwrap_or_else(|| Property::new(uid, "End Opacity", "endOpacity", PropValue::Scalar(100.0)));
            Some(ShapeItem::Repeater {
                uid,
                name,
                enabled,
                copies,
                offset,
                composite,
                transform,
                start_opacity,
                end_opacity,
            })
        }
        "roundCorners" => {
            let radius = find_child(node, "radius")
                .map(|p| parse_property(p, "radius"))
                .unwrap_or_else(|| Property::new(uid, "Radius", "radius", PropValue::Scalar(10.0)));
            Some(ShapeItem::RoundCorners { uid, name, enabled, radius })
        }
        "mergePaths" => {
            let mode = match find_child(node, "mode")
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(0)
            {
                1 => MergePathsMode::Add,
                2 => MergePathsMode::Subtract,
                3 => MergePathsMode::Intersect,
                4 => MergePathsMode::ExcludeIntersections,
                _ => MergePathsMode::Merge,
            };
            Some(ShapeItem::MergePaths { uid, name, enabled, mode })
        }
        _ => None,
    }
}

fn build_per_corner_rounded_rect(center: [f64; 2], size: [f64; 2], radii: [f64; 4]) -> BezierPath {
    let hw = size[0].abs() * 0.5;
    let hh = size[1].abs() * 0.5;
    let max_r = hw.min(hh);
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, max_r));
    let x0 = center[0] - hw;
    let y0 = center[1] - hh;
    let x1 = center[0] + hw;
    let y1 = center[1] + hh;
    const K: f64 = 0.552_284_749_830_793_6;
    let mut verts = Vec::with_capacity(8);
    let push_corner = |verts: &mut Vec<BezierVertex>, a: [f64; 2], out_t: [f64; 2], b: [f64; 2], in_t: [f64; 2], r: f64| {
        if r > 1e-4 {
            verts.push(BezierVertex::new(a, [0.0, 0.0], out_t));
            verts.push(BezierVertex::new(b, in_t, [0.0, 0.0]));
        } else {
            verts.push(BezierVertex::corner(a[0], a[1]));
        }
    };
    push_corner(&mut verts, [x0, y0 + tl], [0.0, -tl * K], [x0 + tl, y0], [-tl * K, 0.0], tl);
    push_corner(&mut verts, [x1 - tr, y0], [tr * K, 0.0], [x1, y0 + tr], [0.0, -tr * K], tr);
    push_corner(&mut verts, [x1, y1 - br], [0.0, br * K], [x1 - br, y1], [br * K, 0.0], br);
    push_corner(&mut verts, [x0 + bl, y1], [-bl * K, 0.0], [x0, y1 - bl], [0.0, bl * K], bl);
    BezierPath { vertices: verts, closed: true }
}

fn parse_gradient_stops(val: &Value) -> Vec<GradientStop> {
    let mut color_stops: Vec<(f64, [f64; 4])> = val
        .get("colors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let a = s.as_array()?;
                    let off = a.first()?.as_f64()?;
                    let c = parse_rgb_or_rgba(a.get(1), [1.0; 4]);
                    Some((off.clamp(0.0, 1.0), c))
                })
                .collect()
        })
        .unwrap_or_default();
    color_stops.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut opacity_stops: Vec<(f64, f64)> = val
        .get("opacities")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let a = s.as_array()?;
                    let off = a.first()?.as_f64()?;
                    let op = a.get(1)?.as_f64()?;
                    Some((off.clamp(0.0, 1.0), op.clamp(0.0, 1.0)))
                })
                .collect()
        })
        .unwrap_or_default();
    opacity_stops.sort_by(|a, b| a.0.total_cmp(&b.0));

    if color_stops.is_empty() {
        return vec![
            GradientStop { offset: 0.0, color: [0.0, 0.0, 0.0, 1.0] },
            GradientStop { offset: 1.0, color: [1.0, 1.0, 1.0, 1.0] },
        ];
    }
    if opacity_stops.is_empty() {
        return color_stops
            .into_iter()
            .map(|(offset, color)| GradientStop { offset, color })
            .collect();
    }

    let mut offsets: Vec<f64> = Vec::with_capacity(color_stops.len() + opacity_stops.len());
    for &(o, _) in &color_stops {
        offsets.push(o);
    }
    for &(o, _) in &opacity_stops {
        offsets.push(o);
    }
    offsets.sort_by(f64::total_cmp);
    offsets.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

    let eval_rgb = |t: f64| -> [f64; 4] {
        if t <= color_stops[0].0 {
            return color_stops[0].1;
        }
        let last = color_stops[color_stops.len() - 1];
        if t >= last.0 {
            return last.1;
        }
        for w in color_stops.windows(2) {
            if t >= w[0].0 && t <= w[1].0 {
                let f = ((t - w[0].0) / (w[1].0 - w[0].0).max(1e-9)).clamp(0.0, 1.0);
                return [
                    w[0].1[0] + (w[1].1[0] - w[0].1[0]) * f,
                    w[0].1[1] + (w[1].1[1] - w[0].1[1]) * f,
                    w[0].1[2] + (w[1].1[2] - w[0].1[2]) * f,
                    w[0].1[3] + (w[1].1[3] - w[0].1[3]) * f,
                ];
            }
        }
        last.1
    };

    let eval_op = |t: f64| -> f64 {
        if t <= opacity_stops[0].0 {
            return opacity_stops[0].1;
        }
        let last = opacity_stops[opacity_stops.len() - 1];
        if t >= last.0 {
            return last.1;
        }
        for w in opacity_stops.windows(2) {
            if t >= w[0].0 && t <= w[1].0 {
                let f = ((t - w[0].0) / (w[1].0 - w[0].0).max(1e-9)).clamp(0.0, 1.0);
                return w[0].1 + (w[1].1 - w[0].1) * f;
            }
        }
        last.1
    };

    offsets
        .into_iter()
        .map(|offset| {
            let mut c = eval_rgb(offset);
            c[3] *= eval_op(offset);
            GradientStop { offset, color: c }
        })
        .collect()
}

fn parse_text_group(group: &Value) -> Option<TextDocument> {
    let st_node = find_child(group, "sourceText")?;
    let val_doc = st_node.get("value").and_then(|v| v.get("v"));
    let text_str = val_doc
        .and_then(|d| d.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut doc = TextDocument::new(text_str);

    if let Some(d) = val_doc {
        if let Some(f) = d.get("font").and_then(Value::as_str) {
            doc.font_family = f.to_string();
        }
        if let Some(s) = d.get("style").and_then(Value::as_str) {
            doc.font_style = s.to_string();
        }
        if let Some(sz) = d.get("size").and_then(Value::as_f64) {
            doc.font_size = sz;
        }
        doc.fill_color = parse_rgb_or_rgba(d.get("fill"), [1.0, 1.0, 1.0, 1.0]);
        doc.apply_fill = d.get("apply_fill").and_then(Value::as_bool).unwrap_or(true);
        doc.stroke_color = parse_rgb_or_rgba(d.get("stroke"), [0.0, 0.0, 0.0, 1.0]);
        doc.apply_stroke = d.get("apply_stroke").and_then(Value::as_bool).unwrap_or(false);
        doc.stroke_width = d.get("stroke_width").and_then(Value::as_f64).unwrap_or(0.0);
        doc.stroke_over_fill = d.get("stroke_over_fill").and_then(Value::as_bool).unwrap_or(true);
        doc.tracking = d.get("tracking").and_then(Value::as_f64).unwrap_or(0.0);
        doc.leading = d.get("leading").and_then(Value::as_f64);
        doc.baseline_shift = d.get("baseline_shift").and_then(Value::as_f64).unwrap_or(0.0);
        doc.horizontal_scale = d.get("h_scale").and_then(Value::as_f64).unwrap_or(100.0);
        doc.vertical_scale = d.get("v_scale").and_then(Value::as_f64).unwrap_or(100.0);
        doc.faux_bold = d.get("faux_bold").and_then(Value::as_bool).unwrap_or(false);
        doc.faux_italic = d.get("faux_italic").and_then(Value::as_bool).unwrap_or(false);
        doc.all_caps = d.get("all_caps").and_then(Value::as_bool).unwrap_or(false);
        doc.small_caps = d.get("small_caps").and_then(Value::as_bool).unwrap_or(false);
        doc.align = match d.get("justify").and_then(Value::as_str) {
            Some("Center") => TextAlign::Center,
            Some("Right") => TextAlign::Right,
            Some("JustifyLeft") => TextAlign::JustifyLeft,
            Some("JustifyCenter") => TextAlign::JustifyCenter,
            Some("JustifyRight") => TextAlign::JustifyRight,
            Some("JustifyAll") => TextAlign::JustifyAll,
            _ => TextAlign::Left,
        };
        if let Some(bs) = d.get("box_size").and_then(Value::as_array)
            && bs.len() >= 2
        {
            let bw = bs[0].as_f64().unwrap_or(0.0);
            let bh = bs[1].as_f64().unwrap_or(0.0);
            if bw > 0.0 && bh > 0.0 {
                doc.box_size = Some([bw, bh]);
            }
        }
    }

    doc.source_text = parse_property(st_node, "ADBE Text Document");
    Some(doc)
}

fn ps_blend_mode_from_index(idx: i32) -> BlendMode {
    match idx {
        0 => BlendMode::Normal,
        1 => BlendMode::Dissolve,
        2 => BlendMode::Darken,
        3 => BlendMode::Multiply,
        4 => BlendMode::ColorBurn,
        5 => BlendMode::LinearBurn,
        6 => BlendMode::DarkerColor,
        7 => BlendMode::Lighten,
        8 => BlendMode::Screen,
        9 => BlendMode::ColorDodge,
        10 => BlendMode::Add,
        11 => BlendMode::LighterColor,
        12 => BlendMode::Overlay,
        13 => BlendMode::SoftLight,
        14 => BlendMode::HardLight,
        15 => BlendMode::VividLight,
        16 => BlendMode::LinearLight,
        17 => BlendMode::PinLight,
        18 => BlendMode::HardMix,
        19 => BlendMode::Difference,
        20 => BlendMode::Exclusion,
        21 => BlendMode::Subtract,
        22 => BlendMode::Divide,
        23 => BlendMode::Hue,
        24 => BlendMode::Saturation,
        25 => BlendMode::Color,
        26 => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

fn parse_layer_styles(group: &Value) -> Vec<LayerStyle> {
    let Some(children) = group.get("children").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for st in children {
        let enabled = st.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let m = st.get("match").and_then(Value::as_str).unwrap_or("");
        let prop_or = |key: &str, def: PropValue| {
            find_child(st, key)
                .map(|p| parse_property(p, key))
                .unwrap_or_else(|| Property::new(0, key, key, def))
        };
        let bool_or = |key: &str, def: bool| {
            find_child(st, key)
                .and_then(|p| parse_prop_value(p.get("value")).as_bool())
                .unwrap_or(def)
        };
        let enum_or = |key: &str, def: i32| {
            find_child(st, key)
                .and_then(|p| parse_prop_value(p.get("value")).as_i32())
                .unwrap_or(def)
        };

        match m {
            "dropShadow" => out.push(LayerStyle::DropShadow {
                enabled,
                blend_mode: ps_blend_mode_from_index(enum_or("blendMode", 3)),
                color: prop_or("color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                opacity: prop_or("opacity", PropValue::Scalar(75.0)),
                use_global_light: bool_or("useGlobalLight", true),
                angle: prop_or("angle", PropValue::Scalar(120.0)),
                distance: prop_or("distance", PropValue::Scalar(5.0)),
                spread: prop_or("spread", PropValue::Scalar(0.0)),
                size: prop_or("size", PropValue::Scalar(5.0)),
                noise: prop_or("noise", PropValue::Scalar(0.0)),
                layer_knocks_out: bool_or("knocksOut", true),
            }),
            "innerShadow" => out.push(LayerStyle::InnerShadow {
                enabled,
                blend_mode: ps_blend_mode_from_index(enum_or("blendMode", 3)),
                color: prop_or("color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                opacity: prop_or("opacity", PropValue::Scalar(75.0)),
                use_global_light: bool_or("useGlobalLight", true),
                angle: prop_or("angle", PropValue::Scalar(120.0)),
                distance: prop_or("distance", PropValue::Scalar(5.0)),
                choke: prop_or("choke", PropValue::Scalar(0.0)),
                size: prop_or("size", PropValue::Scalar(5.0)),
                noise: prop_or("noise", PropValue::Scalar(0.0)),
            }),
            "outerGlow" => out.push(LayerStyle::OuterGlow {
                enabled,
                blend_mode: ps_blend_mode_from_index(enum_or("blendMode", 8)),
                opacity: prop_or("opacity", PropValue::Scalar(75.0)),
                noise: prop_or("noise", PropValue::Scalar(0.0)),
                color: prop_or("color", PropValue::Color([1.0, 1.0, 0.75, 1.0])),
                technique: if enum_or("technique", 0) == 1 {
                    GlowTechnique::Precise
                } else {
                    GlowTechnique::Softer
                },
                spread: prop_or("spread", PropValue::Scalar(0.0)),
                size: prop_or("size", PropValue::Scalar(5.0)),
                range: prop_or("range", PropValue::Scalar(50.0)),
                jitter: prop_or("jitter", PropValue::Scalar(0.0)),
            }),
            "innerGlow" => out.push(LayerStyle::InnerGlow {
                enabled,
                blend_mode: ps_blend_mode_from_index(enum_or("blendMode", 8)),
                opacity: prop_or("opacity", PropValue::Scalar(75.0)),
                noise: prop_or("noise", PropValue::Scalar(0.0)),
                color: prop_or("color", PropValue::Color([1.0, 1.0, 0.75, 1.0])),
                technique: if enum_or("technique", 0) == 1 {
                    GlowTechnique::Precise
                } else {
                    GlowTechnique::Softer
                },
                source: if enum_or("source", 1) == 0 {
                    GlowSource::Center
                } else {
                    GlowSource::Edge
                },
                choke: prop_or("choke", PropValue::Scalar(0.0)),
                size: prop_or("size", PropValue::Scalar(5.0)),
                range: prop_or("range", PropValue::Scalar(50.0)),
                jitter: prop_or("jitter", PropValue::Scalar(0.0)),
            }),
            "bevelEmboss" => out.push(LayerStyle::BevelEmboss {
                enabled,
                style: match enum_or("style", 1) {
                    0 => BevelStyle::OuterBevel,
                    2 => BevelStyle::Emboss,
                    3 => BevelStyle::PillowEmboss,
                    4 => BevelStyle::StrokeEmboss,
                    _ => BevelStyle::InnerBevel,
                },
                technique: match enum_or("technique", 0) {
                    1 => BevelTechnique::ChiselHard,
                    2 => BevelTechnique::ChiselSoft,
                    _ => BevelTechnique::Smooth,
                },
                depth: prop_or("depth", PropValue::Scalar(100.0)),
                direction_up: enum_or("direction", 0) == 0,
                size: prop_or("size", PropValue::Scalar(5.0)),
                soften: prop_or("soften", PropValue::Scalar(0.0)),
                use_global_light: bool_or("useGlobalLight", true),
                angle: prop_or("angle", PropValue::Scalar(120.0)),
                altitude: prop_or("altitude", PropValue::Scalar(30.0)),
                highlight_mode: ps_blend_mode_from_index(enum_or("highlightMode", 8)),
                highlight_color: prop_or("highlightColor", PropValue::Color([1.0; 4])),
                highlight_opacity: prop_or("highlightOpacity", PropValue::Scalar(75.0)),
                shadow_mode: ps_blend_mode_from_index(enum_or("shadowMode", 3)),
                shadow_color: prop_or("shadowColor", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                shadow_opacity: prop_or("shadowOpacity", PropValue::Scalar(75.0)),
            }),
            "colorOverlay" => out.push(LayerStyle::ColorOverlay {
                enabled,
                blend_mode: ps_blend_mode_from_index(enum_or("blendMode", 0)),
                color: prop_or("color", PropValue::Color([1.0, 0.0, 0.0, 1.0])),
                opacity: prop_or("opacity", PropValue::Scalar(100.0)),
            }),
            "stroke" => out.push(LayerStyle::Stroke {
                enabled,
                blend_mode: ps_blend_mode_from_index(enum_or("blendMode", 0)),
                color: prop_or("color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
                size: prop_or("size", PropValue::Scalar(3.0)),
                position: match enum_or("position", 0) {
                    1 => StrokePosition::Inside,
                    2 => StrokePosition::Center,
                    _ => StrokePosition::Outside,
                },
                opacity: prop_or("opacity", PropValue::Scalar(100.0)),
            }),
            _ => {}
        }
    }
    out
}

fn collect_effect_props(node: &Value, out: &mut Vec<(String, Property)>) {
    let Some(children) = node.get("children").and_then(Value::as_array) else {
        return;
    };
    for ch in children {
        match ch.get("node").and_then(Value::as_str) {
            Some("Prop") => {
                let m = ch.get("match").and_then(Value::as_str).unwrap_or("").to_string();
                let prop = parse_property(ch, &m);
                out.push((m, prop));
            }
            Some("Group") => {
                collect_effect_props(ch, out);
            }
            _ => {}
        }
    }
}

fn parse_effects(group: &Value) -> Vec<EffectInstance> {
    let Some(children) = group.get("children").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(children.len());
    for ef in children {
        let uid = ef.get("uid").and_then(Value::as_u64).unwrap_or(0);
        let effect_id = ef
            .get("kind")
            .and_then(|k| k.get("effect"))
            .and_then(Value::as_str)
            .or_else(|| ef.get("match").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let name = ef.get("name").and_then(Value::as_str).unwrap_or(&effect_id).to_string();
        let enabled = ef.get("enabled").and_then(Value::as_bool).unwrap_or(true);

        let mut raw_props = Vec::new();
        collect_effect_props(ef, &mut raw_props);

        let params = map_effect_params(&effect_id, raw_props);
        let mut inst = EffectInstance::new(uid, effect_id, name, params);
        inst.enabled = enabled;
        out.push(inst);
    }
    out
}

fn map_effect_params(effect_id: &str, raw_props: Vec<(String, Property)>) -> Vec<Property> {
    let mut mapped: Vec<Property> = Vec::with_capacity(raw_props.len());
    let mut size_from: Option<i32> = None;
    let mut grid_anchor: Option<[f64; 2]> = None;
    let mut grid_corner: Option<[f64; 2]> = None;
    let mut grid_width_prop: Option<Property> = None;

    for (key, mut prop) in raw_props {
        match effect_id {
            "ec.blur.gaussian" => match key.as_str() {
                "blurriness" => prop.match_name = "blurriness".to_string(),
                "dimensions" => prop.match_name = "blur_dimensions".to_string(),
                "repeatEdge" => prop.match_name = "repeat_edge_pixels".to_string(),
                _ => {}
            },
            "ec.color.tint" => match key.as_str() {
                "black" => prop.match_name = "map_black_to".to_string(),
                "white" => prop.match_name = "map_white_to".to_string(),
                "amount" => prop.match_name = "amount_to_tint".to_string(),
                _ => {}
            },
            "ec.generate.fill" => match key.as_str() {
                "color" => prop.match_name = "color".to_string(),
                "invert" => prop.match_name = "invert".to_string(),
                "horizontalFeather" => prop.match_name = "horizontal_feather".to_string(),
                "verticalFeather" => prop.match_name = "vertical_feather".to_string(),
                "opacity" => prop.match_name = "opacity".to_string(),
                _ => {}
            },
            "ec.generate.gradientramp" => match key.as_str() {
                "start" => prop.match_name = "start_of_ramp".to_string(),
                "startColor" => prop.match_name = "start_color".to_string(),
                "end" => prop.match_name = "end_of_ramp".to_string(),
                "endColor" => prop.match_name = "end_color".to_string(),
                "shape" => prop.match_name = "ramp_shape".to_string(),
                "scatter" => prop.match_name = "ramp_scatter".to_string(),
                "blend" => prop.match_name = "blend_with_original".to_string(),
                _ => {}
            },
            "ec.generate.grid" => match key.as_str() {
                "anchor" => {
                    grid_anchor = prop.value.as_vec2();
                    prop.match_name = "anchor".to_string();
                }
                "sizeFrom" => {
                    size_from = prop.value.as_i32();
                    continue;
                }
                "corner" => {
                    grid_corner = prop.value.as_vec2();
                    continue;
                }
                "width" => {
                    prop.match_name = "width".to_string();
                    grid_width_prop = Some(prop.clone());
                }
                "height" => prop.match_name = "height".to_string(),
                "border" => prop.match_name = "border".to_string(),
                "featherWidth" => prop.match_name = "feather".to_string(),
                "invertGrid" => prop.match_name = "invert_grid".to_string(),
                "color" => prop.match_name = "color".to_string(),
                "opacity" => prop.match_name = "opacity".to_string(),
                "blendingMode" => {
                    let ec_mode = prop.value.as_i32().unwrap_or(0);
                    let eng_mode = match ec_mode {
                        0 => 0,
                        2 => 2,
                        4 => 3,
                        _ => 1,
                    };
                    prop.value = PropValue::Enum(eng_mode);
                    prop.match_name = "blending_mode".to_string();
                }
                _ => {}
            },
            "ec.matte.mattechoker" => match key.as_str() {
                "geometricSoftness1" => prop.match_name = "geometric_softness_1".to_string(),
                "choke1" => prop.match_name = "choke_1".to_string(),
                "grayLevelSoftness1" => prop.match_name = "gray_level_softness_1".to_string(),
                "geometricSoftness2" => prop.match_name = "geometric_softness_2".to_string(),
                "choke2" => prop.match_name = "choke_2".to_string(),
                "grayLevelSoftness2" => prop.match_name = "gray_level_softness_2".to_string(),
                "iterations" => prop.match_name = "iterations".to_string(),
                _ => {}
            },
            "ec.noise.fractal" => match key.as_str() {
                "fractalType" => prop.match_name = "fractal_type".to_string(),
                "noiseType" => prop.match_name = "noise_type".to_string(),
                "invert" => prop.match_name = "invert".to_string(),
                "contrast" => prop.match_name = "contrast".to_string(),
                "brightness" => prop.match_name = "brightness".to_string(),
                "scale" => prop.match_name = "scale".to_string(),
                "complexity" => prop.match_name = "complexity".to_string(),
                "subInfluence" => prop.match_name = "sub_influence".to_string(),
                "subScaling" => prop.match_name = "sub_scaling".to_string(),
                "evolution" => prop.match_name = "evolution".to_string(),
                "opacity" => prop.match_name = "opacity".to_string(),
                "blendingMode" => {
                    let ec_mode = prop.value.as_i32().unwrap_or(0);
                    let eng_mode = match ec_mode {
                        3 => 1,
                        4 => 2,
                        5 => 3,
                        2 => 4,
                        _ => 0,
                    };
                    prop.value = PropValue::Enum(eng_mode);
                    prop.match_name = "blending_mode".to_string();
                }
                _ => {}
            },
            "ec.stylize.mosaic" => match key.as_str() {
                "horizontal" => prop.match_name = "horizontal_blocks".to_string(),
                "vertical" => prop.match_name = "vertical_blocks".to_string(),
                "sharpColors" => prop.match_name = "sharp_colors".to_string(),
                _ => {}
            },
            "ec.transition.linearwipe" => match key.as_str() {
                "completion" => prop.match_name = "completion".to_string(),
                "angle" => prop.match_name = "wipe_angle".to_string(),
                "feather" => prop.match_name = "feather".to_string(),
                _ => {}
            },
            _ => {}
        }
        mapped.push(prop);
    }

    if effect_id == "ec.generate.grid" {
        match size_from {
            Some(1) => {
                if let Some(wp) = grid_width_prop
                    && let Some(hp) = mapped.iter_mut().find(|p| p.match_name == "height")
                {
                    hp.value = wp.value.clone();
                    hp.keyframes = wp.keyframes.clone();
                }
            }
            Some(0) => {
                if let (Some(a), Some(c)) = (grid_anchor, grid_corner) {
                    let gw = (c[0] - a[0]).abs().max(1.0);
                    let gh = (c[1] - a[1]).abs().max(1.0);
                    if let Some(wp) = mapped.iter_mut().find(|p| p.match_name == "width") {
                        wp.value = PropValue::Scalar(gw);
                    }
                    if let Some(hp) = mapped.iter_mut().find(|p| p.match_name == "height") {
                        hp.value = PropValue::Scalar(gh);
                    }
                }
            }
            _ => {}
        }
    }

    mapped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::RenderOptions;
    use crate::session::StudioSession;

    #[test]
    fn parses_schema_v2_ticks_text_keyframes_track_matte_gfill_and_effects() {
        let raw = r#"{
            "schema": 2,
            "savedBy": "0.27.0",
            "activeComp": 100,
            "next_id": 500,
            "settings": { "bit_depth": "Bpc16", "linearize": false },
            "items": {
                "10": {
                    "id": 10, "name": "BG Solid", "label": "Red", "comment": "", "parent": null,
                    "kind": { "type": "Solid", "color": [0.1, 0.2, 0.3], "width": 1920, "height": 1080, "pixel_aspect": 1.0 }
                },
                "100": {
                    "id": 100, "name": "Scene 01", "label": "Sandstone", "comment": "", "parent": null,
                    "kind": {
                        "type": "Comp", "width": 1920, "height": 1080, "pixel_aspect": 1.0,
                        "frame_rate": { "num": 24, "den": 1 },
                        "duration": 508032000000,
                        "background": [0.0, 0.0, 0.0],
                        "work_area": [0, 508032000000],
                        "layers": [
                            {
                                "id": 201, "name": "Matte Shape", "source": { "type": "Shape" },
                                "label": "Blue", "comment": "",
                                "start_time": 0, "in_point": 0, "out_point": 508032000000, "stretch": 100.0,
                                "switches": { "video": false, "audio": false, "effects": true },
                                "blend_mode": "Normal", "track_matte": null, "parent": null,
                                "props": {
                                    "node": "Group", "uid": 202, "match": "layer", "name": "Matte", "enabled": true,
                                    "children": [
                                        {
                                            "node": "Group", "uid": 203, "match": "contents", "name": "Contents", "enabled": true,
                                            "children": [
                                                {
                                                    "node": "Group", "uid": 204, "match": "group", "name": "G1", "enabled": true,
                                                    "children": [
                                                        {
                                                            "node": "Group", "uid": 205, "match": "contents", "name": "Contents", "enabled": true,
                                                            "children": [
                                                                {
                                                                    "node": "Group", "uid": 206, "match": "gfill", "name": "Grad", "enabled": true,
                                                                    "children": [
                                                                        { "node": "Prop", "uid": 207, "match": "type", "name": "Type", "value": { "t": "Enum", "v": 1 } },
                                                                        { "node": "Prop", "uid": 208, "match": "start", "name": "Start", "value": { "t": "Vec2", "v": [0.0, 0.0] } },
                                                                        { "node": "Prop", "uid": 209, "match": "end", "name": "End", "value": { "t": "Vec2", "v": [100.0, 0.0] } },
                                                                        { "node": "Prop", "uid": 210, "match": "colors", "name": "Colors", "value": {
                                                                            "t": "Gradient",
                                                                            "v": {
                                                                                "colors": [[0.0, [1.0, 0.0, 0.0, 1.0]], [1.0, [0.0, 0.0, 1.0, 1.0]]],
                                                                                "opacities": [[0.0, 0.8], [0.5, 0.5], [1.0, 0.0]]
                                                                            }
                                                                        }}
                                                                    ]
                                                                }
                                                            ]
                                                        }
                                                    ]
                                                }
                                            ]
                                        }
                                    ]
                                }
                            },
                            {
                                "id": 220, "name": "Counter", "source": { "type": "Text" },
                                "label": "Red", "comment": "",
                                "start_time": 0, "in_point": 0, "out_point": 508032000000, "stretch": 100.0,
                                "switches": { "video": true, "audio": true, "effects": true },
                                "blend_mode": "SoftLight",
                                "track_matte": { "layer": 201, "kind": "Alpha" },
                                "parent": null,
                                "props": {
                                    "node": "Group", "uid": 221, "match": "layer", "name": "Counter", "enabled": true,
                                    "children": [
                                        {
                                            "node": "Group", "uid": 222, "match": "text", "name": "Text", "enabled": true,
                                            "children": [
                                                {
                                                    "node": "Prop", "uid": 223, "match": "sourceText", "name": "Source Text",
                                                    "hold_only": true,
                                                    "value": { "t": "Text", "v": { "text": "1", "font": "Display-Regular", "size": 120.0, "justify": "Center" } },
                                                    "keys": [
                                                        { "time": 0, "value": { "t": "Text", "v": { "text": "1" } }, "in_interp": "Linear", "out_interp": "Linear" },
                                                        { "time": 254016000000, "value": { "t": "Text", "v": { "text": "26" } }, "in_interp": "Linear", "out_interp": "Linear" }
                                                    ]
                                                }
                                            ]
                                        },
                                        {
                                            "node": "Group", "uid": 224, "match": "transform", "name": "Transform", "enabled": true,
                                            "children": [
                                                {
                                                    "node": "Prop", "uid": 225, "match": "position", "name": "Position",
                                                    "value": { "t": "Vec3", "v": [100.0, 200.0, 0.0] },
                                                    "keys": [
                                                        {
                                                            "time": 0, "value": { "t": "Vec3", "v": [100.0, 200.0, 0.0] },
                                                            "in_interp": "Bezier", "out_interp": "Bezier",
                                                            "in_ease": [{ "speed": 0.0, "influence": 0.8 }],
                                                            "out_ease": [{ "speed": 0.0, "influence": 0.2 }]
                                                        },
                                                        {
                                                            "time": 254016000000, "value": { "t": "Vec3", "v": [300.0, 200.0, 0.0] },
                                                            "in_interp": "Bezier", "out_interp": "Bezier",
                                                            "in_ease": [{ "speed": 0.0, "influence": 0.8 }],
                                                            "out_ease": [{ "speed": 0.0, "influence": 0.2 }]
                                                        }
                                                    ]
                                                }
                                            ]
                                        },
                                        {
                                            "node": "Group", "uid": 226, "match": "effects", "name": "Effects", "enabled": true,
                                            "children": [
                                                {
                                                    "node": "Group", "uid": 227, "match": "ec.generate.grid", "name": "Grid",
                                                    "kind": { "kind": "Effect", "effect": "ec.generate.grid" }, "enabled": true,
                                                    "children": [
                                                        { "node": "Prop", "uid": 228, "match": "sizeFrom", "name": "Size From", "value": { "t": "Enum", "v": 1 } },
                                                        { "node": "Prop", "uid": 229, "match": "width", "name": "Width", "value": { "t": "Scalar", "v": 12.0 } },
                                                        { "node": "Prop", "uid": 230, "match": "height", "name": "Height", "value": { "t": "Scalar", "v": 64.0 } }
                                                    ]
                                                }
                                            ]
                                        }
                                    ]
                                }
                            }
                        ]
                    }
                }
            }
        }"#;

        let proj = Project::load_ecproj_str_with_base(raw, None).expect("parse v2");
        assert_eq!(proj.bits_per_channel, 16);
        assert_eq!(proj.active_comp_id, Some(100));
        let comp = proj.active_comp().unwrap();
        assert!((comp.duration - 2.0).abs() < 1e-6);
        assert_eq!(comp.layers.len(), 2);

        let matte = &comp.layers[0];
        assert!(!matte.enabled);
        if let ShapeItem::Group { items, .. } = &matte.shapes[0] {
            if let ShapeItem::GradientFill { kind, stops, .. } = &items[0] {
                assert_eq!(*kind, GradientKind::Radial);
                assert_eq!(stops.len(), 3);
                assert!((stops[0].color[3] - 0.8).abs() < 1e-6);
                assert!((stops[1].color[0] - 0.5).abs() < 1e-6);
                assert!((stops[1].color[3] - 0.5).abs() < 1e-6);
                assert!((stops[2].color[3] - 0.0).abs() < 1e-6);
            } else {
                panic!("expected GradientFill");
            }
        } else {
            panic!("expected Group");
        }

        let counter = &comp.layers[1];
        assert_eq!(counter.blend_mode, BlendMode::SoftLight);
        assert_eq!(counter.track_matte, TrackMatteType::Alpha);
        assert_eq!(counter.track_matte_layer_id, Some(201));
        let td = counter.text.as_ref().unwrap();
        assert_eq!(td.font_family, "Display-Regular");
        assert_eq!(td.align, TextAlign::Center);
        assert_eq!(td.text_at(0.0), "1");
        assert_eq!(td.text_at(0.95), "1");
        assert_eq!(td.text_at(1.0), "26");

        assert!((counter.transform.position.keyframes[0].in_ease[0].influence - 80.0).abs() < 1e-6);
        assert!((counter.transform.position.keyframes[0].out_ease[0].influence - 20.0).abs() < 1e-6);

        let grid = &counter.effects[0];
        assert_eq!(grid.param_value_at("height", 0.0), Some(PropValue::Scalar(12.0)));
    }

    #[test]
    fn evaluates_source_text_counter_expression_with_regex_and_explicit_track_matte() {
        let mut proj = Project::new("ExprAndMatte");
        let cid = proj.create_comp("Main", 160, 80, FrameRate::FPS_24, 3.0);
        {
            let comp = proj.comp_by_id_mut(cid).unwrap();
            // Matte solid covering left half only (disabled visually, referenced explicitly by UID).
            let mut matte = Layer::new_solid(10, "Matte", 80, 80, [1.0, 1.0, 1.0, 1.0], 3.0);
            matte.enabled = false;
            matte.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);
            matte.transform.position.value = PropValue::Vec3([0.0, 0.0, 0.0]);

            // Red solid spanning full frame, matted by layer 10.
            let mut red = Layer::new_solid(20, "Red", 160, 80, [1.0, 0.0, 0.0, 1.0], 3.0);
            red.transform.anchor_point.value = PropValue::Vec3([0.0, 0.0, 0.0]);
            red.transform.position.value = PropValue::Vec3([0.0, 0.0, 0.0]);
            red.track_matte = TrackMatteType::Alpha;
            red.track_matte_layer_id = Some(10);

            // Counter text with regex expression.
            let mut txt = Layer::new_text(30, "Counter", "26", 160, 80, 3.0);
            if let Some(ref mut td) = txt.text {
                td.source_text.expression = Some(
                    "var v=ease(time,1.0,2.0,1,2600);''+Math.round(v).toString().replace(/\\B(?=(\\d{3})+(?!\\d))/g,',')".to_string(),
                );
                td.source_text.expression_enabled = true;
            }
            comp.layers = vec![txt, red, matte];
        }

        // Verify expression evaluates at t=1.0 -> "1" and t=2.0 -> "2,600".
        let comp = proj.comp_by_id(cid).unwrap();
        let txt_layer = comp.layer_by_id(30).unwrap();
        let prop = &txt_layer.text.as_ref().unwrap().source_text;
        let code = prop.expression.as_deref().unwrap();
        assert_eq!(
            crate::expr::evaluate_expression(code, &proj, comp, txt_layer, prop, 1.0).unwrap(),
            PropValue::Text("1".to_string())
        );
        assert_eq!(
            crate::expr::evaluate_expression(code, &proj, comp, txt_layer, prop, 2.0).unwrap(),
            PropValue::Text("2,600".to_string())
        );

        // Verify explicit non-adjacent track matte masks the red solid to the left half.
        let mut session = StudioSession::new();
        session.project = proj;
        let frame = session.render_frame_at(cid, 0.0, &RenderOptions::default()).unwrap();
        let left_px = frame.color.get_pixel(20, 40);
        let right_px = frame.color.get_pixel(120, 40);
        assert!(left_px[0] > 0.9, "left half should show red solid, got {left_px:?}");
        assert!(right_px[0] < 0.05, "right half should be matted out, got {right_px:?}");
    }

    #[test]
    fn select_comp_matches_exact_case_insensitive_and_numeric_id() {
        let mut proj = Project::new("Multi");
        let id1 = proj.create_comp("MASTER 16x9", 1920, 1080, FrameRate::FPS_24, 2.0);
        let id2 = proj.create_comp("01 Red headline", 1920, 1080, FrameRate::FPS_24, 2.0);
        assert_eq!(proj.select_comp("01 Red headline").unwrap(), id2);
        assert_eq!(proj.active_comp_id, Some(id2));
        assert_eq!(proj.select_comp("master 16x9").unwrap(), id1);
        assert_eq!(proj.select_comp(&id2.to_string()).unwrap(), id2);
        assert!(proj.select_comp("does-not-exist").is_err());
    }

    #[test]
    fn clamps_comp_dimensions_motion_blur_and_enforces_io_policy_on_footage() {
        let base = std::env::temp_dir().join(format!("hr-ecproj-io-{}", std::process::id()));
        let sandbox = base.join("sandbox");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&sandbox).unwrap();
        let outside = base.join("secret.png");
        let inside = sandbox.join("ok.png");
        let png = crate::export::image_io::encode_png(&ImageF32::filled(4, 4, [1.0, 0.0, 0.0, 1.0])).unwrap();
        std::fs::write(&outside, &png).unwrap();
        std::fs::write(&inside, &png).unwrap();

        let raw = serde_json::json!({
            "schema": 2,
            "activeComp": 10,
            "items": {
                "1": { "id": 1, "name": "EscapeRel", "kind": { "type": "Footage", "path": "../secret.png", "kind": "Still" } },
                "2": { "id": 2, "name": "EscapeAbs", "kind": { "type": "Footage", "path": outside.to_string_lossy(), "kind": "Still" } },
                "3": { "id": 3, "name": "Allowed", "kind": { "type": "Footage", "path": "ok.png", "kind": "Still" } },
                "10": {
                    "id": 10,
                    "name": "Huge",
                    "kind": {
                        "type": "Comp",
                        "width": 999_999,
                        "height": 0,
                        "motion_blur_samples": 9_999,
                        "duration": 254_016_000_000.0,
                        "layers": [
                            { "id": 11, "name": "L1", "enabled": true, "source": { "type": "Footage", "item": 1 } },
                            { "id": 12, "name": "L2", "enabled": true, "source": { "type": "Footage", "item": 2 } },
                            { "id": 13, "name": "L3", "enabled": true, "source": { "type": "Footage", "item": 3 } }
                        ]
                    }
                }
            }
        });

        let io = IoPolicy::confined(&sandbox, &sandbox).unwrap();
        let proj = parse_ecproj_v2_with_io(&raw, Some(&sandbox), None, &io).expect("parse v2 confined");
        let comp = proj.active_comp().unwrap();
        assert_eq!((comp.width, comp.height), (16_384, 1));
        assert_eq!(comp.motion_blur_samples, 64);

        let f1 = proj.footage_by_id(1).unwrap();
        let f2 = proj.footage_by_id(2).unwrap();
        let f3 = proj.footage_by_id(3).unwrap();
        assert!(f1.cached_image.is_none(), "relative .. escape must not load");
        assert!(f1.path.as_os_str().is_empty());
        assert!(f2.cached_image.is_none(), "absolute outside escape must not load");
        assert!(f2.path.as_os_str().is_empty());
        assert!(f3.cached_image.is_some(), "contained footage inside sandbox must load");

        let _ = std::fs::remove_dir_all(&base);
    }
}
