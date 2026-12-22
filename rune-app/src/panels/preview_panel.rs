//! Preview & Transport Panel: First/Prev/Play-Pause/RAM Preview/Next/Last Frame,
//! Loop / Ping-Pong / Once mode selector, Audio Mute, Range, Resolution, Frame Rate / Skip,
//! live FPS & render time telemetry, and RAM cache bar.

#![forbid(unsafe_code)]

use std::time::Duration;

use rune::{Cursor, El, TextStyle, Tx, col, el, row, text};
use serde_json::json;

use crate::state::AppState;
use crate::ui::icons;
use crate::ui::kit::{Look, Ui, alpha, scroll};
use crate::ui::tokens::*;

const LOOP_MODE_PINGPONG: &str = "preview.mode.pingpong";
const RANGE_ENTIRE: &str = "preview.range.entire";
const MUTE_KEY: &str = "preview.audio.muted";
const SKIP_PREFIX: &str = "preview.skip.";

fn current_loop_idx(st: &AppState) -> usize {
    if !st.loop_playback {
        2 // Once
    } else if st.timeline.open_groups.contains(LOOP_MODE_PINGPONG) {
        1 // Ping-Pong
    } else {
        0 // Loop
    }
}

fn current_skip_idx(st: &AppState) -> usize {
    for (i, label) in ["0", "1", "2", "5"].iter().enumerate() {
        if st.timeline.open_groups.contains(&format!("{SKIP_PREFIX}{label}")) {
            return i;
        }
    }
    0
}

fn resolution_idx(scale: f32) -> usize {
    if scale >= 0.85 {
        0
    } else if scale >= 0.42 {
        1
    } else if scale >= 0.29 {
        2
    } else {
        3
    }
}

