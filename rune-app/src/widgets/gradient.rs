//! Interactive multi-stop color Gradient ramp widget.

use rune::{Cursor, Drag, El, Phase, SurfaceFit, col, el, row};

use crate::render;
use crate::state::{AppState, GradientStop};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

/// Renders an interactive color gradient ramp with selectable/draggable stops.
pub fn view(ui: &Ui<'_>, w: f32) -> El {
    let t = ui.t;
    let gw = &ui.s.gradient_widget;
    let mut pairs: Vec<(f32, [f64; 4])> = gw.stops.iter().map(|s| (s.pos, s.color)).collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let strip = render::gradient_strip(w.max(64.0) as u32, &pairs);

    let ramp = el()
        .key("widget.gradient.ramp")
        .w(w)
        .h(22.0)
        .radius(4.0)
        .clip_rounded(4.0)
        .border(1.0, t.line_strong)
        .child(el().w_full().h_full().pixels_fit(&strip, SurfaceFit::Stretch));

    let mut stops_row = el().key("widget.gradient.stops").w(w).h(18.0);
    for (idx, stop) in gw.stops.iter().enumerate() {
        let sx = (stop.pos.clamp(0.0, 1.0) * (w - 12.0)).round();
        let selected = idx == gw.selected;
        let col_stop = from_srgb_f64(stop.color);
        stops_row = stops_row.child(
            el().key(format!("widget.gradient.stop.{idx}"))
                .absolute(sx, 2.0)
                .size(12.0, 14.0)
                .radius(3.0)
                .fill(col_stop)
                .border(if selected { 2.0 } else { 1.0 }, if selected { t.accent_text } else { t.knob })
                .cursor(Cursor::Pointer)
                .hit()
                .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                    if matches!(d.phase, Phase::Down | Phase::Move) {
                        st.gradient_widget.selected = idx;
                        if let Some(s) = st.gradient_widget.stops.get_mut(idx) {
                            let next = (s.pos + d.dx / (w - 12.0).max(1.0)).clamp(0.0, 1.0);
                            if d.phase == Phase::Move {
                                s.pos = next;
                            }
                        }
                    }
                }),
        );
    }

    let sel_pos = gw.stops.get(gw.selected).map_or(0.5, |s| s.pos);
    let sel_idx = gw.selected;
    let controls = row()
        .w(w)
        .gap(6.0)
        .items_center()
        .justify_between()
        .child(ui.num_field(
            "widget.gradient.pos",
            "Pos",
            Num::percent(sel_pos * 100.0),
            92.0,
            move |st, v, _| {
                if let Some(s) = st.gradient_widget.stops.get_mut(sel_idx) {
                    s.pos = (v / 100.0).clamp(0.0, 1.0);
                }
            },
        ))
        .child(
            row()
                .gap(4.0)
                .child(
                    ui.icon_btn_sm("widget.gradient.add", &icons::PLUS, "Add Gradient Stop", Look::Idle).on_press(|st: &mut AppState| {
                        let new_pos = 0.5;
                        st.gradient_widget.stops.push(GradientStop { pos: new_pos, color: [0.5, 0.75, 1.0, 1.0] });
                        st.gradient_widget.selected = st.gradient_widget.stops.len() - 1;
                    }),
                )
                .child(
                    ui.icon_btn_sm(
                        "widget.gradient.remove",
                        &icons::MINUS,
                        "Remove Stop",
                        Look::enabled(gw.stops.len() > 2),
                    )
                    .on_press(|st: &mut AppState| {
                        if st.gradient_widget.stops.len() > 2 && st.gradient_widget.selected < st.gradient_widget.stops.len() {
                            st.gradient_widget.stops.remove(st.gradient_widget.selected);
                            st.gradient_widget.selected = st.gradient_widget.selected.saturating_sub(1);
                        }
                    }),
                ),
        );

    col().key("widget.gradient").w(w).gap(4.0).child(ramp).child(stops_row).child(controls)
}
