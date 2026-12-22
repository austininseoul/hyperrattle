//! Split After Effects / EffectCraft Timeline & Inline Graph Editor Panel:
//! - Header bar: Comp tabs, scrubbable/editable SMPTE Timecode, Search filter, Reveal badge,
//!   Graph Editor toggle (`timeline.graphEditor`), Column toggles (Switches/Modes/Parent/In-Out),
//!   Master toggles (Hide Shy / Motion Blur / Draft 3D), and Zoom (`pps`) slider.
//! - Left Column: Layer Stack & expandable Property Tree (Transform, Masks, Effects, Layer Styles,
//!   Text/Animators, Material Options, Camera/Light Options, Audio) with all 8 AE switches,
//!   38 Blend Modes, Track Matte, Parent link, Stopwatch toggles, Keyframe navigators,
//!   scrubbable values, and inline Expression (`=`) badges.
//! - Right Column: Interactive Time Ruler with ticks, Work Area bracket handles, Comp Markers,
//!   vertical CTI playhead, colored Layer Duration Bars with In/Out trim handles & Layer Markers,
//!   crisp Keyframe Diamonds / Hourglasses / Squares / Circles, OR the embedded Graph Editor!

#![forbid(unsafe_code)]

use rattlefx_engine::model::{
    BlendMode, Comp, KeyInterp, Layer, LayerKind, LayerStyle, PropValue, Property, Timecode,
    TrackMatteType,
};
use rune::{
    Color, Cursor, Drag, El, Icon, LineCap, Phase, Shape, TextStyle, WheelEvent, canvas, col, el,
    icon, row, text,
};
use serde_json::json;

use crate::state::{AppState, PanelId, RevealKind};
use crate::ui::icons;
use crate::ui::kit::{Look, TextEditBox, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::number::{self, Num};
use crate::ui::tokens::*;
use crate::widgets::graph_editor;

const HEADER_BAR_H: f32 = 30.0;
const RULER_ROW_H: f32 = 24.0;
const LAYER_ROW_H: f32 = 26.0;
const GROUP_ROW_H: f32 = 22.0;
const PROP_ROW_H: f32 = 26.0;

const CTI_RED: Color = hex(0xff4d4f);

/// One flattened property row to display beneath a layer.
struct PropRowData<'a> {
    path: String,
    label: String,
    prop: &'a Property,
    indent: f32,
}

fn layer_kind_icon(kind: LayerKind) -> &'static Icon {
    match kind {
        LayerKind::Solid => &icons::SOLID_LAYER,
        LayerKind::Shape => &icons::STAR,
        LayerKind::Text => &icons::TYPE,
        LayerKind::Footage => &icons::LAYERS,
        LayerKind::Precomp => &icons::COMP,
        LayerKind::Null => &icons::NULL_OBJ,
        LayerKind::Adjustment => &icons::ADJUSTMENT,
        LayerKind::Camera => &icons::CAMERA_ORBIT,
        LayerKind::Light => &icons::LIGHT,
        LayerKind::Guide => &icons::GRID,
    }
}

fn track_matte_short(m: TrackMatteType) -> &'static str {
    match m {
        TrackMatteType::None => "None",
        TrackMatteType::Alpha => "Alpha",
        TrackMatteType::AlphaInverted => "α Inv",
        TrackMatteType::Luma => "Luma",
        TrackMatteType::LumaInverted => "L Inv",
    }
}

fn next_track_matte(m: TrackMatteType) -> TrackMatteType {
    match m {
        TrackMatteType::None => TrackMatteType::Alpha,
        TrackMatteType::Alpha => TrackMatteType::AlphaInverted,
        TrackMatteType::AlphaInverted => TrackMatteType::Luma,
        TrackMatteType::Luma => TrackMatteType::LumaInverted,
        TrackMatteType::LumaInverted => TrackMatteType::None,
    }
}

fn next_blend_mode(m: BlendMode) -> BlendMode {
    let idx = BlendMode::ALL.iter().position(|b| *b == m).unwrap_or(0);
    BlendMode::ALL[(idx + 1) % BlendMode::ALL.len()]
}

fn mutate_prop(st: &mut AppState, layer_uid: u64, path: &str, f: impl FnOnce(&mut Property, f64)) {
    let cur_t = st.session.current_time;
    if let Some(comp) = st.active_comp_mut()
        && let Some(layer) = comp.layer_by_id_mut(layer_uid)
        && let Some(prop) = layer.property_by_path_mut(path)
    {
        f(prop, cur_t);
    }
    st.mark_dirty();
}

fn set_prop_value(st: &mut AppState, layer_uid: u64, path: &str, val: PropValue) {
    mutate_prop(st, layer_uid, path, move |prop, cur_t| {
        if prop.is_animated() {
            prop.add_keyframe(cur_t, val);
        } else {
            prop.value = val;
        }
    });
}

fn is_reveal_active(st: &AppState, kind: RevealKind) -> bool {
    st.timeline.revealed_filter == Some(kind) || st.timeline.revealed_extra.contains(&kind)
}

fn has_any_reveal(st: &AppState) -> bool {
    st.timeline.revealed_filter.is_some() || !st.timeline.revealed_extra.is_empty()
}

fn style_props<'a>(style: &'a LayerStyle, idx: usize) -> Vec<PropRowData<'a>> {
    let prefix = format!("LayerStyles.{idx}");
    let mut out = Vec::new();
    let push = |out: &mut Vec<PropRowData<'a>>, name: &str, p: &'a Property| {
        out.push(PropRowData {
            path: format!("{prefix}.{name}"),
            label: format!("{} · {}", style.name(), p.name),
            prop: p,
            indent: 34.0,
        });
    };
    match style {
        LayerStyle::DropShadow { opacity, angle, distance, spread, size, color, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Opacity", opacity);
            push(&mut out, "Angle", angle);
            push(&mut out, "Distance", distance);
            push(&mut out, "Spread", spread);
            push(&mut out, "Size", size);
        }
        LayerStyle::InnerShadow { opacity, angle, distance, choke, size, color, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Opacity", opacity);
            push(&mut out, "Angle", angle);
            push(&mut out, "Distance", distance);
            push(&mut out, "Choke", choke);
            push(&mut out, "Size", size);
        }
        LayerStyle::OuterGlow { color, opacity, spread, size, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Opacity", opacity);
            push(&mut out, "Spread", spread);
            push(&mut out, "Size", size);
        }
        LayerStyle::InnerGlow { color, opacity, choke, size, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Opacity", opacity);
            push(&mut out, "Choke", choke);
            push(&mut out, "Size", size);
        }
        LayerStyle::BevelEmboss { depth, size, soften, angle, altitude, .. } => {
            push(&mut out, "Depth", depth);
            push(&mut out, "Size", size);
            push(&mut out, "Soften", soften);
            push(&mut out, "Angle", angle);
            push(&mut out, "Altitude", altitude);
        }
        LayerStyle::Satin { color, opacity, angle, distance, size, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Opacity", opacity);
            push(&mut out, "Angle", angle);
            push(&mut out, "Distance", distance);
            push(&mut out, "Size", size);
        }
        LayerStyle::ColorOverlay { color, opacity, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Opacity", opacity);
        }
        LayerStyle::GradientOverlay { opacity, angle, scale, .. } => {
            push(&mut out, "Opacity", opacity);
            push(&mut out, "Angle", angle);
            push(&mut out, "Scale", scale);
        }
        LayerStyle::Stroke { color, size, opacity, .. } => {
            push(&mut out, "Color", color);
            push(&mut out, "Size", size);
            push(&mut out, "Opacity", opacity);
        }
    }
    out
}

