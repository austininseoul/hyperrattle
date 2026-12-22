//! Navigation stage tools: Hand (pan viewer) and Zoom (click / Alt+click / drag scrub).

use std::cell::Cell;

use rune::{Drag, Phase, Tx};

use crate::state::{AppState, DragState, Rect};

thread_local! {
    static ZOOM_START: Cell<f32> = const { Cell::new(1.0) };
}

/// Handles Hand tool drags to pan the composition viewer smoothly.
pub fn on_hand_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, _comp_rect: Rect) {
    match d.phase {
        Phase::Down => {
            st.drag = DragState::StagePan { start_pan: st.viewer.pan };
        }
        Phase::Move => {
            if let DragState::StagePan { start_pan } = st.drag {
                st.viewer.pan = [start_pan[0] + d.dx, start_pan[1] + d.dy];
            }
        }
        Phase::Up => {
            if d.cancelled()
                && let DragState::StagePan { start_pan } = st.drag
            {
                st.viewer.pan = start_pan;
            }
            st.drag = DragState::None;
        }
    }
}

/// Handles Zoom tool click (zoom in, Alt+click zoom out) and horizontal drag scrub.
pub fn on_zoom_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let cur_scale = comp_scale(st, comp_rect);
    match d.phase {
        Phase::Down => {
            if st.viewer.fit {
                st.viewer.zoom = cur_scale;
            }
            ZOOM_START.with(|z| z.set(st.viewer.zoom));
        }
        Phase::Move => {
            if d.dx.abs() > 3.0 {
                st.viewer.fit = false;
                let base = ZOOM_START.with(Cell::get);
                let factor = (1.0 + d.dx / 220.0).clamp(0.15, 6.0);
                st.viewer.zoom = (base * factor).clamp(0.125, 8.0);
            }
        }
        Phase::Up => {
            if d.cancelled() {
                st.viewer.zoom = ZOOM_START.with(Cell::get);
                return;
            }
            if d.dx.abs() <= 3.0 && d.dy.abs() <= 3.0 {
                st.viewer.fit = false;
                let alt = d.press_mods().alt;
                let next = if alt {
                    (st.viewer.zoom / 1.4).max(0.125)
                } else {
                    (st.viewer.zoom * 1.4).min(8.0)
                };
                st.viewer.zoom = next;
                st.notify(format!("Zoom: {:.0}%", st.viewer.zoom * 100.0));
            }
        }
    }
}

fn comp_scale(st: &AppState, comp_rect: Rect) -> f32 {
    let cw = st.active_comp().map_or(1920.0_f32, |c| c.width as f32).max(1.0);
    (comp_rect.w / cw).max(0.05)
}
