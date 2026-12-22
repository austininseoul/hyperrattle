//! Composition Viewer (Stage):
//! - GPU-tiled rendered composition frame (`s.stage_pixels` or Snapshot comparison)
//! - Optional rulers, safe margins (80% Title + 90% Action), proportional grid, ROI box
//! - Interactive layer bounding box, 8 scale handles, anchor point crosshair, motion path Bezier curve,
//!   mask vertices, and puppet pins
//! - Delegates stage pointer drags cleanly to `crate::tools::on_stage_drag`
//! - Full bottom Composition Viewer Bar (Magnification, Resolution, ROI, Grid/Rulers/Safe Margins,
//!   Checkerboard, Channel RGB/R/G/B/A, Exposure EV, Snapshot, 3D Camera View, Wireframes).

use rattlefx_engine::render3d::CameraView;
use rune::{
    Cursor, Drag, El, ImageFilter, LineCap, MagnifyEvent, PointerEvent, Shape, SurfaceFit, Tx,
    WheelEvent, canvas, col, el, row, text,
};

use crate::state::{AppState, Rect, ToolId, ViewerChannel};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, alpha};
use crate::ui::number::Num;
use crate::ui::tokens::*;

/// Computes the rendered composition rectangle inside the viewer viewport (`vp_w x vp_h`).
pub fn comp_display_rect(st: &AppState, vp_w: f32, vp_h: f32) -> (Rect, f32) {
    let (cw, ch) = st.active_comp().map_or((1920.0_f32, 1080.0_f32), |c| (c.width as f32, c.height as f32));
    let pad = 24.0;
    let fit_scale = ((vp_w - pad).max(16.0) / cw.max(1.0)).min((vp_h - pad).max(16.0) / ch.max(1.0)).clamp(0.05, 4.0);
    let scale = if st.viewer.fit { fit_scale } else { st.viewer.zoom.clamp(0.1, 8.0) };
    let dw = (cw * scale).round();
    let dh = (ch * scale).round();
    let dx = ((vp_w - dw) * 0.5 + st.viewer.pan[0]).round();
    let dy = ((vp_h - dh) * 0.5 + st.viewer.pan[1]).round();
    (Rect::new(dx, dy, dw, dh), scale)
}