fn collect_all_layer_props<'a>(layer: &'a Layer) -> Vec<PropRowData<'a>> {
    let mut all = Vec::new();
    let tr = &layer.transform;
    all.push(PropRowData { path: "Transform.Anchor Point".into(), label: "Anchor Point".into(), prop: &tr.anchor_point, indent: 28.0 });
    if tr.position.dimensions_separated {
        if let Some(ref px) = tr.position_x {
            all.push(PropRowData { path: "Transform.X Position".into(), label: "X Position".into(), prop: px, indent: 28.0 });
        }
        if let Some(ref py) = tr.position_y {
            all.push(PropRowData { path: "Transform.Y Position".into(), label: "Y Position".into(), prop: py, indent: 28.0 });
        }
        if layer.is_3d
            && let Some(ref pz) = tr.position_z
        {
            all.push(PropRowData { path: "Transform.Z Position".into(), label: "Z Position".into(), prop: pz, indent: 28.0 });
        }
    } else {
        all.push(PropRowData { path: "Transform.Position".into(), label: "Position".into(), prop: &tr.position, indent: 28.0 });
    }
    all.push(PropRowData { path: "Transform.Scale".into(), label: "Scale".into(), prop: &tr.scale, indent: 28.0 });
    if layer.is_3d {
        all.push(PropRowData { path: "Transform.Orientation".into(), label: "Orientation".into(), prop: &tr.orientation, indent: 28.0 });
        all.push(PropRowData { path: "Transform.X Rotation".into(), label: "X Rotation".into(), prop: &tr.x_rotation, indent: 28.0 });
        all.push(PropRowData { path: "Transform.Y Rotation".into(), label: "Y Rotation".into(), prop: &tr.y_rotation, indent: 28.0 });
    }
    all.push(PropRowData {
        path: "Transform.Z Rotation".into(),
        label: if layer.is_3d { "Z Rotation" } else { "Rotation" }.into(),
        prop: &tr.z_rotation,
        indent: 28.0,
    });
    all.push(PropRowData { path: "Transform.Opacity".into(), label: "Opacity".into(), prop: &tr.opacity, indent: 28.0 });

    for (mi, mask) in layer.masks.iter().enumerate() {
        all.push(PropRowData { path: format!("Masks.{mi}.Mask Path"), label: format!("{} · Path", mask.name), prop: &mask.path, indent: 28.0 });
        all.push(PropRowData { path: format!("Masks.{mi}.Mask Feather"), label: format!("{} · Feather", mask.name), prop: &mask.feather, indent: 28.0 });
        all.push(PropRowData { path: format!("Masks.{mi}.Mask Opacity"), label: format!("{} · Opacity", mask.name), prop: &mask.opacity, indent: 28.0 });
        all.push(PropRowData { path: format!("Masks.{mi}.Mask Expansion"), label: format!("{} · Expansion", mask.name), prop: &mask.expansion, indent: 28.0 });
    }
    for (ei, fx) in layer.effects.iter().enumerate() {
        for p in &fx.params {
            all.push(PropRowData {
                path: format!("Effects.{ei}.{}", p.name),
                label: format!("{} · {}", fx.name, p.name),
                prop: p,
                indent: 28.0,
            });
        }
    }
    for (si, st_item) in layer.layer_styles.iter().enumerate() {
        all.extend(style_props(st_item, si));
    }
    if let Some(ref td) = layer.text {
        all.push(PropRowData { path: "Text.Source Text".into(), label: "Source Text".into(), prop: &td.source_text, indent: 28.0 });
        for (ai, anim) in td.animators.iter().enumerate() {
            for (ri, sel) in anim.selectors.iter().enumerate() {
                all.push(PropRowData {
                    path: format!("Text.Animator.{ai}.RangeSelector.{ri}.Start"),
                    label: format!("{} · Start", anim.name),
                    prop: &sel.start,
                    indent: 34.0,
                });
                all.push(PropRowData {
                    path: format!("Text.Animator.{ai}.RangeSelector.{ri}.End"),
                    label: format!("{} · End", anim.name),
                    prop: &sel.end,
                    indent: 34.0,
                });
                all.push(PropRowData {
                    path: format!("Text.Animator.{ai}.RangeSelector.{ri}.Offset"),
                    label: format!("{} · Offset", anim.name),
                    prop: &sel.offset,
                    indent: 34.0,
                });
            }
            for (pname, opt) in [
                ("Position", &anim.position),
                ("Scale", &anim.scale),
                ("Rotation", &anim.rotation),
                ("Opacity", &anim.opacity),
                ("Tracking", &anim.tracking),
                ("Blur", &anim.blur),
            ] {
                if let Some(p) = opt {
                    all.push(PropRowData {
                        path: format!("Text.Animator.{ai}.{pname}"),
                        label: format!("{} · {pname}", anim.name),
                        prop: p,
                        indent: 34.0,
                    });
                }
            }
        }
    }
    if layer.is_3d {
        let m = &layer.material;
        for (k, p) in [
            ("Casts Shadows", &m.casts_shadows),
            ("Light Transmission", &m.light_transmission),
            ("Accepts Shadows", &m.accepts_shadows),
            ("Accepts Lights", &m.accepts_lights),
            ("Ambient", &m.ambient),
            ("Diffuse", &m.diffuse),
            ("Specular Intensity", &m.specular_intensity),
            ("Specular Shininess", &m.specular_shininess),
            ("Metal", &m.metal),
        ] {
            all.push(PropRowData { path: format!("Material.{k}"), label: k.into(), prop: p, indent: 28.0 });
        }
    }
    if let Some(ref cam) = layer.camera {
        for (k, p) in [
            ("Point of Interest", &cam.point_of_interest),
            ("Zoom", &cam.zoom),
            ("Depth of Field", &cam.depth_of_field),
            ("Focus Distance", &cam.focus_distance),
            ("Aperture", &cam.aperture),
            ("Blur Level", &cam.blur_level),
        ] {
            all.push(PropRowData { path: format!("Camera.{k}"), label: k.into(), prop: p, indent: 28.0 });
        }
    }
    if let Some(ref lgt) = layer.light {
        for (k, p) in [
            ("Point of Interest", &lgt.point_of_interest),
            ("Color", &lgt.color),
            ("Intensity", &lgt.intensity),
            ("Cone Angle", &lgt.cone_angle),
            ("Cone Feather", &lgt.cone_feather),
            ("Casts Shadows", &lgt.casts_shadows),
            ("Shadow Darkness", &lgt.shadow_darkness),
            ("Shadow Diffusion", &lgt.shadow_diffusion),
        ] {
            all.push(PropRowData { path: format!("Light.{k}"), label: k.into(), prop: p, indent: 28.0 });
        }
    }
    all.push(PropRowData { path: "Audio.Audio Levels".into(), label: "Audio Levels".into(), prop: &layer.audio_levels, indent: 28.0 });
    all
}

enum TreeRow<'a> {
    Layer {
        index: usize,
        layer: &'a Layer,
    },
    Group {
        group_key: String,
        label: String,
        open: bool,
    },
    Prop {
        layer_uid: u64,
        data: PropRowData<'a>,
    },
}

