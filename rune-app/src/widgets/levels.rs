//! Interactive Levels widget: live histogram + 3-handle Input (Black/Gamma/White) + Output levels.

use rune::{Cursor, Drag, El, LineCap, Phase, Shape, canvas, col, el, row};

use super::histogram;
use crate::state::AppState;
use crate::ui::icons;
use crate::ui::kit::{Look, Ui};
use crate::ui::number::Num;

/// Renders the Levels editor with live histogram and interactive 3-handle Input track.
pub fn view(ui: &Ui<'_>, w: f32) -> El {
    let t = ui.t;
    let lv = &ui.s.levels_widget;

    let black_x = lv.input_black.clamp(0.0, 0.95) * w;
    let white_x = lv.input_white.clamp(0.05, 1.0) * w;
    let gamma_frac = ((lv.gamma.ln() / (-2.0_f32)) + 0.5).clamp(0.05, 0.95);
    let mid_x = black_x + (white_x - black_x) * gamma_frac;

    let handles = Shape::new()
        .rect([0.0, 4.0, w, 4.0], t.track)
        .rect([black_x, 4.0, (white_x - black_x).max(0.0), 4.0], t.accent)
        .stroke_with(vec![[black_x, 2.0], [black_x - 5.0, 13.0], [black_x + 5.0, 13.0]], true, 1.5, LineCap::Round, t.text)
        .stroke_with(vec![[mid_x, 2.0], [mid_x - 5.0, 13.0], [mid_x + 5.0, 13.0]], true, 1.5, LineCap::Round, t.accent_text)
        .stroke_with(vec![[white_x, 2.0], [white_x - 5.0, 13.0], [white_x + 5.0, 13.0]], true, 1.5, LineCap::Round, t.knob);

    let slider_bar = el()
        .key("widget.levels.handles")
        .w(w)
        .h(16.0)
        .cursor(Cursor::Pointer)
        .hit()
        .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
            if !matches!(d.phase, Phase::Down | Phase::Move) {
                return;
            }
            let nx = (d.x / w).clamp(0.0, 1.0);
            let b = st.levels_widget.input_black;
            let wh = st.levels_widget.input_white;
            let gm = b + (wh - b) * (((st.levels_widget.gamma.ln() / -2.0) + 0.5).clamp(0.05, 0.95));
            let db = (nx - b).abs();
            let dm = (nx - gm).abs();
            let dw = (nx - wh).abs();
            if db <= dm && db <= dw {
                st.levels_widget.input_black = nx.min(wh - 0.05);
            } else if dw <= dm {
                st.levels_widget.input_white = nx.max(b + 0.05);
            } else {
                let f = ((nx - b) / (wh - b).max(0.05)).clamp(0.05, 0.95);
                st.levels_widget.gamma = ((0.5 - f) * 2.0).exp().clamp(0.1, 9.99);
            }
        })
        .child(canvas(handles));

    let num_w = ((w - 8.0) / 3.0).floor();
    let readouts = row()
        .w(w)
        .gap(4.0)
        .child(ui.num_field(
            "widget.levels.black",
            "In",
            Num::new(lv.input_black * 255.0, 0.0, 250.0, ""),
            num_w,
            |st, v, _| st.levels_widget.input_black = (v / 255.0).min(st.levels_widget.input_white - 0.02),
        ))
        .child(ui.num_field(
            "widget.levels.gamma",
            "γ",
            Num::new(lv.gamma, 0.1, 9.99, "").step(0.05, 2),
            num_w,
            |st, v, _| st.levels_widget.gamma = v,
        ))
        .child(ui.num_field(
            "widget.levels.white",
            "Hi",
            Num::new(lv.input_white * 255.0, 5.0, 255.0, ""),
            num_w,
            |st, v, _| st.levels_widget.input_white = (v / 255.0).max(st.levels_widget.input_black + 0.02),
        ));

    let header = row()
        .w(w)
        .h(26.0)
        .items_center()
        .justify_between()
        .child(ui.segmented(
            "widget.levels.channel",
            &["RGB", "R", "G", "B"],
            lv.channel,
            (w - 30.0).max(110.0),
            |st, idx| st.levels_widget.channel = idx,
        ))
        .child(
            ui.icon_btn_sm("widget.levels.reset", &icons::RESET, "Reset Levels", Look::Idle).on_press(|st: &mut AppState| {
                st.levels_widget = crate::state::LevelsWidgetState::default();
            }),
        );

    col()
        .key("widget.levels")
        .w(w)
        .gap(6.0)
        .child(header)
        .child(histogram::view(ui, &ui.s.stage_histogram, w, 68.0))
        .child(slider_bar)
        .child(readouts)
}
