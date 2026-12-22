//! Source Layer Viewer Panel: Active layer solo preview, Mask / Puppet / Paint overlay controls,
//! and In / Out trim controls.

use std::cell::Cell;

use rune::{El, LineCap, Shape, SurfaceFit, canvas, col, el, row, text};

use crate::state::{AppState, PanelId, ToolId};
use crate::ui::icons;
use crate::ui::kit::{Button, Edit, Look, Ui, alpha, scroll};
use crate::ui::number::Num;
use crate::ui::tokens::*;

thread_local! {
    static OVERLAY_MODE: Cell<usize> = const { Cell::new(0) }; // 0=Masks, 1=Puppet, 2=Paint
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let bar_h = 32.0_f32;
    let trim_h = 38.0_f32;

    let layer = st
        .active_layer_viewer_id
        .and_then(|id| st.active_comp().and_then(|c| c.layer_by_id(id)))
        .or_else(|| st.selected_layer());

    let Some(layer) = layer else {
        return col()
            .key("panel.LayerViewer")
            .w(w)
            .h(h)
            .fill(t.stage)
            .child(ui.empty(
                "No Layer Selected",
                "Select a layer in the Timeline to inspect its source, masks, puppet pins, and trim points.",
                Some(ui.btn("layerView.toComp", "Composition Viewer", Button::Secondary).on_press(|st: &mut AppState| {
                    st.dock.center_active = PanelId::Composition;
                })),
            ));
    };

    let uid = layer.uid;
    let ov_mode = OVERLAY_MODE.with(Cell::get);
    let comp_dur = st.active_comp().map_or(10.0_f32, |c| c.duration as f32);

    let header = row()
        .w(w)
        .h(bar_h)
        .px(10.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(ui.label_dot(layer.label, 10.0))
                .child(ui.label(format!("{} ({})", layer.name, layer.kind.name())))
                .child(ui.badge(if layer.solo { "SOLO" } else { "Source" }, if layer.solo { t.warn } else { t.text2 }, t.control)),
        )
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.segmented("layerView.overlay", &["Masks", "Puppet", "Paint"], ov_mode, 174.0, |st, idx| {
                    OVERLAY_MODE.with(|c| c.set(idx));
                    st.tool = match idx {
                        0 => ToolId::Pen,
                        1 => ToolId::PuppetPin,
                        _ => ToolId::Brush,
                    };
                }))
                .child(
                    ui.icon_btn_sm("layerView.soloToggle", &icons::SOLO, "Toggle Layer Solo", Look::on(layer.solo))
                        .on_press(move |st: &mut AppState| {
                            if let Some(comp) = st.active_comp_mut()
                                && let Some(l) = comp.layer_by_id_mut(uid)
                            {
                                l.solo = !l.solo;
                            }
                            st.mark_dirty();
                        }),
                ),
        );

    // Center solo preview area
    let vp_h = (h - bar_h - trim_h).max(80.0);
    let (cw, ch) = st.active_comp().map_or((1920.0_f32, 1080.0_f32), |c| (c.width as f32, c.height as f32));
    let scale = ((w - 36.0).max(40.0) / cw.max(1.0)).min((vp_h - 28.0).max(40.0) / ch.max(1.0)).clamp(0.05, 2.0);
    let pw = (cw * scale).round();
    let ph = (ch * scale).round();
    let px = ((w - pw) * 0.5).round();
    let py = ((vp_h - ph) * 0.5).round();

    let mut overlay = Shape::new();
    let time = st.session.current_time;
    if ov_mode == 0 {
        for mask in &layer.masks {
            if let Some(path) = mask.path.eval_at(time).as_path()
                && path.vertices.len() >= 2
            {
                let pts: Vec<[f32; 2]> = path
                    .vertices
                    .iter()
                    .map(|v| [px + v.pos[0] as f32 * scale, py + v.pos[1] as f32 * scale])
                    .collect();
                overlay = overlay.stroke_with(pts.clone(), path.closed, 1.5, LineCap::Round, KEYFRAME_GOLD);
                for p in pts {
                    overlay = overlay.rect([p[0] - 3.0, p[1] - 3.0, 6.0, 6.0], KEYFRAME_GOLD);
                }
            }
        }
    } else if ov_mode == 1
        && let Some(ref puppet) = layer.puppet
    {
        for pin in &puppet.pins {
            let p = pin.position.eval_at(time).as_vec2().unwrap_or(pin.rest_position);
            let sx = px + p[0] as f32 * scale;
            let sy = py + p[1] as f32 * scale;
            overlay = overlay
                .rect([sx - 5.0, sy - 5.0, 10.0, 10.0], KEYFRAME_GOLD)
                .line([sx - 8.0, sy], [sx + 8.0, sy], 1.2, LineCap::Round, t.accent_text);
        }
    }

    let preview = el()
        .w(w)
        .h(vp_h)
        .fill(t.stage)
        .child(
            el().absolute(px, py)
                .size(pw, ph)
                .border(1.0, t.line_strong)
                .shadow(6.0, 18.0, t.shadow)
                .pixels_fit(&st.stage_pixels, SurfaceFit::Stretch),
        )
        .child(el().w(w).h(vp_h).inert().child(canvas(overlay)))
        .child(
            row()
                .absolute(10.0, 8.0)
                .gap(6.0)
                .child(ui.badge(&format!("{} masks", layer.masks.len()), t.text2, alpha(t.chrome, 0.85)))
                .child(ui.badge(
                    &format!("{} pins", layer.puppet.as_ref().map_or(0, |p| p.pins.len())),
                    t.text2,
                    alpha(t.chrome, 0.85),
                ))
                .child(ui.badge(&format!("{} fx", layer.effects.len()), t.text2, alpha(t.chrome, 0.85))),
        );

    let in_pt = layer.in_point as f32;
    let out_pt = layer.out_point as f32;
    let dur_val = (out_pt - in_pt).max(0.0);

    let trim_bar = row()
        .w(w)
        .h(trim_h)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.num_field(
                    "layerView.inPoint",
                    "In",
                    Num::new(in_pt, 0.0, comp_dur, "s").step(0.1, 2),
                    86.0,
                    move |st, v, ed| {
                        let before = (ed == Edit::End).then(|| st.session.project.clone());
                        if let Some(comp) = st.active_comp_mut()
                            && let Some(l) = comp.layer_by_id_mut(uid)
                        {
                            l.in_point = (v as f64).min(l.out_point - 0.04).max(0.0);
                        }
                        if let Some(prev) = before {
                            st.session.history.push_snapshot("Trim Layer In", prev);
                        }
                        st.mark_dirty();
                    },
                ))
                .child(ui.num_field(
                    "layerView.outPoint",
                    "Out",
                    Num::new(out_pt, 0.04, comp_dur.max(0.1), "s").step(0.1, 2),
                    86.0,
                    move |st, v, ed| {
                        let before = (ed == Edit::End).then(|| st.session.project.clone());
                        if let Some(comp) = st.active_comp_mut()
                            && let Some(l) = comp.layer_by_id_mut(uid)
                        {
                            l.out_point = (v as f64).max(l.in_point + 0.04);
                        }
                        if let Some(prev) = before {
                            st.session.history.push_snapshot("Trim Layer Out", prev);
                        }
                        st.mark_dirty();
                    },
                ))
                .child(text(format!("Dur: {dur_val:.2}s")).font(TY_CODE_SM).color(t.text3)),
        )
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(ui.btn("layerView.setIn", "In = CTI", Button::Secondary).on_press(move |st: &mut AppState| {
                    let before = st.session.project.clone();
                    let cur = st.session.current_time;
                    if let Some(comp) = st.active_comp_mut()
                        && let Some(l) = comp.layer_by_id_mut(uid)
                    {
                        l.in_point = cur.min(l.out_point - 0.04).max(0.0);
                    }
                    st.session.history.push_snapshot("Trim In to CTI", before);
                    st.mark_dirty();
                }))
                .child(ui.btn("layerView.setOut", "Out = CTI", Button::Secondary).on_press(move |st: &mut AppState| {
                    let before = st.session.project.clone();
                    let cur = st.session.current_time;
                    if let Some(comp) = st.active_comp_mut()
                        && let Some(l) = comp.layer_by_id_mut(uid)
                    {
                        l.out_point = cur.max(l.in_point + 0.04);
                    }
                    st.session.history.push_snapshot("Trim Out to CTI", before);
                    st.mark_dirty();
                })),
        );

    col()
        .key("panel.LayerViewer")
        .w(w)
        .h(h)
        .fill(t.stage)
        .scroll(scroll())
        .child(header)
        .child(preview)
        .child(trim_bar)
}
