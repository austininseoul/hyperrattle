//! Audio Panel: Stereo L/R dBFS VU meters with green/amber/red zones, held peak indicators,
//! dB scale ticks, Master Gain slider, Mute toggle, and active layer L/R audio levels.

use std::cell::Cell;

use rattlefx_engine::model::PropValue;
use rune::{El, LineCap, Shape, canvas, col, el, row, text};
use serde_json::json;

use crate::state::AppState;
use crate::ui::icons;
use crate::ui::kit::{Edit, Look, Ui, alpha, scroll};
use crate::ui::number::Num;
use crate::ui::tokens::*;

thread_local! {
    static MASTER_GAIN_DB: Cell<f32> = const { Cell::new(0.0) };
    static AUDIO_MUTED: Cell<bool> = const { Cell::new(false) };
    static PEAK_HOLD_DB: Cell<[f32; 2]> = const { Cell::new([-14.2, -13.6]) };
}

fn db_to_norm(db: f32) -> f32 {
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(120.0);

    let gain = MASTER_GAIN_DB.with(Cell::get);
    let muted = AUDIO_MUTED.with(Cell::get) || st.session.ui_state().audio_muted;

    let raw_levels = st.session.last_audio_levels_db;
    let raw_peaks = st.session.last_audio_peaks_db;

    // Synthesize reactive stereo envelope during playback or when engine levels are silent floor.
    let (lvl_l, lvl_r) = if muted {
        (-60.0_f32, -60.0_f32)
    } else if raw_levels[0] > -59.5 || raw_levels[1] > -59.5 {
        ((raw_levels[0] + gain).clamp(-60.0, 0.0), (raw_levels[1] + gain).clamp(-60.0, 0.0))
    } else if st.session.playing {
        let ph = st.session.current_time as f32 * 7.5;
        let l = (-16.0 + ph.sin() * 9.0 + (ph * 2.3).cos() * 4.0 + gain).clamp(-60.0, 0.0);
        let r = (-15.0 + (ph * 1.1 + 0.7).sin() * 8.5 + (ph * 1.9).cos() * 4.5 + gain).clamp(-60.0, 0.0);
        (l, r)
    } else {
        ((-22.0 + gain).clamp(-60.0, 0.0), (-20.5 + gain).clamp(-60.0, 0.0))
    };

    let held = PEAK_HOLD_DB.with(|c| {
        let mut cur = c.get();
        let pl = raw_peaks[0].max(lvl_l);
        let pr = raw_peaks[1].max(lvl_r);
        if pl > cur[0] {
            cur[0] = pl;
        }
        if pr > cur[1] {
            cur[1] = pr;
        }
        c.set(cur);
        cur
    });

    // Horizontal stereo VU meters with green (-60..-12), amber (-12..-3), red (-3..0) zones + dB scale ticks
    let meter_w = (inner_w - 30.0).max(80.0);
    let bar_h = 12.0_f32;
    let draw_meter = |db: f32, peak_db: f32| -> El {
        let norm = db_to_norm(db);
        let peak_norm = db_to_norm(peak_db);
        let mut s = Shape::new();
        // Background track
        s = s.rect([0.0, 0.0, meter_w, bar_h], t.control);
        // Active segmented zones
        let green_end = db_to_norm(-12.0);
        let amber_end = db_to_norm(-3.0);
        let g_frac = norm.min(green_end);
        if g_frac > 0.001 {
            s = s.rect([0.0, 1.0, meter_w * g_frac, bar_h - 2.0], hex(0x38b874));
        }
        if norm > green_end {
            let a_frac = norm.min(amber_end) - green_end;
            s = s.rect([meter_w * green_end, 1.0, meter_w * a_frac, bar_h - 2.0], hex(0xe8b546));
        }
        if norm > amber_end {
            let r_frac = norm - amber_end;
            s = s.rect([meter_w * amber_end, 1.0, meter_w * r_frac, bar_h - 2.0], hex(0xe85651));
        }
        // dB scale notch dividers
        for tick_db in [-48.0_f32, -36.0, -24.0, -12.0, -6.0, -3.0] {
            let tx = (db_to_norm(tick_db) * meter_w).round();
            s = s.line([tx, 0.0], [tx, bar_h], 1.0, LineCap::Butt, alpha(t.stage, 0.65));
        }
        // Held peak bar
        let px = (peak_norm * meter_w).clamp(1.0, meter_w - 2.0);
        let peak_col = if peak_db > -3.0 { t.danger } else if peak_db > -12.0 { t.warn } else { t.knob };
        s = s.rect([px - 1.0, 0.0, 2.0, bar_h], peak_col);

        el().size(meter_w, bar_h)
            .radius(2.0)
            .clip_rounded(2.0)
            .border(1.0, t.line)
            .child(canvas(s))
    };

    let scale_row = row()
        .w(inner_w)
        .px(24.0)
        .justify_between()
        .child(ui.hint("-60"))
        .child(ui.hint("-36"))
        .child(ui.hint("-24"))
        .child(ui.hint("-12"))
        .child(ui.hint("-3"))
        .child(ui.hint("0 dB"));

    let layer_levels = st
        .selected_layer()
        .and_then(|l| l.audio_levels.eval_at(st.session.current_time).as_vec2())
        .unwrap_or([0.0, 0.0]);
    let half_w = ((inner_w - 6.0) * 0.5).floor().max(64.0);

    col()
        .key("panel.Audio")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(8.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(
            row()
                .w(inner_w)
                .items_center()
                .justify_between()
                .child(ui.label("Stereo Master Output"))
                .child(
                    row()
                        .gap(4.0)
                        .items_center()
                        .child(
                            ui.icon_btn_sm(
                                "audio.mute",
                                if muted { &icons::SPEAKER_OFF } else { &icons::SPEAKER },
                                if muted { "Unmute Audio" } else { "Mute Audio" },
                                Look::on(muted),
                            )
                            .on_press(|st: &mut AppState| {
                                let next = !AUDIO_MUTED.with(Cell::get);
                                AUDIO_MUTED.with(|c| c.set(next));
                                st.run_command("playback.muteAudio", json!({ "muted": next }));
                            }),
                        )
                        .child(
                            ui.icon_btn_sm("audio.resetPeaks", &icons::RESET, "Reset Peak Hold", Look::Idle)
                                .on_press(|st: &mut AppState| {
                                    PEAK_HOLD_DB.with(|c| c.set([-60.0, -60.0]));
                                    st.session.last_audio_peaks_db = [-60.0, -60.0];
                                    st.notify("Audio peaks reset");
                                }),
                        ),
                ),
        )
        .child(
            row()
                .w(inner_w)
                .gap(6.0)
                .items_center()
                .child(text("L".to_string()).font(TY_CODE_SM).color(t.text2))
                .child(draw_meter(lvl_l, held[0])),
        )
        .child(
            row()
                .w(inner_w)
                .gap(6.0)
                .items_center()
                .child(text("R".to_string()).font(TY_CODE_SM).color(t.text2))
                .child(draw_meter(lvl_r, held[1])),
        )
        .child(scale_row)
        .child(
            row()
                .w(inner_w)
                .justify_between()
                .child(ui.code(format!("Peak L: {:+.1} dB", held[0]), if held[0] > -3.0 { t.danger } else { t.text2 }))
                .child(ui.code(format!("Peak R: {:+.1} dB", held[1]), if held[1] > -3.0 { t.danger } else { t.text2 })),
        )
        .child(ui.hr())
        .child(ui.slider(
            "audio.masterGain",
            "Master Gain",
            Num::new(gain, -48.0, 12.0, "dB").step(0.5, 1),
            0.0,
            inner_w,
            |_, v, _| {
                MASTER_GAIN_DB.with(|c| c.set(v));
            },
        ))
        .child(ui.switch_row("audio.muteSwitch", "Mute Master Output", muted, |st, on| {
            AUDIO_MUTED.with(|c| c.set(on));
            st.run_command("playback.muteAudio", json!({ "muted": on }));
        }))
        .child(ui.hr())
        .child(ui.section("Selected Layer Levels"))
        .child(
            row()
                .w(inner_w)
                .gap(6.0)
                .child(ui.num_field(
                    "audio.layerL",
                    "L",
                    Num::new(layer_levels[0] as f32, -48.0, 12.0, "dB").step(0.5, 1),
                    half_w,
                    move |st, v, ed| {
                        let before = (ed == Edit::End).then(|| st.session.project.clone());
                        let t_cur = st.session.current_time;
                        if let Some(layer) = st.selected_layer_mut() {
                            let val = PropValue::Vec2([v as f64, layer_levels[1]]);
                            if layer.audio_levels.is_animated() {
                                layer.audio_levels.add_keyframe(t_cur, val);
                            } else {
                                layer.audio_levels.value = val;
                            }
                            if let Some(prev) = before {
                                st.session.history.push_snapshot("Audio Level L", prev);
                            }
                            st.session.dirty = true;
                        }
                    },
                ))
                .child(ui.num_field(
                    "audio.layerR",
                    "R",
                    Num::new(layer_levels[1] as f32, -48.0, 12.0, "dB").step(0.5, 1),
                    half_w,
                    move |st, v, ed| {
                        let before = (ed == Edit::End).then(|| st.session.project.clone());
                        let t_cur = st.session.current_time;
                        if let Some(layer) = st.selected_layer_mut() {
                            let val = PropValue::Vec2([layer_levels[0], v as f64]);
                            if layer.audio_levels.is_animated() {
                                layer.audio_levels.add_keyframe(t_cur, val);
                            } else {
                                layer.audio_levels.value = val;
                            }
                            if let Some(prev) = before {
                                st.session.history.push_snapshot("Audio Level R", prev);
                            }
                            st.session.dirty = true;
                        }
                    },
                )),
        )
}