fn build_rows<'a>(st: &'a AppState, comp: &'a Comp) -> Vec<TreeRow<'a>> {
    let query = st.timeline.search_query.0.text.trim().to_ascii_lowercase();
    let filtering = has_any_reveal(st);
    let mut rows = Vec::new();

    for (idx, layer) in comp.layers.iter().enumerate() {
        if comp.hide_shy_layers && layer.shy {
            continue;
        }
        let layer_matches_search = query.is_empty() || layer.name.to_ascii_lowercase().contains(&query);
        let all_props = collect_all_layer_props(layer);
        let matching_search_props: Vec<PropRowData<'a>> = if query.is_empty() {
            Vec::new()
        } else {
            all_props
                .iter()
                .filter(|p| p.label.to_ascii_lowercase().contains(&query))
                .map(|p| PropRowData { path: p.path.clone(), label: p.label.clone(), prop: p.prop, indent: 24.0 })
                .collect()
        };

        if !query.is_empty() && !layer_matches_search && matching_search_props.is_empty() {
            continue;
        }

        rows.push(TreeRow::Layer { index: idx, layer });

        if !query.is_empty() && !matching_search_props.is_empty() {
            for data in matching_search_props {
                rows.push(TreeRow::Prop { layer_uid: layer.uid, data });
            }
            continue;
        }

        let is_open = st.timeline.open_layers.contains(&layer.uid);
        if !is_open {
            continue;
        }

        // Filtered reveal mode (A / P / S / R / T / M / F / MM / E / EE / L / LL / U / UU / AA)
        if filtering {
            let mut revealed: Vec<PropRowData<'a>> = Vec::new();
            for p in all_props {
                let keep = (is_reveal_active(st, RevealKind::Anchor) && p.path == "Transform.Anchor Point")
                    || (is_reveal_active(st, RevealKind::Position) && p.path.contains("Position"))
                    || (is_reveal_active(st, RevealKind::Scale) && p.path == "Transform.Scale")
                    || (is_reveal_active(st, RevealKind::Rotation) && (p.path.contains("Rotation") || p.path == "Transform.Orientation"))
                    || (is_reveal_active(st, RevealKind::Opacity) && p.path == "Transform.Opacity")
                    || (is_reveal_active(st, RevealKind::MaskPath) && p.path.ends_with(".Mask Path"))
                    || (is_reveal_active(st, RevealKind::MaskFeather) && p.path.ends_with(".Mask Feather"))
                    || (is_reveal_active(st, RevealKind::MaskAll) && p.path.starts_with("Masks."))
                    || (is_reveal_active(st, RevealKind::Effects) && p.path.starts_with("Effects."))
                    || ((is_reveal_active(st, RevealKind::Expressions) || is_reveal_active(st, RevealKind::EffectsModified))
                        && p.prop.expression.is_some())
                    || ((is_reveal_active(st, RevealKind::AudioLevels) || is_reveal_active(st, RevealKind::AudioWaveform))
                        && p.path.starts_with("Audio."))
                    || (is_reveal_active(st, RevealKind::Animated) && p.prop.is_animated())
                    || (is_reveal_active(st, RevealKind::Modified) && (p.prop.is_animated() || p.prop.expression.is_some()))
                    || (is_reveal_active(st, RevealKind::MaterialOptions) && p.path.starts_with("Material."));
                if keep {
                    revealed.push(PropRowData { indent: 24.0, ..p });
                }
            }
            for data in revealed {
                rows.push(TreeRow::Prop { layer_uid: layer.uid, data });
            }
            continue;
        }

        // Standard collapsible property groups when twirled open
        let group_open = |suffix: &str, default_open: bool| -> (String, bool) {
            let gk = format!("tl.grp.{}.{suffix}", layer.uid);
            let toggled = st.timeline.open_groups.contains(&gk);
            let open = if default_open { !toggled } else { toggled };
            (gk, open)
        };

        // 1. Transform (open by default when layer is twirled open)
        let (tr_gk, tr_open) = group_open("transform", true);
        rows.push(TreeRow::Group { group_key: tr_gk, label: "Transform".into(), open: tr_open });
        if tr_open {
            let tr = &layer.transform;
            rows.push(TreeRow::Prop {
                layer_uid: layer.uid,
                data: PropRowData { path: "Transform.Anchor Point".into(), label: "Anchor Point".into(), prop: &tr.anchor_point, indent: 32.0 },
            });
            if tr.position.dimensions_separated {
                if let Some(ref px) = tr.position_x {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: "Transform.X Position".into(), label: "X Position".into(), prop: px, indent: 32.0 },
                    });
                }
                if let Some(ref py) = tr.position_y {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: "Transform.Y Position".into(), label: "Y Position".into(), prop: py, indent: 32.0 },
                    });
                }
                if layer.is_3d
                    && let Some(ref pz) = tr.position_z
                {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: "Transform.Z Position".into(), label: "Z Position".into(), prop: pz, indent: 32.0 },
                    });
                }
            } else {
                rows.push(TreeRow::Prop {
                    layer_uid: layer.uid,
                    data: PropRowData { path: "Transform.Position".into(), label: "Position".into(), prop: &tr.position, indent: 32.0 },
                });
            }
            rows.push(TreeRow::Prop {
                layer_uid: layer.uid,
                data: PropRowData { path: "Transform.Scale".into(), label: "Scale".into(), prop: &tr.scale, indent: 32.0 },
            });
            if layer.is_3d {
                rows.push(TreeRow::Prop {
                    layer_uid: layer.uid,
                    data: PropRowData { path: "Transform.Orientation".into(), label: "Orientation".into(), prop: &tr.orientation, indent: 32.0 },
                });
                rows.push(TreeRow::Prop {
                    layer_uid: layer.uid,
                    data: PropRowData { path: "Transform.X Rotation".into(), label: "X Rotation".into(), prop: &tr.x_rotation, indent: 32.0 },
                });
                rows.push(TreeRow::Prop {
                    layer_uid: layer.uid,
                    data: PropRowData { path: "Transform.Y Rotation".into(), label: "Y Rotation".into(), prop: &tr.y_rotation, indent: 32.0 },
                });
            }
            rows.push(TreeRow::Prop {
                layer_uid: layer.uid,
                data: PropRowData {
                    path: "Transform.Z Rotation".into(),
                    label: if layer.is_3d { "Z Rotation" } else { "Rotation" }.into(),
                    prop: &tr.z_rotation,
                    indent: 32.0,
                },
            });
            rows.push(TreeRow::Prop {
                layer_uid: layer.uid,
                data: PropRowData { path: "Transform.Opacity".into(), label: "Opacity".into(), prop: &tr.opacity, indent: 32.0 },
            });
        }

        // 2. Masks
        if !layer.masks.is_empty() {
            let (gk, open) = group_open("masks", false);
            rows.push(TreeRow::Group {
                group_key: gk,
                label: format!("Masks ({})", layer.masks.len()),
                open,
            });
            if open {
                for (mi, mask) in layer.masks.iter().enumerate() {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: format!("Masks.{mi}.Mask Path"), label: format!("{} · Path", mask.name), prop: &mask.path, indent: 32.0 },
                    });
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData {
                            path: format!("Masks.{mi}.Mask Feather"),
                            label: format!("{} · Feather", mask.name),
                            prop: &mask.feather,
                            indent: 32.0,
                        },
                    });
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData {
                            path: format!("Masks.{mi}.Mask Opacity"),
                            label: format!("{} · Opacity", mask.name),
                            prop: &mask.opacity,
                            indent: 32.0,
                        },
                    });
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData {
                            path: format!("Masks.{mi}.Mask Expansion"),
                            label: format!("{} · Expansion", mask.name),
                            prop: &mask.expansion,
                            indent: 32.0,
                        },
                    });
                }
            }
        }

        // 3. Effects
        if !layer.effects.is_empty() {
            let (gk, open) = group_open("effects", false);
            rows.push(TreeRow::Group {
                group_key: gk,
                label: format!("Effects ({})", layer.effects.len()),
                open,
            });
            if open {
                for (ei, fx) in layer.effects.iter().enumerate() {
                    for p in &fx.params {
                        rows.push(TreeRow::Prop {
                            layer_uid: layer.uid,
                            data: PropRowData {
                                path: format!("Effects.{ei}.{}", p.name),
                                label: format!("{} · {}", fx.name, p.name),
                                prop: p,
                                indent: 32.0,
                            },
                        });
                    }
                }
            }
        }

        // 4. Layer Styles
        if !layer.layer_styles.is_empty() {
            let (gk, open) = group_open("styles", false);
            rows.push(TreeRow::Group {
                group_key: gk,
                label: format!("Layer Styles ({})", layer.layer_styles.len()),
                open,
            });
            if open {
                for (si, st_item) in layer.layer_styles.iter().enumerate() {
                    for data in style_props(st_item, si) {
                        rows.push(TreeRow::Prop { layer_uid: layer.uid, data });
                    }
                }
            }
        }

        // 5. Text / Animators
        if let Some(ref td) = layer.text {
            let (gk, open) = group_open("text", false);
            rows.push(TreeRow::Group {
                group_key: gk,
                label: format!("Text ({} animators)", td.animators.len()),
                open,
            });
            if open {
                rows.push(TreeRow::Prop {
                    layer_uid: layer.uid,
                    data: PropRowData { path: "Text.Source Text".into(), label: "Source Text".into(), prop: &td.source_text, indent: 32.0 },
                });
                for (ai, anim) in td.animators.iter().enumerate() {
                    for (ri, sel) in anim.selectors.iter().enumerate() {
                        rows.push(TreeRow::Prop {
                            layer_uid: layer.uid,
                            data: PropRowData {
                                path: format!("Text.Animator.{ai}.RangeSelector.{ri}.Start"),
                                label: format!("{} · Start", anim.name),
                                prop: &sel.start,
                                indent: 36.0,
                            },
                        });
                        rows.push(TreeRow::Prop {
                            layer_uid: layer.uid,
                            data: PropRowData {
                                path: format!("Text.Animator.{ai}.RangeSelector.{ri}.End"),
                                label: format!("{} · End", anim.name),
                                prop: &sel.end,
                                indent: 36.0,
                            },
                        });
                        rows.push(TreeRow::Prop {
                            layer_uid: layer.uid,
                            data: PropRowData {
                                path: format!("Text.Animator.{ai}.RangeSelector.{ri}.Offset"),
                                label: format!("{} · Offset", anim.name),
                                prop: &sel.offset,
                                indent: 36.0,
                            },
                        });
                    }
                }
            }
        }

        // 6. Material Options (3D layers)
        if layer.is_3d {
            let (gk, open) = group_open("material", false);
            rows.push(TreeRow::Group { group_key: gk, label: "Material Options".into(), open });
            if open {
                let m = &layer.material;
                for (k, p) in [
                    ("Casts Shadows", &m.casts_shadows),
                    ("Light Transmission", &m.light_transmission),
                    ("Accepts Shadows", &m.accepts_shadows),
                    ("Accepts Lights", &m.accepts_lights),
                    ("Ambient", &m.ambient),
                    ("Diffuse", &m.diffuse),
                    ("Specular Intensity", &m.specular_intensity),
                    ("Specular Shininess", &m.specular_shininess),
                    ("Metal", &m.metal),
                ] {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: format!("Material.{k}"), label: k.into(), prop: p, indent: 32.0 },
                    });
                }
            }
        }

        // 7. Camera / Light Options
        if let Some(ref cam) = layer.camera {
            let (gk, open) = group_open("camera", true);
            rows.push(TreeRow::Group { group_key: gk, label: "Camera Options".into(), open });
            if open {
                for (k, p) in [
                    ("Point of Interest", &cam.point_of_interest),
                    ("Zoom", &cam.zoom),
                    ("Depth of Field", &cam.depth_of_field),
                    ("Focus Distance", &cam.focus_distance),
                    ("Aperture", &cam.aperture),
                    ("Blur Level", &cam.blur_level),
                ] {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: format!("Camera.{k}"), label: k.into(), prop: p, indent: 32.0 },
                    });
                }
            }
        }
        if let Some(ref lgt) = layer.light {
            let (gk, open) = group_open("light", true);
            rows.push(TreeRow::Group { group_key: gk, label: "Light Options".into(), open });
            if open {
                for (k, p) in [
                    ("Point of Interest", &lgt.point_of_interest),
                    ("Color", &lgt.color),
                    ("Intensity", &lgt.intensity),
                    ("Cone Angle", &lgt.cone_angle),
                    ("Cone Feather", &lgt.cone_feather),
                    ("Casts Shadows", &lgt.casts_shadows),
                    ("Shadow Darkness", &lgt.shadow_darkness),
                    ("Shadow Diffusion", &lgt.shadow_diffusion),
                ] {
                    rows.push(TreeRow::Prop {
                        layer_uid: layer.uid,
                        data: PropRowData { path: format!("Light.{k}"), label: k.into(), prop: p, indent: 32.0 },
                    });
                }
            }
        }

        // 8. Audio Levels
        if layer.audio_enabled {
            let (gk, open) = group_open("audio", false);
            rows.push(TreeRow::Group { group_key: gk, label: "Audio".into(), open });
            if open {
                rows.push(TreeRow::Prop {
                    layer_uid: layer.uid,
                    data: PropRowData { path: "Audio.Audio Levels".into(), label: "Audio Levels".into(), prop: &layer.audio_levels, indent: 32.0 },
                });
            }
        }
    }

    rows
}

