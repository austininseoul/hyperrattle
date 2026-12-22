//! Interactive Stage Tools dispatcher & shared coordinate conversion helpers.

use rune::{Drag, Tx};

use crate::state::{AppState, Rect, ToolId};

pub mod camera;
pub mod catalog;
pub mod navigate;
pub mod paint;
pub mod pen;
pub mod puppet;
pub mod select;
pub mod shape;
pub mod text;

/// Returns the current stage pixels per composition pixel scale factor.
pub(crate) fn comp_scale(st: &AppState, comp_rect: Rect) -> f32 {
    let cw = st.active_comp().map_or(1920.0_f32, |c| c.width as f32).max(1.0);
    (comp_rect.w / cw).max(0.05)
}

/// Converts logical viewer coordinates `(x, y)` into composition pixel coordinates `[cx, cy]`.
pub(crate) fn stage_to_comp(st: &AppState, comp_rect: Rect, x: f32, y: f32) -> [f64; 2] {
    let scale = comp_scale(st, comp_rect).max(1e-4);
    [((x - comp_rect.x) / scale) as f64, ((y - comp_rect.y) / scale) as f64]
}

/// Dispatches all pointer drags inside the Composition Viewer stage to the active tool handler.
pub fn on_stage_drag(st: &mut AppState, d: &mut Drag, tx: &mut Tx, comp_rect: Rect) {
    match st.tool {
        ToolId::Selection => select::on_select_drag(st, d, tx, comp_rect),
        ToolId::Hand => navigate::on_hand_drag(st, d, tx, comp_rect),
        ToolId::Zoom => navigate::on_zoom_drag(st, d, tx, comp_rect),
        ToolId::Rotation => select::on_rotate_drag(st, d, tx, comp_rect),
        ToolId::CameraOrbit => camera::on_camera_drag(st, d, tx, comp_rect),
        ToolId::PanBehind => select::on_pan_behind_drag(st, d, tx, comp_rect),
        ToolId::Shape => shape::on_shape_drag(st, d, tx, comp_rect),
        ToolId::Pen => pen::on_pen_drag(st, d, tx, comp_rect),
        ToolId::Type => text::on_text_drag(st, d, tx, comp_rect),
        ToolId::PuppetPin => puppet::on_puppet_drag(st, d, tx, comp_rect),
        ToolId::Brush
        | ToolId::CloneStamp
        | ToolId::Eraser
        | ToolId::RotoBrush
        | ToolId::RefineEdge
        | ToolId::TrackPoints => paint::on_paint_drag(st, d, tx, comp_rect),
    }
}
