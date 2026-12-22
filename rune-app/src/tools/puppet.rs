//! Puppet Position Pin tool (`Ctrl+P`): place pins on a layer and drag pins to deform the mesh.

use std::cell::RefCell;

use rattlefx_engine::model::{Project, PropValue, PuppetMesh, PuppetPin, PuppetPinKind};
use rune::{Drag, Phase, Tx};

use super::{comp_scale, stage_to_comp};
use crate::state::{AppState, Rect};

struct PuppetDragState {
    layer_uid: u64,
    pin_idx: usize,
    before: Project,
}

thread_local! {
    static PUPPET_DRAG: RefCell<Option<PuppetDragState>> = const { RefCell::new(None) };
}

/// Handles Puppet Pin placement and interactive pin dragging on stage.
pub fn on_puppet_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);
    let time = st.session.current_time;
    let scale = comp_scale(st, comp_rect).max(0.05);

    match d.phase {
        Phase::Down => {
            let Some(layer_uid) = st.selected_layer().filter(|l| !l.locked).map(|l| l.uid) else {
                st.notify("Select an unlocked layer to place Puppet Pins");
                return;
            };
            let before = st.session.project.clone();
            let hit_radius = 14.0 / scale as f64;

            // Check if clicking an existing pin
            let existing_idx = st
                .active_comp()
                .and_then(|c| c.layer_by_id(layer_uid))
                .and_then(|l| l.puppet.as_ref())
                .and_then(|mesh| {
                    mesh.pins.iter().position(|pin| {
                        let p = pin.position.eval_at(time).as_vec2().unwrap_or(pin.rest_position);
                        (p[0] - cx).hypot(p[1] - cy) <= hit_radius
                    })
                });

            let pin_idx = if let Some(idx) = existing_idx {
                idx
            } else {
                let pin_uid = st.session.project.alloc_uid();
                let mut created_idx = 0;
                if let Some(comp) = st.active_comp_mut()
                    && let Some(layer) = comp.layer_by_id_mut(layer_uid)
                {
                    let mesh = layer.puppet.get_or_insert_with(|| PuppetMesh {
                        enabled: true,
                        expansion: 3.0,
                        density: 6,
                        vertices: Vec::new(),
                        triangles: Vec::new(),
                        pins: Vec::new(),
                    });
                    mesh.enabled = true;
                    let idx = mesh.pins.len();
                    let mut pin = PuppetPin::new(pin_uid, format!("Puppet Pin {}", idx + 1), PuppetPinKind::Position, [cx, cy]);
                    pin.position.add_keyframe(time, PropValue::Vec2([cx, cy]));
                    mesh.pins.push(pin);
                    created_idx = idx;
                }
                st.notify(format!("Placed Puppet Pin {}", created_idx + 1));
                created_idx
            };

            PUPPET_DRAG.with(|s| *s.borrow_mut() = Some(PuppetDragState { layer_uid, pin_idx, before }));
            st.mark_dirty();
        }
        Phase::Move => {
            PUPPET_DRAG.with(|slot| {
                let borrow = slot.borrow();
                let Some(ref active) = *borrow else { return };
                if let Some(comp) = st.active_comp_mut()
                    && let Some(layer) = comp.layer_by_id_mut(active.layer_uid)
                    && let Some(ref mut mesh) = layer.puppet
                    && let Some(pin) = mesh.pins.get_mut(active.pin_idx)
                {
                    if pin.position.is_animated() {
                        pin.position.add_keyframe(time, PropValue::Vec2([cx, cy]));
                    } else {
                        pin.position.value = PropValue::Vec2([cx, cy]);
                    }
                }
            });
            st.mark_dirty();
        }
        Phase::Up => {
            let active = PUPPET_DRAG.with(|slot| slot.borrow_mut().take());
            if let Some(active) = active {
                if d.cancelled() {
                    st.session.project = active.before;
                    st.mark_dirty();
                } else {
                    st.session.history.push_snapshot("Puppet Pin", active.before);
                    st.session.dirty = true;
                }
            }
        }
    }
}
