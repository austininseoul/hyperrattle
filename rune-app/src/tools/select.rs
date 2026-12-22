//! Transform stage tools: Selection (pick/move/8-handle scale), Rotation, and Pan Behind (Anchor Point).

use std::cell::RefCell;

use rattlefx_engine::model::{Project, PropValue};
use rune::{Drag, Phase, Tx};

use super::{comp_scale, stage_to_comp};
use crate::state::{AppState, DragState, Rect};

thread_local! {
    static DRAG_SNAPSHOT: RefCell<Option<(String, Project)>> = const { RefCell::new(None) };
    static ROT_START_ANGLE: RefCell<f64> = const { RefCell::new(0.0) };
    static PAN_START_POS: RefCell<[f64; 3]> = const { RefCell::new([0.0; 3]) };
}

fn begin_snapshot(st: &AppState, label: &str) {
    DRAG_SNAPSHOT.with(|slot| {
        *slot.borrow_mut() = Some((label.to_string(), st.session.project.clone()));
    });
}

fn finish_snapshot(st: &mut AppState, cancelled: bool) {
    let snap = DRAG_SNAPSHOT.with(|slot| slot.borrow_mut().take());
    if let Some((label, before)) = snap {
        if cancelled {
            st.session.project = before;
            st.mark_dirty();
        } else {
            st.session.history.push_snapshot(label, before);
            st.session.dirty = true;
        }
    }
}

/// Computes the 8 scale handle screen coordinates for the currently selected layer.
fn selected_layer_handles(st: &AppState, comp_rect: Rect) -> Option<(u64, [f32; 2], [[f32; 2]; 8])> {
    let layer = st.selected_layer()?;
    let scale = comp_scale(st, comp_rect);
    let (cw, ch) = st.active_comp().map_or((1920.0_f32, 1080.0_f32), |c| (c.width as f32, c.height as f32));
    let time = st.session.current_time;
    let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([cw as f64 * 0.5, ch as f64 * 0.5, 0.0]);
    let scl = layer.transform.scale.eval_at(time).as_vec3().unwrap_or([100.0, 100.0, 100.0]);
    let lx = comp_rect.x + pos[0] as f32 * scale;
    let ly = comp_rect.y + pos[1] as f32 * scale;
    let [lw_px, lh_px] = layer.solid_size.map(|s| [s[0] as f32, s[1] as f32]).unwrap_or([cw * 0.42, ch * 0.24]);
    let hw = (lw_px * (scl[0].abs() as f32 / 100.0) * scale * 0.5).clamp(20.0, comp_rect.w * 0.65);
    let hh = (lh_px * (scl[1].abs() as f32 / 100.0) * scale * 0.5).clamp(16.0, comp_rect.h * 0.65);
    Some((
        layer.uid,
        [lx, ly],
        [
            [lx - hw, ly - hh],
            [lx, ly - hh],
            [lx + hw, ly - hh],
            [lx + hw, ly],
            [lx + hw, ly + hh],
            [lx, ly + hh],
            [lx - hw, ly + hh],
            [lx - hw, ly],
        ],
    ))
}

/// Hit-tests topmost visible unlocked layer under `(cx, cy)` in composition coordinates.
fn hit_test_layer(st: &AppState, cx: f64, cy: f64) -> Option<u64> {
    let comp = st.active_comp()?;
    let time = st.session.current_time;
    let cw = comp.width as f64;
    let ch = comp.height as f64;
    for layer in &comp.layers {
        if !layer.enabled || layer.locked || !layer.is_active_at(time) {
            continue;
        }
        let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([cw * 0.5, ch * 0.5, 0.0]);
        let scl = layer.transform.scale.eval_at(time).as_vec3().unwrap_or([100.0, 100.0, 100.0]);
        let [lw, lh] = layer.solid_size.map(|s| [s[0] as f64, s[1] as f64]).unwrap_or([cw * 0.42, ch * 0.24]);
        let hw = (lw * (scl[0].abs() / 100.0) * 0.5).max(36.0);
        let hh = (lh * (scl[1].abs() / 100.0) * 0.5).max(28.0);
        if (cx - pos[0]).abs() <= hw && (cy - pos[1]).abs() <= hh {
            return Some(layer.uid);
        }
    }
    None
}

