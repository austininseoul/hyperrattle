//! Keyframe Velocity Dialog: Incoming & Outgoing Speed (units/sec) and Influence (0.1..100%).

use rattlefx_engine::model::{KeyInterp, KeyframeEase, Property};
use rune::{Cursor, El, col, row, text};

use super::dialog_footer;
use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

const VELOCITY_PRESETS: [(&str, f32, f32); 4] = [
    ("Easy Ease", 33.33, 33.33),
    ("Snappy", 75.0, 75.0),
    ("Dramatic", 90.0, 90.0),
    ("Linear", 16.67, 16.67),
];

fn apply_ease_to_prop(prop: &mut Property, in_ease: KeyframeEase, out_ease: KeyframeEase, sel: &std::collections::HashSet<(u64, u64)>) -> usize {
    let mut n = 0;
    let puid = prop.uid;
    let any_selected = !sel.is_empty();
    let dims = prop.value.dimension_count().max(1);
    for kf in &mut prop.keyframes {
        if !any_selected || sel.contains(&(puid, kf.id)) {
            kf.in_interp = KeyInterp::Bezier;
            kf.out_interp = KeyInterp::Bezier;
            kf.in_ease = vec![in_ease; dims];
            kf.out_ease = vec![out_ease; dims];
            n += 1;
        }
    }
    n
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::KeyframeVelocity.size()[0] - 28.0).max(260.0);
    let half = ((w - 8.0) * 0.5).floor();

    let mut presets = row().w(w).gap(4.0);
    for (i, (lbl, inf_in, inf_out)) in VELOCITY_PRESETS.iter().enumerate() {
        let (inf_in, inf_out) = (*inf_in, *inf_out);
        presets = presets.child(
            row()
                .key(format!("dlg.vel.preset.{i}"))
                .h(24.0)
                .px(8.0)
                .radius(4.0)
                .center()
                .fill(t.control)
                .hover(t.control_hover)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.dialog_forms.in_speed = 0.0;
                    st.dialog_forms.out_speed = 0.0;
                    st.dialog_forms.in_influence = inf_in;
                    st.dialog_forms.out_influence = inf_out;
                })
                .child(text((*lbl).to_string()).font(TY_SMALL_MED).color(t.text2)),
        );
    }

    let confirm = ui.btn("dlg.vel.ok", "Apply Velocity", Button::Primary).on_press(|st: &mut AppState| {
        let in_ease = KeyframeEase::new(st.dialog_forms.in_speed as f64, (st.dialog_forms.in_influence as f64).clamp(0.1, 100.0));
        let out_ease = KeyframeEase::new(st.dialog_forms.out_speed as f64, (st.dialog_forms.out_influence as f64).clamp(0.1, 100.0));
        let sel_layers = st.session.selected_layers.clone();
        let sel_kfs = st.timeline.selected_keyframes.clone();

        let before = st.session.project.clone();
        let mut updated = 0usize;
        if let Some(comp) = st.active_comp_mut() {
            for layer in &mut comp.layers {
                if !sel_layers.is_empty() && !sel_layers.contains(&layer.uid) {
                    continue;
                }
                for prop in [
                    &mut layer.transform.anchor_point,
                    &mut layer.transform.position,
                    &mut layer.transform.scale,
                    &mut layer.transform.z_rotation,
                    &mut layer.transform.opacity,
                ] {
                    updated += apply_ease_to_prop(prop, in_ease, out_ease, &sel_kfs);
                }
                for fx in &mut layer.effects {
                    for p in &mut fx.params {
                        updated += apply_ease_to_prop(p, in_ease, out_ease, &sel_kfs);
                    }
                }
            }
        }
        if updated > 0 {
            st.session.history.push_snapshot("Keyframe Velocity", before);
            st.session.dirty = true;
            st.notify(format!("Applied velocity to {updated} keyframe(s)"));
        } else {
            st.notify("No keyframes found on selected layers");
        }
        st.close_dialog();
        st.mark_dirty();
    });

    col()
        .w(w)
        .gap(10.0)
        .child(ui.section("Incoming Velocity"))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.vel.inSpeed",
                    "Speed",
                    Num::new(f.in_speed, -10000.0, 10000.0, "/s").step(1.0, 1),
                    half,
                    |st, v, _| st.dialog_forms.in_speed = v,
                ))
                .child(ui.num_field(
                    "dlg.vel.inInf",
                    "Influence",
                    Num::new(f.in_influence, 0.1, 100.0, "%").step(1.0, 2),
                    half,
                    |st, v, _| st.dialog_forms.in_influence = v,
                )),
        )
        .child(ui.section("Outgoing Velocity"))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.vel.outSpeed",
                    "Speed",
                    Num::new(f.out_speed, -10000.0, 10000.0, "/s").step(1.0, 1),
                    half,
                    |st, v, _| st.dialog_forms.out_speed = v,
                ))
                .child(ui.num_field(
                    "dlg.vel.outInf",
                    "Influence",
                    Num::new(f.out_influence, 0.1, 100.0, "%").step(1.0, 2),
                    half,
                    |st, v, _| st.dialog_forms.out_influence = v,
                )),
        )
        .child(ui.section("Quick Presets"))
        .child(presets)
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}
