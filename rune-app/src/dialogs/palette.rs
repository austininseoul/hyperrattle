//! Quick Apply & Command Palette (`Ctrl+K`):
//! Instant unified fuzzy search across ALL 450+ engine commands, ALL 308 built-in HDR effects,
//! and ALL 84 built-in animation presets!

use std::cell::Cell;

use rattlefx_engine::effects::{builtin_presets, effect_catalog, instantiate_effect};
use rattlefx_engine::session::StudioSession;
use rune::{Cursor, El, Tx, col, row, text};
use serde_json::json;

use crate::hyperframes::HfCommand;
use crate::state::{AppState, DialogKind, PanelId};
use crate::ui::kit::{Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    All,
    Commands,
    Effects,
    Presets,
}

thread_local! {
    static PALETTE_SCOPE: Cell<Scope> = const { Cell::new(Scope::All) };
}

enum PaletteAction {
    Command(String),
    Effect(String, String),
    Preset(String, String),
    HyperFrames(HfCommand),
}

struct PaletteMatch {
    kind: &'static str,
    title: String,
    subtitle: String,
    badge: String,
    action: PaletteAction,
}

fn matches_query(haystack_a: &str, haystack_b: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let a = haystack_a.to_ascii_lowercase();
    let b = haystack_b.to_ascii_lowercase();
    query.split_whitespace().all(|tok| a.contains(tok) || b.contains(tok))
}

fn apply_effect_direct(st: &mut AppState, fx_id: &str, fx_name: &str) {
    if st.selected_layer().is_none() {
        st.notify("Select a layer first to apply an effect");
        return;
    }
    let before = st.session.project.clone();
    let fx_uid = st.session.project.alloc_uid();
    let mut prop_uid = st.session.project.next_uid.max(1);
    let Some(inst) = instantiate_effect(fx_uid, &mut prop_uid, fx_id) else {
        st.notify(format!("Effect '{fx_id}' not found"));
        return;
    };
    st.session.project.next_uid = prop_uid;
    if let Some(layer) = st.selected_layer_mut() {
        layer.effects.push(inst);
        st.session.history.push_snapshot(format!("Apply {fx_name}"), before);
        st.session.dirty = true;
        st.focus_panel(PanelId::EffectControls);
        st.mark_dirty();
        st.notify(format!("Applied effect: {fx_name}"));
    }
}

