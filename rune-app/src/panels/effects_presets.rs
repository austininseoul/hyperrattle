//! Effects & Presets Browser Panel: live search across all 308 built-in HDR effects
//! across all 21 EffectCraft categories PLUS all 84 built-in Animation Presets,
//! with GPU and 32-bpc capability badges and one-click application to the selected layer.

#![forbid(unsafe_code)]

use std::sync::OnceLock;

use rattlefx_engine::effects::{
    AnimationPreset, builtin_presets, effect_catalog, effect_categories, instantiate_effect,
};
use rune::{Cursor, El, col, el, icon, row, text};
use serde_json::json;

use crate::state::{AppState, PanelId};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;

const CAT_OPEN_PREFIX: &str = "ep.cat.";
const PRESETS_OPEN_KEY: &str = "ep.cat.__presets__";
const FILTER_ONLY_FX: &str = "ep.filter.fx";
const FILTER_ONLY_PRESETS: &str = "ep.filter.presets";

static PRESET_CACHE: OnceLock<Vec<AnimationPreset>> = OnceLock::new();

fn cached_presets() -> &'static [AnimationPreset] {
    PRESET_CACHE.get_or_init(builtin_presets)
}

fn ensure_target_layer(st: &mut AppState) -> Option<u64> {
    if let Some(&uid) = st.session.selected_layers.first()
        && st.active_comp().and_then(|c| c.layer_by_id(uid)).is_some()
    {
        return Some(uid);
    }
    let first = st.active_comp().and_then(|c| c.layers.first()).map(|l| l.uid)?;
    st.session.selected_layers = vec![first];
    Some(first)
}

fn apply_effect_to_selected(st: &mut AppState, effect_id: &str, display_name: &str) {
    let Some(layer_uid) = ensure_target_layer(st) else {
        st.notify("Add a layer first to apply effects");
        return;
    };

    // Prefer StudioSession command dispatch (for undo/logging parity), falling back cleanly to direct instantiation.
    let ok = st
        .session
        .dispatch("effect.add", json!({ "effectId": effect_id, "effect": effect_id, "layer": layer_uid }))
        .is_ok();
    if !ok {
        let before = st.session.project.clone();
        let fx_uid = st.session.project.alloc_uid();
        let mut next_prop = st.session.project.next_uid.max(fx_uid + 1);
        if let Some(inst) = instantiate_effect(fx_uid, &mut next_prop, effect_id) {
            st.session.project.next_uid = next_prop;
            if let Some(comp) = st.active_comp_mut()
                && let Some(layer) = comp.layer_by_id_mut(layer_uid)
            {
                layer.effects.push(inst);
                st.session.history.push_snapshot(format!("Apply {display_name}"), before);
            }
        }
    }
    st.mark_dirty();
    st.focus_panel(PanelId::EffectControls);
    st.notify(format!("Applied effect: {display_name}"));
}

fn apply_preset_to_selected(st: &mut AppState, preset_id: &str, display_name: &str) {
    let Some(layer_uid) = ensure_target_layer(st) else {
        st.notify("Add a layer first to apply presets");
        return;
    };

    let ok = st
        .session
        .dispatch("preset.apply", json!({ "preset": preset_id, "id": preset_id, "layer": layer_uid }))
        .is_ok();
    if !ok
        && let Some(preset) = cached_presets().iter().find(|p| p.id == preset_id)
    {
        let before = st.session.project.clone();
        let base_t = st.session.current_time;

        // 1. Add preset effects + parameter overrides
        let mut added = Vec::new();
        for (fx_id, overrides) in &preset.effects {
            let fx_uid = st.session.project.alloc_uid();
            let mut next_prop = st.session.project.next_uid.max(fx_uid + 1);
            if let Some(mut inst) = instantiate_effect(fx_uid, &mut next_prop, fx_id) {
                st.session.project.next_uid = next_prop;
                for (k, v) in overrides {
                    if let Some(p) = inst.param_by_name_mut(k) {
                        p.value = v.clone();
                    }
                }
                added.push(inst);
            }
        }
        if let Some(comp) = st.active_comp_mut()
            && let Some(layer) = comp.layer_by_id_mut(layer_uid)
        {
            layer.effects.extend(added);
            // 2. Apply preset expressions
            for (path, code) in &preset.expressions {
                if let Some(prop) = layer.property_by_path_mut(path) {
                    prop.expression = Some(code.clone());
                    prop.expression_enabled = true;
                }
            }
            // 3. Apply preset keyframes relative to CTI
            for (path, keys) in &preset.keyframes {
                if let Some(prop) = layer.property_by_path_mut(path) {
                    for (rel_t, val) in keys {
                        prop.add_keyframe(base_t + *rel_t, val.clone());
                    }
                }
            }
            st.session.history.push_snapshot(format!("Apply Preset: {display_name}"), before);
        }
    }
    st.mark_dirty();
    st.focus_panel(PanelId::EffectControls);
    st.notify(format!("Applied preset: {display_name}"));
}

