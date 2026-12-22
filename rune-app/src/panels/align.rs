//! Align Panel: Align Layers To (Composition vs Selection), 6 Align actions
//! (Left, Center H, Right, Top, Center V, Bottom), and 2 Distribute actions (Horizontal, Vertical).

use std::cell::Cell;

use rattlefx_engine::model::{Layer, PropValue};
use rune::{Cursor, El, col, row, text};

use crate::state::AppState;
use crate::ui::kit::{Button, Ui, scroll};
use crate::ui::tokens::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlignScope {
    Composition,
    Selection,
}

#[derive(Clone, Copy)]
enum AlignOp {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

thread_local! {
    static ALIGN_SCOPE: Cell<AlignScope> = const { Cell::new(AlignScope::Composition) };
}

fn layer_half_size(layer: &Layer, comp_w: f64, comp_h: f64, time: f64) -> [f64; 2] {
    let scl = layer.transform.scale.eval_at(time).as_vec3().unwrap_or([100.0, 100.0, 100.0]);
    let [lw, lh] = layer.solid_size.map(|s| [s[0] as f64, s[1] as f64]).unwrap_or([comp_w * 0.36, comp_h * 0.22]);
    [(lw * scl[0].abs() * 0.005).max(8.0), (lh * scl[1].abs() * 0.005).max(8.0)]
}

fn apply_align(st: &mut AppState, op: AlignOp) {
    let scope = ALIGN_SCOPE.with(Cell::get);
    let time = st.session.current_time;
    let selected = st.session.selected_layers.clone();
    if selected.is_empty() {
        st.notify("Select at least one layer to align");
        return;
    }

    let Some(comp) = st.active_comp() else { return };
    let cw = comp.width as f64;
    let ch = comp.height as f64;

    let (min_x, max_x, min_y, max_y) = if scope == AlignScope::Selection && selected.len() >= 2 {
        let mut x0 = f64::INFINITY;
        let mut x1 = f64::NEG_INFINITY;
        let mut y0 = f64::INFINITY;
        let mut y1 = f64::NEG_INFINITY;
        for &uid in &selected {
            if let Some(l) = comp.layer_by_id(uid) {
                let p = l.transform.position.eval_at(time).as_vec3().unwrap_or([cw * 0.5, ch * 0.5, 0.0]);
                let [hw, hh] = layer_half_size(l, cw, ch, time);
                x0 = x0.min(p[0] - hw);
                x1 = x1.max(p[0] + hw);
                y0 = y0.min(p[1] - hh);
                y1 = y1.max(p[1] + hh);
            }
        }
        (x0, x1, y0, y1)
    } else {
        (0.0, cw, 0.0, ch)
    };

    let before = st.session.project.clone();
    let mut changed = 0usize;
    if let Some(comp) = st.active_comp_mut() {
        for layer in &mut comp.layers {
            if !selected.contains(&layer.uid) || layer.locked {
                continue;
            }
            let mut pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([cw * 0.5, ch * 0.5, 0.0]);
            let [hw, hh] = layer_half_size(layer, cw, ch, time);
            match op {
                AlignOp::Left => pos[0] = min_x + hw,
                AlignOp::CenterH => pos[0] = (min_x + max_x) * 0.5,
                AlignOp::Right => pos[0] = max_x - hw,
                AlignOp::Top => pos[1] = min_y + hh,
                AlignOp::CenterV => pos[1] = (min_y + max_y) * 0.5,
                AlignOp::Bottom => pos[1] = max_y - hh,
            }
            if layer.transform.position.is_animated() {
                layer.transform.position.add_keyframe(time, PropValue::Vec3(pos));
            } else {
                layer.transform.position.value = PropValue::Vec3(pos);
            }
            changed += 1;
        }
    }
    if changed > 0 {
        st.session.history.push_snapshot("Align Layers", before);
        st.session.dirty = true;
        st.mark_dirty();
        st.notify(format!("Aligned {changed} layer(s)"));
    }
}

fn apply_distribute(st: &mut AppState, horizontal: bool) {
    let time = st.session.current_time;
    let selected = st.session.selected_layers.clone();
    if selected.len() < 2 {
        st.notify("Select at least 2 layers to distribute");
        return;
    }
    let Some(comp) = st.active_comp() else { return };
    let cw = comp.width as f64;
    let ch = comp.height as f64;

    let mut entries: Vec<(u64, f64)> = selected
        .iter()
        .filter_map(|&uid| {
            let l = comp.layer_by_id(uid)?;
            if l.locked {
                return None;
            }
            let p = l.transform.position.eval_at(time).as_vec3().unwrap_or([cw * 0.5, ch * 0.5, 0.0]);
            Some((uid, if horizontal { p[0] } else { p[1] }))
        })
        .collect();
    if entries.len() < 2 {
        return;
    }
    entries.sort_by(|a, b| a.1.total_cmp(&b.1));

    let scope = ALIGN_SCOPE.with(Cell::get);
    let (start, end) = if scope == AlignScope::Selection && entries.len() >= 3 {
        (entries.first().unwrap().1, entries.last().unwrap().1)
    } else if horizontal {
        (cw * 0.12, cw * 0.88)
    } else {
        (ch * 0.12, ch * 0.88)
    };
    let n = entries.len();
    let step = if n > 1 { (end - start) / (n - 1) as f64 } else { 0.0 };

    let before = st.session.project.clone();
    if let Some(comp) = st.active_comp_mut() {
        for (i, (uid, _)) in entries.iter().enumerate() {
            if let Some(layer) = comp.layer_by_id_mut(*uid) {
                let mut pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([cw * 0.5, ch * 0.5, 0.0]);
                let target = start + step * i as f64;
                if horizontal {
                    pos[0] = target;
                } else {
                    pos[1] = target;
                }
                if layer.transform.position.is_animated() {
                    layer.transform.position.add_keyframe(time, PropValue::Vec3(pos));
                } else {
                    layer.transform.position.value = PropValue::Vec3(pos);
                }
            }
        }
    }
    st.session.history.push_snapshot("Distribute Layers", before);
    st.session.dirty = true;
    st.mark_dirty();
    st.notify(format!("Distributed {} layers {}", n, if horizontal { "horizontally" } else { "vertically" }));
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(120.0);
    let scope = ALIGN_SCOPE.with(Cell::get);
    let scope_idx = if scope == AlignScope::Composition { 0 } else { 1 };
    let sel_count = st.session.selected_layers.len();

    let cell3 = ((inner_w - 8.0) / 3.0).floor().max(42.0);
    let cell2 = ((inner_w - 6.0) * 0.5).floor().max(60.0);

    let tile = |key: &str, label: &str, tw: f32| -> El {
        row()
            .key(key.to_string())
            .role("button")
            .w(tw)
            .h(28.0)
            .radius(size::R_FIELD)
            .center()
            .fill(t.control)
            .hover(t.control_hover)
            .border(1.0, t.line)
            .cursor(Cursor::Pointer)
            .hit()
            .child(text(label.to_string()).font(TY_SMALL_MED).color(t.text))
    };

    col()
        .key("panel.Align")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(8.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(
            row()
                .w(inner_w)
                .items_center()
                .justify_between()
                .child(ui.label("Align Layers To"))
                .child(ui.badge(&format!("{sel_count} sel"), t.text2, t.control)),
        )
        .child(ui.segmented("align.scope", &["Composition", "Selection"], scope_idx, inner_w, |_, idx| {
            ALIGN_SCOPE.with(|c| c.set(if idx == 0 { AlignScope::Composition } else { AlignScope::Selection }));
        }))
        .child(ui.hr())
        .child(ui.section("Align Horizontal"))
        .child(
            row()
                .w(inner_w)
                .gap(4.0)
                .child(tile("align.left", "Left", cell3).on_press(|st: &mut AppState| apply_align(st, AlignOp::Left)))
                .child(tile("align.centerH", "Center H", cell3).on_press(|st: &mut AppState| apply_align(st, AlignOp::CenterH)))
                .child(tile("align.right", "Right", cell3).on_press(|st: &mut AppState| apply_align(st, AlignOp::Right))),
        )
        .child(ui.section("Align Vertical"))
        .child(
            row()
                .w(inner_w)
                .gap(4.0)
                .child(tile("align.top", "Top", cell3).on_press(|st: &mut AppState| apply_align(st, AlignOp::Top)))
                .child(tile("align.centerV", "Center V", cell3).on_press(|st: &mut AppState| apply_align(st, AlignOp::CenterV)))
                .child(tile("align.bottom", "Bottom", cell3).on_press(|st: &mut AppState| apply_align(st, AlignOp::Bottom))),
        )
        .child(ui.hr())
        .child(ui.section("Distribute Layers"))
        .child(
            row()
                .w(inner_w)
                .gap(6.0)
                .child(tile("align.distH", "Distribute H", cell2).on_press(|st: &mut AppState| apply_distribute(st, true)))
                .child(tile("align.distV", "Distribute V", cell2).on_press(|st: &mut AppState| apply_distribute(st, false))),
        )
        .child(ui.gap(4.0))
        .child(
            ui.btn("align.centerComp", "Center in Comp", Button::Secondary)
                .on_press(|st: &mut AppState| {
                    apply_align(st, AlignOp::CenterH);
                    apply_align(st, AlignOp::CenterV);
                }),
        )
}