/// Top Timeline Header Bar: Comp Tabs, Scrubbable Timecode, Search, Reveal badge,
/// Graph Editor toggle, Master switches, Column toggles, and Zoom (`pps`) slider.
fn header_bar(ui: &Ui<'_>, comp: Option<&Comp>, w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let tl = &st.timeline;

    // Comp tabs
    let mut comp_tabs = row().gap(2.0).items_center();
    for c in st.session.project.comps().take(4) {
        let cid = c.id;
        let active = st.session.project.active_comp_id == Some(cid);
        let tw = (measure::med(&c.name) + 18.0).clamp(54.0, 128.0);
        comp_tabs = comp_tabs.child(
            row()
                .key(format!("timeline.compTab.{cid}"))
                .role("tab")
                .w(tw)
                .h(22.0)
                .px(7.0)
                .gap(4.0)
                .radius(4.0)
                .items_center()
                .fill(if active { t.raised } else { Color::TRANSPARENT })
                .hover(if active { t.raised } else { t.hover })
                .border(if active { 1.0 } else { 0.0 }, if active { t.line_strong } else { Color::TRANSPARENT })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.session.project.active_comp_id = Some(cid);
                    st.session.selected_layers.clear();
                    if let Some(first) = st.active_comp().and_then(|c| c.layers.first()).map(|l| l.uid) {
                        st.session.selected_layers = vec![first];
                    }
                    st.mark_dirty();
                })
                .child(icon(&icons::COMP, 11.0).color(if active { t.accent_text } else { t.text3 }))
                .child(
                    text(measure::fit(&c.name, tw - 26.0, 11.0, if active { 600.0 } else { 450.0 }))
                        .font(if active { TY_SMALL_MED } else { TY_SMALL })
                        .color(if active { t.text } else { t.text2 }),
                ),
        );
    }

    // Scrubbable & clickable Timecode readout
    let tc_str = st.timecode_string();
    let cur_t = st.session.current_time;
    let fps = comp.map_or(rattlefx_engine::model::FrameRate::FPS_30, |c| c.frame_rate);
    let tc_el = if ui.is_typing("timeline.timecode") {
        row().w(86.0).child(ui.input("timeline.timecode.edit", &st.controls.typing_edit.0, "00:00:00:00", 86.0, |st| {
            &mut st.controls.typing_edit.0
        }))
    } else {
        row()
            .key("timeline.timecode")
            .role("spinbutton")
            .h(22.0)
            .px(7.0)
            .radius(4.0)
            .center()
            .fill(t.control)
            .hover(t.control_hover)
            .cursor(Cursor::Pointer)
            .help("Drag to scrub CTI, click to enter timecode or seconds")
            .hit()
            .on_drag(move |st: &mut AppState, d: &mut Drag, _| match d.phase {
                Phase::Down => st.drag = crate::state::DragState::ScrubCti { start_time: cur_t },
                Phase::Move => {
                    if let crate::state::DragState::ScrubCti { start_time } = st.drag {
                        let dt = d.dx as f64 / st.timeline.pps.max(20.0) as f64;
                        st.set_time(start_time + dt);
                    }
                }
                Phase::Up => {
                    let moved = d.dx.abs() >= 3.0;
                    st.drag = crate::state::DragState::None;
                    if !moved && !d.cancelled() {
                        let current_tc = st.timecode_string();
                        st.begin_typing("timeline.timecode", &current_tc, move |st, typed| {
                            if let Ok(parsed_tc) = Timecode::parse(typed, fps) {
                                st.set_time(parsed_tc.to_seconds(fps));
                            } else if let Some(secs) = number::parse(typed) {
                                st.set_time(secs as f64);
                            }
                        });
                    }
                }
            })
            .child(text(tc_str).font(TY_CODE).color(t.accent_text))
    };

    // Search filter + optional Reveal filter badge
    let search_w = if w > 1100.0 { 130.0 } else { 92.0 };
    let mut mid = row()
        .gap(5.0)
        .items_center()
        .child(ui.input("timeline.search", &tl.search_query.0, "Filter layers…", search_w, |st| {
            &mut st.timeline.search_query.0
        }));

    if let Some(rev) = tl.revealed_filter {
        mid = mid.child(
            row()
                .key("timeline.revealBadge")
                .h(20.0)
                .px(6.0)
                .gap(4.0)
                .radius(4.0)
                .items_center()
                .fill(t.selection)
                .border(1.0, alpha(t.accent, 0.45))
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(|st: &mut AppState| {
                    st.timeline.revealed_filter = None;
                    st.timeline.revealed_extra.clear();
                })
                .child(text(rev.label().to_string()).font(TY_SMALL_MED).color(t.accent_text))
                .child(icon(&icons::CLOSE, 10.0).color(t.accent_text)),
        );
    }

    // Master Switches + Graph Editor toggle + Column toggles + Zoom slider
    let hide_shy = comp.is_some_and(|c| c.hide_shy_layers);
    let mb_on = comp.is_some_and(|c| c.motion_blur_enabled);
    let d3d_on = comp.is_some_and(|c| c.draft_3d);

    let col_pill = |key: &'static str, label: &'static str, on: bool, toggle: fn(&mut AppState)| -> El {
        row()
            .key(key)
            .role("button")
            .h(20.0)
            .px(5.0)
            .radius(3.0)
            .center()
            .fill(if on { t.selection } else { t.control })
            .hover(if on { t.selection } else { t.control_hover })
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(toggle)
            .child(text(label.to_string()).font(TY_SMALL_MED).color(if on { t.accent_text } else { t.text3 }))
    };

    // Compact draggable zoom slider (`pps` in 20..=300)
    let zoom_w = 64.0_f32;
    let zoom_frac = ((tl.pps - 20.0) / 280.0).clamp(0.0, 1.0);
    let zoom_slider = el()
        .key("timeline.zoomSlider")
        .role("slider")
        .size(zoom_w, 18.0)
        .cursor(Cursor::Pointer)
        .help("Timeline Zoom (Pixels per Second)")
        .hit()
        .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let f = (d.x / zoom_w).clamp(0.0, 1.0);
                st.timeline.pps = 20.0 + f * 280.0;
            }
        })
        .child(el().absolute(0.0, 7.5).size(zoom_w, 3.0).radius(1.5).fill(t.track))
        .child(el().absolute(0.0, 7.5).size(zoom_w * zoom_frac, 3.0).radius(1.5).fill(t.accent))
        .child(el().absolute((zoom_w * zoom_frac - 4.5).clamp(0.0, zoom_w - 9.0), 4.5).size(9.0, 9.0).radius(4.5).fill(t.knob));

    let right_ctrls = row()
        .gap(3.0)
        .items_center()
        .child(
            ui.icon_btn_sm(
                "timeline.graphEditor",
                &icons::GRAPH_EDITOR,
                "Toggle Graph Editor (Shift+F3)",
                Look::on(tl.graph_editor),
            )
            .on_press(|st: &mut AppState| {
                st.timeline.graph_editor = !st.timeline.graph_editor;
            }),
        )
        .child(ui.vr())
        .child(
            ui.icon_btn_sm("timeline.hideShy", &icons::SHY, "Hide Shy Layers", Look::on(hide_shy))
                .on_press(|st: &mut AppState| st.run_command("comp.toggleHideShy", json!({}))),
        )
        .child(
            ui.icon_btn_sm("timeline.motionBlur", &icons::MOTION_BLUR, "Enable Motion Blur", Look::on(mb_on))
                .on_press(|st: &mut AppState| st.run_command("comp.toggleMotionBlur", json!({}))),
        )
        .child(
            ui.icon_btn_sm("timeline.draft3d", &icons::CUBE_3D, "Draft 3D", Look::on(d3d_on))
                .on_press(|st: &mut AppState| st.run_command("comp.toggleDraft3d", json!({}))),
        )
        .child(ui.vr())
        .child(col_pill("timeline.col.switches", "Sw", tl.show_switches, |st| st.timeline.show_switches = !st.timeline.show_switches))
        .child(col_pill("timeline.col.modes", "Md", tl.show_modes, |st| st.timeline.show_modes = !st.timeline.show_modes))
        .child(col_pill("timeline.col.parent", "Pr", tl.show_parent, |st| st.timeline.show_parent = !st.timeline.show_parent))
        .child(col_pill("timeline.col.inout", "In/Out", tl.show_in_out, |st| st.timeline.show_in_out = !st.timeline.show_in_out))
        .child(ui.vr())
        .child(
            ui.icon_btn_sm("timeline.zoomOut", &icons::MINUS, "Zoom Out Timeline", Look::Idle).on_press(|st: &mut AppState| {
                st.timeline.pps = (st.timeline.pps * 0.8).clamp(20.0, 300.0);
            }),
        )
        .child(zoom_slider)
        .child(
            ui.icon_btn_sm("timeline.zoomIn", &icons::PLUS, "Zoom In Timeline", Look::Idle).on_press(|st: &mut AppState| {
                st.timeline.pps = (st.timeline.pps * 1.25).clamp(20.0, 300.0);
            }),
        );

    row()
        .key("timeline.headerBar")
        .w(w)
        .h(HEADER_BAR_H)
        .px(6.0)
        .gap(8.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(row().gap(6.0).items_center().child(comp_tabs).child(tc_el).child(mid))
        .child(right_ctrls)
}

/// Column header for the Left layer stack.
fn left_column_header(ui: &Ui<'_>, left_w: f32) -> El {
    let t = ui.t;
    let tl = &ui.s.timeline;
    let switches_w = if tl.show_switches { 132.0 } else { 0.0 };
    let modes_w = if tl.show_modes { 112.0 } else { 0.0 };
    let parent_w = if tl.show_parent { 78.0 } else { 0.0 };
    let inout_w = if tl.show_in_out { 70.0 } else { 0.0 };
    let av_w = 72.0; // Eye + Audio + Solo + Lock
    let idx_w = 34.0; // Label + #
    let name_w = (left_w - av_w - idx_w - switches_w - modes_w - parent_w - inout_w - 8.0).max(70.0);

    let mut hdr = row()
        .w(left_w)
        .h(RULER_ROW_H)
        .px(4.0)
        .items_center()
        .fill(t.chrome)
        .border_sides([0.0, 1.0, 1.0, 0.0], t.line_strong)
        .child(
            row()
                .w(av_w)
                .gap(3.0)
                .center()
                .child(icon(&icons::EYE, 11.0).color(t.text3))
                .child(icon(&icons::SPEAKER, 11.0).color(t.text3))
                .child(icon(&icons::SOLO, 11.0).color(t.text3))
                .child(icon(&icons::LOCK, 11.0).color(t.text3)),
        )
        .child(row().w(idx_w).center().child(text("#").font(TY_SMALL_MED).color(t.text3)))
        .child(row().w(name_w).items_center().child(text("Layer Name").font(TY_SMALL_MED).color(t.text3)));

    if tl.show_switches {
        hdr = hdr.child(
            row()
                .w(switches_w)
                .gap(2.0)
                .center()
                .child(icon(&icons::SHY, 10.0).color(t.text3))
                .child(icon(&icons::COLLAPSE, 10.0).color(t.text3))
                .child(icon(&icons::QUALITY_BEST, 10.0).color(t.text3))
                .child(icon(&icons::FX, 10.0).color(t.text3))
                .child(icon(&icons::FRAME_BLEND, 10.0).color(t.text3))
                .child(icon(&icons::MOTION_BLUR, 10.0).color(t.text3))
                .child(icon(&icons::ADJUSTMENT, 10.0).color(t.text3))
                .child(icon(&icons::CUBE_3D, 10.0).color(t.text3)),
        );
    }
    if tl.show_modes {
        hdr = hdr.child(
            row()
                .w(modes_w)
                .gap(4.0)
                .items_center()
                .child(text("Mode").font(TY_SMALL_MED).color(t.text3))
                .child(ui.spacer())
                .child(text("TrkMat").font(TY_SMALL_MED).color(t.text3)),
        );
    }
    if tl.show_parent {
        hdr = hdr.child(row().w(parent_w).px(4.0).items_center().child(text("Parent").font(TY_SMALL_MED).color(t.text3)));
    }
    if tl.show_in_out {
        hdr = hdr.child(row().w(inout_w).px(2.0).items_center().child(text("In / Out").font(TY_SMALL_MED).color(t.text3)));
    }
    hdr
}

