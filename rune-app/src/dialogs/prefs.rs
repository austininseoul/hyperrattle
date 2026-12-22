//! Preferences Dialog: Theme Palette (Dark/Medium/Gray/Light), UI Scale, Bits per Channel
//! (8/16/32 HDR), Working Color Space, Auto-Save, RAM Cache, and Reduce Motion.

use std::cell::Cell;

use rattlefx_engine::model::ColorSpace;
use rune::{El, col, row};
use serde_json::json;

use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::Palette;

thread_local! {
    static UI_SCALE_IDX: Cell<usize> = const { Cell::new(1) }; // 0=90%, 1=100%, 2=110%, 3=125%
    static AUTOSAVE_ON: Cell<bool> = const { Cell::new(true) };
    static AUTOSAVE_MINS: Cell<f32> = const { Cell::new(5.0) };
    static RAM_CACHE_MB: Cell<f32> = const { Cell::new(2048.0) };
}

pub fn view(ui: &Ui<'_>) -> El {
    let st = ui.s;
    let w = (DialogKind::Preferences.size()[0] - 28.0).max(280.0);
    let half = ((w - 8.0) * 0.5).floor();

    let pal_idx = Palette::ALL.iter().position(|&p| p == st.palette).unwrap_or(0);
    let bpc_idx = match st.session.project.bits_per_channel {
        8 => 0,
        16 => 1,
        _ => 2,
    };
    let cs_idx = ColorSpace::ALL
        .iter()
        .position(|&c| c == st.session.project.color_space)
        .unwrap_or(0);

    let scale_idx = UI_SCALE_IDX.with(Cell::get);
    let autosave = AUTOSAVE_ON.with(Cell::get);
    let autosave_m = AUTOSAVE_MINS.with(Cell::get);
    let ram_mb = RAM_CACHE_MB.with(Cell::get);

    col()
        .w(w)
        .gap(9.0)
        .child(ui.section("Appearance & Theme"))
        .child(ui.segmented(
            "dlg.prefs.palette",
            &["Dark", "Medium", "Gray", "Light"],
            pal_idx,
            w,
            |st, idx| {
                st.palette = Palette::ALL[idx.min(3)];
                st.notify(format!("Theme: {}", st.palette.label()));
            },
        ))
        .child(ui.prop_row(
            "Interface Scale",
            ui.segmented("dlg.prefs.scale", &["90%", "100%", "110%", "125%"], scale_idx, 210.0, |st, idx| {
                UI_SCALE_IDX.with(|c| c.set(idx));
                let pct = [90, 100, 110, 125][idx.min(3)];
                st.notify(format!("UI Scale: {pct}%"));
            }),
        ))
        .child(ui.switch_row("dlg.prefs.reduceMotion", "Reduce UI Motion Animations", st.reduce_motion, |st, on| {
            st.reduce_motion = on;
        }))
        .child(ui.hr())
        .child(ui.section("Color Management & Precision"))
        .child(ui.segmented(
            "dlg.prefs.bpc",
            &["8-bit / ch", "16-bit / ch", "32-bit Float HDR"],
            bpc_idx,
            w,
            |st, idx| {
                let bpc = [8u8, 16u8, 32u8][idx.min(2)];
                let _ = st.session.project.set_bits_per_channel(bpc);
                st.mark_dirty();
                st.notify(format!("Working depth: {bpc}-bit per channel"));
            },
        ))
        .child(ui.segmented(
            "dlg.prefs.colorSpace",
            &["sRGB", "Linear", "ACEScg", "Rec.709"],
            cs_idx,
            w,
            |st, idx| {
                st.session.project.color_space = ColorSpace::ALL[idx.min(3)];
                st.mark_dirty();
                st.notify(format!("Working Color Space: {}", st.session.project.color_space.name()));
            },
        ))
        .child(ui.hr())
        .child(ui.section("Auto-Save & RAM Cache"))
        .child(ui.switch_row("dlg.prefs.autoSave", "Enable Auto-Save", autosave, |st, on| {
            AUTOSAVE_ON.with(|c| c.set(on));
            st.run_command("prefs.autoSave", json!({ "enabled": on }));
        }))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.prefs.autoMins",
                    "Every",
                    Num::new(autosave_m, 1.0, 60.0, "min"),
                    half,
                    |st, v, _| {
                        AUTOSAVE_MINS.with(|c| c.set(v));
                        st.run_command("prefs.autoSave", json!({ "intervalMinutes": v as i64 }));
                    },
                ))
                .child(ui.num_field(
                    "dlg.prefs.ramCache",
                    "RAM",
                    Num::new(ram_mb, 256.0, 32768.0, "MB").step(256.0, 0),
                    half,
                    |st, v, _| {
                        RAM_CACHE_MB.with(|c| c.set(v));
                        st.run_command("prefs.memory", json!({ "ramCacheMb": v as i64 }));
                    },
                )),
        )
        .child(ui.hr())
        .child(
            row()
                .w(w)
                .justify_end()
                .child(ui.btn("dlg.prefs.done", "Done", Button::Primary).on_press(|st: &mut AppState| st.close_dialog())),
        )
}
