//! Unified 3D Camera stage tool (`C`): Orbit, Track XY (Pan), and Track Z (Dolly).

use std::cell::RefCell;

use rattlefx_engine::model::{Layer, LayerKind, Project, PropValue};
use rune::{Drag, Phase, Tx};

use crate::state::{AppState, CameraToolKind, Rect};

struct CamDragStart {
    cam_uid: u64,
    pos: [f64; 3],
    poi: [f64; 3],
    before: Project,
}

thread_local! {
    static CAM_DRAG: RefCell<Option<CamDragStart>> = const { RefCell::new(None) };
}

/// Handles 3D Camera Orbit, Pan (Track XY), and Dolly (Track Z) drags on stage.
pub fn on_camera_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, _comp_rect: Rect) {
    let time = st.session.current_time;

    match d.phase {
        Phase::Down => {
            let before = st.session.project.clone();
            // Locate existing active camera layer or auto-create a 50mm 2-node camera.
            let mut cam_uid = st
                .active_comp()
                .and_then(|c| c.layers.iter().find(|l| l.kind == LayerKind::Camera && l.enabled))
                .map(|l| l.uid);

            if cam_uid.is_none() {
                if let Some((cw, ch, dur)) = st.active_comp().map(|c| (c.width, c.height, c.duration)) {
                    let uid = st.session.project.alloc_uid();
                    let cam = Layer::new_camera(uid, "Camera 1", cw, ch, dur);
                    if let Some(comp) = st.active_comp_mut() {
                        comp.layers.insert(0, cam);
                        cam_uid = Some(uid);
                    }
                }
            }

            if let Some(uid) = cam_uid
                && let Some(layer) = st.active_comp().and_then(|c| c.layer_by_id(uid))
            {
                let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([960.0, 540.0, -1600.0]);
                let poi = layer
                    .camera
                    .as_ref()
                    .and_then(|c| c.point_of_interest.eval_at(time).as_vec3())
                    .unwrap_or([960.0, 540.0, 0.0]);
                CAM_DRAG.with(|s| *s.borrow_mut() = Some(CamDragStart { cam_uid: uid, pos, poi, before }));
            }
        }
        Phase::Move => {
            let mode = st.tool_opts.camera_kind;
            CAM_DRAG.with(|slot| {
                let borrow = slot.borrow();
                let Some(ref start) = *borrow else { return };
                let Some(comp) = st.active_comp_mut() else { return };
                let Some(cam) = comp.layer_by_id_mut(start.cam_uid) else { return };

                let next_pos;
                let mut next_poi = start.poi;

                match mode {
                    CameraToolKind::Orbit => {
                        let rx = start.pos[0] - start.poi[0];
                        let ry = start.pos[1] - start.poi[1];
                        let rz = start.pos[2] - start.poi[2];
                        let radius = (rx * rx + ry * ry + rz * rz).sqrt().max(50.0);
                        let yaw0 = rx.atan2(-rz);
                        let pitch0 = (ry / radius).clamp(-0.98, 0.98).asin();
                        let yaw = yaw0 + (d.dx as f64) * 0.006;
                        let pitch = (pitch0 + (d.dy as f64) * 0.006).clamp(-1.35, 1.35);
                        let cos_p = pitch.cos();
                        next_pos = [
                            start.poi[0] + radius * cos_p * yaw.sin(),
                            start.poi[1] + radius * pitch.sin(),
                            start.poi[2] - radius * cos_p * yaw.cos(),
                        ];
                    }
                    CameraToolKind::Pan => {
                        let sx = -(d.dx as f64) * 1.8;
                        let sy = -(d.dy as f64) * 1.8;
                        next_pos = [start.pos[0] + sx, start.pos[1] + sy, start.pos[2]];
                        next_poi = [start.poi[0] + sx, start.poi[1] + sy, start.poi[2]];
                    }
                    CameraToolKind::Dolly => {
                        let dz = (d.dy as f64 - d.dx as f64 * 0.4) * 4.5;
                        next_pos = [start.pos[0], start.pos[1], (start.pos[2] + dz).clamp(-12000.0, -80.0)];
                    }
                }

                if cam.transform.position.is_animated() {
                    cam.transform.position.add_keyframe(time, PropValue::Vec3(next_pos));
                } else {
                    cam.transform.position.value = PropValue::Vec3(next_pos);
                }
                if let Some(ref mut copts) = cam.camera {
                    if copts.point_of_interest.is_animated() {
                        copts.point_of_interest.add_keyframe(time, PropValue::Vec3(next_poi));
                    } else {
                        copts.point_of_interest.value = PropValue::Vec3(next_poi);
                    }
                }
            });
            st.mark_dirty();
        }
        Phase::Up => {
            let start = CAM_DRAG.with(|slot| slot.borrow_mut().take());
            if let Some(start) = start {
                if d.cancelled() || (d.dx.abs() < 1.0 && d.dy.abs() < 1.0) {
                    st.session.project = start.before;
                    st.mark_dirty();
                } else {
                    st.session.history.push_snapshot(format!("Camera {}", st.tool_opts.camera_kind.label()), start.before);
                    st.session.dirty = true;
                }
            }
        }
    }
}
