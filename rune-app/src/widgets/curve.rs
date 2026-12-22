//! Interactive Curves spline editor widget (RGB / R / G / B channels with live histogram backdrop).

use rune::{Cursor, Drag, El, LineCap, Phase, Shape, canvas, col, el, row};

use crate::state::AppState;
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, alpha};
use crate::ui::tokens::*;

/// Renders the interactive Curves spline widget.
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let cw = &ui.s.curve_widget;
    let plot_h = (h - 32.0).max(96.0);

    let line_col = match cw.channel {
        1 => AXIS_X,
        2 => AXIS_Y,
        3 => AXIS_Z,
        _ => t.text,
    };

    let mut shape = Shape::new();
    // 4x4 grid
    for i in 1..4 {
        let gx = w * (i as f32 / 4.0);
        let gy = plot_h * (i as f32 / 4.0);
        shape = shape
            .line([gx, 0.0], [gx, plot_h], 1.0, LineCap::Butt, alpha(t.line, 0.65))
            .line([0.0, gy], [w, gy], 1.0, LineCap::Butt, alpha(t.line, 0.65));
    }
    // Identity diagonal reference
    shape = shape.line([0.0, plot_h], [w, 0.0], 1.0, LineCap::Butt, alpha(t.line_strong, 0.6));

    // Subtle histogram silhouette
    let bar_w = w / 64.0;
    for i in 0..64 {
        let bh = ui.s.stage_histogram.luma[i] * (plot_h * 0.75);
        if bh > 1.0 {
            shape = shape.rect([i as f32 * bar_w, plot_h - bh, bar_w, bh], alpha(t.text3, 0.16));
        }
    }

    // Smooth monotonic Hermite interpolation through sorted control points
    let mut pts = cw.points.clone();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut curve_pts = Vec::with_capacity(65);
    for i in 0..=64 {
        let x = i as f32 / 64.0;
        let y = eval_spline(&pts, x);
        curve_pts.push([x * w, (1.0 - y) * plot_h]);
    }
    shape = shape.stroke_with(curve_pts, false, 2.0, LineCap::Round, line_col);

    // Control point handles
    for (idx, p) in pts.iter().enumerate() {
        let px = p[0] * w;
        let py = (1.0 - p[1]) * plot_h;
        let c = if cw.active_point == Some(idx) { t.accent_text } else { t.knob };
        shape = shape.rect([px - 4.0, py - 4.0, 8.0, 8.0], c);
    }

    let header = row()
        .w(w)
        .h(26.0)
        .items_center()
        .justify_between()
        .child(ui.segmented(
            "widget.curve.channel",
            &["RGB", "R", "G", "B"],
            cw.channel,
            (w - 30.0).max(110.0),
            |st, idx| st.curve_widget.channel = idx,
        ))
        .child(
            ui.icon_btn_sm("widget.curve.reset", &icons::RESET, "Reset Curve", Look::Idle).on_press(|st: &mut AppState| {
                st.curve_widget.points = vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]];
                st.curve_widget.active_point = None;
            }),
        );

    let area = el()
        .key("widget.curve.canvas")
        .w(w)
        .h(plot_h)
        .radius(4.0)
        .fill(t.stage)
        .border(1.0, t.line_strong)
        .cursor(Cursor::Crosshair)
        .hit()
        .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
            let nx = (d.x / w).clamp(0.0, 1.0);
            let ny = (1.0 - d.y / plot_h).clamp(0.0, 1.0);
            match d.phase {
                Phase::Down => {
                    let hit = st
                        .curve_widget
                        .points
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let da = (a[0] - nx).hypot(a[1] - ny);
                            let db = (b[0] - nx).hypot(b[1] - ny);
                            da.total_cmp(&db)
                        })
                        .and_then(|(i, p)| ((p[0] - nx).hypot(p[1] - ny) < 0.09).then_some(i));
                    if let Some(i) = hit {
                        st.curve_widget.active_point = Some(i);
                    } else if st.curve_widget.points.len() < 12 {
                        st.curve_widget.points.push([nx, ny]);
                        st.curve_widget.active_point = Some(st.curve_widget.points.len() - 1);
                    }
                }
                Phase::Move => {
                    if let Some(i) = st.curve_widget.active_point
                        && let Some(pt) = st.curve_widget.points.get_mut(i)
                    {
                        pt[0] = nx;
                        pt[1] = ny;
                    }
                }
                Phase::Up => {}
            }
        })
        .child(canvas(shape));

    col().key("widget.curve").w(w).gap(6.0).child(header).child(area)
}

fn eval_spline(pts: &[[f32; 2]], x: f32) -> f32 {
    if pts.is_empty() {
        return x;
    }
    if x <= pts[0][0] {
        return pts[0][1];
    }
    if x >= pts[pts.len() - 1][0] {
        return pts[pts.len() - 1][1];
    }
    for i in 0..pts.len() - 1 {
        let p0 = pts[i];
        let p1 = pts[i + 1];
        if x <= p1[0] {
            let dx = (p1[0] - p0[0]).max(1e-5);
            let t = ((x - p0[0]) / dx).clamp(0.0, 1.0);
            // Smoothstep cubic interpolation
            let s = t * t * (3.0 - 2.0 * t);
            return (p0[1] + (p1[1] - p0[1]) * s).clamp(0.0, 1.0);
        }
    }
    pts[pts.len() - 1][1]
}
