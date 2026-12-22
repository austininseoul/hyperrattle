//! Studio panel docks (Left, Right upper+lower split, and full-width Bottom Timeline).
//! Delegates panel body rendering cleanly to `crate::panels::view_panel(ui, panel_id, w, h)`.

use rune::{El, col};

use super::tabs;
use crate::state::{PanelId, Rect};
use crate::ui::kit::Ui;
use crate::ui::tokens::size;

/// Left dock: Project bin & Effect Controls tabs.
pub fn left(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let body_h = (r.h - size::TABS_H).max(40.0);
    let active = ui.s.dock.left_active;

    col()
        .key("dock.left")
        .w(r.w)
        .h(r.h)
        .fill(t.panel)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .child(tabs::tab_bar(
            ui,
            "dock.left.tabs",
            &ui.s.dock.left_tabs,
            active,
            r.w - 1.0,
            |st, p| st.dock.left_active = p,
        ))
        .child(crate::panels::view_panel(ui, active, (r.w - 1.0).max(1.0), body_h))
}

/// Right dock: Upper stack (Preview / Audio / Info / Align) + Lower stack (Effects & Presets / Character / Paragraph / Console).
pub fn right(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (r.w - 1.0).max(1.0);

    let mut out = col()
        .key("dock.right")
        .w(r.w)
        .h(r.h)
        .fill(t.panel)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.line);

    match (st.dock.right_open, st.dock.right_lower_open) {
        (true, true) => {
            let top_h = (r.h * 0.44).round().clamp(140.0, (r.h - 140.0).max(140.0));
            let bot_h = (r.h - top_h).max(80.0);
            let top_active = st.dock.right_active;
            let bot_active = st.dock.right_lower_active;

            out = out
                .child(
                    col()
                        .w(inner_w)
                        .h(top_h)
                        .border_sides([0.0, 0.0, 1.0, 0.0], t.line_strong)
                        .child(tabs::tab_bar(
                            ui,
                            "dock.rightTop.tabs",
                            &st.dock.right_tabs,
                            top_active,
                            inner_w,
                            |st, p| st.dock.right_active = p,
                        ))
                        .child(crate::panels::view_panel(ui, top_active, inner_w, (top_h - size::TABS_H - 1.0).max(40.0))),
                )
                .child(
                    col()
                        .w(inner_w)
                        .h(bot_h)
                        .child(tabs::tab_bar(
                            ui,
                            "dock.rightBot.tabs",
                            &st.dock.right_lower_tabs,
                            bot_active,
                            inner_w,
                            |st, p| st.dock.right_lower_active = p,
                        ))
                        .child(crate::panels::view_panel(ui, bot_active, inner_w, (bot_h - size::TABS_H).max(40.0))),
                );
        }
        (true, false) => {
            let top_active = st.dock.right_active;
            out = out
                .child(tabs::tab_bar(
                    ui,
                    "dock.rightTop.tabs",
                    &st.dock.right_tabs,
                    top_active,
                    inner_w,
                    |st, p| st.dock.right_active = p,
                ))
                .child(crate::panels::view_panel(ui, top_active, inner_w, (r.h - size::TABS_H).max(40.0)));
        }
        (false, true) => {
            let bot_active = st.dock.right_lower_active;
            out = out
                .child(tabs::tab_bar(
                    ui,
                    "dock.rightBot.tabs",
                    &st.dock.right_lower_tabs,
                    bot_active,
                    inner_w,
                    |st, p| st.dock.right_lower_active = p,
                ))
                .child(crate::panels::view_panel(ui, bot_active, inner_w, (r.h - size::TABS_H).max(40.0)));
        }
        (false, false) => {}
    }

    out
}

/// Full-width Bottom Dock hosting the Timeline + inline Graph Editor.
pub fn bottom(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    col()
        .key("dock.bottom")
        .w(r.w)
        .h(r.h)
        .fill(t.panel)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line_strong)
        .child(crate::panels::view_panel(ui, PanelId::Timeline, r.w, (r.h - 1.0).max(40.0)))
}
