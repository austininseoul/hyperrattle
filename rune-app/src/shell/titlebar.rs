//! Top application title bar: Brand + Home button, Menu Bar, Workspace Switcher strip,
//! Quick Apply (`Ctrl+K`), Palette cycle toggle, and active Project Name.

use rune::{Cursor, El, row, text};

use super::menus;
use crate::state::{AppState, DialogKind, Rect, WorkspaceKind};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, alpha};
use crate::ui::measure;
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let st = ui.s;

    // Brand badge + Home toggle
    let brand = row()
        .gap(6.0)
        .items_center()
        .child(
            ui.icon_btn_sm("titlebar.home", &icons::HOME, "Home Screen", Look::on(st.home))
                .on_press(|st: &mut AppState| st.home = !st.home),
        )
        .child(
            row()
                .h(20.0)
                .px(6.0)
                .radius(4.0)
                .center()
                .fill(t.accent)
                .child(text("RFX").font(TY_SMALL_MED).color(t.on_accent)),
        );

    let menu_strip = menus::bar(ui, 76.0);

    // Featured Workspace Switcher Strip
    let mut ws_strip = row().gap(2.0).items_center();
    for ws in WorkspaceKind::STRIP {
        let active = !st.home && st.workspace == ws;
        let lbl = ws.label();
        let w = (measure::small(lbl) + 14.0).ceil();
        ws_strip = ws_strip.child(
            row()
                .key(ws.key())
                .role("tab")
                .h(22.0)
                .w(w)
                .radius(4.0)
                .center()
                .fill(if active { t.selection } else { rune::Color::TRANSPARENT })
                .hover(if active { t.selection } else { t.hover })
                .border(if active { 1.0 } else { 0.0 }, if active { alpha(t.accent, 0.45) } else { rune::Color::TRANSPARENT })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| st.set_workspace(ws))
                .child(text(lbl.to_string()).font(TY_SMALL_MED).color(if active { t.accent_text } else { t.text2 })),
        );
    }

    // Quick Apply (Ctrl+K) pill
    let quick_apply = row()
        .key("titlebar.quickApply")
        .role("button")
        .h(22.0)
        .px(8.0)
        .gap(5.0)
        .radius(5.0)
        .items_center()
        .fill(t.control)
        .hover(t.control_hover)
        .border(1.0, t.line)
        .cursor(Cursor::Pointer)
        .hit()
        .on_press(|st: &mut AppState| st.open_dialog(DialogKind::CommandPalette))
        .child(ui.icon(&icons::COMMAND, 12.0, t.text2))
        .child(text("Quick Apply").font(TY_SMALL).color(t.text2))
        .child(text("Ctrl+K").font(TY_CODE_SM).color(t.text3));

    // Palette toggle
    let theme_ic = if t.dark { &icons::SUN } else { &icons::MOON };
    let palette_btn = ui
        .icon_btn_sm(
            "titlebar.palette",
            theme_ic,
            &format!("Switch Theme (Current: {})", st.palette.label()),
            Look::Idle,
        )
        .on_press(|st: &mut AppState| {
            st.palette = st.palette.next();
            st.notify(format!("Theme: {}", st.palette.label()));
        });

    let dirty_dot = if st.session.dirty { " •" } else { "" };
    let proj_label = format!("{}{dirty_dot}", measure::fit(&st.session.project.name, 140.0, 11.0, 500.0));

    row()
        .key("shell.titlebar")
        .w(r.w)
        .h(r.h)
        .px(8.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(row().gap(10.0).items_center().child(brand).child(menu_strip))
        .child(ws_strip)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(quick_apply)
                .child(palette_btn)
                .child(text(proj_label).font(TY_SMALL_MED).color(t.text3)),
        )
}
