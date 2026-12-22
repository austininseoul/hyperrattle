//! Solid Settings Dialog: Name, Width × Height, Make Comp Size button, and Color Picker.

use rattlefx_engine::model::Layer;
use rune::{El, col, row};

use super::dialog_footer;
use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

const SOLID_SWATCHES: [[f64; 4]; 8] = [
    [0.06, 0.08, 0.14, 1.0],
    [0.14, 0.28, 0.58, 1.0],
    [0.29, 0.62, 1.0, 1.0],
    [0.16, 0.72, 0.54, 1.0],
    [0.95, 0.74, 0.22, 1.0],
    [0.90, 0.30, 0.34, 1.0],
    [0.64, 0.34, 0.88, 1.0],
    [0.96, 0.97, 0.99, 1.0],
];

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::SolidSettings.size()[0] - 28.0).max(260.0);
    let half = ((w - 8.0) * 0.5).floor();
    let third = ((w - 12.0) / 3.0).floor();

    let mut swatches = row().gap(6.0).items_center();
    for (i, sc) in SOLID_SWATCHES.iter().enumerate() {
        let c = *sc;
        let on = (f.solid_color[0] - c[0]).abs() < 0.05
            && (f.solid_color[1] - c[1]).abs() < 0.05
            && (f.solid_color[2] - c[2]).abs() < 0.05;
        swatches = swatches.child(
            ui.color_swatch(format!("dlg.solid.sw.{i}"), from_srgb_f64(c), 24.0, 22.0)
                .border(if on { 2.0 } else { 1.0 }, if on { t.accent } else { t.line_strong })
                .hit()
                .on_press(move |st: &mut AppState| st.dialog_forms.solid_color = c),
        );
    }

    let confirm = ui.btn("dlg.solid.ok", "Create Solid", Button::Primary).on_press(|st: &mut AppState| {
        let Some((dur, cw, ch)) = st.active_comp().map(|c| (c.duration, c.width, c.height)) else {
            st.close_dialog();
            return;
        };
        let name = st.dialog_forms.solid_name.0.text.trim().to_string();
        let name = if name.is_empty() { "Solid 1".to_string() } else { name };
        let sw = st.dialog_forms.solid_width.clamp(16, 8192);
        let sh = st.dialog_forms.solid_height.clamp(16, 8192);
        let color = st.dialog_forms.solid_color;

        let before = st.session.project.clone();
        let uid = st.session.project.alloc_uid();
        let mut layer = Layer::new_solid(uid, name.clone(), sw, sh, color, dur);
        layer.transform.position.value = rattlefx_engine::model::PropValue::Vec3([cw as f64 * 0.5, ch as f64 * 0.5, 0.0]);
        if let Some(comp) = st.active_comp_mut() {
            comp.layers.insert(0, layer);
            st.session.selected_layers = vec![uid];
            st.session.history.push_snapshot("New Solid", before);
            st.session.dirty = true;
            st.notify(format!("Added Solid '{name}' ({sw}×{sh})"));
        }
        st.close_dialog();
        st.mark_dirty();
    });

    col()
        .w(w)
        .gap(10.0)
        .child(ui.section("Solid Name"))
        .child(ui.input(
            "dlg.solid.name",
            &f.solid_name.0,
            "Royal Blue Solid 1",
            w,
            |st: &mut AppState| &mut st.dialog_forms.solid_name.0,
        ))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.solid.w",
                    "W",
                    Num::new(f.solid_width as f32, 16.0, 8192.0, "px"),
                    half,
                    |st, v, _| st.dialog_forms.solid_width = v.round() as u32,
                ))
                .child(ui.num_field(
                    "dlg.solid.h",
                    "H",
                    Num::new(f.solid_height as f32, 16.0, 8192.0, "px"),
                    half,
                    |st, v, _| st.dialog_forms.solid_height = v.round() as u32,
                )),
        )
        .child(
            row()
                .w(w)
                .justify_between()
                .items_center()
                .child(ui.btn("dlg.solid.compSize", "Make Comp Size", Button::Secondary).on_press(|st: &mut AppState| {
                    if let Some((cw, ch)) = st.active_comp().map(|c| (c.width, c.height)) {
                        st.dialog_forms.solid_width = cw;
                        st.dialog_forms.solid_height = ch;
                    }
                }))
                .child(ui.color_swatch("dlg.solid.preview", from_srgb_f64(f.solid_color), 56.0, 24.0)),
        )
        .child(ui.section("Color"))
        .child(swatches)
        .child(
            row()
                .w(w)
                .gap(6.0)
                .child(ui.num_field(
                    "dlg.solid.r",
                    "R",
                    Num::new((f.solid_color[0] * 255.0) as f32, 0.0, 255.0, ""),
                    third,
                    |st, v, _| st.dialog_forms.solid_color[0] = (v / 255.0) as f64,
                ))
                .child(ui.num_field(
                    "dlg.solid.g",
                    "G",
                    Num::new((f.solid_color[1] * 255.0) as f32, 0.0, 255.0, ""),
                    third,
                    |st, v, _| st.dialog_forms.solid_color[1] = (v / 255.0) as f64,
                ))
                .child(ui.num_field(
                    "dlg.solid.b",
                    "B",
                    Num::new((f.solid_color[2] * 255.0) as f32, 0.0, 255.0, ""),
                    third,
                    |st, v, _| st.dialog_forms.solid_color[2] = (v / 255.0) as f64,
                )),
        )
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}
