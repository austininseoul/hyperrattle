//! Horizontal After Effects / EffectCraft top tool bar:
//! - All 16 tool groups driven from `crate::tools::catalog::TOOLS`
//! - Context-sensitive tool options:
//!   - Tool Creates Shape / Mask toggle + Fill & Stroke swatches + Stroke Width (for Shape/Pen)
//!   - Font Family & Size + Text Color (for Type tool)
//!   - Brush Size & Hardness (for Brush/Clone/Eraser)
//!   - Camera Mode cycle (Orbit / Track XY / Track Z) for Camera tool.

use rune::{El, row, text};

use crate::state::{AppState, Rect, ToolCreates, ToolId};
use crate::ui::icons;
use crate::ui::kit::{Look, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let st = ui.s;

    let mut tools_row = row().gap(2.0).items_center();
    for (idx, spec) in crate::tools::catalog::TOOLS.iter().enumerate() {
        if idx == 3 || idx == 6 || idx == 9 || idx == 12 {
            tools_row = tools_row.child(ui.vr());
        }
        let tid = spec.id;
        let active = st.tool == tid;
        let ic = match tid {
            ToolId::Shape => st.tool_opts.shape_kind.icon(),
            ToolId::CameraOrbit => st.tool_opts.camera_kind.icon(),
            _ => spec.icon,
        };
        let tip = if spec.shortcut.is_empty() {
            spec.label.to_string()
        } else {
            format!("{} ({})", spec.label, spec.shortcut)
        };
        tools_row = tools_row.child(
            ui.icon_btn(spec.key, ic, &tip, Look::on(active)).on_press(move |st: &mut AppState| {
                if st.tool == tid {
                    if tid == ToolId::Shape {
                        st.tool_opts.shape_kind = st.tool_opts.shape_kind.next();
                    } else if tid == ToolId::CameraOrbit {
                        st.tool_opts.camera_kind = st.tool_opts.camera_kind.next();
                    }
                } else {
                    st.tool = tid;
                }
            }),
        );
    }

    // Right-hand contextual options for the active tool
    let context_opts = match st.tool {
        ToolId::Shape | ToolId::Pen => {
            let creates_idx = if st.tool_opts.creates == ToolCreates::Shape { 0 } else { 1 };
            let fill_col = from_srgb_f64(st.tool_opts.fill_color);
            let stroke_col = from_srgb_f64(st.tool_opts.stroke_color);
            row()
                .gap(8.0)
                .items_center()
                .child(ui.segmented("toolbar.creates", &["Shape", "Mask"], creates_idx, 108.0, |st, i| {
                    st.tool_opts.creates = if i == 0 { ToolCreates::Shape } else { ToolCreates::Mask };
                }))
                .child(row().gap(4.0).items_center().child(ui.hint("Fill")).child(
                    ui.color_swatch("toolbar.fill", fill_col, 20.0, 20.0).hit().on_press(|st: &mut AppState| {
                        let palette: [[f64; 4]; 5] = [
                            [0.29, 0.62, 1.0, 1.0],
                            [0.95, 0.36, 0.36, 1.0],
                            [0.96, 0.78, 0.22, 1.0],
                            [0.32, 0.85, 0.56, 1.0],
                            [0.82, 0.42, 0.96, 1.0],
                        ];
                        let cur = st.tool_opts.fill_color;
                        let next = palette
                            .iter()
                            .position(|c| (c[0] - cur[0]).abs() < 0.05)
                            .map_or(0, |i| (i + 1) % palette.len());
                        st.tool_opts.fill_color = palette[next];
                    }),
                ))
                .child(row().gap(4.0).items_center().child(ui.hint("Stroke")).child(
                    ui.color_swatch("toolbar.stroke", stroke_col, 20.0, 20.0).hit().on_press(|st: &mut AppState| {
                        st.tool_opts.stroke_enabled = !st.tool_opts.stroke_enabled;
                    }),
                ))
                .child(ui.num_field(
                    "toolbar.strokeWidth",
                    "W",
                    Num::new(st.tool_opts.stroke_width, 0.0, 120.0, "px"),
                    68.0,
                    |st, v, _| st.tool_opts.stroke_width = v,
                ))
        }
        ToolId::Type => {
            let font_col = from_srgb_f64(st.tool_opts.font_color);
            row()
                .gap(8.0)
                .items_center()
                .child(ui.badge(&st.tool_opts.font_family, t.text, t.control))
                .child(ui.num_field(
                    "toolbar.fontSize",
                    "Size",
                    Num::new(st.tool_opts.font_size, 8.0, 400.0, "px"),
                    82.0,
                    |st, v, _| st.tool_opts.font_size = v,
                ))
                .child(ui.color_swatch("toolbar.fontColor", font_col, 20.0, 20.0).hit().on_press(|st: &mut AppState| {
                    st.tool_opts.font_color = if st.tool_opts.font_color[1] > 0.8 {
                        [0.29, 0.62, 1.0, 1.0]
                    } else {
                        [1.0, 1.0, 1.0, 1.0]
                    };
                }))
        }
        ToolId::Brush | ToolId::CloneStamp | ToolId::Eraser | ToolId::RotoBrush => row()
            .gap(8.0)
            .items_center()
            .child(ui.num_field(
                "toolbar.brushSize",
                "Size",
                Num::new(st.tool_opts.brush_size, 1.0, 400.0, "px"),
                82.0,
                |st, v, _| st.tool_opts.brush_size = v,
            ))
            .child(ui.num_field(
                "toolbar.brushHardness",
                "Hard",
                Num::percent(st.tool_opts.brush_hardness),
                82.0,
                |st, v, _| st.tool_opts.brush_hardness = v,
            )),
        ToolId::CameraOrbit => row()
            .gap(6.0)
            .items_center()
            .child(ui.hint("Camera:"))
            .child(ui.badge(st.tool_opts.camera_kind.label(), t.accent_text, t.selection)),
        _ => row()
            .gap(6.0)
            .items_center()
            .child(
                ui.icon_btn_sm("toolbar.undo", &icons::UNDO, "Undo (Ctrl+Z)", Look::enabled(st.session.can_undo()))
                    .on_press(|st: &mut AppState| st.undo()),
            )
            .child(
                ui.icon_btn_sm("toolbar.redo", &icons::REDO, "Redo (Ctrl+Shift+Z)", Look::enabled(st.session.can_redo()))
                    .on_press(|st: &mut AppState| st.redo()),
            )
            .child(ui.vr())
            .child(text(st.tool.label().to_string()).font(TY_SMALL_MED).color(t.text2)),
    };

    row()
        .key("shell.toolbar")
        .w(r.w)
        .h(r.h)
        .px(8.0)
        .items_center()
        .justify_between()
        .fill(t.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(tools_row)
        .child(context_opts)
}
