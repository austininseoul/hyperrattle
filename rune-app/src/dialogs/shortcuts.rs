//! Keyboard Shortcuts Reference & Rebinding Dialog covering all AE / EffectCraft shortcuts.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use rune::{Cursor, El, col, row, text};
use serde_json::json;

use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui, scroll};
use crate::ui::tokens::*;

struct ShortcutEntry {
    category: &'static str,
    command_id: &'static str,
    action: &'static str,
    default_keys: &'static str,
}

const CATEGORIES: [&str; 7] = ["All", "Tools", "Timeline", "Keyframes", "Playback", "Composition", "File"];

const SHORTCUTS: &[ShortcutEntry] = &[
    ShortcutEntry { category: "File", command_id: "hyperframes.open", action: "Open HyperFrames HTML", default_keys: "Ctrl+Shift+O" },
    ShortcutEntry { category: "File", command_id: "hyperframes.save", action: "Save HyperFrames HTML", default_keys: "Ctrl+S" },
    ShortcutEntry { category: "File", command_id: "hyperframes.saveAs", action: "Save HyperFrames HTML As", default_keys: "Ctrl+Shift+S" },
    ShortcutEntry { category: "Playback", command_id: "playback.toggle", action: "Play / Pause Preview", default_keys: "Space" },
    ShortcutEntry { category: "Playback", command_id: "time.prevFrame", action: "Previous Frame (Shift: -10)", default_keys: "PageUp" },
    ShortcutEntry { category: "Playback", command_id: "time.nextFrame", action: "Next Frame (Shift: +10)", default_keys: "PageDown" },
    ShortcutEntry { category: "Playback", command_id: "time.start", action: "Jump to Comp Start / End", default_keys: "Home / End" },
    ShortcutEntry { category: "Playback", command_id: "time.workAreaStart", action: "Set Work Area Start / End", default_keys: "B / N" },
    ShortcutEntry { category: "Tools", command_id: "tool.Selection", action: "Selection Tool", default_keys: "V" },
    ShortcutEntry { category: "Tools", command_id: "tool.Hand", action: "Hand Tool", default_keys: "H" },
    ShortcutEntry { category: "Tools", command_id: "tool.Zoom", action: "Zoom Tool", default_keys: "Z" },
    ShortcutEntry { category: "Tools", command_id: "tool.Rotation", action: "Rotation Tool", default_keys: "W" },
    ShortcutEntry { category: "Tools", command_id: "tool.CameraOrbit", action: "Unified 3D Camera (Cycle)", default_keys: "C" },
    ShortcutEntry { category: "Tools", command_id: "tool.PanBehind", action: "Pan Behind (Anchor Point)", default_keys: "Y" },
    ShortcutEntry { category: "Tools", command_id: "tool.Shape", action: "Shape Tool (Cycle Shapes)", default_keys: "Q" },
    ShortcutEntry { category: "Tools", command_id: "tool.Pen", action: "Pen Tool (Bezier)", default_keys: "G" },
    ShortcutEntry { category: "Tools", command_id: "tool.Type", action: "Type Tool", default_keys: "Ctrl+T" },
    ShortcutEntry { category: "Tools", command_id: "tool.Brush", action: "Brush / Paint Tool", default_keys: "Ctrl+B" },
    ShortcutEntry { category: "Tools", command_id: "tool.PuppetPin", action: "Puppet Position Pin Tool", default_keys: "Ctrl+P" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.anchor", action: "Reveal Anchor / Material (AA)", default_keys: "A / AA" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.position", action: "Reveal Position", default_keys: "P" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.scale", action: "Reveal Scale", default_keys: "S" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.rotation", action: "Reveal Rotation", default_keys: "R" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.opacity", action: "Reveal Opacity", default_keys: "T" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.masks", action: "Reveal Mask Path / All Masks", default_keys: "M / MM" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.effects", action: "Reveal Effects / Expressions", default_keys: "E / EE" },
    ShortcutEntry { category: "Timeline", command_id: "reveal.animated", action: "Reveal Animated / Modified", default_keys: "U / UU" },
    ShortcutEntry { category: "Timeline", command_id: "timeline.twirl", action: "Twirl Selected Layers", default_keys: "Ctrl+`" },
    ShortcutEntry { category: "Timeline", command_id: "layer.trimInOut", action: "Trim Layer In / Out to CTI", default_keys: "[ / ]" },
    ShortcutEntry { category: "Keyframes", command_id: "keyframe.easyEase", action: "Easy Ease (In: Shift, Out: Ctrl+Shift)", default_keys: "F9" },
    ShortcutEntry { category: "Keyframes", command_id: "time.prevNextKey", action: "Previous / Next Keyframe", default_keys: "J / K" },
    ShortcutEntry { category: "Keyframes", command_id: "keyframe.addAtCti", action: "Add Transform Keyframe at CTI", default_keys: "Alt+Shift+A/P/S/R/T" },
    ShortcutEntry { category: "Keyframes", command_id: "ui.graphEditor.toggle", action: "Toggle Graph Editor", default_keys: "Shift+F3" },
    ShortcutEntry { category: "Composition", command_id: "ui.dialog.commandPalette", action: "Quick Apply & Command Palette", default_keys: "Ctrl+K" },
    ShortcutEntry { category: "Composition", command_id: "ui.dialog.newComp", action: "New Composition", default_keys: "Ctrl+N" },
    ShortcutEntry { category: "Composition", command_id: "ui.dialog.compSettings", action: "Composition Settings", default_keys: "Ctrl+Shift+K" },
    ShortcutEntry { category: "Composition", command_id: "ui.dialog.solidSettings", action: "New Solid Layer", default_keys: "Ctrl+Y" },
    ShortcutEntry { category: "Composition", command_id: "renderQueue.addComp", action: "Add Comp to Render Queue", default_keys: "Ctrl+M" },
    ShortcutEntry { category: "Composition", command_id: "layer.duplicate", action: "Duplicate / Undo / Redo", default_keys: "Ctrl+D / Z / Shift+Z" },
    ShortcutEntry { category: "Composition", command_id: "ui.miniFlowchart.toggle", action: "Toggle Mini-Flowchart", default_keys: "Tab" },
];

thread_local! {
    static CAT_IDX: Cell<usize> = const { Cell::new(0) };
    static CUSTOM_OVERRIDES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let w = (DialogKind::Shortcuts.size()[0] - 28.0).max(320.0);
    let cat_idx = CAT_IDX.with(Cell::get);
    let active_cat = CATEGORIES[cat_idx.min(CATEGORIES.len() - 1)];
    let q = st.palette_search.0.text.trim().to_ascii_lowercase();

    let mut cat_row = row().w(w).gap(4.0).flex_wrap();
    for (i, c) in CATEGORIES.iter().enumerate() {
        let on = i == cat_idx;
        cat_row = cat_row.child(
            row()
                .key(format!("dlg.sc.cat.{i}"))
                .h(22.0)
                .px(8.0)
                .radius(4.0)
                .center()
                .fill(if on { t.selection } else { t.control })
                .hover(t.control_hover)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |_: &mut AppState| CAT_IDX.with(|cell| cell.set(i)))
                .child(text((*c).to_string()).font(TY_SMALL_MED).color(if on { t.accent_text } else { t.text2 })),
        );
    }

    let overrides = CUSTOM_OVERRIDES.with(|m| m.borrow().clone());
    let mut rows = col().w(w).gap(3.0);
    for (idx, sc) in SHORTCUTS.iter().enumerate() {
        if active_cat != "All" && sc.category != active_cat {
            continue;
        }
        if !q.is_empty()
            && !sc.action.to_ascii_lowercase().contains(&q)
            && !sc.default_keys.to_ascii_lowercase().contains(&q)
            && !sc.category.to_ascii_lowercase().contains(&q)
        {
            continue;
        }
        let effective = overrides.get(sc.command_id).map(String::as_str).unwrap_or(sc.default_keys);
        let is_custom = overrides.contains_key(sc.command_id);
        let cmd_id = sc.command_id;
        let def_k = sc.default_keys;

        rows = rows.child(
            row()
                .key(format!("dlg.sc.row.{idx}"))
                .w(w)
                .h(26.0)
                .px(8.0)
                .radius(4.0)
                .items_center()
                .justify_between()
                .fill(if idx % 2 == 0 { t.panel } else { t.chrome })
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    // Toggle a quick Alt-prefixed alternate binding demonstration and sync with engine
                    let alt = format!("Alt+{def_k}");
                    let next_k = CUSTOM_OVERRIDES.with(|m| {
                        let mut map = m.borrow_mut();
                        if map.remove(cmd_id).is_some() {
                            def_k.to_string()
                        } else {
                            map.insert(cmd_id.to_string(), alt.clone());
                            alt
                        }
                    });
                    st.run_command("shortcuts.set", json!({ "command": cmd_id, "shortcut": next_k }));
                    st.notify(format!("Shortcut '{cmd_id}' -> {next_k}"));
                })
                .child(
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(ui.badge(sc.category, t.text3, t.control))
                        .child(text(sc.action.to_string()).font(TY).color(t.text)),
                )
                .child(ui.badge(effective, if is_custom { t.warn } else { t.accent_text }, if is_custom { t.control } else { t.selection })),
        );
    }

    col()
        .w(w)
        .gap(8.0)
        .child(ui.input(
            "dlg.sc.search",
            &st.palette_search.0,
            "Filter shortcuts (e.g. Easy Ease, Pen, Position)…",
            w,
            |st: &mut AppState| &mut st.palette_search.0,
        ))
        .child(cat_row)
        .child(col().w(w).h(280.0).scroll(scroll()).child(rows))
        .child(ui.hr())
        .child(
            row()
                .w(w)
                .items_center()
                .justify_between()
                .child(ui.btn("dlg.sc.reset", "Reset Defaults", Button::Secondary).on_press(|st: &mut AppState| {
                    CUSTOM_OVERRIDES.with(|m| m.borrow_mut().clear());
                    st.run_command("shortcuts.reset", json!({}));
                    st.notify("Keyboard shortcuts reset to AE defaults");
                }))
                .child(ui.btn("dlg.sc.close", "Close", Button::Primary).on_press(|st: &mut AppState| st.close_dialog())),
        )
}