/// Interactive Time Ruler with ticks, Work Area bracket bar + draggable handles, Comp Markers, and CTI cap.
fn time_ruler(ui: &Ui<'_>, comp: &Comp, right_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let pps = st.timeline.pps.max(20.0);
    let scroll_start = (st.timeline.scroll_x / pps).max(0.0) as f64;
    let dur = comp.duration.max(0.5);
    let wa_start = comp.work_area_start;
    let wa_end = (comp.work_area_start + comp.work_area_duration).min(dur);

    let to_x = |tm: f64| -> f32 { ((tm - scroll_start) * pps as f64) as f32 };

    let major_step = if pps >= 180.0 {
        0.5
    } else if pps >= 70.0 {
        1.0
    } else if pps >= 35.0 {
        2.0
    } else {
        5.0
    };
    let sub_divs = 4;
    let t_end = scroll_start + (right_w / pps) as f64;

    let mut shape = Shape::new();
    let first_major = (scroll_start / major_step).floor() * major_step;
    let mut tm = first_major;
    let mut labels: Vec<(f32, String)> = Vec::new();
    while tm <= t_end + major_step {
        let x = to_x(tm);
        if x >= -20.0 && x <= right_w + 20.0 {
            shape = shape.line([x, 12.0], [x, RULER_ROW_H], 1.0, LineCap::Butt, t.line_strong);
            if tm >= -1e-6 {
                let lbl = if major_step < 1.0 { format!("{tm:.1}s") } else { format!("{tm:.0}s") };
                labels.push((x + 3.0, lbl));
            }
        }
        for s in 1..sub_divs {
            let st_m = tm + major_step * (s as f64 / sub_divs as f64);
            let sx = to_x(st_m);
            if sx >= 0.0 && sx <= right_w {
                shape = shape.line([sx, 18.0], [sx, RULER_ROW_H], 1.0, LineCap::Butt, alpha(t.line_strong, 0.55));
            }
        }
        tm += major_step;
    }

    // Work Area bar along top of ruler
    let wa_x0 = to_x(wa_start).clamp(0.0, right_w);
    let wa_x1 = to_x(wa_end).clamp(wa_x0, right_w);
    if wa_x1 > wa_x0 + 1.0 {
        shape = shape.rect([wa_x0, 0.0, wa_x1 - wa_x0, 5.0], alpha(t.accent, 0.72));
    }

    // CTI head marker on ruler
    let cti_x = to_x(st.session.current_time);
    if cti_x >= -6.0 && cti_x <= right_w + 6.0 {
        shape = shape
            .rect([cti_x - 4.5, 0.0, 9.0, 9.0], CTI_RED)
            .line([cti_x, 9.0], [cti_x, RULER_ROW_H], 1.5, LineCap::Butt, CTI_RED);
    }

    let mut ruler = el()
        .key("timeline.ruler")
        .w(right_w)
        .h(RULER_ROW_H)
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line_strong)
        .clip_rounded(0.0)
        .cursor(Cursor::Pointer)
        .hit()
        .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let pps_now = st.timeline.pps.max(20.0) as f64;
                let s_start = (st.timeline.scroll_x as f64 / pps_now).max(0.0);
                let target_t = s_start + (d.x.clamp(0.0, right_w) as f64 / pps_now);
                st.set_time(target_t);
            }
        })
        .on_wheel(|st: &mut AppState, ev: WheelEvent, _| {
            if ev.dy.abs() > 0.0 {
                let factor = if ev.dy > 0.0 { 1.1 } else { 0.9 };
                st.timeline.pps = (st.timeline.pps * factor).clamp(20.0, 300.0);
                return true;
            }
            false
        })
        .child(canvas(shape));

    for (lx, lbl) in labels {
        let tx = if lx < 10.0 { 10.0 } else { lx };
        if tx < right_w - 22.0 {
            ruler = ruler.child(el().absolute(tx, 10.0).inert().child(text(lbl).font(TY_CODE_SM).color(t.text2)));
        }
    }

    // Draggable Work Area Start & End bracket handles
    if wa_x0 >= 0.0 && wa_x0 <= right_w - 6.0 {
        ruler = ruler.child(
            el().key("timeline.workArea.start")
                .absolute(wa_x0, 0.0)
                .size(7.0, 8.0)
                .fill(t.accent_text)
                .cursor(Cursor::Pointer)
                .help("Drag Work Area Start")
                .hit()
                .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                    if matches!(d.phase, Phase::Move) {
                        let dt = d.dx as f64 / st.timeline.pps.max(20.0) as f64;
                        if let Some(c) = st.active_comp_mut() {
                            let end = c.work_area_start + c.work_area_duration;
                            let next_start = (wa_start + dt).clamp(0.0, (end - 0.1).max(0.0));
                            c.work_area_start = next_start;
                            c.work_area_duration = (end - next_start).max(0.1);
                        }
                    }
                }),
        );
    }
    if wa_x1 >= 6.0 && wa_x1 <= right_w {
        ruler = ruler.child(
            el().key("timeline.workArea.end")
                .absolute((wa_x1 - 7.0).max(0.0), 0.0)
                .size(7.0, 8.0)
                .fill(t.accent_text)
                .cursor(Cursor::Pointer)
                .help("Drag Work Area End")
                .hit()
                .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                    if matches!(d.phase, Phase::Move) {
                        let dt = d.dx as f64 / st.timeline.pps.max(20.0) as f64;
                        if let Some(c) = st.active_comp_mut() {
                            let next_end = (wa_end + dt).clamp(c.work_area_start + 0.1, c.duration);
                            c.work_area_duration = (next_end - c.work_area_start).max(0.1);
                        }
                    }
                }),
        );
    }

    // Comp Markers on ruler
    for (mi, marker) in comp.markers.iter().enumerate() {
        let mx = to_x(marker.time);
        if mx >= 0.0 && mx <= right_w - 8.0 {
            let m_time = marker.time;
            let col_m = if marker.label > 0 { label_color(marker.label) } else { t.ok };
            ruler = ruler.child(
                row()
                    .key(format!("timeline.compMarker.{mi}"))
                    .absolute(mx - 4.0, 2.0)
                    .size(10.0, 10.0)
                    .radius(2.0)
                    .center()
                    .fill(col_m)
                    .cursor(Cursor::Pointer)
                    .help(if marker.comment.is_empty() { format!("Marker {}", mi + 1) } else { marker.comment.clone() })
                    .hit()
                    .on_press(move |st: &mut AppState| st.set_time(m_time))
                    .child(text(format!("{}", mi + 1)).font(TextStyle::new(8.0, 700.0)).color(t.on_accent)),
            );
        }
    }

    ruler
}

