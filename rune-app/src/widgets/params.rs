//! Generic Effect Parameter editor widget used by Effect Controls and Inspector panels.
//! Renders the stopwatch, keyframe diamond, and appropriate interactive widget for every
//! `EffectParamKind` (`Slider`, `Scalar`, `Angle`, `Point2D`, `Point3D`, `Color`, `Checkbox`,
//! `Popup`, `LayerRef`, `Curves`, `Text`).

use rattlefx_engine::effects::{EffectParamKind, EffectParamSpec};
use rattlefx_engine::model::{PropValue, Property};
use rune::{El, col, row, text};

use super::curve;
use crate::state::AppState;
use crate::ui::kit::Ui;
use crate::ui::measure;
use crate::ui::number::Num;
use crate::ui::tokens::*;

/// Updates an effect parameter value (creating/updating a keyframe if the parameter is animated).
pub fn set_effect_param_value(st: &mut AppState, layer_uid: u64, effect_uid: u64, param_uid: u64, val: PropValue) {
    let t = st.session.current_time;
    if let Some(comp) = st.active_comp_mut()
        && let Some(layer) = comp.layer_by_id_mut(layer_uid)
        && let Some(fx) = layer.effects.iter_mut().find(|e| e.uid == effect_uid)
        && let Some(prop) = fx.params.iter_mut().find(|p| p.uid == param_uid)
    {
        if prop.is_animated() {
            prop.add_keyframe(t, val);
        } else {
            prop.value = val;
        }
    }
    st.mark_dirty();
}

/// Toggles animation (stopwatch) on an effect parameter.
pub fn toggle_effect_param_stopwatch(st: &mut AppState, layer_uid: u64, effect_uid: u64, param_uid: u64) {
    let t = st.session.current_time;
    if let Some(comp) = st.active_comp_mut()
        && let Some(layer) = comp.layer_by_id_mut(layer_uid)
        && let Some(fx) = layer.effects.iter_mut().find(|e| e.uid == effect_uid)
        && let Some(prop) = fx.params.iter_mut().find(|p| p.uid == param_uid)
    {
        if prop.is_animated() {
            let cur = prop.eval_at(t);
            prop.keyframes.clear();
            prop.value = cur;
        } else {
            let cur = prop.value.clone();
            prop.add_keyframe(t, cur);
        }
    }
    st.mark_dirty();
}

