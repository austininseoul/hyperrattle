//! Paint, Clone Stamp, Eraser, Roto Brush, Refine Edge, and Track Points stage tools.

use std::cell::RefCell;

use rattlefx_engine::model::{
    BezierPath, BezierVertex, BlendMode, Layer, LineCap, LineJoin, Mask, MaskMode, Project,
    PropValue, Property, ShapeItem, ShapeTransform,
};
use rune::{Drag, Phase, Tx};

use super::stage_to_comp;
use crate::state::{AppState, Rect, ToolId};

struct StrokeCapture {
    points: Vec<[f64; 2]>,
    before: Project,
}

thread_local! {
    static STROKE: RefCell<Option<StrokeCapture>> = const { RefCell::new(None) };
    static CLONE_SOURCE: RefCell<Option<[f64; 2]>> = const { RefCell::new(None) };
}

/// Handles Brush, Clone Stamp, Eraser, Roto Brush, Refine Edge, and Track Points drags on stage.
pub fn on_paint_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);
    let tool = st.tool;

    // Alt+click with Clone Stamp records the clone source anchor point.
    if tool == ToolId::CloneStamp && d.press_mods().alt {
        if d.phase == Phase::Down {
            CLONE_SOURCE.with(|s| *s.borrow_mut() = Some([cx, cy]));
            st.notify(format!("Clone source set at ({cx:.0}, {cy:.0})"));
        }
        return;
    }

    // Track Points places a tracked Null object at the clicked coordinate.
    if tool == ToolId::TrackPoints {
        if d.phase == Phase::Up && !d.cancelled() {
            let Some((cw, ch, dur, idx)) = st.active_comp().map(|c| (c.width, c.height, c.duration, c.layers.len() + 1)) else {
                return;
            };
            let before = st.session.project.clone();
            let uid = st.session.project.alloc_uid();
            let mut tracker = Layer::new_null(uid, format!("Track Point {idx}"), cw, ch, dur);
            tracker.transform.position.value = PropValue::Vec3([cx, cy, 0.0]);
            tracker.transform.position.add_keyframe(st.session.current_time, PropValue::Vec3([cx, cy, 0.0]));
            if let Some(comp) = st.active_comp_mut() {
                comp.layers.insert(0, tracker);
                st.session.selected_layers = vec![uid];
                st.session.history.push_snapshot("Add Track Point", before);
                st.session.dirty = true;
                st.mark_dirty();
                st.notify(format!("Added Track Point {idx} at ({cx:.0}, {cy:.0})"));
            }
        }
        return;
    }

    match d.phase {
        Phase::Down => {
            STROKE.with(|s| {
                *s.borrow_mut() = Some(StrokeCapture {
                    points: vec![[cx, cy]],
                    before: st.session.project.clone(),
                });
            });
        }
        Phase::Move => {
            STROKE.with(|slot| {
                if let Some(ref mut cap) = *slot.borrow_mut() {
                    let append = cap.points.last().is_none_or(|p| (p[0] - cx).hypot(p[1] - cy) >= 6.0);
                    if append {
                        cap.points.push([cx, cy]);
                    }
                }
            });
        }
        Phase::Up => {
            let cap = STROKE.with(|slot| slot.borrow_mut().take());
            let Some(cap) = cap else { return };
            if d.cancelled() || cap.points.is_empty() {
                return;
            }

            let stroke_w = st.tool_opts.brush_size.max(2.0) as f64;
            match tool {
                ToolId::Eraser | ToolId::RotoBrush | ToolId::RefineEdge => {
                    // Commit as an Add / Subtract / feathered vector mask on the selected layer.
                    if st.selected_layer().is_some() {
                        let mask_uid = st.session.project.alloc_uid();
                        let mut verts: Vec<BezierVertex> = cap.points.iter().map(|&p| BezierVertex::corner(p[0], p[1])).collect();
                        if verts.len() == 1 {
                            let p = verts[0].pos;
                            let r = stroke_w * 0.5;
                            verts = BezierPath::ellipse(p[0], p[1], r, r).vertices;
                        }
                        let path = BezierPath { vertices: verts, closed: true };
                        let mut mask = Mask::new(
                            mask_uid,
                            match tool {
                                ToolId::Eraser => "Eraser Mask",
                                ToolId::RotoBrush => "Roto Matte",
                                _ => "Refine Edge",
                            },
                            path,
                        );
                        mask.mode = if tool == ToolId::Eraser || d.press_mods().alt {
                            MaskMode::Subtract
                        } else {
                            MaskMode::Add
                        };
                        let feather = ((100.0 - st.tool_opts.brush_hardness) * 0.4).max(if tool == ToolId::RefineEdge { 12.0 } else { 0.0 }) as f64;
                        mask.feather.value = PropValue::Vec2([feather, feather]);

                        if let Some(layer) = st.selected_layer_mut() {
                            layer.masks.push(mask);
                            st.session.history.push_snapshot(tool.label(), cap.before);
                            st.session.dirty = true;
                            st.mark_dirty();
                            st.notify(format!("Applied {} stroke ({} pts)", tool.label(), cap.points.len()));
                        }
                    } else {
                        st.notify("Select a layer before applying mask/roto stroke");
                    }
                }
                _ => {
                    // Brush & Clone Stamp: commit as a vector Paint Stroke shape layer so it renders cleanly in HDR.
                    let Some((cw, ch, dur, next_idx)) = st.active_comp().map(|c| (c.width, c.height, c.duration, c.layers.len() + 1)) else {
                        return;
                    };
                    let uid = st.session.project.alloc_uid();
                    let grp_uid = st.session.project.alloc_uid();
                    let path_uid = st.session.project.alloc_uid();
                    let stroke_uid = st.session.project.alloc_uid();
                    let half_w = cw as f64 * 0.5;
                    let half_h = ch as f64 * 0.5;
                    let mut verts: Vec<BezierVertex> = cap
                        .points
                        .iter()
                        .map(|&p| BezierVertex::corner(p[0] - half_w, p[1] - half_h))
                        .collect();
                    if verts.len() == 1 {
                        let p = verts[0].pos;
                        verts.push(BezierVertex::corner(p[0] + 1.0, p[1] + 1.0));
                    }
                    let path = BezierPath { vertices: verts, closed: false };
                    let mut layer = Layer::new_shape(uid, format!("{} Stroke {next_idx}", tool.label()), cw, ch, dur);
                    layer.shapes.push(ShapeItem::Group {
                        uid: grp_uid,
                        name: "Paint Stroke".to_string(),
                        enabled: true,
                        blend_mode: BlendMode::Normal,
                        items: vec![
                            ShapeItem::Path {
                                uid: path_uid,
                                name: "Stroke Path".to_string(),
                                enabled: true,
                                path: Property::new(path_uid + 1, "Path", "ADBE Vector Shape", PropValue::Path(path)),
                                reversed: false,
                            },
                            ShapeItem::Stroke {
                                uid: stroke_uid,
                                name: "Brush Stroke".to_string(),
                                enabled: true,
                                blend_mode: BlendMode::Normal,
                                color: Property::new(stroke_uid + 1, "Color", "ADBE Vector Stroke Color", PropValue::Color(st.tool_opts.fill_color)),
                                opacity: Property::new(stroke_uid + 2, "Opacity", "ADBE Vector Stroke Opacity", PropValue::Scalar(st.tool_opts.brush_opacity as f64)),
                                width: Property::new(stroke_uid + 3, "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(stroke_w)),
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
                        st.session.history.push_snapshot(format!("{} Stroke", tool.label()), cap.before);
                        st.session.dirty = true;
                        st.mark_dirty();
                        st.notify(format!("Painted {} stroke ({} pts)", tool.label(), cap.points.len()));
                    }
                }
            }
        }
    }
}