/// Renders the Preview & Transport panel.
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(120.0);

    let playing = st.session.playing;
    let muted = st.timeline.open_groups.contains(MUTE_KEY);
    let entire_range = st.timeline.open_groups.contains(RANGE_ENTIRE);
    let loop_idx = current_loop_idx(st);
    let res_idx = resolution_idx(st.session.resolution_scale);
    let skip_idx = current_skip_idx(st);

    let (comp_fps, total_frames, dur, wa_start, wa_end) = st.active_comp().map_or((30.0, 300_u64, 10.0, 0.0, 10.0), |c| {
        (
            c.frame_rate.as_f64(),
            c.total_frames(),
            c.duration.max(0.01),
            c.work_area_start,
            (c.work_area_start + c.work_area_duration).min(c.duration),
        )
    });
    let cur_frame = st.current_frame_index().max(0) as u64;
    let tc = st.timecode_string();

    let render_ms: f64 = st.session.last_render_ms.max(0.1);
    let effective_fps: f64 = if playing {
        (1000.0_f64 / render_ms).min(comp_fps)
    } else {
        st.preview_fps.min(comp_fps)
    };
    let fps_col = if effective_fps >= comp_fps * 0.85 {
        t.ok
    } else if effective_fps >= comp_fps * 0.5 {
        t.warn
    } else {
        t.danger
    };

    // Timecode & Live Status Banner
    let status_banner = row()
        .w(inner_w)
        .h(38.0)
        .px(10.0)
        .radius(6.0)
        .items_center()
        .justify_between()
        .fill(t.stage)
        .border(1.0, t.line_strong)
        .child(
            col()
                .gap(1.0)
                .child(text(tc).font(TextStyle::new(15.0, 600.0).mono()).color(t.accent_text))
                .child(text(format!("Frame {cur_frame} / {total_frames}")).font(TY_CODE_SM).color(t.text3)),
        )
        .child(
            col()
                .items_end()
                .gap(2.0)
                .child(ui.badge(
                    if playing { "PLAYING" } else { "READY" },
                    if playing { t.ok } else { t.text2 },
                    if playing { alpha(t.ok, 0.16) } else { t.control },
                ))
                .child(text(format!("{effective_fps:.1} fps · {render_ms:.1} ms")).font(TY_CODE_SM).color(fps_col)),
        );

    // Primary Transport Controls Row
    let transport = row()
        .key("preview.transport")
        .w(inner_w)
        .h(34.0)
        .px(4.0)
        .gap(3.0)
        .radius(6.0)
        .center()
        .fill(t.chrome)
        .border(1.0, t.line)
        .child(
            ui.icon_btn("preview.firstFrame", &icons::FIRST_FRAME, "First Frame (Home)", Look::Idle)
                .on_press(move |st: &mut AppState| {
                    let target = if st.timeline.open_groups.contains(RANGE_ENTIRE) { 0.0 } else { wa_start };
                    st.set_time(target);
                }),
        )
        .child(
            ui.icon_btn("preview.prevFrame", &icons::PREV_FRAME, "Previous Frame (PageUp)", Look::Idle)
                .on_press(|st: &mut AppState| {
                    let step = match current_skip_idx(st) {
                        1 => 2,
                        2 => 3,
                        3 => 6,
                        _ => 1,
                    };
                    st.step_frames(-step);
                }),
        )
        .child(
            ui.icon_btn(
                "preview.play",
                if playing { &icons::PAUSE } else { &icons::PLAY },
                if playing { "Pause (Space)" } else { "Play / Pause (Space)" },
                Look::on(playing),
            )
            .on_press(|st: &mut AppState, tx: &mut Tx| {
                st.toggle_play(Some(tx));
            }),
        )
        .child(
            ui.icon_btn("preview.ramPreview", &icons::RAM_PREVIEW, "RAM Preview Work Area (Numpad 0)", Look::Idle)
                .on_press(move |st: &mut AppState, tx: &mut Tx| {
                    st.loop_playback = true;
                    st.set_time(wa_start);
                    st.session.playing = true;
                    st.last_playback_tick = st.clock;
                    tx.wake_after(Duration::from_millis(33));
                    st.notify("RAM Preview started");
                }),
        )
        .child(
            ui.icon_btn("preview.nextFrame", &icons::NEXT_FRAME, "Next Frame (PageDown)", Look::Idle)
                .on_press(|st: &mut AppState| {
                    let step = match current_skip_idx(st) {
                        1 => 2,
                        2 => 3,
                        3 => 6,
                        _ => 1,
                    };
                    st.step_frames(step);
                }),
        )
        .child(
            ui.icon_btn("preview.lastFrame", &icons::LAST_FRAME, "Last Frame (End)", Look::Idle)
                .on_press(move |st: &mut AppState| {
                    let target = if st.timeline.open_groups.contains(RANGE_ENTIRE) { dur } else { wa_end };
                    st.set_time(target);
                }),
        )
        .child(ui.vr())
        .child(
            ui.icon_btn(
                "preview.muteAudio",
                if muted { &icons::SPEAKER_OFF } else { &icons::SPEAKER },
                if muted { "Unmute Audio" } else { "Mute Audio" },
                Look::on(!muted),
            )
            .on_press(|st: &mut AppState| {
                if !st.timeline.open_groups.remove(MUTE_KEY) {
                    st.timeline.open_groups.insert(MUTE_KEY.to_string());
                    st.notify("Preview Audio: Muted");
                } else {
                    st.notify("Preview Audio: Enabled");
                }
            }),
        );

    // Loop / Ping-Pong / Once segmented selector
    let loop_row = col()
        .w(inner_w)
        .gap(4.0)
        .child(ui.hint("Loop Mode"))
        .child(ui.segmented("preview.loopMode", &["Loop", "Ping-Pong", "Once"], loop_idx, inner_w, |st, idx| {
            match idx {
                0 => {
                    st.loop_playback = true;
                    st.timeline.open_groups.remove(LOOP_MODE_PINGPONG);
                    st.run_command("playback.setLoopMode", json!({ "mode": "loop" }));
                }
                1 => {
                    st.loop_playback = true;
                    st.timeline.open_groups.insert(LOOP_MODE_PINGPONG.to_string());
                    st.run_command("playback.setLoopMode", json!({ "mode": "pingpong" }));
                }
                _ => {
                    st.loop_playback = false;
                    st.timeline.open_groups.remove(LOOP_MODE_PINGPONG);
                    st.run_command("playback.setLoopMode", json!({ "mode": "once" }));
                }
            }
        }));

    // Range selector (Work Area vs Entire Duration)
    let range_row = col()
        .w(inner_w)
        .gap(4.0)
        .child(ui.hint("Range"))
        .child(ui.segmented(
            "preview.range",
            &["Work Area", "Entire Duration"],
            usize::from(entire_range),
            inner_w,
            |st, idx| {
                if idx == 1 {
                    st.timeline.open_groups.insert(RANGE_ENTIRE.to_string());
                } else {
                    st.timeline.open_groups.remove(RANGE_ENTIRE);
                }
            },
        ));

    // Resolution selector
    let res_row = col()
        .w(inner_w)
        .gap(4.0)
        .child(ui.hint("Resolution"))
        .child(ui.segmented("preview.resolution", &["Full", "Half", "Third", "Quarter"], res_idx, inner_w, |st, idx| {
            st.session.resolution_scale = match idx {
                0 => 1.0,
                1 => 0.5,
                2 => 1.0 / 3.0,
                _ => 0.25,
            };
            st.mark_dirty();
        }));

    // Frame Rate & Skip Frames
    let skip_w = (inner_w * 0.56).max(96.0);
    let fps_skip_row = row()
        .w(inner_w)
        .items_center()
        .justify_between()
        .child(
            col()
                .gap(2.0)
                .child(ui.hint("Frame Rate"))
                .child(text(format!("{comp_fps:.2} fps")).font(TY_CODE).color(t.text)),
        )
        .child(
            col()
                .w(skip_w)
                .gap(2.0)
                .child(ui.hint("Skip Frames"))
                .child(ui.segmented("preview.skip", &["0", "1", "2", "5"], skip_idx, skip_w, |st, idx| {
                    for label in ["0", "1", "2", "5"] {
                        st.timeline.open_groups.remove(&format!("{SKIP_PREFIX}{label}"));
                    }
                    let chosen = ["0", "1", "2", "5"][idx.min(3)];
                    st.timeline.open_groups.insert(format!("{SKIP_PREFIX}{chosen}"));
                })),
        );

    // RAM Cache bar showing work area & playhead progress
    let wa_l = ((wa_start / dur) as f32).clamp(0.0, 1.0) * inner_w;
    let wa_w = (((wa_end - wa_start) / dur) as f32).clamp(0.02, 1.0) * inner_w;
    let cti_x = ((st.session.current_time / dur) as f32).clamp(0.0, 1.0) * inner_w;
    let cached_pct = ((st.session.current_time.max(wa_start) - wa_start) / (wa_end - wa_start).max(0.01)).clamp(0.15, 1.0) as f32;

    let ram_cache = col()
        .w(inner_w)
        .gap(4.0)
        .child(
            row()
                .w(inner_w)
                .items_center()
                .justify_between()
                .child(ui.hint("RAM Cache"))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(text(format!("{:.0}% cached", cached_pct * 100.0)).font(TY_CODE_SM).color(t.ok))
                        .child(
                            row()
                                .key("preview.purgeCache")
                                .role("button")
                                .h(18.0)
                                .px(6.0)
                                .radius(3.0)
                                .center()
                                .fill(t.control)
                                .hover(t.control_hover)
                                .cursor(Cursor::Pointer)
                                .hit()
                                .on_press(|st: &mut AppState| {
                                    st.run_command("render.clearCache", json!({}));
                                    st.notify("Purged RAM Preview Cache");
                                })
                                .child(text("Purge").font(TY_SMALL).color(t.text2)),
                        ),
                ),
        )
        .child(
            el().w(inner_w)
                .h(8.0)
                .radius(4.0)
                .fill(t.track)
                .child(el().absolute(wa_l, 0.0).size((wa_w * cached_pct).max(4.0), 8.0).radius(4.0).fill(t.ok))
                .child(el().absolute((cti_x - 1.0).clamp(0.0, inner_w - 2.0), 0.0).size(2.0, 8.0).fill(CTI_BLUE)),
        );

    let body = col()
        .w(w)
        .padding(size::PAD)
        .gap(10.0)
        .child(status_banner)
        .child(transport)
        .child(loop_row)
        .child(range_row)
        .child(res_row)
        .child(fps_skip_row)
        .child(ui.hr())
        .child(ram_cache);

    col()
        .key("panel.Preview")
        .w(w)
        .h(h)
        .fill(t.panel)
        .scroll(scroll())
        .child(body)
}