/// Renders one effect parameter row with stopwatch, keyframe diamond, label, and typed control.
pub fn view_effect_param(
    ui: &Ui<'_>,
    layer_uid: u64,
    effect_uid: u64,
    prop: &Property,
    spec: Option<&EffectParamSpec>,
    w: f32,
) -> El {
    let t = ui.t;
    let time = ui.s.session.current_time;
    let puid = prop.uid;
    let val = prop.eval_at(time);
    let animated = prop.is_animated();
    let at_key = prop.keyframes.iter().any(|k| (k.time - time).abs() < 0.016);
    let base_key = format!("fx.{effect_uid}.param.{puid}");

    let kind = spec.map(|s| s.kind).unwrap_or_else(|| match &val {
        PropValue::Scalar(_) => EffectParamKind::Slider,
        PropValue::Vec2(_) => EffectParamKind::Point2D,
        PropValue::Vec3(_) => EffectParamKind::Point3D,
        PropValue::Color(_) => EffectParamKind::Color,
        PropValue::Bool(_) => EffectParamKind::Checkbox,
        PropValue::Enum(_) => EffectParamKind::Popup,
        PropValue::LayerRef(_) => EffectParamKind::LayerRef,
        PropValue::Text(_) => EffectParamKind::Text,
        _ => EffectParamKind::Scalar,
    });

    let left_ctrl = row()
        .gap(3.0)
        .items_center()
        .child(ui.stopwatch_btn(format!("{base_key}.sw"), animated, move |st| {
            toggle_effect_param_stopwatch(st, layer_uid, effect_uid, puid);
        }))
        .child(ui.keyframe_diamond(format!("{base_key}.kf"), at_key, false, move |st| {
            let cur_t = st.session.current_time;
            if let Some(comp) = st.active_comp_mut()
                && let Some(layer) = comp.layer_by_id_mut(layer_uid)
                && let Some(fx) = layer.effects.iter_mut().find(|e| e.uid == effect_uid)
                && let Some(p) = fx.params.iter_mut().find(|p| p.uid == puid)
            {
                if p.remove_keyframe_at_time(cur_t, 0.016).is_none() {
                    let v = p.eval_at(cur_t);
                    p.add_keyframe(cur_t, v);
                }
            }
            st.mark_dirty();
        }))
        .child(text(measure::fit(&prop.name, (w * 0.44).max(70.0), 11.0, 450.0)).font(TY_SMALL).color(t.text2));

    let ctrl_w = (w * 0.48).max(90.0);

    match kind {
        EffectParamKind::Curves => col().w(w).gap(4.0).child(left_ctrl).child(curve::view(ui, w, 148.0)),
        EffectParamKind::Slider | EffectParamKind::Scalar => {
            let cur = val.as_f64().unwrap_or(0.0) as f32;
            let lo = spec.and_then(|s| s.min).unwrap_or(-1000.0) as f32;
            let hi = spec.and_then(|s| s.max).unwrap_or(1000.0) as f32;
            let unit: &'static str = match spec.map(|s| s.unit.as_str()).unwrap_or("") {
                "%" => "%",
                "px" => "px",
                "deg" | "°" => "°",
                "dB" => "dB",
                "Hz" => "Hz",
                _ => "",
            };
            let decimals = if (hi - lo) <= 10.0 { 2 } else if (hi - lo) <= 100.0 { 1 } else { 0 };
            let step = if decimals == 2 { 0.05 } else if decimals == 1 { 0.5 } else { 1.0 };
            let num = Num::new(cur, lo, hi, unit).step(step, decimals);
            row()
                .w(w)
                .h(26.0)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(ui.num_field(&base_key, "", num, ctrl_w, move |st, v, _| {
                    set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Scalar(v as f64));
                }))
        }
        EffectParamKind::Angle => {
            let cur = val.as_f64().unwrap_or(0.0) as f32;
            row()
                .w(w)
                .h(28.0)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(ui.angle_dial(&base_key, cur, move |st, v, _| {
                    set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Scalar(v as f64));
                }))
        }
        EffectParamKind::Point2D => {
            let v2 = val.as_vec2().unwrap_or([0.0, 0.0]);
            let half = ((ctrl_w - 4.0) * 0.5).floor();
            let (vx, vy) = (v2[0], v2[1]);
            row()
                .w(w)
                .h(26.0)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(
                    row()
                        .gap(4.0)
                        .child(ui.num_field(
                            &format!("{base_key}.x"),
                            "X",
                            Num::new(vx as f32, -8000.0, 8000.0, ""),
                            half,
                            move |st, nx, _| {
                                set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Vec2([nx as f64, vy]));
                            },
                        ))
                        .child(ui.num_field(
                            &format!("{base_key}.y"),
                            "Y",
                            Num::new(vy as f32, -8000.0, 8000.0, ""),
                            half,
                            move |st, ny, _| {
                                set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Vec2([vx, ny as f64]));
                            },
                        )),
                )
        }
        EffectParamKind::Point3D => {
            let v3 = val.as_vec3().unwrap_or([0.0, 0.0, 0.0]);
            let third = ((ctrl_w - 6.0) / 3.0).floor().max(34.0);
            let (vx, vy, vz) = (v3[0], v3[1], v3[2]);
            row()
                .w(w)
                .h(26.0)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(
                    row()
                        .gap(3.0)
                        .child(ui.num_field(
                            &format!("{base_key}.x"),
                            "",
                            Num::new(vx as f32, -8000.0, 8000.0, ""),
                            third,
                            move |st, nx, _| {
                                set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Vec3([nx as f64, vy, vz]));
                            },
                        ))
                        .child(ui.num_field(
                            &format!("{base_key}.y"),
                            "",
                            Num::new(vy as f32, -8000.0, 8000.0, ""),
                            third,
                            move |st, ny, _| {
                                set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Vec3([vx, ny as f64, vz]));
                            },
                        ))
                        .child(ui.num_field(
                            &format!("{base_key}.z"),
                            "",
                            Num::new(vz as f32, -8000.0, 8000.0, ""),
                            third,
                            move |st, nz, _| {
                                set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Vec3([vx, vy, nz as f64]));
                            },
                        )),
                )
        }
        EffectParamKind::Color => {
            let c = val.as_color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
            let swatch = ui.color_swatch(format!("{base_key}.color"), from_srgb_f64(c), 44.0, 18.0).hit().on_press(
                move |st: &mut AppState| {
                    // Cycle vibrant studio accent colors on click for fast testing & tweaking.
                    let presets: [[f64; 4]; 6] = [
                        [0.29, 0.62, 1.0, 1.0],
                        [0.98, 0.42, 0.25, 1.0],
                        [0.96, 0.80, 0.22, 1.0],
                        [0.35, 0.88, 0.56, 1.0],
                        [0.86, 0.38, 0.96, 1.0],
                        [1.0, 1.0, 1.0, 1.0],
                    ];
                    let next = presets
                        .iter()
                        .position(|p| (p[0] - c[0]).abs() < 0.05 && (p[1] - c[1]).abs() < 0.05)
                        .map_or(0, |i| (i + 1) % presets.len());
                    set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Color(presets[next]));
                },
            );
            row().w(w).h(26.0).items_center().justify_between().child(left_ctrl).child(swatch)
        }
        EffectParamKind::Checkbox => {
            let on = val.as_bool().unwrap_or(false);
            row()
                .w(w)
                .h(26.0)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(row().hit().on_press(move |st: &mut AppState| {
                    set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Bool(!on));
                }).child(ui.switch(on)))
        }
        EffectParamKind::Popup => {
            let cur = val.as_i32().unwrap_or(0).max(0) as usize;
            let opts: Vec<String> = spec
                .map(|s| s.options.clone())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| vec!["Option 1".into(), "Option 2".into(), "Option 3".into()]);
            row()
                .w(w)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(ui.select_inline(&base_key, &opts, Some(cur.min(opts.len().saturating_sub(1))), ctrl_w, move |st, idx| {
                    set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::Enum(idx as i32));
                }))
        }
        EffectParamKind::LayerRef => {
            let mut opts = vec!["None".to_string()];
            let mut ids: Vec<Option<u64>> = vec![None];
            if let Some(comp) = ui.s.active_comp() {
                for (i, l) in comp.layers.iter().enumerate() {
                    opts.push(format!("{}. {}", i + 1, l.name));
                    ids.push(Some(l.uid));
                }
            }
            let cur_id = val.as_layer_ref();
            let cur_idx = ids.iter().position(|id| *id == cur_id).unwrap_or(0);
            row()
                .w(w)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(ui.select_inline(&base_key, &opts, Some(cur_idx), ctrl_w, move |st, idx| {
                    let chosen = ids.get(idx).copied().flatten();
                    set_effect_param_value(st, layer_uid, effect_uid, puid, PropValue::LayerRef(chosen));
                }))
        }
        EffectParamKind::Text => {
            let txt = val.as_str().unwrap_or("").to_string();
            row()
                .w(w)
                .h(26.0)
                .items_center()
                .justify_between()
                .child(left_ctrl)
                .child(ui.badge(&measure::fit(&txt, ctrl_w - 12.0, 11.0, 450.0), t.text, t.control))
        }
    }
}
