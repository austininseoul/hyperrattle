//! Dock panel tab strips for Left, Center, and Right studio docks.

use rune::{Color, Cursor, El, el, row, text};

use crate::state::{AppState, PanelId, Rect};
use crate::ui::kit::Ui;
use crate::ui::measure;
use crate::ui::tokens::*;

/// Renders a dock tab strip for `tabs` with `active` highlighted by an accent underline.
pub fn tab_bar(
    ui: &Ui<'_>,
    key_prefix: &str,
    tabs: &[PanelId],
    active: PanelId,
    w: f32,
    on_pick: impl Fn(&mut AppState, PanelId) + Clone + 'static,
) -> El {
    let t = ui.t;
    let mut strip = row()
        .key(key_prefix.to_string())
        .w(w)
        .h(size::TABS_H)
        .px(4.0)
        .gap(2.0)
        .items_center()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line);

    let max_tab_w = ((w - 16.0) / tabs.len().max(1) as f32).clamp(64.0, 152.0);
    for &panel in tabs {
        let is_on = panel == active;
        let pick = on_pick.clone();
        let label = if panel == PanelId::Composition {
            ui.s.active_comp().map(|c| format!("Comp: {}", c.name)).unwrap_or_else(|| "Composition".into())
        } else {
            panel.label().to_string()
        };
        let shown = measure::fit(&label, max_tab_w - 28.0, 11.0, 500.0);
        let tab_w = (measure::small(&shown) + 30.0).min(max_tab_w).ceil();

        let mut tab = row()
            .key(format!("{key_prefix}.{}", panel.key()))
            .role("tab")
            .w(tab_w)
            .h(size::TABS_H - 4.0)
            .px(7.0)
            .gap(5.0)
            .radius(4.0)
            .items_center()
            .fill(if is_on { t.panel } else { Color::TRANSPARENT })
            .hover(if is_on { t.panel } else { t.hover })
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(move |st: &mut AppState| pick(st, panel))
            .child(ui.icon(panel.icon(), 12.0, if is_on { t.accent_text } else { t.text3 }))
            .child(text(shown).font(TY_SMALL_MED).color(if is_on { t.text } else { t.text2 }));

        if is_on {
            tab = tab.child(el().absolute(4.0, size::TABS_H - 6.0).size((tab_w - 8.0).max(8.0), 2.0).radius(1.0).fill(t.accent));
        }
        strip = strip.child(tab);
    }

    strip
}

/// Center dock tab bar (`Composition`, `Layer`, `Footage`, `Render Queue`, `Flowchart`).
pub fn center_tabs(ui: &Ui<'_>, r: Rect) -> El {
    tab_bar(
        ui,
        "dock.center.tabs",
        &ui.s.dock.center_tabs,
        ui.s.dock.center_active,
        r.w,
        |st, p| st.dock.center_active = p,
    )
}
