//! Effect Controls Panel: displays the selected (or locked) layer's stacked EffectInstances
//! with color label bars, fx bypass toggles, twirl collapse, Reset/Remove/Reorder controls,
//! typed parameter widgets via `widgets::params`, and inline Curve / Levels / Gradient editors.

#![forbid(unsafe_code)]

use rattlefx_engine::effects::find_effect;
use rune::{Cursor, El, col, el, icon, row, text};

use crate::state::{AppState, PanelId};
use crate::ui::icons;
use crate::ui::kit::{Button, Look, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;
use crate::widgets::{curve, gradient, levels, params};

const LOCK_PREFIX: &str = "ec.lock.";
const COLLAPSED_PREFIX: &str = "ec.collapsed.";

fn locked_layer_uid(st: &AppState) -> Option<u64> {
    for k in &st.timeline.open_groups {
        if let Some(rest) = k.strip_prefix(LOCK_PREFIX)
            && let Ok(uid) = rest.parse::<u64>()
        {
            return Some(uid);
        }
    }
    None
}

fn set_locked_layer(st: &mut AppState, uid: Option<u64>) {
    st.timeline.open_groups.retain(|k| !k.starts_with(LOCK_PREFIX));
    if let Some(u) = uid {
        st.timeline.open_groups.insert(format!("{LOCK_PREFIX}{u}"));
    }
}

fn reset_effect_defaults(st: &mut AppState, layer_uid: u64, effect_uid: u64) {
    let before = st.session.project.clone();
    let mut fx_name = String::new();
    if let Some(comp) = st.active_comp_mut()
        && let Some(layer) = comp.layer_by_id_mut(layer_uid)
        && let Some(fx) = layer.effects.iter_mut().find(|e| e.uid == effect_uid)
    {
        fx_name = fx.name.clone();
        if let Some(spec) = find_effect(&fx.effect_id) {
            for p in &mut fx.params {
                if let Some(ps) = spec.params.iter().find(|s| s.id == p.match_name || s.name == p.name) {
                    p.keyframes.clear();
                    p.value = ps.default.clone();
                }
            }
        }
    }
    if !fx_name.is_empty() {
        st.session.history.push_snapshot(format!("Reset {fx_name}"), before);
        st.mark_dirty();
        st.notify(format!("Reset {fx_name}"));
    }
}

fn reset_all_effects(st: &mut AppState, layer_uid: u64) {
    let before = st.session.project.clone();
    let mut count = 0usize;
    if let Some(comp) = st.active_comp_mut()
        && let Some(layer) = comp.layer_by_id_mut(layer_uid)
    {
        for fx in &mut layer.effects {
            if let Some(spec) = find_effect(&fx.effect_id) {
                for p in &mut fx.params {
                    if let Some(ps) = spec.params.iter().find(|s| s.id == p.match_name || s.name == p.name) {
                        p.keyframes.clear();
                        p.value = ps.default.clone();
                    }
                }
                count += 1;
            }
        }
    }
    if count > 0 {
        st.session.history.push_snapshot("Reset All Effects", before);
        st.mark_dirty();
        st.notify(format!("Reset {count} effect(s) to defaults"));
    }
}

/// Renders the Effect Controls panel.
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let locked_uid = locked_layer_uid(st);
    let target_layer = locked_uid
        .and_then(|uid| st.active_comp()?.layer_by_id(uid))
        .or_else(|| st.selected_layer());
    let is_locked = locked_uid.is_some();

    let (layer_header_label, layer_label_idx, layer_uid_opt, effect_count) = match target_layer {
        Some(l) => {
            let idx = st
                .active_comp()
                .and_then(|c| c.layers.iter().position(|x| x.uid == l.uid))
                .map_or(1, |i| i + 1);
            (format!("#{idx} {}", l.name), l.label, Some(l.uid), l.effects.len())
        }
        None => ("No Layer Selected".to_string(), 0, None, 0),
    };

    // Panel Header Bar with Lock-to-Layer, Add Effect, Reset All
    let title_budget = (w - 110.0).max(60.0);
    let header = row()
        .key("ec.header")
        .w(w)
        .h(size::HEADER_H)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.label_dot(layer_label_idx, 8.0))
                .child(text(measure::fit(&layer_header_label, title_budget, 12.0, 600.0)).font(TY_SEMI).color(t.text)),
        )
        .child(
            row()
                .gap(2.0)
                .items_center()
                .child(
                    ui.icon_btn_sm(
                        "panel.tab.EffectControls.lock",
                        &icons::LOCK,
                        if is_locked { "Unlock Effect Controls from Layer" } else { "Lock Effect Controls to Current Layer" },
                        Look::on(is_locked),
                    )
                    .on_press(move |st: &mut AppState| {
                        if locked_layer_uid(st).is_some() {
                            set_locked_layer(st, None);
                            st.notify("Effect Controls unlocked");
                        } else if let Some(uid) = layer_uid_opt {
                            set_locked_layer(st, Some(uid));
                            st.notify("Effect Controls locked to layer");
                        }
                    }),
                )
                .child(
                    ui.icon_btn_sm("ec.addEffect", &icons::PLUS, "Add Effect (Open Effects & Presets)", Look::Idle)
                        .on_press(|st: &mut AppState| st.focus_panel(PanelId::EffectsPresets)),
                )
                .child(
                    ui.icon_btn_sm(
                        "ec.resetAll",
                        &icons::RESET,
                        "Reset All Effects on Layer",
                        Look::enabled(layer_uid_opt.is_some() && effect_count > 0),
                    )
                    .on_press(move |st: &mut AppState| {
                        if let Some(uid) = layer_uid_opt {
                            reset_all_effects(st, uid);
                        }
                    }),
                ),
        );

    let card_w = (w - 16.0).max(160.0);
    let inner_w = (card_w - 18.0).max(140.0);
    let mut stack = col().w(w).padding(8.0).gap(8.0);

    match target_layer {
        None => {
            stack = stack.child(ui.empty(
                "No Layer Selected",
                "Select a layer in the Timeline or Composition viewer to inspect and edit its effect stack.",
                None,
            ));
        }
        Some(layer) if layer.effects.is_empty() => {
            stack = stack.child(ui.empty(
                "No Effects Applied",
                "Browse all 308 built-in HDR effects and 84 presets to add glow, blur, color grading, distortion, or particles.",
                Some(
                    ui.btn("ec.empty.browse", "Browse Effects & Presets", Button::Primary)
                        .on_press(|st: &mut AppState| st.focus_panel(PanelId::EffectsPresets)),
                ),
            ));
        }
        Some(layer) => {
            let l_uid = layer.uid;
            let total_fx = layer.effects.len();

            // Layer-level master fx bypass warning if layer.effects_active is false
            if !layer.effects_active {
                stack = stack.child(
                    row()
                        .w(card_w)
                        .h(24.0)
                        .px(8.0)
                        .radius(4.0)
                        .items_center()
                        .justify_between()
                        .fill(alpha(t.warn, 0.16))
                        .border(1.0, alpha(t.warn, 0.45))
                        .child(text("Layer FX switch is bypassed").font(TY_SMALL_MED).color(t.warn))
                        .child(
                            row()
                                .key("ec.enableLayerFx")
                                .role("button")
                                .px(6.0)
                                .h(18.0)
                                .radius(3.0)
                                .center()
                                .fill(t.control)
                                .cursor(Cursor::Pointer)
                                .hit()
                                .on_press(move |st: &mut AppState| {
                                    if let Some(comp) = st.active_comp_mut()
                                        && let Some(l) = comp.layer_by_id_mut(l_uid)
                                    {
                                        l.effects_active = true;
                                    }
                                    st.mark_dirty();
                                })
                                .child(text("Enable").font(TY_SMALL).color(t.text)),
                        ),
                );
            }

            for (fx_idx, fx) in layer.effects.iter().enumerate() {
                let fx_uid = fx.uid;
                let collapse_key = format!("{COLLAPSED_PREFIX}{fx_uid}");
                let expanded = !st.timeline.open_groups.contains(&collapse_key);
                let spec = find_effect(&fx.effect_id);
                let accent_bar = if fx.label > 0 { label_color(fx.label) } else { t.accent };

                let fx_name_budget = (card_w - 154.0).max(60.0);
                let ck_toggle = collapse_key.clone();

                let fx_header = row()
                    .w(card_w - 4.0)
                    .h(28.0)
                    .px(6.0)
                    .gap(4.0)
                    .items_center()
                    .justify_between()
                    .fill(t.chrome)
                    .child(
                        row()
                            .gap(4.0)
                            .items_center()
                            .child(
                                row()
                                    .key(format!("ec.effect.{fx_uid}.twirl"))
                                    .size(18.0, 18.0)
                                    .radius(3.0)
                                    .center()
                                    .hover(t.hover)
                                    .cursor(Cursor::Pointer)
                                    .hit()
                                    .on_press(move |st: &mut AppState| {
                                        if !st.timeline.open_groups.remove(&ck_toggle) {
                                            st.timeline.open_groups.insert(ck_toggle.clone());
                                        }
                                    })
                                    .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(t.text3)),
                            )
                            .child(
                                ui.icon_btn_sm(
                                    format!("ec.effect.{fx_uid}.enable"),
                                    &icons::FX,
                                    if fx.enabled { "Bypass Effect" } else { "Enable Effect" },
                                    Look::on(fx.enabled),
                                )
                                .on_press(move |st: &mut AppState| {
                                    let before = st.session.project.clone();
                                    if let Some(comp) = st.active_comp_mut()
                                        && let Some(l) = comp.layer_by_id_mut(l_uid)
                                        && let Some(e) = l.effects.iter_mut().find(|e| e.uid == fx_uid)
                                    {
                                        e.enabled = !e.enabled;
                                        let label = if e.enabled { "Enable Effect" } else { "Bypass Effect" };
                                        st.session.history.push_snapshot(label, before);
                                    }
                                    st.mark_dirty();
                                }),
                            )
                            .child(
                                text(measure::fit(&fx.name, fx_name_budget, 12.0, 600.0))
                                    .font(TY_SEMI)
                                    .color(if fx.enabled { t.text } else { t.text3 }),
                            ),
                    )
                    .child(
                        row()
                            .gap(2.0)
                            .items_center()
                            .child(
                                ui.icon_btn_sm(
                                    format!("ec.effect.{fx_uid}.up"),
                                    &icons::CHEVRON_LEFT,
                                    "Move Effect Up",
                                    Look::enabled(fx_idx > 0),
                                )
                                .on_press(move |st: &mut AppState| {
                                    if fx_idx > 0
                                        && let Some(comp) = st.active_comp_mut()
                                        && let Some(l) = comp.layer_by_id_mut(l_uid)
                                        && fx_idx < l.effects.len()
                                    {
                                        l.effects.swap(fx_idx - 1, fx_idx);
                                    }
                                    st.mark_dirty();
                                }),
                            )
                            .child(
                                ui.icon_btn_sm(format!("ec.effect.{fx_uid}.reset"), &icons::RESET, "Reset Effect Parameters", Look::Idle)
                                    .on_press(move |st: &mut AppState| reset_effect_defaults(st, l_uid, fx_uid)),
                            )
                            .child(
                                ui.icon_btn_sm(format!("ec.effect.{fx_uid}.remove"), &icons::TRASH, "Remove Effect", Look::Idle)
                                    .on_press(move |st: &mut AppState| {
                                        let before = st.session.project.clone();
                                        let mut removed_name = None;
                                        if let Some(comp) = st.active_comp_mut()
                                            && let Some(l) = comp.layer_by_id_mut(l_uid)
                                            && let Some(pos) = l.effects.iter().position(|e| e.uid == fx_uid)
                                        {
                                            removed_name = Some(l.effects.remove(pos).name);
                                        }
                                        if let Some(name) = removed_name {
                                            st.session.history.push_snapshot(format!("Remove {name}"), before);
                                            st.mark_dirty();
                                            st.notify(format!("Removed {name}"));
                                        }
                                    }),
                            ),
                    );

                // Effect ID + capability badge strip
                let id_strip = row()
                    .w(card_w - 4.0)
                    .h(20.0)
                    .px(8.0)
                    .items_center()
                    .justify_between()
                    .fill(alpha(t.panel, 0.55))
                    .border_sides([1.0, 0.0, 1.0, 0.0], t.line)
                    .child(text(measure::fit(&fx.effect_id, card_w - 86.0, 11.0, 450.0)).font(TY_CODE_SM).color(t.text3))
                    .child(
                        row()
                            .gap(4.0)
                            .items_center()
                            .child(if spec.is_some_and(|s| s.supports_gpu) {
                                ui.badge("GPU", t.ok, alpha(t.ok, 0.14))
                            } else {
                                el().size(0.0, 0.0)
                            })
                            .child(if spec.is_some_and(|s| s.supports_32bpc) {
                                ui.badge("32b", t.accent_text, t.selection)
                            } else {
                                el().size(0.0, 0.0)
                            }),
                    );

                let mut card_inner = col().w(card_w - 4.0).child(fx_header);

                if expanded {
                    card_inner = card_inner.child(id_strip);
                    let mut body = col().w(card_w - 4.0).padding(7.0).gap(5.0);

                    // Specialized inline visual editors for Curves, Levels, and Gradient Ramp
                    let fx_lower = fx.effect_id.to_ascii_lowercase();
                    let name_lower = fx.name.to_ascii_lowercase();
                    if fx_lower.contains("curves") || name_lower == "curves" {
                        body = body.child(curve::view(ui, inner_w, 148.0)).child(ui.hr());
                    } else if fx_lower.contains("levels") || name_lower.starts_with("levels") {
                        body = body.child(levels::view(ui, inner_w)).child(ui.hr());
                    } else if fx_lower.contains("ramp") || fx_lower.contains("gradient") || name_lower.contains("gradient") {
                        body = body.child(gradient::view(ui, inner_w)).child(ui.hr());
                    }

                    // Render every parameter via `widgets::params::view_effect_param`
                    for p in &fx.params {
                        let pspec = spec.and_then(|s| s.params.iter().find(|ps| ps.id == p.match_name || ps.name == p.name));
                        body = body.child(params::view_effect_param(ui, l_uid, fx_uid, p, pspec, inner_w));
                    }

                    if fx.params.is_empty() {
                        body = body.child(ui.hint("No editable parameters."));
                    }

                    card_inner = card_inner.child(body);
                }

                let _ = total_fx;
                let card = col()
                    .key(format!("ec.effect.{fx_uid}"))
                    .w(card_w)
                    .radius(6.0)
                    .clip_rounded(6.0)
                    .fill(t.raised)
                    .border(1.0, if fx.enabled { t.line_strong } else { t.line })
                    .child(el().w(card_w).h(3.0).fill(if fx.enabled { accent_bar } else { t.track }))
                    .child(card_inner);

                stack = stack.child(card);
            }
        }
    }

    let body_h = (h - size::HEADER_H).max(40.0);
    col()
        .key("panel.EffectControls")
        .w(w)
        .h(h)
        .fill(t.panel)
        .child(header)
        .child(col().key("ec.stack").w(w).h(body_h).scroll(scroll()).child(stack))
}