/// Handles Selection tool (`V`): hit-test scale handles, pick layers, move position, or scale.
pub fn on_select_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let scale = comp_scale(st, comp_rect).max(1e-4);
    let time = st.session.current_time;

    match d.phase {
        Phase::Down => {
            // 1. Check 8 scale handles on selected layer first
            if st.viewer.show_handles
                && let Some((uid, _, handles)) = selected_layer_handles(st, comp_rect)
            {
                for (hi, [hx, hy]) in handles.iter().enumerate() {
                    if (d.x - hx).abs() <= 9.0 && (d.y - hy).abs() <= 9.0 {
                        if let Some(layer) = st.active_comp().and_then(|c| c.layer_by_id(uid))
                            && !layer.locked
                        {
                            let start_scale = layer.transform.scale.eval_at(time).as_vec3().unwrap_or([100.0, 100.0, 100.0]);
                            begin_snapshot(st, "Scale Layer");
                            st.drag = DragState::ScaleLayer { layer_uid: uid, handle: hi, start_scale };
                            return;
                        }
                    }
                }
            }

            // 2. Hit-test layer under pointer (or fall back to currently selected layer)
            let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);
            let target_uid = hit_test_layer(st, cx, cy)
                .or_else(|| st.selected_layer().filter(|l| !l.locked).map(|l| l.uid));

            if let Some(uid) = target_uid {
                if !st.session.selected_layers.contains(&uid) {
                    if d.press_mods().shift {
                        st.session.selected_layers.push(uid);
                    } else {
                        st.session.selected_layers = vec![uid];
                    }
                }
                if let Some(layer) = st.active_comp().and_then(|c| c.layer_by_id(uid))
                    && !layer.locked
                {
                    let start_pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
                    begin_snapshot(st, "Move Layer");
                    st.drag = DragState::MoveLayer { layer_uid: uid, start_pos };
                }
            }
        }
        Phase::Move => match st.drag.clone() {
            DragState::MoveLayer { layer_uid, start_pos } => {
                let mut dcx = (d.dx / scale) as f64;
                let mut dcy = (d.dy / scale) as f64;
                if d.press_mods().shift {
                    if dcx.abs() >= dcy.abs() {
                        dcy = 0.0;
                    } else {
                        dcx = 0.0;
                    }
                }
                let next = [start_pos[0] + dcx, start_pos[1] + dcy, start_pos[2]];
                if let Some(comp) = st.active_comp_mut()
                    && let Some(layer) = comp.layer_by_id_mut(layer_uid)
                {
                    if layer.transform.position.is_animated() {
                        layer.transform.position.add_keyframe(time, PropValue::Vec3(next));
                    } else {
                        layer.transform.position.value = PropValue::Vec3(next);
                    }
                }
                st.mark_dirty();
            }
            DragState::ScaleLayer { layer_uid, handle, start_scale } => {
                let sign_x = match handle {
                    0 | 6 | 7 => -1.0_f64,
                    2 | 3 | 4 => 1.0_f64,
                    _ => 0.0_f64,
                };
                let sign_y = match handle {
                    0 | 1 | 2 => -1.0_f64,
                    4 | 5 | 6 => 1.0_f64,
                    _ => 0.0_f64,
                };
                let dx_pct = (d.dx as f64 / scale as f64) * 0.45 * sign_x;
                let dy_pct = (d.dy as f64 / scale as f64) * 0.45 * sign_y;
                let uniform = d.press_mods().shift || (sign_x != 0.0 && sign_y != 0.0);
                let (nx, ny) = if uniform && sign_x != 0.0 && sign_y != 0.0 {
                    let delta = (dx_pct + dy_pct) * 0.5;
                    ((start_scale[0] + delta).clamp(1.0, 2000.0), (start_scale[1] + delta).clamp(1.0, 2000.0))
                } else {
                    ((start_scale[0] + dx_pct).clamp(1.0, 2000.0), (start_scale[1] + dy_pct).clamp(1.0, 2000.0))
                };
                let next = [nx, ny, start_scale[2]];
                if let Some(comp) = st.active_comp_mut()
                    && let Some(layer) = comp.layer_by_id_mut(layer_uid)
                {
                    if layer.transform.scale.is_animated() {
                        layer.transform.scale.add_keyframe(time, PropValue::Vec3(next));
                    } else {
                        layer.transform.scale.value = PropValue::Vec3(next);
                    }
                }
                st.mark_dirty();
            }
            _ => {}
        },
        Phase::Up => {
            let moved = d.dx.abs() > 0.5 || d.dy.abs() > 0.5;
            finish_snapshot(st, d.cancelled() || !moved);
            st.drag = DragState::None;
        }
    }
}