/// Renders the Composition Viewer + bottom viewer control bar.
pub fn view(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let st = ui.s;
    let bar_h = size::VIEWER_BAR_H;
    let ruler = if st.viewer.rulers { size::RULER } else { 0.0 };
    let vp_w = (r.w - ruler).max(40.0);
    let vp_h = (r.h - bar_h - ruler).max(40.0);

    let (comp_rect, scale) = comp_display_rect(st, vp_w, vp_h);
    let (cw, ch) = st.active_comp().map_or((1920.0_f32, 1080.0_f32), |c| (c.width as f32, c.height as f32));

    let active_pixels = if st.viewer.show_snapshot {
        st.viewer.snapshot_pixels.as_ref().unwrap_or(&st.stage_pixels)
    } else {
        &st.stage_pixels
    };

    // Build crisp vector overlays (safe margins, grid, ROI, selection box, motion path, masks, puppet pins).
    let mut overlay = Shape::new();

    // Composition border
    overlay = overlay.stroke_with(
        vec![
            [comp_rect.x, comp_rect.y],
            [comp_rect.right(), comp_rect.y],
            [comp_rect.right(), comp_rect.bottom()],
            [comp_rect.x, comp_rect.bottom()],
        ],
        true,
        1.0,
        LineCap::Butt,
        t.line_strong,
    );

    // Safe Margins (90% Action Safe + 80% Title Safe + Center Crosshair)
    if st.viewer.safe_margins {
        let safe_col = alpha(t.accent_text, 0.55);
        for inset in [0.05_f32, 0.10_f32] {
            let x0 = comp_rect.x + comp_rect.w * inset;
            let y0 = comp_rect.y + comp_rect.h * inset;
            let x1 = comp_rect.right() - comp_rect.w * inset;
            let y1 = comp_rect.bottom() - comp_rect.h * inset;
            overlay = overlay.stroke_with(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]], true, 1.0, LineCap::Butt, safe_col);
        }
        let cx = comp_rect.x + comp_rect.w * 0.5;
        let cy = comp_rect.y + comp_rect.h * 0.5;
        overlay = overlay
            .line([cx - 8.0, cy], [cx + 8.0, cy], 1.0, LineCap::Butt, safe_col)
            .line([cx, cy - 8.0], [cx, cy + 8.0], 1.0, LineCap::Butt, safe_col);
    }

    // Proportional Grid
    if st.viewer.grid || st.viewer.percentage_guides {
        let gcol = alpha(t.text3, 0.35);
        let divs = if st.viewer.percentage_guides { 4 } else { 8 };
        for i in 1..divs {
            let frac = i as f32 / divs as f32;
            let gx = comp_rect.x + comp_rect.w * frac;
            let gy = comp_rect.y + comp_rect.h * frac;
            overlay = overlay
                .line([gx, comp_rect.y], [gx, comp_rect.bottom()], 1.0, LineCap::Butt, gcol)
                .line([comp_rect.x, gy], [comp_rect.right(), gy], 1.0, LineCap::Butt, gcol);
        }
    }

    // Region of Interest
    if st.viewer.roi_enabled {
        let [rx, ry, rw, rh] = st.viewer.roi;
        let x0 = comp_rect.x + rx * comp_rect.w;
        let y0 = comp_rect.y + ry * comp_rect.h;
        let x1 = x0 + rw * comp_rect.w;
        let y1 = y0 + rh * comp_rect.h;
        overlay = overlay.stroke_with(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]], true, 1.5, LineCap::Butt, KEYFRAME_GOLD);
    }

    // Selected layer bounding box, 8 scale handles, anchor crosshair, motion path, masks, and puppet pins
    if let Some(layer) = st.selected_layer() {
        let time = st.session.current_time;
        let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([cw as f64 * 0.5, ch as f64 * 0.5, 0.0]);
        let scl = layer.transform.scale.eval_at(time).as_vec3().unwrap_or([100.0, 100.0, 100.0]);
        let lx = comp_rect.x + pos[0] as f32 * scale;
        let ly = comp_rect.y + pos[1] as f32 * scale;

        let [lw_px, lh_px] = layer.solid_size.map(|s| [s[0] as f32, s[1] as f32]).unwrap_or([cw * 0.42, ch * 0.24]);
        let hw = (lw_px * (scl[0].abs() as f32 / 100.0) * scale * 0.5).clamp(20.0, comp_rect.w * 0.65);
        let hh = (lh_px * (scl[1].abs() as f32 / 100.0) * scale * 0.5).clamp(16.0, comp_rect.h * 0.65);

        if st.viewer.show_handles {
            let box_col = t.accent;
            overlay = overlay.stroke_with(
                vec![[lx - hw, ly - hh], [lx + hw, ly - hh], [lx + hw, ly + hh], [lx - hw, ly + hh]],
                true,
                1.2,
                LineCap::Butt,
                box_col,
            );
            // 8 scale handles
            for [hx, hy] in [
                [lx - hw, ly - hh],
                [lx, ly - hh],
                [lx + hw, ly - hh],
                [lx + hw, ly],
                [lx + hw, ly + hh],
                [lx, ly + hh],
                [lx - hw, ly + hh],
                [lx - hw, ly],
            ] {
                overlay = overlay.rect([hx - 3.5, hy - 3.5, 7.0, 7.0], t.knob);
            }
            // Anchor point crosshair
            overlay = overlay
                .line([lx - 7.0, ly], [lx + 7.0, ly], 1.2, LineCap::Round, KEYFRAME_GOLD)
                .line([lx, ly - 7.0], [lx, ly + 7.0], 1.2, LineCap::Round, KEYFRAME_GOLD);
        }

        // Keyframed Motion Path Bezier curve
        if st.viewer.show_motion_paths && layer.transform.position.keyframes.len() >= 2 {
            let kfs = &layer.transform.position.keyframes;
            let t0 = kfs.first().map_or(0.0, |k| k.time);
            let t1 = kfs.last().map_or(1.0, |k| k.time);
            let samples = layer.transform.position.sample_value_curve(t0, t1, 48);
            let path_pts: Vec<[f32; 2]> = samples
                .iter()
                .filter_map(|(_, v)| v.as_vec2().map(|p| [comp_rect.x + p[0] as f32 * scale, comp_rect.y + p[1] as f32 * scale]))
                .collect();
            if path_pts.len() >= 2 {
                overlay = overlay.stroke_with(path_pts, false, 1.4, LineCap::Round, alpha(t.accent_text, 0.85));
            }
            for kf in kfs {
                if let Some(p) = kf.value.as_vec2() {
                    let kx = comp_rect.x + p[0] as f32 * scale;
                    let ky = comp_rect.y + p[1] as f32 * scale;
                    overlay = overlay.rect([kx - 3.0, ky - 3.0, 6.0, 6.0], KEYFRAME_GOLD);
                }
            }
        }

        // Vector Masks overlay
        if st.viewer.show_masks {
            for mask in &layer.masks {
                if let Some(path) = mask.path.eval_at(time).as_path()
                    && path.vertices.len() >= 2
                {
                    let mc = rgba(
                        (mask.color[0].clamp(0.0, 1.0) * 255.0) as u8,
                        (mask.color[1].clamp(0.0, 1.0) * 255.0) as u8,
                        (mask.color[2].clamp(0.0, 1.0) * 255.0) as u8,
                        0.9,
                    );
                    let pts: Vec<[f32; 2]> = path
                        .vertices
                        .iter()
                        .map(|v| [comp_rect.x + v.pos[0] as f32 * scale, comp_rect.y + v.pos[1] as f32 * scale])
                        .collect();
                    overlay = overlay.stroke_with(pts.clone(), path.closed, 1.4, LineCap::Round, mc);
                    for p in pts {
                        overlay = overlay.rect([p[0] - 2.5, p[1] - 2.5, 5.0, 5.0], mc);
                    }
                }
            }
        }

        // Puppet Pins overlay
        if let Some(ref puppet) = layer.puppet {
            for pin in &puppet.pins {
                let p = pin.position.eval_at(time).as_vec2().unwrap_or([0.0, 0.0]);
                let px = comp_rect.x + p[0] as f32 * scale;
                let py = comp_rect.y + p[1] as f32 * scale;
                overlay = overlay.rect([px - 4.0, py - 4.0, 8.0, 8.0], KEYFRAME_GOLD);
            }
        }
    }

    let cursor = match st.tool {
        ToolId::Hand => Cursor::Grab,
        ToolId::Zoom => Cursor::ZoomIn,
        ToolId::Type => Cursor::Text,
        ToolId::Pen | ToolId::Shape | ToolId::Brush | ToolId::PuppetPin => Cursor::Crosshair,
        _ => Cursor::Default,
    };

    let stage_box = el()
        .key("viewer.comp")
        .w(vp_w)
        .h(vp_h)
        .fill(t.stage)
        .cursor(cursor)
        .hit()
        .on_drag(move |st: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            crate::tools::on_stage_drag(st, d, tx, comp_rect);
        })
        .on_wheel(|st: &mut AppState, ev: WheelEvent, _| {
            if ev.precise {
                st.viewer.pan[0] += ev.dx;
                st.viewer.pan[1] += ev.dy;
            } else {
                st.viewer.fit = false;
                let factor = if ev.dy > 0.0 { 1.12 } else { 1.0 / 1.12 };
                st.viewer.zoom = (st.viewer.zoom * factor).clamp(0.125, 8.0);
            }
            true
        })
        .on_magnify(|st: &mut AppState, ev: MagnifyEvent, _| {
            st.viewer.fit = false;
            st.viewer.zoom = (st.viewer.zoom * (1.0 + ev.delta)).clamp(0.125, 8.0);
            true
        })
        .on_pointer_move_local(move |st: &mut AppState, ev: PointerEvent, _| {
            let cx = (ev.x - comp_rect.x) / scale.max(1e-4);
            let cy = (ev.y - comp_rect.y) / scale.max(1e-4);
            st.viewer.last_pointer_comp = Some([cx, cy]);
            if let Some(ref frame) = st.stage_frame {
                let sx = (cx * st.session.resolution_scale).round() as i32;
                let sy = (cy * st.session.resolution_scale).round() as i32;
                st.viewer.last_sample_rgba = Some(frame.color.get_pixel(sx, sy));
            }
        })
        .child(
            el().key("viewer.comp.frame")
                .absolute(comp_rect.x, comp_rect.y)
                .size(comp_rect.w, comp_rect.h)
                .shadow(6.0, 20.0, t.shadow)
                .image_filter(if scale >= 2.0 { ImageFilter::Nearest } else { ImageFilter::Linear })
                .pixels_fit(active_pixels, SurfaceFit::Stretch)
                .inert(),
        )
        .child(el().w(vp_w).h(vp_h).inert().child(canvas(overlay)));

    // Wrap with optional top/left rulers
    let viewport = if st.viewer.rulers {
        let top_ruler = ruler_bar_h(ui, vp_w, comp_rect.x, scale);
        let left_ruler = ruler_bar_v(ui, vp_h, comp_rect.y, scale);
        col()
            .w(r.w)
            .h(r.h - bar_h)
            .child(
                row()
                    .w(r.w)
                    .h(ruler)
                    .child(el().size(ruler, ruler).fill(t.chrome).border_sides([0.0, 1.0, 1.0, 0.0], t.line))
                    .child(top_ruler),
            )
            .child(row().w(r.w).h(vp_h).child(left_ruler).child(stage_box))
    } else {
        stage_box
    };

    col()
        .key("panel.Composition")
        .w(r.w)
        .h(r.h)
        .child(viewport)
        .child(viewer_bar(ui, r.w, bar_h, scale))
}

