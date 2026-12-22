//! Interactive Value Graph & Speed Graph Editor for keyframed properties.
//!
//! Renders multi-channel color-coded curves (X = Red, Y = Green, Z = Blue, Scalar = Accent),
//! gridlines with value/time labels, keyframe diamonds, Bezier tangent handles with influence
//! readouts, CTI playhead, and the bottom Graph Editor easing toolbar.

use rattlefx_engine::model::{KeyInterp, KeyframeEase, Property};
use rune::{Color, Cursor, Drag, El, LineCap, Phase, Shape, canvas, col, el, row, text};
use serde_json::json;

use crate::state::{AppState, GraphEditorMode};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, alpha};
use crate::ui::tokens::*;

const AXIS_W: f32 = 46.0;
const BAR_H: f32 = 28.0;
const PAD_Y: f32 = 16.0;

/// Collects properties to plot in the Graph Editor from selected layers (falling back to any animated property).
fn collect_graph_properties<'a>(st: &'a AppState) -> Vec<(u64, String, &'a Property)> {
    let mut out = Vec::new();
    let Some(comp) = st.active_comp() else { return out };

    let scan = |only_selected: bool, out: &mut Vec<(u64, String, &'a Property)>| {
        for layer in &comp.layers {
            if only_selected && !st.session.selected_layers.is_empty() && !st.session.selected_layers.contains(&layer.uid) {
                continue;
            }
            let props: [(&str, &Property); 7] = [
                ("Position", &layer.transform.position),
                ("Scale", &layer.transform.scale),
                ("Rotation", &layer.transform.z_rotation),
                ("Opacity", &layer.transform.opacity),
                ("Anchor Point", &layer.transform.anchor_point),
                ("X Rotation", &layer.transform.x_rotation),
                ("Y Rotation", &layer.transform.y_rotation),
            ];
            for (name, p) in props {
                if p.keyframes.len() >= 2 {
                    out.push((layer.uid, format!("{} · {}", layer.name, name), p));
                }
            }
            for fx in &layer.effects {
                for p in &fx.params {
                    if p.keyframes.len() >= 2 {
                        out.push((layer.uid, format!("{} · {} · {}", layer.name, fx.name, p.name), p));
                    }
                }
            }
            if let Some(ref td) = layer.text {
                for anim in &td.animators {
                    for sel in &anim.selectors {
                        if sel.start.keyframes.len() >= 2 {
                            out.push((layer.uid, format!("{} · {} Start", layer.name, sel.name), &sel.start));
                        }
                        if sel.end.keyframes.len() >= 2 {
                            out.push((layer.uid, format!("{} · {} End", layer.name, sel.name), &sel.end));
                        }
                        if sel.offset.keyframes.len() >= 2 {
                            out.push((layer.uid, format!("{} · {} Offset", layer.name, sel.name), &sel.offset));
                        }
                    }
                }
            }
        }
    };

    scan(true, &mut out);
    if out.is_empty() {
        scan(false, &mut out);
    }
    out
}

