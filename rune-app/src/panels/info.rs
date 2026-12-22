//! Info Panel: Live cursor RGBA readout (8-bit + 32-bit float HDR), XY comp coordinates,
//! active composition WxH / FPS / Duration / Bit-depth / Color Space, layer count, last render ms,
//! and RAM memory estimate.

use rune::{El, col, row, text};

use crate::ui::kit::{Ui, scroll};
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(120.0);

    let rgba_f = st.viewer.last_sample_rgba.unwrap_or([0.0, 0.0, 0.0, 0.0]);
    let r8 = (rgba_f[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g8 = (rgba_f[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b8 = (rgba_f[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let a8 = (rgba_f[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    let is_hdr = rgba_f[0] > 1.0 || rgba_f[1] > 1.0 || rgba_f[2] > 1.0;

    let swatch_col = rgba(r8, g8, b8, rgba_f[3].clamp(0.0, 1.0));
    let (px_str, py_str) = match st.viewer.last_pointer_comp {
        Some([x, y]) => (format!("{x:.1}"), format!("{y:.1}")),
        None => ("—".to_string(), "—".to_string()),
    };

    let (comp_name, cw, ch, fps, dur, layers_n, layers_3d, fx_n) = match st.active_comp() {
        Some(c) => (
            c.name.as_str(),
            c.width,
            c.height,
            c.frame_rate.as_f64(),
            c.duration,
            c.layers.len(),
            c.layers.iter().filter(|l| l.is_3d).count(),
            c.layers.iter().map(|l| l.effects.len()).sum::<usize>(),
        ),
        None => ("No Active Comp", 0, 0, 30.0, 0.0, 0, 0, 0),
    };

    let bpc = st.session.project.bits_per_channel;
    let cs = st.session.project.color_space.name();
    let frame_mb = (cw as f64 * ch as f64 * 16.0) / (1024.0 * 1024.0);
    let est_ram_mb = (frame_mb * (layers_n.max(1) as f64 + 3.0) + 42.0).max(48.0);

    let stat_row = |k: &str, v: String| -> El {
        row()
            .w(inner_w)
            .h(20.0)
            .items_center()
            .justify_between()
            .child(text(k.to_string()).font(TY_SMALL).color(t.text3))
            .child(text(v).font(TY_CODE_SM).color(t.text))
    };

    col()
        .key("panel.Info")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(6.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(
            row()
                .w(inner_w)
                .items_center()
                .justify_between()
                .child(ui.section("Pixel Inspector"))
                .child(if is_hdr {
                    ui.badge("HDR > 1.0", t.warn, t.control)
                } else {
                    ui.badge(&format!("{bpc}-bpc"), t.accent_text, t.selection)
                }),
        )
        .child(
            row()
                .w(inner_w)
                .gap(8.0)
                .items_center()
                .child(ui.color_swatch("info.sampleSwatch", swatch_col, 34.0, 34.0))
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .child(ui.code(format!("R {r8:3}"), AXIS_X))
                                .child(ui.code(format!("G {g8:3}"), AXIS_Y))
                                .child(ui.code(format!("B {b8:3}"), AXIS_Z))
                                .child(ui.code(format!("A {a8:3}"), t.text2)),
                        )
                        .child(
                            row()
                                .gap(6.0)
                                .child(text(format!("{:.3} {:.3} {:.3} {:.2}", rgba_f[0], rgba_f[1], rgba_f[2], rgba_f[3])).font(TY_CODE_SM).color(t.text3)),
                        ),
                ),
        )
        .child(
            row()
                .w(inner_w)
                .justify_between()
                .child(ui.code(format!("X: {px_str} px"), t.text2))
                .child(ui.code(format!("Y: {py_str} px"), t.text2)),
        )
        .child(ui.hr())
        .child(ui.section("Composition Telemetry"))
        .child(stat_row("Active Comp", comp_name.to_string()))
        .child(stat_row("Resolution", format!("{cw} × {ch}")))
        .child(stat_row("Frame Rate", format!("{fps:.3} fps")))
        .child(stat_row("Duration", format!("{dur:.2} s ({})", st.timecode_string())))
        .child(stat_row("Color Space", format!("{cs} · {bpc}-bit")))
        .child(stat_row("Layers", format!("{layers_n} ({layers_3d} 3D · {fx_n} FX)")))
        .child(ui.hr())
        .child(ui.section("Engine Performance"))
        .child(stat_row("Last Render", format!("{:.1} ms", st.session.last_render_ms)))
        .child(stat_row("Stage Scale", format!("{:.0}%", st.session.resolution_scale * 100.0)))
        .child(stat_row("Est. RAM", format!("{est_ram_mb:.1} MB")))
}