fn apply_preset_direct(st: &mut AppState, preset_id: &str, preset_name: &str) {
    if st.selected_layer().is_none() {
        st.notify("Select a layer first to apply an animation preset");
        return;
    }
    let presets = builtin_presets();
    let Some(preset) = presets.into_iter().find(|p| p.id == preset_id) else {
        st.notify(format!("Preset '{preset_id}' not found"));
        return;
    };
    let before = st.session.project.clone();
    let base_t = st.session.current_time;

    for (fx_id, overrides) in preset.effects {
        let fx_uid = st.session.project.alloc_uid();
        let mut prop_uid = st.session.project.next_uid.max(1);
        if let Some(mut inst) = instantiate_effect(fx_uid, &mut prop_uid, &fx_id) {
            st.session.project.next_uid = prop_uid;
            for (k, v) in overrides {
                if let Some(p) = inst.param_by_name_mut(&k) {
                    p.value = v;
                }
            }
            if let Some(layer) = st.selected_layer_mut() {
                layer.effects.push(inst);
            }
        }
    }
    if let Some(layer) = st.selected_layer_mut() {
        for (path, expr) in preset.expressions {
            if let Some(prop) = layer.property_by_path_mut(&path) {
                prop.expression = Some(expr);
                prop.expression_enabled = true;
            }
        }
        for (path, keys) in preset.keyframes {
            if let Some(prop) = layer.property_by_path_mut(&path) {
                for (dt, val) in keys {
                    prop.add_keyframe(base_t + dt, val);
                }
            }
        }
    }

    st.session.history.push_snapshot(format!("Apply Preset: {preset_name}"), before);
    st.session.dirty = true;
    st.focus_panel(PanelId::EffectControls);
    st.mark_dirty();
    st.notify(format!("Applied preset: {preset_name}"));
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let w = (DialogKind::CommandPalette.size()[0] - 28.0).max(320.0);
    let q = st.palette_search.0.text.trim().to_ascii_lowercase();
    let scope = PALETTE_SCOPE.with(Cell::get);
    let scope_idx = match scope {
        Scope::All => 0,
        Scope::Commands => 1,
        Scope::Effects => 2,
        Scope::Presets => 3,
    };

    let commands = StudioSession::command_catalog();
    let effects = effect_catalog();
    let presets = builtin_presets();

    let mut results: Vec<PaletteMatch> = Vec::with_capacity(48);

    // Listed first so the effect catalog cannot push them past the result cap.
    if matches!(scope, Scope::All | Scope::Commands) {
        for &command in HfCommand::ALL {
            if matches_query(command.label(), "file hyperframes html", &q) {
                results.push(PaletteMatch {
                    kind: "CMD",
                    title: command.label().to_string(),
                    subtitle: "File".to_string(),
                    badge: if command.shortcut().is_empty() { "Command" } else { command.shortcut() }.to_string(),
                    action: PaletteAction::HyperFrames(command),
                });
            }
        }
    }

    if matches!(scope, Scope::All | Scope::Effects) {
        for fx in effects {
            if results.len() >= 42 {
                break;
            }
            if matches_query(&fx.name, &fx.category, &q) || fx.id.to_ascii_lowercase().contains(&q) {
                results.push(PaletteMatch {
                    kind: "FX",
                    title: fx.name.clone(),
                    subtitle: fx.category.clone(),
                    badge: "Effect".to_string(),
                    action: PaletteAction::Effect(fx.id.clone(), fx.name.clone()),
                });
            }
        }
    }

    if matches!(scope, Scope::All | Scope::Presets) {
        for pr in &presets {
            if results.len() >= 42 {
                break;
            }
            if matches_query(&pr.name, &pr.category, &q) {
                results.push(PaletteMatch {
                    kind: "PR",
                    title: pr.name.clone(),
                    subtitle: pr.category.clone(),
                    badge: "Preset".to_string(),
                    action: PaletteAction::Preset(pr.id.clone(), pr.name.clone()),
                });
            }
        }
    }

    if matches!(scope, Scope::All | Scope::Commands) {
        for cmd in &commands {
            if results.len() >= 42 {
                break;
            }
            if matches_query(&cmd.label, &cmd.id, &q) || cmd.menu.to_ascii_lowercase().contains(&q) {
                results.push(PaletteMatch {
                    kind: "CMD",
                    title: cmd.label.clone(),
                    subtitle: format!("{} · {}", cmd.menu, cmd.id),
                    badge: if cmd.shortcut.is_empty() { "Command".to_string() } else { cmd.shortcut.clone() },
                    action: PaletteAction::Command(cmd.id.clone()),
                });
            }
        }
    }

    let mut list = col().w(w).gap(3.0);
    if results.is_empty() {
        list = list.child(ui.empty("No Matches", "Try searching for 'Gaussian', 'Glow', 'Wiggle', 'Render', or 'Solid'.", None));
    } else {
        for (i, item) in results.into_iter().enumerate() {
            let tag_col = match item.kind {
                "FX" => t.accent_text,
                "PR" => t.ok,
                _ => t.warn,
            };
            let action = item.action;
            list = list.child(
                row()
                    .key(format!("dlg.pal.item.{i}"))
                    .w(w)
                    .h(34.0)
                    .px(8.0)
                    .gap(8.0)
                    .radius(5.0)
                    .items_center()
                    .justify_between()
                    .fill(t.panel)
                    .hover(t.selection)
                    .cursor(Cursor::Pointer)
                    .hit()
                    .on_press(move |st: &mut AppState, tx: &mut Tx| {
                        st.close_dialog();
                        match &action {
                            PaletteAction::HyperFrames(command) => st.run_hyperframes(*command, tx),
                            PaletteAction::Command(id) => st.run_command(id, json!({})),
                            PaletteAction::Effect(id, name) => apply_effect_direct(st, id, name),
                            PaletteAction::Preset(id, name) => apply_preset_direct(st, id, name),
                        }
                    })
                    .child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .child(ui.badge(item.kind, tag_col, alpha(tag_col, 0.16)))
                            .child(
                                col()
                                    .gap(1.0)
                                    .child(text(measure::fit(&item.title, w - 160.0, 12.0, 500.0)).font(TY_MED).color(t.text))
                                    .child(text(measure::fit(&item.subtitle, w - 160.0, 11.0, 450.0)).font(TY_SMALL).color(t.text3)),
                            ),
                    )
                    .child(ui.badge(&item.badge, t.text2, t.control)),
            );
        }
    }

    col()
        .w(w)
        .gap(8.0)
        .child(ui.input(
            "dlg.pal.search",
            &st.palette_search.0,
            &format!("Search {} commands, {} effects, {} presets…", commands.len(), effects.len(), presets.len()),
            w,
            |st: &mut AppState| &mut st.palette_search.0,
        ))
        .child(ui.segmented(
            "dlg.pal.scope",
            &["All", "Commands", "Effects (308)", "Presets (84)"],
            scope_idx,
            w,
            |_, idx| {
                PALETTE_SCOPE.with(|c| {
                    c.set(match idx {
                        1 => Scope::Commands,
                        2 => Scope::Effects,
                        3 => Scope::Presets,
                        _ => Scope::All,
                    });
                });
            },
        ))
        .child(col().w(w).h(268.0).scroll(scroll()).child(list))
        .child(
            row()
                .w(w)
                .justify_between()
                .child(ui.hint("Click any result to execute or apply to selected layer"))
                .child(ui.hint("Esc to close")),
        )
}
