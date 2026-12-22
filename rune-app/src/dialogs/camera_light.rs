//! Camera Settings & Light Settings Dialogs:
//! - Camera: One/Two-Node, Focal Length presets & Zoom, Depth of Field, Focus Distance, Aperture, Blur Level
//! - Light: Parallel/Spot/Point/Ambient, Color, Intensity, Cone Angle, Casts Shadows, Shadow Darkness & Diffusion.

use std::cell::Cell;

use rattlefx_engine::model::{CameraKind, Layer, LightKind, PropValue};
use rune::{Cursor, El, col, row, text};

use super::dialog_footer;
use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

const FOCAL_PRESETS: [(&str, f32); 4] = [("24mm", 24.0), ("35mm", 35.0), ("50mm", 50.0), ("85mm", 85.0)];

const LIGHT_SWATCHES: [[f64; 4]; 6] = [
    [1.0, 1.0, 1.0, 1.0],
    [1.0, 0.94, 0.84, 1.0],
    [0.82, 0.92, 1.0, 1.0],
    [1.0, 0.65, 0.40, 1.0],
    [0.45, 0.72, 1.0, 1.0],
    [0.95, 0.45, 0.82, 1.0],
];

thread_local! {
    static CAM_BLUR_LEVEL: Cell<f32> = const { Cell::new(100.0) };
    static LIGHT_SHADOW_DARKNESS: Cell<f32> = const { Cell::new(85.0) };
    static LIGHT_SHADOW_DIFFUSION: Cell<f32> = const { Cell::new(14.0) };
}

pub fn view_camera(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::CameraSettings.size()[0] - 28.0).max(260.0);
    let half = ((w - 8.0) * 0.5).floor();
    let comp_w = st.active_comp().map_or(1920.0_f32, |c| c.width as f32);
    let zoom_px = comp_w * (f.camera_focal_mm / 36.0);
    let blur_lvl = CAM_BLUR_LEVEL.with(Cell::get);

    let mut focal_pills = row().gap(5.0);
    for (i, (lbl, mm)) in FOCAL_PRESETS.iter().enumerate() {
        let mm = *mm;
        let on = (f.camera_focal_mm - mm).abs() < 0.5;
        focal_pills = focal_pills.child(
            row()
                .key(format!("dlg.cam.mm.{i}"))
                .h(22.0)
                .px(8.0)
                .radius(4.0)
                .center()
                .fill(if on { t.selection } else { t.control })
                .hover(t.control_hover)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| st.dialog_forms.camera_focal_mm = mm)
                .child(text((*lbl).to_string()).font(TY_CODE_SM).color(if on { t.accent_text } else { t.text2 })),
        );
    }

    let confirm = ui.btn("dlg.cam.ok", "Create Camera", Button::Primary).on_press(|st: &mut AppState| {
        let Some((cw, ch, dur)) = st.active_comp().map(|c| (c.width, c.height, c.duration)) else {
            st.close_dialog();
            return;
        };
        let name = st.dialog_forms.camera_name.0.text.trim().to_string();
        let name = if name.is_empty() { "Camera 1".to_string() } else { name };
        let two_node = st.dialog_forms.camera_two_node;
        let focal = st.dialog_forms.camera_focal_mm as f64;
        let zoom = cw as f64 * (focal / 36.0);
        let dof = st.dialog_forms.camera_dof;
        let aperture = st.dialog_forms.camera_aperture as f64;
        let blur = CAM_BLUR_LEVEL.with(Cell::get) as f64;

        let before = st.session.project.clone();
        let uid = st.session.project.alloc_uid();
        let mut cam = Layer::new_camera(uid, name.clone(), cw, ch, dur);
        if let Some(ref mut copts) = cam.camera {
            copts.kind = if two_node { CameraKind::TwoNode } else { CameraKind::OneNode };
            copts.zoom.value = PropValue::Scalar(zoom);
            copts.depth_of_field.value = PropValue::Bool(dof);
            copts.focus_distance.value = PropValue::Scalar(zoom);
            copts.aperture.value = PropValue::Scalar(aperture);
            copts.blur_level.value = PropValue::Scalar(blur);
        }
        cam.transform.position.value = PropValue::Vec3([cw as f64 * 0.5, ch as f64 * 0.5, -zoom]);

        if let Some(comp) = st.active_comp_mut() {
            comp.layers.insert(0, cam);
            st.session.selected_layers = vec![uid];
            st.session.history.push_snapshot("New Camera", before);
            st.session.dirty = true;
            st.notify(format!("Added Camera '{name}' ({focal:.0}mm)"));
        }
        st.close_dialog();
        st.mark_dirty();
    });

    col()
        .w(w)
        .gap(9.0)
        .child(ui.section("Camera Name & Type"))
        .child(ui.input(
            "dlg.cam.name",
            &f.camera_name.0,
            "Camera 1",
            w,
            |st: &mut AppState| &mut st.dialog_forms.camera_name.0,
        ))
        .child(ui.segmented(
            "dlg.cam.type",
            &["One-Node Camera", "Two-Node Camera"],
            usize::from(f.camera_two_node),
            w,
            |st, idx| st.dialog_forms.camera_two_node = idx == 1,
        ))
        .child(ui.section("Optics & Focal Length"))
        .child(focal_pills)
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.cam.focal",
                    "Focal",
                    Num::new(f.camera_focal_mm, 12.0, 200.0, "mm"),
                    half,
                    |st, v, _| st.dialog_forms.camera_focal_mm = v,
                ))
                .child(
                    row()
                        .w(half)
                        .h(size::FIELD_H)
                        .px(8.0)
                        .radius(size::R_FIELD)
                        .items_center()
                        .justify_between()
                        .fill(t.control)
                        .child(ui.hint("Zoom"))
                        .child(ui.code(format!("{zoom_px:.0} px"), t.text2)),
                ),
        )
        .child(ui.switch_row("dlg.cam.dof", "Enable Depth of Field", f.camera_dof, |st, on| {
            st.dialog_forms.camera_dof = on;
        }))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.cam.aperture",
                    "Aperture",
                    Num::new(f.camera_aperture, 1.0, 300.0, "px"),
                    half,
                    |st, v, _| st.dialog_forms.camera_aperture = v,
                ))
                .child(ui.num_field(
                    "dlg.cam.blur",
                    "Blur",
                    Num::new(blur_lvl, 0.0, 400.0, "%"),
                    half,
                    |_, v, _| CAM_BLUR_LEVEL.with(|c| c.set(v)),
                )),
        )
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}