/// Handles Rotation tool (`W`): drags around selected layer's position to rotate `z_rotation`.
pub fn on_rotate_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let time = st.session.current_time;
    let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);

    match d.phase {
        Phase::Down => {
            if let Some(layer) = st.selected_layer()
                && !layer.locked
            {
                let uid = layer.uid;
                let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
                let start_rot = layer.transform.z_rotation.eval_at(time).as_f64().unwrap_or(0.0);
                let a0 = (cy - pos[1]).atan2(cx - pos[0]).to_degrees();
                ROT_START_ANGLE.with(|s| *s.borrow_mut() = a0);
                begin_snapshot(st, "Rotate Layer");
                st.drag = DragState::RotateLayer { layer_uid: uid, start_rot };
            }
        }
        Phase::Move => {
            if let DragState::RotateLayer { layer_uid, start_rot } = st.drag {
                let a0 = ROT_START_ANGLE.with(|s| *s.borrow());
                if let Some(comp) = st.active_comp_mut()
                    && let Some(layer) = comp.layer_by_id_mut(layer_uid)
                {
                    let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
                    let a1 = (cy - pos[1]).atan2(cx - pos[0]).to_degrees();
                    let mut rot = start_rot + (a1 - a0);
                    if d.press_mods().shift {
                        rot = (rot / 45.0).round() * 45.0;
                    }
                    if layer.transform.z_rotation.is_animated() {
                        layer.transform.z_rotation.add_keyframe(time, PropValue::Scalar(rot));
                    } else {
                        layer.transform.z_rotation.value = PropValue::Scalar(rot);
                    }
                }
                st.mark_dirty();
            }
        }
        Phase::Up => {
            let moved = d.dx.abs() > 0.5 || d.dy.abs() > 0.5;
            finish_snapshot(st, d.cancelled() || !moved);
            st.drag = DragState::None;
        }
    }
}

/// Handles Pan Behind tool (`Y`): moves anchor point and compensates position equally.
pub fn on_pan_behind_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let scale = comp_scale(st, comp_rect).max(1e-4);
    let time = st.session.current_time;

    match d.phase {
        Phase::Down => {
            if let Some(layer) = st.selected_layer()
                && !layer.locked
            {
                let uid = layer.uid;
                let start_anchor = layer.transform.anchor_point.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
                let start_pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
                PAN_START_POS.with(|s| *s.borrow_mut() = start_pos);
                begin_snapshot(st, "Move Anchor Point");
                st.drag = DragState::MoveAnchor { layer_uid: uid, start_anchor };
            }
        }
        Phase::Move => {
            if let DragState::MoveAnchor { layer_uid, start_anchor } = st.drag {
                let start_pos = PAN_START_POS.with(|s| *s.borrow());
                let dcx = (d.dx / scale) as f64;
                let dcy = (d.dy / scale) as f64;
                let next_anchor = [start_anchor[0] + dcx, start_anchor[1] + dcy, start_anchor[2]];
                let next_pos = [start_pos[0] + dcx, start_pos[1] + dcy, start_pos[2]];
                if let Some(comp) = st.active_comp_mut()
                    && let Some(layer) = comp.layer_by_id_mut(layer_uid)
                {
                    if layer.transform.anchor_point.is_animated() {
                        layer.transform.anchor_point.add_keyframe(time, PropValue::Vec3(next_anchor));
                    } else {
                        layer.transform.anchor_point.value = PropValue::Vec3(next_anchor);
                    }
                    if layer.transform.position.is_animated() {
                        layer.transform.position.add_keyframe(time, PropValue::Vec3(next_pos));
                    } else {
                        layer.transform.position.value = PropValue::Vec3(next_pos);
                    }
                }
                st.mark_dirty();
            }
        }
        Phase::Up => {
            let moved = d.dx.abs() > 0.5 || d.dy.abs() > 0.5;
            finish_snapshot(st, d.cancelled() || !moved);
            st.drag = DragState::None;
        }
    }
}
