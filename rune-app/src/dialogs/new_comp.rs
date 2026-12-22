//! New Composition & Composition Settings Dialog:
//! Name, Resolution Presets (1080p HD, 4K UHD, 720p, Square 1080, Vertical 9:16),
//! Width × Height, Frame Rate (23.976..120), Duration, and Background Color.

use rattlefx_engine::model::FrameRate;
use rune::{Cursor, El, col, row, text};

use super::dialog_footer;
use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

const COMP_PRESETS: [(&str, u32, u32, f32); 5] = [
    ("1080p HD", 1920, 1080, 30.0),
    ("4K UHD", 3840, 2160, 30.0),
    ("720p", 1280, 720, 30.0),
    ("Square", 1080, 1080, 60.0),
    ("Vertical", 1080, 1920, 30.0),
];

const FPS_PRESETS: [(&str, f32); 6] = [
    ("23.976", 23.976),
    ("24", 24.0),
    ("25", 25.0),
    ("29.97", 29.97),
    ("30", 30.0),
    ("60", 60.0),
];

const BG_SWATCHES: [[f64; 4]; 6] = [
    [0.0, 0.0, 0.0, 1.0],
    [0.04, 0.05, 0.09, 1.0],
    [0.12, 0.13, 0.16, 1.0],
    [1.0, 1.0, 1.0, 1.0],
    [0.0, 0.65, 0.25, 1.0],
    [0.06, 0.18, 0.42, 1.0],
];

pub fn view(ui: &Ui<'_>, is_settings: bool) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::NewComp.size()[0] - 28.0).max(260.0);
    let half = ((w - 8.0) * 0.5).floor();

    let mut preset_row = row().w(w).gap(4.0).flex_wrap();
    for (pi, (lbl, pw, ph, pfps)) in COMP_PRESETS.iter().enumerate() {
        let on = f.comp_width == *pw && f.comp_height == *ph;
        let (pw, ph, pfps) = (*pw, *ph, *pfps);
        preset_row = preset_row.child(
            row()
                .key(format!("dlg.comp.preset.{pi}"))
                .h(24.0)
                .px(8.0)
                .radius(4.0)
                .center()
                .fill(if on { t.selection } else { t.control })
                .hover(if on { t.selection } else { t.control_hover })
                .border(1.0, if on { t.accent } else { t.line })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.dialog_forms.comp_width = pw;
                    st.dialog_forms.comp_height = ph;
                    st.dialog_forms.comp_fps = pfps;
                })
                .child(text((*lbl).to_string()).font(TY_SMALL_MED).color(if on { t.accent_text } else { t.text2 })),
        );
    }

    let mut fps_row = row().w(w).gap(4.0).items_center();
    for (fi, (lbl, rate)) in FPS_PRESETS.iter().enumerate() {
        let rate = *rate;
        let on = (f.comp_fps - rate).abs() < 0.05;
        fps_row = fps_row.child(
            row()
                .key(format!("dlg.comp.fps.{fi}"))
                .h(22.0)
                .px(7.0)
                .radius(4.0)
                .center()
                .fill(if on { t.selection } else { t.control })
                .hover(t.control_hover)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| st.dialog_forms.comp_fps = rate)
                .child(text((*lbl).to_string()).font(TY_CODE_SM).color(if on { t.accent_text } else { t.text2 })),
        );
    }

    let mut bg_row = row().gap(6.0).items_center();
    for (si, col_arr) in BG_SWATCHES.iter().enumerate() {
        let c = *col_arr;
        let on = (f.comp_bg[0] - c[0]).abs() < 0.04 && (f.comp_bg[1] - c[1]).abs() < 0.04 && (f.comp_bg[2] - c[2]).abs() < 0.04;
        bg_row = bg_row.child(
            ui.color_swatch(format!("dlg.comp.bg.{si}"), from_srgb_f64(c), 24.0, 22.0)
                .border(if on { 2.0 } else { 1.0 }, if on { t.accent } else { t.line_strong })
                .hit()
                .on_press(move |st: &mut AppState| st.dialog_forms.comp_bg = c),
        );
    }

    let confirm_label = if is_settings { "Apply Settings" } else { "Create Composition" };
    let confirm = ui
        .btn("dlg.comp.confirm", confirm_label, Button::Primary)
        .on_press(move |st: &mut AppState| {
            let name = st.dialog_forms.comp_name.0.text.trim().to_string();
            let name = if name.is_empty() { "Comp 1".to_string() } else { name };
            let cw = st.dialog_forms.comp_width.clamp(16, 8192);
            let ch = st.dialog_forms.comp_height.clamp(16, 8192);
            let fps = FrameRate::from_f64((st.dialog_forms.comp_fps as f64).clamp(1.0, 240.0));
            let dur = (st.dialog_forms.comp_duration as f64).clamp(0.1, 3600.0);
            let bg = st.dialog_forms.comp_bg;

            let before = st.session.project.clone();
            if is_settings {
                if let Some(c) = st.active_comp_mut() {
                    c.name = name.clone();
                    c.width = cw;
                    c.height = ch;
                    c.frame_rate = fps;
                    c.duration = dur;
                    c.work_area_duration = c.work_area_duration.min(dur).max(0.1);
                    c.bg_color = bg;
                }
                st.session.history.push_snapshot("Composition Settings", before);
                st.notify(format!("Updated '{name}' ({cw}×{ch})"));
            } else {
                let id = st.session.project.create_comp(name.clone(), cw, ch, fps, dur);
                if let Some(c) = st.session.project.comp_by_id_mut(id) {
                    c.bg_color = bg;
                }
                st.session.project.active_comp_id = Some(id);
                st.session.selected_layers.clear();
                st.session.current_time = 0.0;
                st.session.history.push_snapshot("New Composition", before);
                st.notify(format!("Created '{name}' ({cw}×{ch} @ {:.2} fps)", fps.as_f64()));
            }
            st.session.dirty = true;
            st.close_dialog();
            st.mark_dirty();
        });

    col()
        .w(w)
        .gap(10.0)
        .child(ui.section("Composition Name"))
        .child(ui.input(
            "dlg.comp.name",
            &f.comp_name.0,
            "Comp 1",
            w,
            |st: &mut AppState| &mut st.dialog_forms.comp_name.0,
        ))
        .child(ui.section("Preset"))
        .child(preset_row)
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.comp.width",
                    "Width",
                    Num::new(f.comp_width as f32, 16.0, 8192.0, "px"),
                    half,
                    |st, v, _| st.dialog_forms.comp_width = v.round() as u32,
                ))
                .child(ui.num_field(
                    "dlg.comp.height",
                    "Height",
                    Num::new(f.comp_height as f32, 16.0, 8192.0, "px"),
                    half,
                    |st, v, _| st.dialog_forms.comp_height = v.round() as u32,
                )),
        )
        .child(ui.section("Frame Rate & Duration"))
        .child(fps_row)
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.comp.fpsNum",
                    "FPS",
                    Num::new(f.comp_fps, 1.0, 120.0, "fps").step(0.5, 3),
                    half,
                    |st, v, _| st.dialog_forms.comp_fps = v,
                ))
                .child(ui.num_field(
                    "dlg.comp.duration",
                    "Duration",
                    Num::new(f.comp_duration, 0.5, 600.0, "s").step(0.5, 2),
                    half,
                    |st, v, _| st.dialog_forms.comp_duration = v,
                )),
        )
        .child(ui.prop_row("Background Color", bg_row))
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}