pub fn view_light(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::LightSettings.size()[0] - 28.0).max(260.0);
    let half = ((w - 8.0) * 0.5).floor();
    let shadow_dark = LIGHT_SHADOW_DARKNESS.with(Cell::get);
    let shadow_diff = LIGHT_SHADOW_DIFFUSION.with(Cell::get);

    let mut swatches = row().gap(6.0).items_center();
    for (i, sc) in LIGHT_SWATCHES.iter().enumerate() {
        let c = *sc;
        let on = (f.light_color[0] - c[0]).abs() < 0.05
            && (f.light_color[1] - c[1]).abs() < 0.05
            && (f.light_color[2] - c[2]).abs() < 0.05;
        swatches = swatches.child(
            ui.color_swatch(format!("dlg.light.col.{i}"), from_srgb_f64(c), 24.0, 22.0)
                .border(if on { 2.0 } else { 1.0 }, if on { t.accent } else { t.line_strong })
                .hit()
                .on_press(move |st: &mut AppState| st.dialog_forms.light_color = c),
        );
    }

    let confirm = ui.btn("dlg.light.ok", "Create Light", Button::Primary).on_press(|st: &mut AppState| {
        let Some((cw, ch, dur)) = st.active_comp().map(|c| (c.width, c.height, c.duration)) else {
            st.close_dialog();
            return;
        };
        let name = st.dialog_forms.light_name.0.text.trim().to_string();
        let name = if name.is_empty() { "Light 1".to_string() } else { name };
        let kind = match st.dialog_forms.light_kind {
            0 => LightKind::Parallel,
            1 => LightKind::Spot,
            2 => LightKind::Point,
            _ => LightKind::Ambient,
        };
        let intensity = st.dialog_forms.light_intensity as f64;
        let cone = st.dialog_forms.light_cone_angle as f64;
        let casts = st.dialog_forms.light_casts_shadows;
        let color = st.dialog_forms.light_color;
        let dark = LIGHT_SHADOW_DARKNESS.with(Cell::get) as f64;
        let diff = LIGHT_SHADOW_DIFFUSION.with(Cell::get) as f64;

        let before = st.session.project.clone();
        let uid = st.session.project.alloc_uid();
        let mut light = Layer::new_light(uid, name.clone(), kind, cw, ch, dur);
        if let Some(ref mut lopts) = light.light {
            lopts.color.value = PropValue::Color(color);
            lopts.intensity.value = PropValue::Scalar(intensity);
            lopts.cone_angle.value = PropValue::Scalar(cone);
            lopts.casts_shadows.value = PropValue::Bool(casts);
            lopts.shadow_darkness.value = PropValue::Scalar(dark);
            lopts.shadow_diffusion.value = PropValue::Scalar(diff);
        }

        if let Some(comp) = st.active_comp_mut() {
            comp.layers.insert(0, light);
            st.session.selected_layers = vec![uid];
            st.session.history.push_snapshot("New Light", before);
            st.session.dirty = true;
            st.notify(format!("Added {:?} Light '{name}'", kind));
        }
        st.close_dialog();
        st.mark_dirty();
    });

    col()
        .w(w)
        .gap(9.0)
        .child(ui.section("Light Name & Type"))
        .child(ui.input(
            "dlg.light.name",
            &f.light_name.0,
            "Spot Light 1",
            w,
            |st: &mut AppState| &mut st.dialog_forms.light_name.0,
        ))
        .child(ui.segmented(
            "dlg.light.kind",
            &["Parallel", "Spot", "Point", "Ambient"],
            f.light_kind.min(3),
            w,
            |st, idx| st.dialog_forms.light_kind = idx,
        ))
        .child(ui.prop_row("Light Color", swatches))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.light.intensity",
                    "Intensity",
                    Num::new(f.light_intensity, 0.0, 500.0, "%"),
                    half,
                    |st, v, _| st.dialog_forms.light_intensity = v,
                ))
                .child(ui.num_field(
                    "dlg.light.cone",
                    "Cone",
                    Num::new(f.light_cone_angle, 1.0, 180.0, "°"),
                    half,
                    |st, v, _| st.dialog_forms.light_cone_angle = v,
                )),
        )
        .child(ui.switch_row("dlg.light.shadows", "Casts Ray-Traced Soft Shadows", f.light_casts_shadows, |st, on| {
            st.dialog_forms.light_casts_shadows = on;
        }))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.light.shDark",
                    "Darkness",
                    Num::new(shadow_dark, 0.0, 100.0, "%"),
                    half,
                    |_, v, _| LIGHT_SHADOW_DARKNESS.with(|c| c.set(v)),
                ))
                .child(ui.num_field(
                    "dlg.light.shDiff",
                    "Diffusion",
                    Num::new(shadow_diff, 0.0, 200.0, "px"),
                    half,
                    |_, v, _| LIGHT_SHADOW_DIFFUSION.with(|c| c.set(v)),
                )),
        )
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}
