//! Panel registry & dispatcher routing all 18 `PanelId` variants to their dedicated panel modules.

use rune::{El, col, row, text};

use crate::state::{AppState, PanelId, Rect, ToolId};
use crate::ui::kit::{Look, Ui, scroll};
use crate::ui::tokens::*;

// Core studio panels (Part A)
pub mod effect_controls;
pub mod effects_presets;
pub mod preview_panel;
pub mod project;
pub mod render_queue;
pub mod timeline;

// Utility, typography, audio, flowchart, viewers & scripting panels (Part B)
pub mod align;
pub mod audio;
pub mod character;
pub mod console;
pub mod flowchart;
pub mod footage_viewer;
pub mod info;
pub mod layer_viewer;
pub mod paragraph;
pub mod progress;

/// Renders the body of any of the 18 studio panels inside a `(w x h)` dock slot.
pub fn view_panel(ui: &Ui<'_>, panel_id: PanelId, w: f32, h: f32) -> El {
    match panel_id {
        PanelId::Project => project::view(ui, w, h),
        PanelId::Composition => crate::shell::stage::view(ui, Rect::new(0.0, 0.0, w, h)),
        PanelId::Timeline => timeline::view(ui, w, h),
        PanelId::EffectControls => effect_controls::view(ui, w, h),
        PanelId::EffectsPresets => effects_presets::view(ui, w, h),
        PanelId::LayerViewer => layer_viewer::view(ui, w, h),
        PanelId::FootageViewer => footage_viewer::view(ui, w, h),
        PanelId::Preview => preview_panel::view(ui, w, h),
        PanelId::RenderQueue => render_queue::view(ui, w, h),
        PanelId::Audio => audio::view(ui, w, h),
        PanelId::Info => info::view(ui, w, h),
        PanelId::Character => character::view(ui, w, h),
        PanelId::Paragraph => paragraph::view(ui, w, h),
        PanelId::Align => align::view(ui, w, h),
        PanelId::Flowchart => flowchart::view(ui, w, h),
        PanelId::Console => console::view(ui, w, h),
        PanelId::Progress => progress::view(ui, w, h),
        PanelId::Tools => view_tools_panel(ui, w, h),
    }
}

/// Dockable Tools panel presenting all 16 stage tools in a compact scrollable grid with hints.
fn view_tools_panel(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(80.0);

    let mut grid = row().w(inner_w).gap(4.0).flex_wrap();
    for spec in crate::tools::catalog::TOOLS {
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
        grid = grid.child(
            ui.icon_btn(format!("panelTools.{}", spec.key), ic, &tip, Look::on(active))
                .on_press(move |st: &mut AppState| {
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

    col()
        .key("panel.Tools")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(8.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(ui.section("Stage Tools (16)"))
        .child(grid)
        .child(ui.hr())
        .child(text(st.tool.label().to_string()).font(TY_SEMI).color(t.text))
        .child(ui.paragraph(st.tool.hint(), inner_w))
}
