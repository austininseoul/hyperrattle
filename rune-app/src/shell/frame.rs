//! Modal dialog window frame wrapping `crate::dialogs::view_dialog(ui, dialog)`.

use rune::{Cursor, El, col, el, row, text};

use crate::state::{AppState, DialogKind, Rect};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, scroll};
use crate::ui::motion;
use crate::ui::tokens::*;

const HEAD_H: f32 = 40.0;

/// Renders the active modal dialog (if any) centered over a dim backdrop scrim.
pub fn view(ui: &Ui<'_>) -> Option<El> {
    let dialog = ui.s.dialog?;
    let t = ui.t;
    let [win_w, win_h] = ui.win;
    let [dw, dh] = dialog.size();
    let w = dw.min(win_w - 32.0).max(280.0);
    let h = dh.min(win_h - 48.0).max(180.0);
    let r = Rect::new((win_w - w) * 0.5, ((win_h - h) * 0.44).max(24.0), w, h);

    let is_palette = dialog == DialogKind::CommandPalette;

    let scrim = el()
        .key("dialog.scrim")
        .absolute(0.0, 0.0)
        .size(win_w, win_h)
        .fill(t.scrim)
        .cursor(Cursor::Default)
        .hit()
        .on_press(move |st: &mut AppState| {
            if is_palette || dialog == DialogKind::About || dialog == DialogKind::Shortcuts {
                st.close_dialog();
            }
        });

    let header = row()
        .w(w)
        .h(HEAD_H)
        .px(14.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(text(dialog.title().to_string()).font(TY_TITLE).color(t.text))
        .child(
            ui.icon_btn_sm("dialog.close", &icons::CLOSE, "Close (Esc)", Look::Idle)
                .on_press(|st: &mut AppState| st.close_dialog()),
        );

    let body = col()
        .key("dialog.body")
        .w(w)
        .h((h - HEAD_H).max(80.0))
        .padding(14.0)
        .scroll(scroll())
        .child(crate::dialogs::view_dialog(ui, dialog));

    let window = col()
        .key("dialog.window")
        .role("dialog")
        .absolute(r.x.round(), r.y.round())
        .size(r.w, r.h)
        .radius(size::R_DIALOG)
        .clip_rounded(size::R_DIALOG)
        .fill(t.raised)
        .border(1.0, t.line_strong)
        .shadow(18.0, 48.0, t.shadow)
        .cursor(Cursor::Default)
        .hit()
        .on_press(|_: &mut AppState| {})
        .child(header)
        .child(body);

    if is_palette {
        Some(motion::still(scrim).child(motion::still(window)))
    } else {
        Some(motion::layer(scrim).child(motion::surface(window)))
    }
}