/// Renders one Layer's left cell (A/V/Solo/Lock, Label, #, Name/Inline-Rename, 8 Switches, Modes, Parent, In/Out).
fn layer_left_cell(ui: &Ui<'_>, comp: &Comp, index: usize, layer: &Layer, left_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let tl = &st.timeline;
    let l_uid = layer.uid;
    let selected = st.session.selected_layers.contains(&l_uid);
    let is_open = tl.open_layers.contains(&l_uid);
    let renaming = tl.rename_layer == Some(l_uid);

    let switches_w = if tl.show_switches { 132.0 } else { 0.0 };
    let modes_w = if tl.show_modes { 112.0 } else { 0.0 };
    let parent_w = if tl.show_parent { 78.0 } else { 0.0 };
    let inout_w = if tl.show_in_out { 70.0 } else { 0.0 };
    let av_w = 72.0;
    let idx_w = 34.0;
    let name_w = (left_w - av_w - idx_w - switches_w - modes_w - parent_w - inout_w - 8.0).max(70.0);

    let bg = if selected {
        t.selection
    } else if index % 2 == 1 {
        alpha(t.chrome, 0.30)
    } else {
        t.panel
    };

    let mini_toggle = |key: String, ic: &'static Icon, help: &'static str, on: bool, active_col: Color, click: Box<dyn Fn(&mut AppState)>| -> El {
        row()
            .key(key)
            .role("button")
            .size(16.0, 16.0)
            .radius(3.0)
            .center()
            .fill(if on { alpha(active_col, 0.16) } else { Color::TRANSPARENT })
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .help(help)
            .hit()
            .on_press(move |st: &mut AppState| click(st))
            .child(icon(ic, 11.0).color(if on { active_col } else { alpha(t.text3, 0.45) }))
    };

    // A / V / Solo / Lock
    let av_cell = row()
        .w(av_w)
        .gap(2.0)
        .center()
        .child(mini_toggle(
            format!("timeline.layer.{l_uid}.video"),
            if layer.enabled { &icons::EYE } else { &icons::EYE_OFF },
            "Toggle Video Visibility",
            layer.enabled,
            t.text,
            Box::new(move |st| {
                if let Some(c) = st.active_comp_mut()
                    && let Some(l) = c.layer_by_id_mut(l_uid)
                {
                    l.enabled = !l.enabled;
                }
                st.mark_dirty();
            }),
        ))
        .child(mini_toggle(
            format!("timeline.layer.{l_uid}.audio"),
            if layer.audio_enabled { &icons::SPEAKER } else { &icons::SPEAKER_OFF },
            "Toggle Audio",
            layer.audio_enabled,
            t.text,
            Box::new(move |st| {
                if let Some(c) = st.active_comp_mut()
                    && let Some(l) = c.layer_by_id_mut(l_uid)
                {
                    l.audio_enabled = !l.audio_enabled;
                }
                st.mark_dirty();
            }),
        ))
        .child(mini_toggle(
            format!("timeline.layer.{l_uid}.solo"),
            &icons::SOLO,
            "Toggle Solo",
            layer.solo,
            t.warn,
            Box::new(move |st| {
                if let Some(c) = st.active_comp_mut()
                    && let Some(l) = c.layer_by_id_mut(l_uid)
                {
                    l.solo = !l.solo;
                }
                st.mark_dirty();
            }),
        ))
        .child(mini_toggle(
            format!("timeline.layer.{l_uid}.lock"),
            &icons::LOCK,
            "Toggle Lock",
            layer.locked,
            t.danger,
            Box::new(move |st| {
                if let Some(c) = st.active_comp_mut()
                    && let Some(l) = c.layer_by_id_mut(l_uid)
                {
                    l.locked = !l.locked;
                }
            }),
        ));

    // Label color swatch (click cycles 1..=16) + 1-based layer index
    let idx_cell = row()
        .w(idx_w)
        .gap(4.0)
        .center()
        .child(
            row()
                .key(format!("timeline.layer.{l_uid}.label"))
                .size(11.0, 11.0)
                .center()
                .cursor(Cursor::Pointer)
                .help("Cycle Layer Label Color")
                .hit()
                .on_press(move |st: &mut AppState| {
                    if let Some(c) = st.active_comp_mut()
                        && let Some(l) = c.layer_by_id_mut(l_uid)
                    {
                        l.label = (l.label % 16) + 1;
                    }
                })
                .child(ui.label_dot(layer.label, 9.0)),
        )
        .child(text(format!("{}", index + 1)).font(TY_CODE_SM).color(t.text3));

    // Twirl chevron + layer kind icon + name / inline rename
    let twirl_btn = row()
        .key(format!("timeline.layer.{l_uid}.twirl"))
        .role("button")
        .size(16.0, 18.0)
        .radius(3.0)
        .center()
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .help("Expand/Collapse Layer Properties")
        .hit()
        .on_press(move |st: &mut AppState| {
            if !st.timeline.open_layers.remove(&l_uid) {
                st.timeline.open_layers.insert(l_uid);
            }
        })
        .child(icon(if is_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(t.text2));

    let name_content = if renaming {
        let edit_w = (name_w - 40.0).max(46.0);
        row()
            .gap(3.0)
            .items_center()
            .child(ui.input(&format!("timeline.layer.{l_uid}.renameInput"), &tl.rename_edit.0, "Layer name", edit_w, |st| {
                &mut st.timeline.rename_edit.0
            }))
            .child(
                ui.icon_btn_sm(format!("timeline.layer.{l_uid}.renameOk"), &icons::CHECK, "Commit Name", Look::On)
                    .on_press(move |st: &mut AppState| {
                        let next = st.timeline.rename_edit.0.text.trim().to_string();
                        if !next.is_empty()
                            && let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.name = next;
                        }
                        st.timeline.rename_layer = None;
                    }),
            )
    } else {
        let layer_name = layer.name.clone();
        row()
            .key(format!("timeline.layer.{l_uid}.select"))
            .w((name_w - 20.0).max(44.0))
            .h(LAYER_ROW_H - 2.0)
            .gap(4.0)
            .items_center()
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(move |st: &mut AppState| {
                let dbl = st.controls.is_double(&format!("timeline.layer.{l_uid}.select"));
                st.session.selected_layers = vec![l_uid];
                if dbl {
                    st.timeline.rename_layer = Some(l_uid);
                    st.timeline.rename_edit = TextEditBox(rune::TextEdit::new(layer_name.clone()));
                }
            })
            .child(icon(layer_kind_icon(layer.kind), 12.0).color(if selected { t.accent_text } else { t.text2 }))
            .child(
                text(measure::fit(&layer.name, (name_w - 40.0).max(28.0), 12.0, if selected { 600.0 } else { 450.0 }))
                    .font(if selected { TY_SEMI } else { TY })
                    .color(if selected { t.text } else { t.text2 }),
            )
    };

    let name_cell = row().w(name_w).gap(2.0).items_center().child(twirl_btn).child(name_content);

    let mut out = row()
        .key(format!("timeline.layer.{l_uid}"))
        .w(left_w)
        .h(LAYER_ROW_H)
        .px(4.0)
        .items_center()
        .fill(bg)
        .hover(if selected { t.selection } else { t.hover })
        .border_sides([0.0, 1.0, 1.0, 0.0], t.line)
        .child(av_cell)
        .child(idx_cell)
        .child(name_cell);

    // 8 AE Layer Switches
    if tl.show_switches {
        out = out.child(
            row()
                .w(switches_w)
                .gap(0.5)
                .center()
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.shy"),
                    &icons::SHY,
                    "Shy Layer",
                    layer.shy,
                    t.accent_text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.shy = !l.shy;
                        }
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.collapse"),
                    &icons::COLLAPSE,
                    "Collapse Transformations / Continuously Rasterize",
                    layer.collapse_transform,
                    t.accent_text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.collapse_transform = !l.collapse_transform;
                        }
                        st.mark_dirty();
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.quality"),
                    if layer.quality_best { &icons::QUALITY_BEST } else { &icons::QUALITY_DRAFT },
                    "Quality Best / Draft",
                    layer.quality_best,
                    t.text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.quality_best = !l.quality_best;
                        }
                        st.mark_dirty();
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.fx"),
                    &icons::FX,
                    "Effects Switch",
                    layer.effects_active && !layer.effects.is_empty(),
                    t.accent_text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.effects_active = !l.effects_active;
                        }
                        st.mark_dirty();
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.fb"),
                    &icons::FRAME_BLEND,
                    "Frame Blending",
                    layer.frame_blending,
                    t.accent_text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.frame_blending = !l.frame_blending;
                        }
                        st.mark_dirty();
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.mb"),
                    &icons::MOTION_BLUR,
                    "Motion Blur",
                    layer.motion_blur,
                    t.accent_text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.motion_blur = !l.motion_blur;
                        }
                        st.mark_dirty();
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.adj"),
                    &icons::ADJUSTMENT,
                    "Adjustment Layer",
                    layer.adjustment_layer,
                    t.warn,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.adjustment_layer = !l.adjustment_layer;
                        }
                        st.mark_dirty();
                    }),
                ))
                .child(mini_toggle(
                    format!("timeline.layer.{l_uid}.3d"),
                    &icons::CUBE_3D,
                    "3D Layer",
                    layer.is_3d,
                    t.accent_text,
                    Box::new(move |st| {
                        if let Some(c) = st.active_comp_mut()
                            && let Some(l) = c.layer_by_id_mut(l_uid)
                        {
                            l.is_3d = !l.is_3d;
                        }
                        st.mark_dirty();
                    }),
                )),
        );
    }

    // Blend Mode + Track Matte selectors
    if tl.show_modes {
        let bm_name = layer.blend_mode.name();
        let tm_name = track_matte_short(layer.track_matte);
        out = out.child(
            row()
                .w(modes_w)
                .gap(3.0)
                .items_center()
                .child(
                    row()
                        .key(format!("timeline.layer.{l_uid}.blend"))
                        .role("button")
                        .w(64.0)
                        .h(18.0)
                        .px(4.0)
                        .radius(3.0)
                        .items_center()
                        .fill(t.control)
                        .hover(t.control_hover)
                        .cursor(Cursor::Pointer)
                        .help(format!("Blend Mode: {bm_name} (click to cycle)"))
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            if let Some(c) = st.active_comp_mut()
                                && let Some(l) = c.layer_by_id_mut(l_uid)
                            {
                                l.blend_mode = next_blend_mode(l.blend_mode);
                                let next_name = l.blend_mode.name();
                                st.notify(format!("Blend Mode: {next_name}"));
                            }
                            st.mark_dirty();
                        })
                        .child(text(measure::fit(bm_name, 56.0, 10.0, 450.0)).font(TY_SMALL).color(t.text2)),
                )
                .child(
                    row()
                        .key(format!("timeline.layer.{l_uid}.matte"))
                        .role("button")
                        .w(42.0)
                        .h(18.0)
                        .px(4.0)
                        .radius(3.0)
                        .center()
                        .fill(if layer.track_matte != TrackMatteType::None { t.selection } else { t.control })
                        .hover(t.control_hover)
                        .cursor(Cursor::Pointer)
                        .help("Cycle Track Matte Mode")
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            if let Some(c) = st.active_comp_mut()
                                && let Some(l) = c.layer_by_id_mut(l_uid)
                            {
                                l.track_matte = next_track_matte(l.track_matte);
                            }
                            st.mark_dirty();
                        })
                        .child(
                            text(tm_name.to_string())
                                .font(TY_SMALL)
                                .color(if layer.track_matte != TrackMatteType::None { t.accent_text } else { t.text3 }),
                        ),
                ),
        );
    }

    // Parent Link
    if tl.show_parent {
        let parent_label = layer
            .parent_id
            .and_then(|pid| comp.layers.iter().enumerate().find(|(_, l)| l.uid == pid))
            .map_or_else(|| "None".to_string(), |(i, l)| format!("{}. {}", i + 1, l.name));
        out = out.child(
            row()
                .key(format!("timeline.layer.{l_uid}.parent"))
                .role("button")
                .w(parent_w)
                .h(18.0)
                .px(4.0)
                .gap(3.0)
                .radius(3.0)
                .items_center()
                .fill(t.control)
                .hover(t.control_hover)
                .cursor(Cursor::Pointer)
                .help("Click to cycle Parent Layer link")
                .hit()
                .on_press(move |st: &mut AppState| {
                    if let Some(c) = st.active_comp_mut() {
                        let candidates: Vec<Option<u64>> = std::iter::once(None)
                            .chain(c.layers.iter().filter(|l| l.uid != l_uid).map(|l| Some(l.uid)))
                            .collect();
                        if let Some(l) = c.layer_by_id_mut(l_uid) {
                            let cur = candidates.iter().position(|p| *p == l.parent_id).unwrap_or(0);
                            l.parent_id = candidates[(cur + 1) % candidates.len()];
                        }
                    }
                    st.mark_dirty();
                })
                .child(icon(&icons::PICK_WHIP, 10.0).color(if layer.parent_id.is_some() { t.accent_text } else { t.text3 }))
                .child(
                    text(measure::fit(&parent_label, parent_w - 22.0, 10.0, 450.0))
                        .font(TY_SMALL)
                        .color(if layer.parent_id.is_some() { t.accent_text } else { t.text3 }),
                ),
        );
    }

    // In / Out column
    if tl.show_in_out {
        out = out.child(
            row()
                .w(inout_w)
                .px(2.0)
                .items_center()
                .child(text(format!("{:.1}-{:.1}s", layer.in_point, layer.out_point)).font(TY_CODE_SM).color(t.text3)),
        );
    }

    out
}