fn ruler_bar_h(ui: &Ui<'_>, w: f32, origin_x: f32, scale: f32) -> El {
    let t = ui.t;
    let mut s = Shape::new();
    let step_px = (100.0 * scale).max(24.0);
    let mut x = origin_x.rem_euclid(step_px);
    while x < w {
        s = s.line([x, 10.0], [x, size::RULER], 1.0, LineCap::Butt, t.text3);
        x += step_px;
    }
    el().w(w)
        .h(size::RULER)
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(canvas(s))
}

fn ruler_bar_v(ui: &Ui<'_>, h: f32, origin_y: f32, scale: f32) -> El {
    let t = ui.t;
    let mut s = Shape::new();
    let step_px = (100.0 * scale).max(24.0);
    let mut y = origin_y.rem_euclid(step_px);
    while y < h {
        s = s.line([10.0, y], [size::RULER, y], 1.0, LineCap::Butt, t.text3);
        y += step_px;
    }
    el().w(size::RULER)
        .h(h)
        .fill(t.chrome)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .child(canvas(s))
}

/// Bottom Composition Viewer control bar.
fn viewer_bar(ui: &Ui<'_>, w: f32, h: f32, effective_scale: f32) -> El {
    let t = ui.t;
    let st = ui.s;

    let zoom_label = if st.viewer.fit {
        format!("Fit ({:.0}%)", effective_scale * 100.0)
    } else {
        format!("{:.0}%", st.viewer.zoom * 100.0)
    };
    let zoom_btn = row()
        .key("viewer.zoom")
        .h(22.0)
        .px(7.0)
        .radius(4.0)
        .center()
        .fill(t.control)
        .hover(t.control_hover)
        .cursor(Cursor::Pointer)
        .hit()
        .on_press(|st: &mut AppState| {
            if st.viewer.fit {
                st.viewer.fit = false;
                st.viewer.zoom = 1.0;
            } else if st.viewer.zoom < 1.5 {
                st.viewer.zoom = 2.0;
            } else {
                st.viewer.fit = true;
                st.viewer.pan = [0.0, 0.0];
            }
        })
        .child(text(zoom_label).font(TY_SMALL_MED).color(t.text));

    let res_label = if st.session.resolution_scale >= 0.99 {
        "Full"
    } else if st.session.resolution_scale >= 0.49 {
        "Half"
    } else if st.session.resolution_scale >= 0.32 {
        "Third"
    } else {
        "Quarter"
    };
    let res_btn = row()
        .key("viewer.resolution")
        .h(22.0)
        .px(7.0)
        .radius(4.0)
        .center()
        .fill(t.control)
        .hover(t.control_hover)
        .cursor(Cursor::Pointer)
        .hit()
        .on_press(|st: &mut AppState| {
            st.session.resolution_scale = if st.session.resolution_scale >= 0.99 {
                0.5
            } else if st.session.resolution_scale >= 0.49 {
                0.333
            } else if st.session.resolution_scale >= 0.32 {
                0.25
            } else {
                1.0
            };
            st.render_stage_pixels();
        })
        .child(text(res_label.to_string()).font(TY_SMALL_MED).color(t.text));

    let chan_col = match st.viewer.channel {
        ViewerChannel::Rgb => t.text,
        ViewerChannel::Red => AXIS_X,
        ViewerChannel::Green => AXIS_Y,
        ViewerChannel::Blue => AXIS_Z,
        ViewerChannel::Alpha => t.accent_text,
    };
    let chan_btn = row()
        .key("viewer.channel")
        .h(22.0)
        .px(7.0)
        .radius(4.0)
        .center()
        .fill(t.control)
        .hover(t.control_hover)
        .cursor(Cursor::Pointer)
        .hit()
        .on_press(|st: &mut AppState| {
            st.viewer.channel = st.viewer.channel.next();
            st.refresh_stage_display();
        })
        .child(text(st.viewer.channel.label().to_string()).font(TY_SMALL_MED).color(chan_col));

    let cam_label = camera_view_label(st.viewer.camera_view);
    let cam_btn = row()
        .key("viewer.cameraView")
        .h(22.0)
        .px(7.0)
        .radius(4.0)
        .center()
        .fill(t.control)
        .hover(t.control_hover)
        .cursor(Cursor::Pointer)
        .hit()
        .on_press(|st: &mut AppState| {
            st.viewer.camera_view = next_camera_view(st.viewer.camera_view);
            st.render_stage_pixels();
        })
        .child(text(cam_label.to_string()).font(TY_SMALL_MED).color(t.text));

    let left_group = row()
        .gap(5.0)
        .items_center()
        .child(zoom_btn)
        .child(res_btn)
        .child(
            ui.icon_btn_sm("viewer.roi", &icons::ROI, "Region of Interest", Look::on(st.viewer.roi_enabled))
                .on_press(|st: &mut AppState| st.viewer.roi_enabled = !st.viewer.roi_enabled),
        )
        .child(
            ui.icon_btn_sm("viewer.safeMargins", &icons::SAFE_MARGINS, "Title/Action Safe Margins", Look::on(st.viewer.safe_margins))
                .on_press(|st: &mut AppState| st.viewer.safe_margins = !st.viewer.safe_margins),
        )
        .child(
            ui.icon_btn_sm("viewer.grid", &icons::GRID, "Proportional Grid", Look::on(st.viewer.grid))
                .on_press(|st: &mut AppState| st.viewer.grid = !st.viewer.grid),
        )
        .child(
            ui.icon_btn_sm("viewer.rulers", &icons::RULER, "Rulers (Ctrl+R)", Look::on(st.viewer.rulers))
                .on_press(|st: &mut AppState| st.viewer.rulers = !st.viewer.rulers),
        )
        .child(
            ui.icon_btn_sm(
                "viewer.checkerboard",
                &icons::CHECKERBOARD,
                "Toggle Transparency Grid",
                Look::on(st.viewer.transparency_grid),
            )
            .on_press(|st: &mut AppState| {
                st.viewer.transparency_grid = !st.viewer.transparency_grid;
                st.refresh_stage_display();
            }),
        );

    let right_group = row()
        .gap(5.0)
        .items_center()
        .child(chan_btn)
        .child(ui.num_field(
            "viewer.exposure",
            "EV",
            Num::new(st.viewer.exposure, -6.0, 6.0, "").step(0.25, 2),
            66.0,
            |st, v, _| {
                st.viewer.exposure = v;
                st.refresh_stage_display();
            },
        ))
        .child(
            ui.icon_btn_sm("viewer.takeSnapshot", &icons::SNAPSHOT, "Take Snapshot", Look::Idle)
                .on_press(|st: &mut AppState| st.take_snapshot()),
        )
        .child(
            ui.icon_btn_sm(
                "viewer.showSnapshot",
                &icons::EYE,
                "Show Snapshot",
                if st.viewer.snapshot_pixels.is_none() { Look::Disabled } else { Look::on(st.viewer.show_snapshot) },
            )
            .on_press(|st: &mut AppState| {
                if st.viewer.snapshot_pixels.is_some() {
                    st.viewer.show_snapshot = !st.viewer.show_snapshot;
                }
            }),
        )
        .child(cam_btn)
        .child(
            ui.icon_btn_sm("viewer.wireframes", &icons::WIREFRAME, "3D Wireframes", Look::on(st.viewer.show_wireframes))
                .on_press(|st: &mut AppState| {
                    st.viewer.show_wireframes = !st.viewer.show_wireframes;
                    st.render_stage_pixels();
                }),
        );

    row()
        .key("viewer.bar")
        .w(w)
        .h(h)
        .px(8.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(left_group)
        .child(right_group)
}

fn camera_view_label(v: CameraView) -> &'static str {
    match v {
        CameraView::ActiveCamera => "Active Camera",
        CameraView::Front => "Front",
        CameraView::Left => "Left",
        CameraView::Top => "Top",
        CameraView::Back => "Back",
        CameraView::Right => "Right",
        CameraView::Bottom => "Bottom",
        CameraView::Custom1 => "Custom View 1",
        CameraView::Custom2 => "Custom View 2",
        CameraView::Custom3 => "Custom View 3",
    }
}

fn next_camera_view(v: CameraView) -> CameraView {
    match v {
        CameraView::ActiveCamera => CameraView::Custom1,
        CameraView::Custom1 => CameraView::Custom2,
        CameraView::Custom2 => CameraView::Custom3,
        CameraView::Custom3 => CameraView::Top,
        CameraView::Top => CameraView::Front,
        CameraView::Front => CameraView::Left,
        CameraView::Left => CameraView::Right,
        CameraView::Right => CameraView::Back,
        CameraView::Back => CameraView::Bottom,
        CameraView::Bottom => CameraView::ActiveCamera,
    }
}
