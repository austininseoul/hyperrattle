//! Character Panel: Typography controls for the active Text layer (or Type tool defaults).
//! Font family picker (Inter, Inter Medium, Inter SemiBold, JetBrains Mono + VF variable-font badge),
//! Font Size, Leading, Tracking, Fill & Stroke swatches, Stroke Width, Faux Bold/Italic/All Caps/Small Caps,
//! Baseline Shift, Horizontal & Vertical Scale.

use rattlefx_engine::model::{LayerKind, TextDocument};
use rune::{El, col, row, text};
use serde_json::json;

use crate::state::AppState;
use crate::ui::kit::{Button, Edit, Look, Ui, alpha, scroll};
use crate::ui::number::Num;
use crate::ui::tokens::*;

const FONT_FAMILIES: [&str; 4] = ["Inter", "Inter Medium", "Inter SemiBold", "JetBrains Mono"];

const SWATCH_PALETTE: [[f64; 4]; 6] = [
    [1.0, 1.0, 1.0, 1.0],
    [0.29, 0.62, 1.0, 1.0],
    [0.96, 0.78, 0.22, 1.0],
    [0.95, 0.36, 0.36, 1.0],
    [0.32, 0.85, 0.56, 1.0],
    [0.06, 0.07, 0.10, 1.0],
];

fn cycle_color(cur: [f64; 4]) -> [f64; 4] {
    let idx = SWATCH_PALETTE
        .iter()
        .position(|c| (c[0] - cur[0]).abs() < 0.06 && (c[1] - cur[1]).abs() < 0.06 && (c[2] - cur[2]).abs() < 0.06)
        .map_or(0, |i| (i + 1) % SWATCH_PALETTE.len());
    SWATCH_PALETTE[idx]
}

