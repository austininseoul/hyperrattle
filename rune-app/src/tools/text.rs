//! Type tool (`Ctrl+T`): click stage to place a new styled Text layer at pointer coordinates.

use rattlefx_engine::model::{Layer, PropValue, TextAlign};
use rune::{Drag, Phase, Tx};

use super::stage_to_comp;
use crate::state::{AppState, PanelId, Rect};

/// Places a new Text layer when clicking on the stage with the Type tool.
pub fn on_text_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    if d.phase != Phase::Up || d.cancelled() {
        return;
    }
    let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);
    let Some((cw, ch, dur, next_idx)) = st.active_comp().map(|c| (c.width, c.height, c.duration, c.layers.len() + 1)) else {
        return;
    };

    let before = st.session.project.clone();
    let uid = st.session.project.alloc_uid();
    let label = format!("Title {next_idx}");
    let mut layer = Layer::new_text(uid, label.clone(), "RattleFX Title", cw, ch, dur);
    layer.transform.position.value = PropValue::Vec3([cx, cy, 0.0]);
    if let Some(ref mut td) = layer.text {
        td.font_family = st.tool_opts.font_family.clone();
        td.font_size = st.tool_opts.font_size as f64;
        td.fill_color = st.tool_opts.font_color;
        td.align = TextAlign::Center;
        if d.dx.abs() > 24.0 && d.dy.abs() > 24.0 {
            td.box_size = Some([d.dx.abs() as f64 * 2.0, d.dy.abs() as f64 * 2.0]);
        }
    }

    if let Some(comp) = st.active_comp_mut() {
        comp.layers.insert(0, layer);
        st.session.selected_layers = vec![uid];
        st.session.history.push_snapshot("New Text Layer", before);
        st.session.dirty = true;
        st.focus_panel(PanelId::Character);
        st.mark_dirty();
        st.notify(format!("Placed Text layer '{label}' at ({cx:.0}, {cy:.0})"));
    }
}
