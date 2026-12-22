//! Keyframe Interpolation Dialog: Temporal & Spatial Interpolation modes
//! (Linear, Bezier, Hold, Auto Bezier, Continuous Bezier) + Roving Across Time toggle.

use rattlefx_engine::model::{KeyInterp, Property};
use rune::{El, col};

use super::dialog_footer;
use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};

fn idx_to_interp(idx: usize) -> KeyInterp {
    match idx {
        0 => KeyInterp::Linear,
        1 => KeyInterp::Bezier,
        2 => KeyInterp::Hold,
        3 => KeyInterp::AutoBezier,
        _ => KeyInterp::ContinuousBezier,
    }
}

fn apply_interp(prop: &mut Property, interp: KeyInterp, roving: bool, sel: &std::collections::HashSet<(u64, u64)>) -> usize {
    let mut n = 0;
    let puid = prop.uid;
    let any_selected = !sel.is_empty();
    let len = prop.keyframes.len();
    for (i, kf) in prop.keyframes.iter_mut().enumerate() {
        if !any_selected || sel.contains(&(puid, kf.id)) {
            kf.in_interp = interp;
            kf.out_interp = interp;
            if i > 0 && i + 1 < len {
                kf.roving = roving;
            }
            n += 1;
        }
    }
    n
}

pub fn view(ui: &Ui<'_>) -> El {
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::KeyframeInterpolation.size()[0] - 28.0).max(260.0);

    let confirm = ui.btn("dlg.interp.ok", "Apply Interpolation", Button::Primary).on_press(|st: &mut AppState| {
        let interp = idx_to_interp(st.dialog_forms.interp_temporal);
        let roving = st.dialog_forms.interp_roving;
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
                    updated += apply_interp(prop, interp, roving, &sel_kfs);
                }
            }
        }
        if updated > 0 {
            st.session.history.push_snapshot("Keyframe Interpolation", before);
            st.session.dirty = true;
            st.notify(format!("Updated interpolation on {updated} keyframe(s)"));
        } else {
            st.notify("No keyframes found on selected layers");
        }
        st.close_dialog();
        st.mark_dirty();
    });

    col()
        .w(w)
        .gap(10.0)
        .child(ui.section("Temporal Interpolation"))
        .child(ui.segmented(
            "dlg.interp.temporal",
            &["Linear", "Bezier", "Hold", "Auto", "Cont."],
            f.interp_temporal.min(4),
            w,
            |st, idx| st.dialog_forms.interp_temporal = idx,
        ))
        .child(ui.section("Spatial Interpolation"))
        .child(ui.segmented(
            "dlg.interp.spatial",
            &["Linear", "Bezier", "Auto", "Cont."],
            f.interp_spatial.min(3),
            w,
            |st, idx| st.dialog_forms.interp_spatial = idx,
        ))
        .child(ui.hr())
        .child(ui.switch_row(
            "dlg.interp.roving",
            "Rove Across Time (Smooth Constant Speed)",
            f.interp_roving,
            |st, on| st.dialog_forms.interp_roving = on,
        ))
        .child(ui.paragraph(
            "Roving keyframes automatically adjust intermediate keyframe timing to maintain uniform spatial speed along motion paths.",
            w,
        ))
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}