/// Renders one Layer's right cell: colored duration bar with In/Out trim handles, body slide drag, and Layer Markers.
fn layer_right_cell(ui: &Ui<'_>, comp: &Comp, layer: &Layer, right_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let l_uid = layer.uid;
    let selected = st.session.selected_layers.contains(&l_uid);
    let pps = st.timeline.pps.max(20.0);
    let scroll_start = (st.timeline.scroll_x / pps).max(0.0) as f64;
    let dur = comp.duration.max(0.5);

    let x0 = ((layer.in_point - scroll_start) * pps as f64) as f32;
    let x1 = ((layer.out_point - scroll_start) * pps as f64) as f32;
    let vis_x0 = x0.clamp(0.0, right_w);
    let vis_x1 = x1.clamp(vis_x0, right_w);
    let bar_w = (vis_x1 - vis_x0).max(0.0);

    let base_col = label_color(layer.label);
    let bar_fill = alpha(base_col, if selected { 0.86 } else if layer.enabled { 0.58 } else { 0.25 });
    let bar_border = if selected { t.knob } else { alpha(base_col, 0.9) };

    let mut track = el()
        .w(right_w)
        .h(LAYER_ROW_H)
        .fill(if selected { alpha(t.selection, 0.35) } else { t.stage })
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .clip_rounded(0.0);

    if bar_w >= 4.0 {
        let orig_in = layer.in_point;
        let orig_out = layer.out_point;
        let orig_start = layer.start_time;

        let mut bar = el()
            .key(format!("timeline.bar.{l_uid}"))
            .absolute(vis_x0, 4.0)
            .size(bar_w, LAYER_ROW_H - 8.0)
            .radius(3.0)
            .fill(bar_fill)
            .border(1.0, bar_border)
            .cursor(Cursor::Grab)
            .hit()
            .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                if d.phase == Phase::Down {
                    st.session.selected_layers = vec![l_uid];
                } else if d.phase == Phase::Move {
                    let dt = d.dx as f64 / st.timeline.pps.max(20.0) as f64;
                    if let Some(c) = st.active_comp_mut()
                        && let Some(l) = c.layer_by_id_mut(l_uid)
                        && !l.locked
                    {
                        let span = (orig_out - orig_in).max(0.05);
                        let next_in = (orig_in + dt).clamp(0.0, (dur - span).max(0.0));
                        l.in_point = next_in;
                        l.out_point = (next_in + span).min(dur);
                        l.start_time = orig_start + (next_in - orig_in);
                    }
                    st.mark_dirty();
                }
            });

        if bar_w > 34.0 {
            bar = bar.child(
                row()
                    .absolute(8.0, 2.0)
                    .inert()
                    .child(text(measure::fit(&layer.name, bar_w - 16.0, 10.0, 500.0)).font(TY_SMALL_MED).color(t.text)),
            );
        }

        // Left In-point trim handle
        if bar_w >= 14.0 {
            bar = bar.child(
                el().key(format!("timeline.bar.{l_uid}.in"))
                    .absolute(0.0, 0.0)
                    .size(6.0, LAYER_ROW_H - 8.0)
                    .fill(alpha(t.knob, 0.45))
                    .cursor(Cursor::Pointer)
                    .help("Drag Layer In Point")
                    .hit()
                    .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                        if d.phase == Phase::Move {
                            let dt = d.dx as f64 / st.timeline.pps.max(20.0) as f64;
                            if let Some(c) = st.active_comp_mut()
                                && let Some(l) = c.layer_by_id_mut(l_uid)
                                && !l.locked
                            {
                                l.in_point = (orig_in + dt).clamp(0.0, (orig_out - 0.05).max(0.0));
                            }
                            st.mark_dirty();
                        }
                    }),
            );
            // Right Out-point trim handle
            bar = bar.child(
                el().key(format!("timeline.bar.{l_uid}.out"))
                    .absolute(bar_w - 6.0, 0.0)
                    .size(6.0, LAYER_ROW_H - 8.0)
                    .fill(alpha(t.knob, 0.45))
                    .cursor(Cursor::Pointer)
                    .help("Drag Layer Out Point")
                    .hit()
                    .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                        if d.phase == Phase::Move {
                            let dt = d.dx as f64 / st.timeline.pps.max(20.0) as f64;
                            if let Some(c) = st.active_comp_mut()
                                && let Some(l) = c.layer_by_id_mut(l_uid)
                                && !l.locked
                            {
                                l.out_point = (orig_out + dt).clamp(orig_in + 0.05, dur);
                            }
                            st.mark_dirty();
                        }
                    }),
            );
        }

        track = track.child(bar);
    }

    // Layer Markers along top of bar
    for (mi, marker) in layer.markers.iter().enumerate() {
        let mx = ((marker.time - scroll_start) * pps as f64) as f32;
        if mx >= 0.0 && mx <= right_w - 6.0 {
            let m_t = marker.time;
            track = track.child(
                el().key(format!("timeline.layerMarker.{l_uid}.{mi}"))
                    .absolute(mx - 3.0, 2.0)
                    .size(7.0, 7.0)
                    .radius(1.5)
                    .fill(KEYFRAME_GOLD)
                    .border(1.0, t.stage)
                    .cursor(Cursor::Pointer)
                    .help(if marker.comment.is_empty() { "Layer Marker".into() } else { marker.comment.clone() })
                    .hit()
                    .on_press(move |st: &mut AppState| st.set_time(m_t)),
            );
        }
    }

    track
}

/// Renders one Property Row's left cell: prev/add/next keyframe navigator, stopwatch, name,
/// inline expression badge (`=`), and scrubbable value controls!
fn prop_left_cell(ui: &Ui<'_>, layer_uid: u64, data: &PropRowData<'_>, left_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let time = st.session.current_time;
    let prop = data.prop;
    let puid = prop.uid;
    let val = prop.eval_at(time);
    let animated = prop.is_animated();
    let at_key = prop.keyframes.iter().any(|k| (k.time - time).abs() < 0.016);
    let has_prev = prop.keyframes.iter().any(|k| k.time < time - 1e-4);
    let has_next = prop.keyframes.iter().any(|k| k.time > time + 1e-4);

    let prev_t = prop.keyframes.iter().rev().find(|k| k.time < time - 1e-4).map(|k| k.time);
    let next_t = prop.keyframes.iter().find(|k| k.time > time + 1e-4).map(|k| k.time);

    let nav_kf = row()
        .w(44.0)
        .gap(1.0)
        .center()
        .child(
            row()
                .key(format!("timeline.prop.{puid}.prevKf"))
                .size(13.0, 16.0)
                .center()
                .cursor(if has_prev { Cursor::Pointer } else { Cursor::Default })
                .hit()
                .on_press(move |st: &mut AppState| {
                    if let Some(pt) = prev_t {
                        st.set_time(pt);
                    }
                })
                .child(icon(&icons::CHEVRON_LEFT, 10.0).color(if has_prev { t.text2 } else { alpha(t.text3, 0.3) })),
        )
        .child({
            let path_kf = data.path.clone();
            ui.keyframe_diamond(format!("timeline.prop.{puid}.kf"), at_key, false, move |st| {
                mutate_prop(st, layer_uid, &path_kf, |p, cur_t| {
                    if p.remove_keyframe_at_time(cur_t, 0.016).is_none() {
                        let v = p.eval_at(cur_t);
                        p.add_keyframe(cur_t, v);
                    }
                });
            })
        })
        .child(
            row()
                .key(format!("timeline.prop.{puid}.nextKf"))
                .size(13.0, 16.0)
                .center()
                .cursor(if has_next { Cursor::Pointer } else { Cursor::Default })
                .hit()
                .on_press(move |st: &mut AppState| {
                    if let Some(nt) = next_t {
                        st.set_time(nt);
                    }
                })
                .child(icon(&icons::CHEVRON_RIGHT, 10.0).color(if has_next { t.text2 } else { alpha(t.text3, 0.3) })),
        );

    let path_sw = data.path.clone();
    let sw = ui.stopwatch_btn(format!("timeline.prop.{puid}.stopwatch"), animated, move |st| {
        mutate_prop(st, layer_uid, &path_sw, |p, cur_t| {
            if p.is_animated() {
                let cur = p.eval_at(cur_t);
                p.keyframes.clear();
                p.value = cur;
            } else {
                let cur = p.value.clone();
                p.add_keyframe(cur_t, cur);
            }
        });
    });

    // Inline Expression indicator (`=`)
    let expr_badge = if prop.expression.is_some() {
        let path_ex = data.path.clone();
        let ex_on = prop.expression_enabled;
        row()
            .key(format!("timeline.prop.{puid}.expr"))
            .size(16.0, 16.0)
            .radius(3.0)
            .center()
            .fill(if ex_on { alpha(t.danger, 0.22) } else { t.control })
            .cursor(Cursor::Pointer)
            .help("Expression Active — click to toggle / edit in Console")
            .hit()
            .on_press(move |st: &mut AppState| {
                mutate_prop(st, layer_uid, &path_ex, |p, _| {
                    p.expression_enabled = !p.expression_enabled;
                });
                st.focus_panel(PanelId::Console);
            })
            .child(text("=").font(TY_CODE_SM).color(if ex_on { t.danger } else { t.text3 }))
    } else {
        el().size(0.0, 0.0)
    };

    // Compact scrubbable value control
    let ctrl_w = (left_w * 0.38).clamp(84.0, 176.0);
    let path_v = data.path.clone();
    let val_ctrl = match &val {
        PropValue::Scalar(v) => {
            let (lo, hi, unit, dec) = if data.label.contains("Opacity") || data.label.contains("Start") || data.label.contains("End") {
                (0.0, 100.0, "%", 1)
            } else if data.label.contains("Rotation") || data.label.contains("Angle") {
                (-3600.0, 3600.0, "°", 1)
            } else {
                (-10000.0, 10000.0, "", 1)
            };
            ui.num_field(
                &format!("timeline.prop.{puid}.val"),
                "",
                Num::new(*v as f32, lo, hi, unit).step(1.0, dec),
                ctrl_w.min(92.0),
                move |st, nv, _| set_prop_value(st, layer_uid, &path_v, PropValue::Scalar(nv as f64)),
            )
        }
        PropValue::Vec2(v2) => {
            let half = ((ctrl_w - 4.0) * 0.5).floor().max(40.0);
            let (vx, vy) = (v2[0], v2[1]);
            let p1 = path_v.clone();
            let p2 = path_v;
            row()
                .gap(3.0)
                .child(ui.num_field(
                    &format!("timeline.prop.{puid}.x"),
                    "",
                    Num::new(vx as f32, -8000.0, 8000.0, "").step(1.0, 1),
                    half,
                    move |st, nx, _| set_prop_value(st, layer_uid, &p1, PropValue::Vec2([nx as f64, vy])),
                ))
                .child(ui.num_field(
                    &format!("timeline.prop.{puid}.y"),
                    "",
                    Num::new(vy as f32, -8000.0, 8000.0, "").step(1.0, 1),
                    half,
                    move |st, ny, _| set_prop_value(st, layer_uid, &p2, PropValue::Vec2([vx, ny as f64])),
                ))
        }
        PropValue::Vec3(v3) => {
            let is_scale = data.label == "Scale";
            let unit = if is_scale { "%" } else { "" };
            let half = ((ctrl_w - 4.0) * 0.5).floor().max(42.0);
            let (vx, vy, vz) = (v3[0], v3[1], v3[2]);
            let p1 = path_v.clone();
            let p2 = path_v;
            row()
                .gap(3.0)
                .child(ui.num_field(
                    &format!("timeline.prop.{puid}.x"),
                    "",
                    Num::new(vx as f32, -8000.0, 8000.0, unit).step(1.0, 1),
                    half,
                    move |st, nx, _| set_prop_value(st, layer_uid, &p1, PropValue::Vec3([nx as f64, vy, vz])),
                ))
                .child(ui.num_field(
                    &format!("timeline.prop.{puid}.y"),
                    "",
                    Num::new(vy as f32, -8000.0, 8000.0, unit).step(1.0, 1),
                    half,
                    move |st, ny, _| set_prop_value(st, layer_uid, &p2, PropValue::Vec3([vx, ny as f64, vz])),
                ))
        }
        PropValue::Color(c) => {
            let c_now = *c;
            ui.color_swatch(format!("timeline.prop.{puid}.col"), from_srgb_f64(c_now), 36.0, 16.0)
                .hit()
                .on_press(move |st: &mut AppState| {
                    let next = [c_now[1], c_now[2], (c_now[0] + 0.35) % 1.0, c_now[3]];
                    set_prop_value(st, layer_uid, &path_v, PropValue::Color(next));
                })
        }
        PropValue::Bool(b) => {
            let b_now = *b;
            row()
                .key(format!("timeline.prop.{puid}.bool"))
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| set_prop_value(st, layer_uid, &path_v, PropValue::Bool(!b_now)))
                .child(ui.switch(b_now))
        }
        PropValue::Enum(i) => {
            let i_now = *i;
            row()
                .key(format!("timeline.prop.{puid}.enum"))
                .h(18.0)
                .px(6.0)
                .radius(3.0)
                .center()
                .fill(t.control)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| set_prop_value(st, layer_uid, &path_v, PropValue::Enum((i_now + 1) % 3)))
                .child(text(format!("Mode {i_now}")).font(TY_SMALL).color(t.accent_text))
        }
        PropValue::Text(s) => ui.badge(&measure::fit(s, ctrl_w - 8.0, 10.0, 450.0), t.text2, t.control),
        PropValue::Path(p) => ui.badge(&format!("{} pts", p.vertices.len()), t.text2, t.control),
        _ => el().size(0.0, 0.0),
    };

    let name_budget = (left_w - 44.0 - data.indent - ctrl_w - 42.0).max(40.0);
    row()
        .w(left_w)
        .h(PROP_ROW_H)
        .px(4.0)
        .gap(4.0)
        .items_center()
        .justify_between()
        .fill(alpha(t.panel, 0.88))
        .border_sides([0.0, 1.0, 1.0, 0.0], alpha(t.line, 0.7))
        .child(
            row()
                .gap(3.0)
                .items_center()
                .child(nav_kf)
                .child(el().w((data.indent - 16.0).max(0.0)).h(1.0))
                .child(sw)
                .child(expr_badge)
                .child(
                    text(measure::fit(&data.label, name_budget, 11.0, 450.0))
                        .font(TY_SMALL)
                        .color(if prop.expression.is_some() && prop.expression_enabled {
                            t.danger
                        } else if animated {
                            t.text
                        } else {
                            t.text2
                        }),
                ),
        )
        .child(val_ctrl)
}