fn filter_mode(st: &AppState) -> usize {
    if st.timeline.open_groups.contains(FILTER_ONLY_FX) {
        1
    } else if st.timeline.open_groups.contains(FILTER_ONLY_PRESETS) {
        2
    } else {
        0
    }
}

/// Renders the Effects & Presets panel covering all 308 built-in effects and 84 animation presets.
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let catalog = effect_catalog();
    let categories = effect_categories();
    let presets = cached_presets();

    let query = st.effects_search.0.text.trim().to_ascii_lowercase();
    let searching = !query.is_empty();
    let mode = filter_mode(st);
    let show_presets = mode != 1;
    let show_effects = mode != 2;

    // Filter presets
    let matching_presets: Vec<&AnimationPreset> = if show_presets {
        presets
            .iter()
            .filter(|p| {
                !searching
                    || p.name.to_ascii_lowercase().contains(&query)
                    || p.category.to_ascii_lowercase().contains(&query)
                    || p.description.to_ascii_lowercase().contains(&query)
                    || p.id.to_ascii_lowercase().contains(&query)
            })
            .collect()
    } else {
        Vec::new()
    };

    // Filter effects grouped by all 21 EffectCraft categories
    let mut grouped_effects: Vec<(&'static str, Vec<&rattlefx_engine::effects::EffectSpec>)> = Vec::with_capacity(categories.len());
    let mut total_fx_matches = 0usize;
    if show_effects {
        for &cat in &categories {
            let cat_lower = cat.to_ascii_lowercase();
            let items: Vec<_> = catalog
                .iter()
                .filter(|s| {
                    s.category == cat
                        && (!searching
                            || s.name.to_ascii_lowercase().contains(&query)
                            || s.id.to_ascii_lowercase().contains(&query)
                            || cat_lower.contains(&query))
                })
                .collect();
            if !items.is_empty() {
                total_fx_matches += items.len();
                grouped_effects.push((cat, items));
            }
        }
    }

    // Top search bar + filter mode strip
    let clear_w = if searching { 24.0 } else { 0.0 };
    let search_w = (w - 16.0 - clear_w - 4.0).max(80.0);
    let mut search_row = row()
        .w(w)
        .h(32.0)
        .px(8.0)
        .gap(4.0)
        .items_center()
        .fill(t.chrome)
        .child(ui.input("effects.search", &st.effects_search.0, "Search 308 effects & 84 presets…", search_w, |st| {
            &mut st.effects_search.0
        }));
    if searching {
        search_row = search_row.child(
            ui.icon_btn_sm("effects.search.clear", &icons::CLOSE, "Clear Search", Look::Idle).on_press(|st: &mut AppState| {
                st.effects_search.0.text.clear();
            }),
        );
    }

    let filter_bar = row()
        .w(w)
        .h(30.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ui.segmented("effects.filter", &["All", "Effects", "Presets"], mode, (w - 86.0).clamp(112.0, 196.0), |st, idx| {
            st.timeline.open_groups.remove(FILTER_ONLY_FX);
            st.timeline.open_groups.remove(FILTER_ONLY_PRESETS);
            if idx == 1 {
                st.timeline.open_groups.insert(FILTER_ONLY_FX.to_string());
            } else if idx == 2 {
                st.timeline.open_groups.insert(FILTER_ONLY_PRESETS.to_string());
            }
        }))
        .child(text(format!("{total_fx_matches} + {}", matching_presets.len())).font(TY_CODE_SM).color(t.text3));

    // Tree body
    let mut tree = col().w(w).py(4.0);

    // 1. Animation Presets Group (84 built-in presets)
    if show_presets && !matching_presets.is_empty() {
        let presets_open = searching || mode == 2 || st.timeline.open_groups.contains(PRESETS_OPEN_KEY);
        let hdr = row()
            .key("ep.cat.presets")
            .w(w)
            .h(24.0)
            .px(8.0)
            .gap(6.0)
            .items_center()
            .justify_between()
            .fill(alpha(t.accent, 0.08))
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(|st: &mut AppState| {
                if !st.timeline.open_groups.remove(PRESETS_OPEN_KEY) {
                    st.timeline.open_groups.insert(PRESETS_OPEN_KEY.to_string());
                }
            })
            .child(
                row()
                    .gap(5.0)
                    .items_center()
                    .child(icon(if presets_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(t.accent_text))
                    .child(icon(&icons::SPARKLES, 12.0).color(KEYFRAME_GOLD))
                    .child(text(format!("Animation Presets ({})", matching_presets.len())).font(TY_SEMI).color(t.text)),
            )
            .child(ui.badge("PRESET", KEYFRAME_GOLD, alpha(KEYFRAME_GOLD, 0.14)));
        tree = tree.child(hdr);

        if presets_open {
            for p in &matching_presets {
                let pid = p.id.clone();
                let pname = p.name.clone();
                let name_budget = (w - 110.0).max(70.0);
                tree = tree.child(
                    row()
                        .key(format!("ep.preset.{}", p.id))
                        .w(w)
                        .h(24.0)
                        .px(12.0)
                        .gap(6.0)
                        .items_center()
                        .justify_between()
                        .hover(t.selection)
                        .cursor(Cursor::Pointer)
                        .help(p.description.clone())
                        .hit()
                        .on_press(move |st: &mut AppState| apply_preset_to_selected(st, &pid, &pname))
                        .child(
                            row()
                                .gap(6.0)
                                .items_center()
                                .child(el().w(6.0).h(1.0))
                                .child(icon(&icons::SPARKLES, 11.0).color(KEYFRAME_GOLD))
                                .child(text(measure::fit(&p.name, name_budget, 12.0, 450.0)).font(TY).color(t.text)),
                        )
                        .child(text(measure::fit(&p.category, 74.0, 10.0, 450.0)).font(TY_SMALL).color(t.text3)),
                );
            }
        }
    }

    // 2. All 21 EffectCraft Effect Categories (308 effects)
    for (cat, specs) in &grouped_effects {
        let cat_key = format!("{CAT_OPEN_PREFIX}{cat}");
        let default_open = *cat == "Blur & Sharpen" || *cat == "Color Correction";
        let toggled = st.timeline.open_groups.contains(&cat_key);
        let is_open = searching || if default_open { !toggled } else { toggled };
        let ck_press = cat_key.clone();

        let cat_hdr = row()
            .key(format!("ep.cat.{cat}"))
            .w(w)
            .h(24.0)
            .px(8.0)
            .gap(6.0)
            .items_center()
            .justify_between()
            .fill(alpha(t.chrome, 0.45))
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(move |st: &mut AppState| {
                if !st.timeline.open_groups.remove(&ck_press) {
                    st.timeline.open_groups.insert(ck_press.clone());
                }
            })
            .child(
                row()
                    .gap(5.0)
                    .items_center()
                    .child(icon(if is_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(t.text3))
                    .child(text(format!("{cat} ({})", specs.len())).font(TY_MED).color(t.text)),
            );

        tree = tree.child(cat_hdr);

        if is_open {
            for spec in specs {
                let fx_id = spec.id.clone();
                let fx_name = spec.name.clone();
                let badges_w = if spec.supports_gpu && spec.supports_32bpc {
                    68.0
                } else if spec.supports_gpu || spec.supports_32bpc {
                    38.0
                } else {
                    0.0
                };
                let name_budget = (w - 42.0 - badges_w).max(60.0);

                let mut badges = row().gap(3.0).items_center();
                if spec.supports_gpu {
                    badges = badges.child(ui.badge("GPU", t.ok, alpha(t.ok, 0.14)));
                }
                if spec.supports_32bpc {
                    badges = badges.child(ui.badge("32", t.accent_text, t.selection));
                }

                tree = tree.child(
                    row()
                        .key(format!("ep.fx.{}", spec.id))
                        .w(w)
                        .h(23.0)
                        .px(12.0)
                        .gap(6.0)
                        .items_center()
                        .justify_between()
                        .hover(t.selection)
                        .cursor(Cursor::Pointer)
                        .help(format!("Apply {} ({})", spec.name, spec.id))
                        .hit()
                        .on_press(move |st: &mut AppState| apply_effect_to_selected(st, &fx_id, &fx_name))
                        .child(
                            row()
                                .gap(6.0)
                                .items_center()
                                .child(el().w(6.0).h(1.0))
                                .child(icon(if spec.is_audio { &icons::AUDIO } else { &icons::FX }, 11.0).color(t.text2))
                                .child(text(measure::fit(&spec.name, name_budget, 12.0, 450.0)).font(TY).color(t.text)),
                        )
                        .child(badges),
                );
            }
        }
    }

    if total_fx_matches == 0 && matching_presets.is_empty() {
        tree = tree.child(ui.empty(
            "No Matching Effects",
            "Try searching for Glow, Blur, Curves, Levels, Keylight, Particle, Wipe, or Preset.",
            None,
        ));
    }

    let body_h = (h - 62.0).max(40.0);
    col()
        .key("panel.EffectsPresets")
        .w(w)
        .h(h)
        .fill(t.panel)
        .child(search_row)
        .child(filter_bar)
        .child(col().key("effects.tree").w(w).h(body_h).scroll(scroll()).child(tree))
}