/// Renders the full Graph Editor view (curve canvas + Y-axis labels + bottom button bar).
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let plot_w = (w - AXIS_W).max(40.0);
    let plot_h = (h - BAR_H).max(60.0);
    let duration = st.active_comp().map_or(10.0, |c| c.duration.max(0.5));
    let pps = st.timeline.pps.max(20.0);
    let scroll_x = st.timeline.scroll_x.max(0.0);
    let t_start = (scroll_x / pps) as f64;
    let t_end = ((scroll_x + plot_w) / pps) as f64;
    let t_span = (t_end - t_start).max(0.25);

    let props = collect_graph_properties(st);
    let mode = st.timeline.graph_mode;

    // Compute value/speed Y range across plotted curves.
    let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let steps = (plot_w as usize / 4).clamp(48, 220);

    let mut value_samples: Vec<(Vec<Vec<(f64, f64)>>, Vec<Color>)> = Vec::new();
    let mut speed_samples: Vec<(Vec<(f64, f64)>, Color)> = Vec::new();

    if props.is_empty() {
        v_min = 0.0;
        v_max = 100.0;
    } else {
        for (_, _, prop) in props.iter().take(4) {
            match mode {
                GraphEditorMode::Value => {
                    let sampled = prop.sample_value_curve(t_start.max(0.0), t_end.min(duration), steps);
                    let dims = prop.value.dimension_count().clamp(1, 3);
                    let mut ch_curves: Vec<Vec<(f64, f64)>> = vec![Vec::with_capacity(sampled.len()); dims];
                    for (tm, val) in sampled {
                        let comps = val.to_components();
                        for d in 0..dims {
                            let v = comps.get(d).copied().unwrap_or(0.0);
                            if v.is_finite() {
                                v_min = v_min.min(v);
                                v_max = v_max.max(v);
                                ch_curves[d].push((tm, v));
                            }
                        }
                    }
                    let colors = if dims == 1 {
                        vec![t.accent_text]
                    } else if dims == 2 {
                        vec![AXIS_X, AXIS_Y]
                    } else {
                        vec![AXIS_X, AXIS_Y, AXIS_Z]
                    };
                    value_samples.push((ch_curves, colors));
                }
                GraphEditorMode::Speed => {
                    let sampled = prop.sample_speed_curve(t_start.max(0.0), t_end.min(duration), steps);
                    for &(_, spd) in &sampled {
                        if spd.is_finite() {
                            v_min = v_min.min(spd);
                            v_max = v_max.max(spd);
                        }
                    }
                    speed_samples.push((sampled, t.accent_text));
                }
            }
        }
    }

    if !v_min.is_finite() || !v_max.is_finite() || (v_max - v_min).abs() < 1e-3 {
        v_min = 0.0;
        v_max = 100.0;
    }
    let pad_v = (v_max - v_min) * 0.16;
    v_min -= pad_v;
    v_max += pad_v;
    let v_span = (v_max - v_min).max(1e-3);

    let to_x = |tm: f64| -> f32 { ((tm - t_start) / t_span) as f32 * plot_w };
    let to_y = |v: f64| -> f32 { PAD_Y + (1.0 - ((v - v_min) / v_span) as f32) * (plot_h - 2.0 * PAD_Y) };

    // Build vector Shape for gridlines, curves, tangent handles, keyframes, and CTI.
    let mut shape = Shape::new();

    // Horizontal value gridlines (5 divisions)
    let mut y_labels = col().w(AXIS_W).h(plot_h).fill(t.chrome).border_sides([0.0, 1.0, 0.0, 0.0], t.line);
    for i in 0..=4 {
        let frac = i as f32 / 4.0;
        let y = PAD_Y + frac * (plot_h - 2.0 * PAD_Y);
        let val = v_max - (frac as f64) * v_span;
        shape = shape.line([0.0, y], [plot_w, y], 1.0, LineCap::Butt, alpha(t.line_strong, 0.45));
        y_labels = y_labels.child(
            row()
                .absolute(4.0, (y - 7.0).max(2.0))
                .w(AXIS_W - 8.0)
                .justify_end()
                .child(text(format!("{val:.0}")).font(TY_CODE_SM).color(t.text3)),
        );
    }

    // Vertical time gridlines every 1 second (or 0.5s when zoomed in)
    let sec_step = if pps >= 140.0 { 0.5 } else if pps >= 50.0 { 1.0 } else { 2.0 };
    let first_sec = (t_start / sec_step).floor() * sec_step;
    let mut sec = first_sec;
    while sec <= t_end + sec_step {
        let x = to_x(sec);
        if x >= 0.0 && x <= plot_w {
            shape = shape.line([x, 0.0], [x, plot_h], 1.0, LineCap::Butt, alpha(t.line, 0.7));
        }
        sec += sec_step;
    }

    // Plot curves
    match mode {
        GraphEditorMode::Value => {
            for (ch_curves, colors) in &value_samples {
                for (d, pts) in ch_curves.iter().enumerate() {
                    if pts.len() >= 2 {
                        let screen_pts: Vec<[f32; 2]> = pts.iter().map(|&(tm, v)| [to_x(tm), to_y(v)]).collect();
                        let col_line = colors.get(d).copied().unwrap_or(t.accent_text);
                        shape = shape.stroke_with(screen_pts, false, 2.0, LineCap::Round, col_line);
                    }
                }
            }
        }
        GraphEditorMode::Speed => {
            for (pts, col_line) in &speed_samples {
                if pts.len() >= 2 {
                    let screen_pts: Vec<[f32; 2]> = pts.iter().map(|&(tm, spd)| [to_x(tm), to_y(spd)]).collect();
                    shape = shape.stroke_with(screen_pts, false, 2.0, LineCap::Round, *col_line);
                }
            }
        }
    }

    // Draw Bezier tangent handles & keyframe nodes for the primary plotted property.
    let mut handle_readout = String::new();
    if let Some((_, label, prop)) = props.first() {
        let kfs = &prop.keyframes;
        for (i, kf) in kfs.iter().enumerate() {
            let kx = to_x(kf.time);
            if kx < -12.0 || kx > plot_w + 12.0 {
                continue;
            }
            let ky = match mode {
                GraphEditorMode::Value => {
                    let v = kf.value.to_components().first().copied().unwrap_or(0.0);
                    to_y(v)
                }
                GraphEditorMode::Speed => {
                    let spd = prop.velocity_at(kf.time).to_components().iter().map(|v| v * v).sum::<f64>().sqrt();
                    to_y(spd)
                }
            };

            // Outgoing Bezier tangent handle
            if i + 1 < kfs.len() && kf.out_interp != KeyInterp::Hold {
                let dt = (kfs[i + 1].time - kf.time).max(0.05);
                let out_ease = kf.out_ease.first().copied().unwrap_or_else(KeyframeEase::easy_ease);
                let infl = (out_ease.influence / 100.0).clamp(0.05, 0.95);
                let hx = to_x(kf.time + dt * infl);
                let hy = if mode == GraphEditorMode::Value {
                    let v0 = kf.value.to_components().first().copied().unwrap_or(0.0);
                    to_y(v0 + out_ease.speed * dt * infl)
                } else {
                    ky
                };
                shape = shape
                    .line([kx, ky], [hx, hy], 1.2, LineCap::Round, KEYFRAME_GOLD)
                    .rect([hx - 3.0, hy - 3.0, 6.0, 6.0], KEYFRAME_GOLD);
                if handle_readout.is_empty() {
                    handle_readout = format!("{label}  Out: {:.1}% ({:.1} u/s)", out_ease.influence, out_ease.speed);
                }
            }

            // Incoming Bezier tangent handle
            if i > 0 && kf.in_interp != KeyInterp::Hold {
                let dt = (kf.time - kfs[i - 1].time).max(0.05);
                let in_ease = kf.in_ease.first().copied().unwrap_or_else(KeyframeEase::easy_ease);
                let infl = (in_ease.influence / 100.0).clamp(0.05, 0.95);
                let hx = to_x(kf.time - dt * infl);
                let hy = if mode == GraphEditorMode::Value {
                    let v0 = kf.value.to_components().first().copied().unwrap_or(0.0);
                    to_y(v0 - in_ease.speed * dt * infl)
                } else {
                    ky
                };
                shape = shape
                    .line([kx, ky], [hx, hy], 1.2, LineCap::Round, KEYFRAME_GOLD)
                    .rect([hx - 3.0, hy - 3.0, 6.0, 6.0], KEYFRAME_GOLD);
            }

            // Keyframe node square/diamond
            let is_sel = st.timeline.selected_keyframes.contains(&(prop.uid, kf.id));
            let node_col = if is_sel { t.accent_text } else { KEYFRAME_GOLD };
            shape = shape.rect([kx - 4.0, ky - 4.0, 8.0, 8.0], node_col);
        }
    }

    // CTI vertical playhead line
    let cti_x = to_x(st.session.current_time);
    if cti_x >= 0.0 && cti_x <= plot_w {
        shape = shape
            .line([cti_x, 0.0], [cti_x, plot_h], 1.5, LineCap::Butt, CTI_BLUE)
            .rect([cti_x - 4.0, 0.0, 8.0, 8.0], CTI_BLUE);
    }

    // Legend / active property pill overlaid in top-left of graph canvas
    let header_note = if !handle_readout.is_empty() {
        handle_readout
    } else if let Some((_, label, _)) = props.first() {
        format!("{label} ({})", if mode == GraphEditorMode::Value { "Value Graph" } else { "Speed Graph" })
    } else {
        "Select a keyframed property (U) to edit curves in Graph Editor".to_string()
    };

    let plot_area = el()
        .key("graph.canvas")
        .w(plot_w)
        .h(plot_h)
        .fill(t.stage)
        .cursor(Cursor::Crosshair)
        .hit()
        .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let target_t = t_start + (d.x.clamp(0.0, plot_w) / plot_w) as f64 * t_span;
                st.set_time(target_t);
            }
        })
        .child(canvas(shape))
        .child(
            row()
                .absolute(8.0, 6.0)
                .gap(8.0)
                .items_center()
                .px(8.0)
                .h(20.0)
                .radius(4.0)
                .fill(alpha(t.raised, 0.88))
                .border(1.0, t.line)
                .inert()
                .child(text(header_note).font(TY_SMALL_MED).color(t.text2)),
        );

    // Bottom Graph Editor button bar
    let bar = row()
        .key("graph.toolbar")
        .w(w)
        .h(BAR_H)
        .px(8.0)
        .gap(4.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(
                    ui.icon_btn_sm(
                        "graph.mode.value",
                        &icons::VALUE_GRAPH,
                        "Edit Value Graph",
                        Look::on(mode == GraphEditorMode::Value),
                    )
                    .on_press(|st: &mut AppState| {
                        st.timeline.graph_mode = GraphEditorMode::Value;
                    }),
                )
                .child(
                    ui.icon_btn_sm(
                        "graph.mode.speed",
                        &icons::SPEED_GRAPH,
                        "Edit Speed Graph",
                        Look::on(mode == GraphEditorMode::Speed),
                    )
                    .on_press(|st: &mut AppState| {
                        st.timeline.graph_mode = GraphEditorMode::Speed;
                    }),
                )
                .child(ui.vr())
                .child(
                    ui.icon_btn_sm(
                        "graph.autoZoom",
                        &icons::AUTO_ZOOM,
                        "Auto-Zoom Graph Height",
                        Look::on(st.timeline.graph_auto_zoom),
                    )
                    .on_press(|st: &mut AppState| {
                        st.timeline.graph_auto_zoom = !st.timeline.graph_auto_zoom;
                    }),
                )
                .child(
                    ui.icon_btn_sm("graph.snap", &icons::SNAP, "Snap Keyframes", Look::on(st.timeline.graph_snap))
                        .on_press(|st: &mut AppState| {
                            st.timeline.graph_snap = !st.timeline.graph_snap;
                        }),
                )
                .child(ui.vr())
                .child(
                    ui.icon_btn_sm("graph.separateDims", &icons::SEPARATE_DIMS, "Separate Dimensions", Look::Idle)
                        .on_press(|st: &mut AppState| {
                            st.run_command("layer.separateDimensions", json!({}));
                        }),
                ),
        )
        .child(
            row()
                .gap(3.0)
                .items_center()
                .child(ui.hint("Ease:"))
                .child(
                    ui.icon_btn_sm("graph.key.hold", &icons::KEY_HOLD, "Convert Selected Keyframes to Hold", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("keyframe.toggleHold", json!({}))),
                )
                .child(
                    ui.icon_btn_sm("graph.key.linear", &icons::KEY_LINEAR, "Convert Selected Keyframes to Linear", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("keyframe.setLinear", json!({}))),
                )
                .child(
                    ui.icon_btn_sm("graph.key.auto", &icons::KEY_AUTO, "Auto Bezier", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("keyframe.autoBezier", json!({}))),
                )
                .child(
                    ui.icon_btn_sm("graph.key.easyEase", &icons::KEY_EASE, "Easy Ease (F9)", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("keyframe.easyEase", json!({}))),
                )
                .child(
                    ui.icon_btn_sm("graph.key.easyEaseIn", &icons::KEY_EASE_IN, "Easy Ease In (Shift+F9)", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("keyframe.easyEaseIn", json!({}))),
                )
                .child(
                    ui.icon_btn_sm("graph.key.easyEaseOut", &icons::KEY_EASE_OUT, "Easy Ease Out (Ctrl+Shift+F9)", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("keyframe.easyEaseOut", json!({}))),
                ),
        );

    col()
        .key("panel.GraphEditor")
        .w(w)
        .h(h)
        .child(row().w(w).h(plot_h).child(y_labels).child(plot_area))
        .child(bar)
}