fn mutate_text(st: &mut AppState, label: &str, commit: bool, f: impl FnOnce(&mut TextDocument)) {
    let before = commit.then(|| st.session.project.clone());
    let mut updated = false;
    if let Some(layer) = st.selected_layer_mut()
        && let Some(ref mut td) = layer.text
    {
        f(td);
        updated = true;
    }
    if updated {
        if let Some(prev) = before {
            st.session.history.push_snapshot(label, prev);
            st.session.dirty = true;
        }
        st.mark_dirty();
    }
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(120.0);

    let text_layer = st.selected_layer().filter(|l| l.kind == LayerKind::Text || l.text.is_some());
    let td = text_layer.and_then(|l| l.text.as_ref());

    let font_family = td.map(|d| d.font_family.as_str()).unwrap_or(&st.tool_opts.font_family);
    let font_size = td.map(|d| d.font_size as f32).unwrap_or(st.tool_opts.font_size);
    let leading = td.and_then(|d| d.leading).map(|v| v as f32).unwrap_or((font_size * 1.2).round());
    let tracking = td.map(|d| d.tracking as f32).unwrap_or(0.0);
    let fill_color = td.map(|d| d.fill_color).unwrap_or(st.tool_opts.font_color);
    let apply_fill = td.map(|d| d.apply_fill).unwrap_or(true);
    let stroke_color = td.map(|d| d.stroke_color).unwrap_or(st.tool_opts.stroke_color);
    let apply_stroke = td.map(|d| d.apply_stroke).unwrap_or(false);
    let stroke_width = td.map(|d| d.stroke_width as f32).unwrap_or(st.tool_opts.stroke_width);
    let baseline_shift = td.map(|d| d.baseline_shift as f32).unwrap_or(0.0);
    let h_scale = td.map(|d| d.horizontal_scale as f32).unwrap_or(100.0);
    let v_scale = td.map(|d| d.vertical_scale as f32).unwrap_or(100.0);
    let faux_bold = td.is_some_and(|d| d.faux_bold);
    let faux_italic = td.is_some_and(|d| d.faux_italic);
    let all_caps = td.is_some_and(|d| d.all_caps);
    let small_caps = td.is_some_and(|d| d.small_caps);

    let font_opts: Vec<String> = FONT_FAMILIES.iter().map(|s| (*s).to_string()).collect();
    let current_font = FONT_FAMILIES.iter().position(|f| f.eq_ignore_ascii_case(font_family)).or(Some(0));

    let half_w = ((inner_w - 6.0) * 0.5).floor().max(64.0);

    let header_bar = row()
        .w(inner_w)
        .items_center()
        .justify_between()
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.label(text_layer.map(|l| l.name.as_str()).unwrap_or("Type Tool Defaults")))
                .child(ui.badge("VF", t.accent_text, t.selection)),
        )
        .child(if text_layer.is_none() {
            ui.btn("char.newText", "+ Text", Button::Secondary)
                .on_press(|st: &mut AppState| st.run_command("layer.newText", json!({})))
        } else {
            ui.badge("Text", t.ok, alpha(t.ok, 0.16))
        });

    let font_picker = ui.select_inline(
        "char.fontFamily",
        &font_opts,
        current_font,
        inner_w,
        |st, idx| {
            let fam = FONT_FAMILIES.get(idx).copied().unwrap_or("Inter");
            st.tool_opts.font_family = fam.to_string();
            mutate_text(st, "Change Font Family", true, |d| {
                d.font_family = fam.to_string();
                d.font_style = match fam {
                    "Inter Medium" => "Medium",
                    "Inter SemiBold" => "SemiBold",
                    _ => "Regular",
                }
                .to_string();
            });
        },
    );

    let size_leading = row()
        .w(inner_w)
        .gap(6.0)
        .child(ui.num_field(
            "char.fontSize",
            "Size",
            Num::new(font_size, 6.0, 600.0, "px"),
            half_w,
            |st, v, ed| {
                st.tool_opts.font_size = v;
                mutate_text(st, "Font Size", ed == Edit::End, |d| d.font_size = v as f64);
            },
        ))
        .child(ui.num_field(
            "char.leading",
            "Lead",
            Num::new(leading, 6.0, 600.0, "px"),
            half_w,
            |st, v, ed| {
                mutate_text(st, "Leading", ed == Edit::End, |d| d.leading = Some(v as f64));
            },
        ));

    let tracking_baseline = row()
        .w(inner_w)
        .gap(6.0)
        .child(ui.num_field(
            "char.tracking",
            "Track",
            Num::new(tracking, -200.0, 1000.0, ""),
            half_w,
            |st, v, ed| {
                mutate_text(st, "Tracking", ed == Edit::End, |d| d.tracking = v as f64);
            },
        ))
        .child(ui.num_field(
            "char.baseline",
            "Base",
            Num::new(baseline_shift, -200.0, 200.0, "px"),
            half_w,
            |st, v, ed| {
                mutate_text(st, "Baseline Shift", ed == Edit::End, |d| d.baseline_shift = v as f64);
            },
        ));

    let scales_row = row()
        .w(inner_w)
        .gap(6.0)
        .child(ui.num_field(
            "char.hScale",
            "Scale X",
            Num::new(h_scale, 10.0, 400.0, "%"),
            half_w,
            |st, v, ed| {
                mutate_text(st, "Horizontal Scale", ed == Edit::End, |d| d.horizontal_scale = v as f64);
            },
        ))
        .child(ui.num_field(
            "char.vScale",
            "Scale Y",
            Num::new(v_scale, 10.0, 400.0, "%"),
            half_w,
            |st, v, ed| {
                mutate_text(st, "Vertical Scale", ed == Edit::End, |d| d.vertical_scale = v as f64);
            },
        ));

    let colors_row = row()
        .w(inner_w)
        .items_center()
        .justify_between()
        .gap(6.0)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.hint("Fill"))
                .child(
                    ui.color_swatch("char.fillColor", from_srgb_f64(fill_color), 24.0, 22.0)
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            let next = cycle_color(fill_color);
                            st.tool_opts.font_color = next;
                            mutate_text(st, "Text Fill Color", true, |d| {
                                d.fill_color = next;
                                d.apply_fill = true;
                            });
                        }),
                )
                .child(
                    ui.btn_look("char.fillToggle", if apply_fill { "On" } else { "Off" }, Button::Quiet, Look::on(apply_fill))
                        .on_press(move |st: &mut AppState| {
                            mutate_text(st, "Toggle Text Fill", true, |d| d.apply_fill = !apply_fill);
                        }),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.hint("Stroke"))
                .child(
                    ui.color_swatch("char.strokeColor", from_srgb_f64(stroke_color), 24.0, 22.0)
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            let next = cycle_color(stroke_color);
                            st.tool_opts.stroke_color = next;
                            mutate_text(st, "Text Stroke Color", true, |d| {
                                d.stroke_color = next;
                                d.apply_stroke = true;
                            });
                        }),
                )
                .child(
                    ui.btn_look("char.strokeToggle", if apply_stroke { "On" } else { "Off" }, Button::Quiet, Look::on(apply_stroke))
                        .on_press(move |st: &mut AppState| {
                            mutate_text(st, "Toggle Text Stroke", true, |d| d.apply_stroke = !apply_stroke);
                        }),
                ),
        );

    let stroke_row = ui.prop_row(
        "Stroke Width",
        ui.num_field(
            "char.strokeWidth",
            "",
            Num::new(stroke_width, 0.0, 80.0, "px").step(0.5, 1),
            104.0,
            |st, v, ed| {
                st.tool_opts.stroke_width = v;
                mutate_text(st, "Text Stroke Width", ed == Edit::End, |d| {
                    d.stroke_width = v as f64;
                    if v > 0.0 {
                        d.apply_stroke = true;
                    }
                });
            },
        ),
    );

    let faux_w = ((inner_w - 12.0) / 4.0).floor().max(34.0);
    let faux_btn = |key: &str, lbl: &str, active: bool| -> El {
        row()
            .key(key.to_string())
            .role("button")
            .w(faux_w)
            .h(26.0)
            .radius(size::R_FIELD)
            .center()
            .fill(if active { t.selection } else { t.control })
            .hover(if active { t.selection } else { t.control_hover })
            .border(1.0, if active { alpha(t.accent, 0.55) } else { t.line })
            .cursor(rune::Cursor::Pointer)
            .hit()
            .child(text(lbl.to_string()).font(TY_SEMI).color(if active { t.accent_text } else { t.text2 }))
    };

    let faux_row = row()
        .w(inner_w)
        .gap(4.0)
        .child(faux_btn("char.fauxBold", "B", faux_bold).on_press(move |st: &mut AppState| {
            mutate_text(st, "Faux Bold", true, |d| d.faux_bold = !faux_bold);
        }))
        .child(faux_btn("char.fauxItalic", "I", faux_italic).on_press(move |st: &mut AppState| {
            mutate_text(st, "Faux Italic", true, |d| d.faux_italic = !faux_italic);
        }))
        .child(faux_btn("char.allCaps", "TT", all_caps).on_press(move |st: &mut AppState| {
            mutate_text(st, "All Caps", true, |d| {
                d.all_caps = !all_caps;
                if d.all_caps {
                    d.small_caps = false;
                }
            });
        }))
        .child(faux_btn("char.smallCaps", "Tt", small_caps).on_press(move |st: &mut AppState| {
            mutate_text(st, "Small Caps", true, |d| {
                d.small_caps = !small_caps;
                if d.small_caps {
                    d.all_caps = false;
                }
            });
        }));

    col()
        .key("panel.Character")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(8.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(header_bar)
        .child(ui.hr())
        .child(ui.section("Font Family"))
        .child(font_picker)
        .child(size_leading)
        .child(tracking_baseline)
        .child(scales_row)
        .child(ui.hr())
        .child(ui.section("Fill & Stroke"))
        .child(colors_row)
        .child(stroke_row)
        .child(ui.hr())
        .child(ui.section("Style Transforms"))
        .child(faux_row)
}