/// Renders one Property Row's right track cell with crisp Keyframe glyphs positioned at
/// exact `x = (kf.time - scroll_start) * pps` (Diamonds / Hourglasses / Squares / Circles).
fn prop_right_cell(ui: &Ui<'_>, prop: &Property, right_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let pps = st.timeline.pps.max(20.0);
    let scroll_start = (st.timeline.scroll_x / pps).max(0.0) as f64;
    let puid = prop.uid;

    let mut track = el()
        .w(right_w)
        .h(PROP_ROW_H)
        .fill(alpha(t.stage, 0.92))
        .border_sides([0.0, 0.0, 1.0, 0.0], alpha(t.line, 0.55))
        .clip_rounded(0.0)
        .child(el().absolute(0.0, (PROP_ROW_H * 0.5).floor()).size(right_w, 1.0).fill(alpha(t.line, 0.35)).inert());

    for kf in &prop.keyframes {
        let kx = ((kf.time - scroll_start) * pps as f64) as f32;
        if kx < -10.0 || kx > right_w + 10.0 {
            continue;
        }
        let kf_id = kf.id;
        let kf_time = kf.time;
        let is_sel = st.timeline.selected_keyframes.contains(&(puid, kf_id));
        let col_kf = if is_sel { t.accent_text } else { KEYFRAME_GOLD };

        let glyph = if kf.roving {
            // Roving keyframe -> crisp circle
            el().size(7.0, 7.0).radius(3.5).fill(col_kf).border(1.0, t.stage)
        } else if kf.out_interp == KeyInterp::Hold {
            // Hold keyframe -> crisp square
            el().size(7.0, 7.0).radius(1.0).fill(col_kf).border(1.0, t.stage)
        } else if matches!(kf.in_interp, KeyInterp::Bezier | KeyInterp::AutoBezier | KeyInterp::ContinuousBezier)
            || matches!(kf.out_interp, KeyInterp::Bezier | KeyInterp::AutoBezier | KeyInterp::ContinuousBezier)
        {
            // Easy Ease / Bezier -> crisp hourglass polygon
            let hg = Shape::new().stroke_with(
                vec![[1.5, 1.5], [9.5, 1.5], [6.5, 5.5], [9.5, 9.5], [1.5, 9.5], [4.5, 5.5]],
                true,
                1.6,
                LineCap::Round,
                col_kf,
            );
            el().size(11.0, 11.0).child(canvas(hg))
        } else {
            // Linear -> crisp diamond
            icon(&icons::DIAMOND_FILLED, 10.0).color(col_kf)
        };

        track = track.child(
            row()
                .key(format!("timeline.kf.{puid}.{kf_id}"))
                .role("button")
                .absolute((kx - 7.0).round(), ((PROP_ROW_H - 14.0) * 0.5).round())
                .size(14.0, 14.0)
                .center()
                .cursor(Cursor::Pointer)
                .help(format!("Keyframe @ {:.2}s ({:?})", kf_time, kf.out_interp))
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.timeline.selected_keyframes.clear();
                    st.timeline.selected_keyframes.insert((puid, kf_id));
                    st.set_time(kf_time);
                })
                .child(glyph),
        );
    }

    track
}

/// Renders the Timeline + inline Graph Editor studio panel.
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let comp = st.active_comp();

    let hdr = header_bar(ui, comp, w);
    let body_h = (h - HEADER_BAR_H).max(60.0);

    let Some(comp) = comp else {
        return col()
            .key("panel.Timeline")
            .w(w)
            .h(h)
            .fill(t.panel)
            .child(hdr)
            .child(ui.empty("No Active Composition", "Create or open a composition from the Project panel.", None));
    };

    let left_w = (w * 0.44).clamp(320.0, 560.0).min((w - 180.0).max(200.0)).round();
    let right_w = (w - left_w).max(160.0);
    let rows_h = (body_h - RULER_ROW_H).max(36.0);

    let top_cols = row().w(w).h(RULER_ROW_H).child(left_column_header(ui, left_w)).child(time_ruler(ui, comp, right_w));
    let tree_rows = build_rows(st, comp);

    let pps = st.timeline.pps.max(20.0);
    let scroll_start = (st.timeline.scroll_x / pps).max(0.0) as f64;
    let cti_x = ((st.session.current_time - scroll_start) * pps as f64) as f32;

    let body = if st.timeline.graph_editor {
        // Inline Graph Editor mode: scrollable property tree on Left, full Graph Editor on Right!
        let mut left_list = col().w(left_w);
        for item in &tree_rows {
            match item {
                TreeRow::Layer { index, layer } => {
                    left_list = left_list.child(layer_left_cell(ui, comp, *index, layer, left_w));
                }
                TreeRow::Group { group_key, label, open, .. } => {
                    let gk = group_key.clone();
                    left_list = left_list.child(
                        row()
                            .key(group_key.clone())
                            .w(left_w)
                            .h(GROUP_ROW_H)
                            .px(16.0)
                            .gap(4.0)
                            .items_center()
                            .fill(alpha(t.chrome, 0.5))
                            .border_sides([0.0, 1.0, 1.0, 0.0], alpha(t.line, 0.7))
                            .cursor(Cursor::Pointer)
                            .hit()
                            .on_press(move |st: &mut AppState| {
                                if !st.timeline.open_groups.remove(&gk) {
                                    st.timeline.open_groups.insert(gk.clone());
                                }
                            })
                            .child(icon(if *open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 10.0).color(t.text3))
                            .child(text(label.clone()).font(TY_SMALL_MED).color(t.text2)),
                    );
                }
                TreeRow::Prop { layer_uid, data } => {
                    left_list = left_list.child(prop_left_cell(ui, *layer_uid, data, left_w));
                }
            }
        }
        row()
            .w(w)
            .h(rows_h)
            .child(col().key("timeline.leftTree").w(left_w).h(rows_h).scroll(scroll()).child(left_list))
            .child(graph_editor::view(ui, right_w, rows_h))
    } else {
        // Synchronized split layer/keyframe rows so left & right scroll 100% in lockstep
        let mut synced = col().w(w);
        for item in &tree_rows {
            match item {
                TreeRow::Layer { index, layer } => {
                    synced = synced.child(
                        row()
                            .w(w)
                            .h(LAYER_ROW_H)
                            .child(layer_left_cell(ui, comp, *index, layer, left_w))
                            .child(layer_right_cell(ui, comp, layer, right_w)),
                    );
                }
                TreeRow::Group { group_key, label, open, .. } => {
                    let gk = group_key.clone();
                    let left_g = row()
                        .key(group_key.clone())
                        .w(left_w)
                        .h(GROUP_ROW_H)
                        .px(16.0)
                        .gap(4.0)
                        .items_center()
                        .fill(alpha(t.chrome, 0.5))
                        .border_sides([0.0, 1.0, 1.0, 0.0], alpha(t.line, 0.7))
                        .cursor(Cursor::Pointer)
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            if !st.timeline.open_groups.remove(&gk) {
                                st.timeline.open_groups.insert(gk.clone());
                            }
                        })
                        .child(icon(if *open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 10.0).color(t.text3))
                        .child(text(label.clone()).font(TY_SMALL_MED).color(t.text2));
                    let right_g = el()
                        .w(right_w)
                        .h(GROUP_ROW_H)
                        .fill(alpha(t.stage, 0.85))
                        .border_sides([0.0, 0.0, 1.0, 0.0], alpha(t.line, 0.45));
                    synced = synced.child(row().w(w).h(GROUP_ROW_H).child(left_g).child(right_g));
                }
                TreeRow::Prop { layer_uid, data } => {
                    synced = synced.child(
                        row()
                            .w(w)
                            .h(PROP_ROW_H)
                            .child(prop_left_cell(ui, *layer_uid, data, left_w))
                            .child(prop_right_cell(ui, data.prop, right_w)),
                    );
                }
            }
        }

        let mut split_container = el()
            .w(w)
            .h(rows_h)
            .clip_rounded(0.0)
            .child(col().key("timeline.rows").w(w).h(rows_h).scroll(scroll()).child(synced));

        // Full-height crisp vertical CTI playhead line across the right timeline track area
        if cti_x >= 0.0 && cti_x <= right_w {
            split_container = split_container.child(
                el().key("timeline.ctiLine")
                    .absolute((left_w + cti_x).round(), 0.0)
                    .size(1.5, rows_h)
                    .fill(CTI_RED)
                    .inert(),
            );
        }

        split_container
    };

    col()
        .key("panel.Timeline")
        .w(w)
        .h(h)
        .fill(t.panel)
        .child(hdr)
        .child(top_cols)
        .child(body)
}
