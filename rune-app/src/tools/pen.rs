//! Bezier Pen tool (`G`): click to append vertices, drag to pull smooth symmetric tangent handles.

use std::cell::RefCell;

use rattlefx_engine::model::{
    BezierPath, BezierVertex, BlendMode, Layer, LineCap, LineJoin, Mask, Project, PropValue,
    Property, ShapeItem, ShapeTransform,
};
use rune::{Drag, Phase, Tx};

use super::stage_to_comp;
use crate::state::{AppState, Rect, ToolCreates};

thread_local! {
    static PEN_SNAPSHOT: RefCell<Option<Project>> = const { RefCell::new(None) };
    static PEN_ANCHOR: RefCell<[f64; 2]> = const { RefCell::new([0.0, 0.0]) };
}

/// Handles Pen tool click/drag on stage to append Bezier vertices and pull tangent handles.
pub fn on_pen_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);
    let time = st.session.current_time;

    match d.phase {
        Phase::Down => {
            PEN_SNAPSHOT.with(|s| *s.borrow_mut() = Some(st.session.project.clone()));
            PEN_ANCHOR.with(|s| *s.borrow_mut() = [cx, cy]);

            let as_mask = st.tool_opts.creates == ToolCreates::Mask && st.selected_layer().is_some();
            if as_mask {
                let new_mask_uid = st.session.project.alloc_uid();
                if let Some(layer) = st.selected_layer_mut() {
                    if layer.masks.is_empty() {
                        let path = BezierPath { vertices: vec![BezierVertex::corner(cx, cy)], closed: false };
                        layer.masks.push(Mask::new(new_mask_uid, "Mask 1", path));
                    } else if let Some(mask) = layer.masks.last_mut() {
                        let mut p = mask.path.eval_at(time).as_path().cloned().unwrap_or_default();
                        if let Some(first) = p.vertices.first()
                            && p.vertices.len() >= 3
                            && (first.pos[0] - cx).hypot(first.pos[1] - cy) < 16.0
                        {
                            p.closed = true;
                        } else {
                            p.vertices.push(BezierVertex::corner(cx, cy));
                        }
                        if mask.path.is_animated() {
                            mask.path.add_keyframe(time, PropValue::Path(p));
                        } else {
                            mask.path.value = PropValue::Path(p);
                        }
                    }
                }
                st.mark_dirty();
                return;
            }

            // Shape Path mode: append to selected Shape layer's Path item, or create one.
            let need_new_layer = !st.selected_layer().is_some_and(|l| l.kind == rattlefx_engine::model::LayerKind::Shape);
            if need_new_layer {
                let Some((cw, ch, dur, next_idx)) = st.active_comp().map(|c| (c.width, c.height, c.duration, c.layers.len() + 1)) else {
                    return;
                };
                let uid = st.session.project.alloc_uid();
                let grp_uid = st.session.project.alloc_uid();
                let path_uid = st.session.project.alloc_uid();
                let stroke_uid = st.session.project.alloc_uid();
                let local = [cx - cw as f64 * 0.5, cy - ch as f64 * 0.5];
                let path = BezierPath { vertices: vec![BezierVertex::corner(local[0], local[1])], closed: false };
                let mut layer = Layer::new_shape(uid, format!("Pen Path {next_idx}"), cw, ch, dur);
                layer.shapes.push(ShapeItem::Group {
                    uid: grp_uid,
                    name: "Path Group 1".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    items: vec![
                        ShapeItem::Path {
                            uid: path_uid,
                            name: "Path 1".to_string(),
                            enabled: true,
                            path: Property::new(path_uid + 1, "Path", "ADBE Vector Shape", PropValue::Path(path)),
                            reversed: false,
                        },
                        ShapeItem::Stroke {
                            uid: stroke_uid,
                            name: "Stroke 1".to_string(),
                            enabled: true,
                            blend_mode: BlendMode::Normal,
                            color: Property::new(stroke_uid + 1, "Color", "ADBE Vector Stroke Color", PropValue::Color(st.tool_opts.stroke_color)),
                            opacity: Property::new(stroke_uid + 2, "Opacity", "ADBE Vector Stroke Opacity", PropValue::Scalar(100.0)),
                            width: Property::new(stroke_uid + 3, "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(st.tool_opts.stroke_width.max(2.0) as f64)),
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            miter_limit: Property::new(stroke_uid + 4, "Miter Limit", "ADBE Vector Stroke Miter Limit", PropValue::Scalar(4.0)),
                            dashes: Vec::new(),
                            dash_offset: Property::new(stroke_uid + 5, "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
                        },
                    ],
                    transform: ShapeTransform::default(),
                });
                if let Some(comp) = st.active_comp_mut() {
                    comp.layers.insert(0, layer);
                    st.session.selected_layers = vec![uid];
                }
            } else if let Some(layer) = st.selected_layer_mut() {
                let pos = layer.transform.position.eval_at(time).as_vec3().unwrap_or([0.0; 3]);
                let local = [cx - pos[0], cy - pos[1]];
                append_shape_vertex(&mut layer.shapes, local, time);
            }
            st.mark_dirty();
        }
        Phase::Move => {
            let [ax, ay] = PEN_ANCHOR.with(|s| *s.borrow());
            let tx_out = cx - ax;
            let ty_out = cy - ay;
            if tx_out.hypot(ty_out) < 2.0 {
                return;
            }
            let as_mask = st.tool_opts.creates == ToolCreates::Mask;
            if as_mask {
                if let Some(layer) = st.selected_layer_mut()
                    && let Some(mask) = layer.masks.last_mut()
                {
                    let mut p = mask.path.eval_at(time).as_path().cloned().unwrap_or_default();
                    if let Some(last) = p.vertices.last_mut() {
                        last.out_tangent = [tx_out, ty_out];
                        last.in_tangent = [-tx_out, -ty_out];
                    }
                    if mask.path.is_animated() {
                        mask.path.add_keyframe(time, PropValue::Path(p));
                    } else {
                        mask.path.value = PropValue::Path(p);
                    }
                }
            } else if let Some(layer) = st.selected_layer_mut() {
                update_last_shape_tangent(&mut layer.shapes, [tx_out, ty_out], time);
            }
            st.mark_dirty();
        }
        Phase::Up => {
            let snap = PEN_SNAPSHOT.with(|s| s.borrow_mut().take());
            if let Some(before) = snap {
                if d.cancelled() {
                    st.session.project = before;
                    st.mark_dirty();
                } else {
                    st.session.history.push_snapshot("Pen Vertex", before);
                    st.session.dirty = true;
                }
            }
        }
    }
}

fn append_shape_vertex(items: &mut [ShapeItem], local: [f64; 2], time: f64) -> bool {
    for item in items.iter_mut() {
        match item {
            ShapeItem::Group { items: sub, .. } => {
                if append_shape_vertex(sub, local, time) {
                    return true;
                }
            }
            ShapeItem::Path { path, .. } => {
                let mut p = path.eval_at(time).as_path().cloned().unwrap_or_default();
                if let Some(first) = p.vertices.first()
                    && p.vertices.len() >= 3
                    && (first.pos[0] - local[0]).hypot(first.pos[1] - local[1]) < 16.0
                {
                    p.closed = true;
                } else {
                    p.vertices.push(BezierVertex::corner(local[0], local[1]));
                }
                if path.is_animated() {
                    path.add_keyframe(time, PropValue::Path(p));
                } else {
                    path.value = PropValue::Path(p);
                }
                return true;
            }
            _ => {}
        }
    }
    false
}

fn update_last_shape_tangent(items: &mut [ShapeItem], tangent: [f64; 2], time: f64) -> bool {
    for item in items.iter_mut() {
        match item {
            ShapeItem::Group { items: sub, .. } => {
                if update_last_shape_tangent(sub, tangent, time) {
                    return true;
                }
            }
            ShapeItem::Path { path, .. } => {
                let mut p = path.eval_at(time).as_path().cloned().unwrap_or_default();
                if let Some(last) = p.vertices.last_mut() {
                    last.out_tangent = tangent;
                    last.in_tangent = [-tangent[0], -tangent[1]];
                }
                if path.is_animated() {
                    path.add_keyframe(time, PropValue::Path(p));
                } else {
                    path.value = PropValue::Path(p);
                }
                return true;
            }
            _ => {}
        }
    }
    false
}
