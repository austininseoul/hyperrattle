//! Vector Shape & Mask drawing tool (`Q`): Rect, RoundedRect, Ellipse, Polygon, Star.

use rattlefx_engine::model::{
    BezierPath, BlendMode, FillRule, Layer, LineCap, LineJoin, Mask, PolystarKind, PropValue,
    Property, ShapeItem, ShapeTransform,
};
use rune::{Drag, Phase, Tx};

use super::stage_to_comp;
use crate::state::{AppState, DragState, Rect, ShapeToolKind, ToolCreates};

/// Handles Shape tool drags on stage, creating either a Shape Layer or a Vector Mask.
pub fn on_shape_drag(st: &mut AppState, d: &mut Drag, _tx: &mut Tx, comp_rect: Rect) {
    let [cx, cy] = stage_to_comp(st, comp_rect, d.x, d.y);

    match d.phase {
        Phase::Down => {
            st.drag = DragState::DrawShape {
                start_comp: [cx as f32, cy as f32],
                cur_comp: [cx as f32, cy as f32],
            };
        }
        Phase::Move => {
            if let DragState::DrawShape { start_comp, .. } = st.drag {
                st.drag = DragState::DrawShape { start_comp, cur_comp: [cx as f32, cy as f32] };
            }
        }
        Phase::Up => {
            let DragState::DrawShape { start_comp, .. } = st.drag else {
                st.drag = DragState::None;
                return;
            };
            st.drag = DragState::None;
            if d.cancelled() {
                return;
            }

            let mut x0 = start_comp[0] as f64;
            let mut y0 = start_comp[1] as f64;
            let mut x1 = cx;
            let mut y1 = cy;
            if (x1 - x0).abs() < 6.0 && (y1 - y0).abs() < 6.0 {
                // Single click creates a crisp 240x160 default shape centered at click
                x0 = cx - 120.0;
                y0 = cy - 80.0;
                x1 = cx + 120.0;
                y1 = cy + 80.0;
            } else if d.press_mods().shift {
                let side = (x1 - x0).abs().max((y1 - y0).abs());
                x1 = x0 + side * (x1 - x0).signum();
                y1 = y0 + side * (y1 - y0).signum();
            }

            let min_x = x0.min(x1);
            let min_y = y0.min(y1);
            let w = (x1 - x0).abs().max(8.0);
            let h = (y1 - y0).abs().max(8.0);
            let center_x = min_x + w * 0.5;
            let center_y = min_y + h * 0.5;

            let kind = st.tool_opts.shape_kind;
            let before = st.session.project.clone();

            if st.tool_opts.creates == ToolCreates::Mask && st.selected_layer().is_some() {
                let path = match kind {
                    ShapeToolKind::Ellipse => BezierPath::ellipse(center_x, center_y, w * 0.5, h * 0.5),
                    _ => BezierPath::rect(min_x, min_y, w, h),
                };
                let mask_uid = st.session.project.alloc_uid();
                if let Some(layer) = st.selected_layer_mut() {
                    let idx = layer.masks.len() + 1;
                    layer.masks.push(Mask::new(mask_uid, format!("Mask {idx}"), path));
                    st.session.history.push_snapshot("Draw Mask", before);
                    st.session.dirty = true;
                    st.mark_dirty();
                    st.notify(format!("Added Mask {idx} ({})", kind.label()));
                }
                return;
            }

            let Some((cw, ch, dur, next_idx)) = st.active_comp().map(|c| (c.width, c.height, c.duration, c.layers.len() + 1)) else {
                return;
            };

            let uid = st.session.project.alloc_uid();
            let grp_uid = st.session.project.alloc_uid();
            let geom_uid = st.session.project.alloc_uid();
            let fill_uid = st.session.project.alloc_uid();
            let stroke_uid = st.session.project.alloc_uid();

            let geom = match kind {
                ShapeToolKind::Rect | ShapeToolKind::RoundedRect => ShapeItem::Rect {
                    uid: geom_uid,
                    name: format!("{} 1", kind.label()),
                    enabled: true,
                    size: Property::new(geom_uid + 1, "Size", "ADBE Vector Rect Size", PropValue::Vec2([w, h])),
                    position: Property::new(geom_uid + 2, "Position", "ADBE Vector Rect Position", PropValue::Vec2([0.0, 0.0])),
                    roundness: Property::new(
                        geom_uid + 3,
                        "Roundness",
                        "ADBE Vector Rect Roundness",
                        PropValue::Scalar(if kind == ShapeToolKind::RoundedRect { (w.min(h) * 0.2).min(36.0) } else { 0.0 }),
                    ),
                    reversed: false,
                },
                ShapeToolKind::Ellipse => ShapeItem::Ellipse {
                    uid: geom_uid,
                    name: "Ellipse 1".to_string(),
                    enabled: true,
                    size: Property::new(geom_uid + 1, "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([w, h])),
                    position: Property::new(geom_uid + 2, "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([0.0, 0.0])),
                    reversed: false,
                },
                ShapeToolKind::Polygon | ShapeToolKind::Star => {
                    let outer = w.min(h) * 0.5;
                    ShapeItem::Polystar {
                        uid: geom_uid,
                        name: format!("{} 1", kind.label()),
                        enabled: true,
                        kind: if kind == ShapeToolKind::Star { PolystarKind::Star } else { PolystarKind::Polygon },
                        points: Property::new(geom_uid + 1, "Points", "ADBE Vector Star Points", PropValue::Scalar(if kind == ShapeToolKind::Star { 5.0 } else { 6.0 })),
                        position: Property::new(geom_uid + 2, "Position", "ADBE Vector Star Position", PropValue::Vec2([0.0, 0.0])),
                        rotation: Property::new(geom_uid + 3, "Rotation", "ADBE Vector Star Rotation", PropValue::Scalar(0.0)),
                        inner_radius: Property::new(geom_uid + 4, "Inner Radius", "ADBE Vector Star Inner Radius", PropValue::Scalar(outer * 0.45)),
                        outer_radius: Property::new(geom_uid + 5, "Outer Radius", "ADBE Vector Star Outer Radius", PropValue::Scalar(outer)),
                        inner_roundness: Property::new(geom_uid + 6, "Inner Roundness", "ADBE Vector Star Inner Round", PropValue::Scalar(0.0)),
                        outer_roundness: Property::new(geom_uid + 7, "Outer Roundness", "ADBE Vector Star Outer Round", PropValue::Scalar(0.0)),
                        reversed: false,
                    }
                }
            };

            let mut group_items = vec![geom];
            if st.tool_opts.fill_enabled {
                group_items.push(ShapeItem::Fill {
                    uid: fill_uid,
                    name: "Fill 1".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: Property::new(fill_uid + 1, "Color", "ADBE Vector Fill Color", PropValue::Color(st.tool_opts.fill_color)),
                    opacity: Property::new(fill_uid + 2, "Opacity", "ADBE Vector Fill Opacity", PropValue::Scalar(100.0)),
                    fill_rule: FillRule::NonZero,
                });
            }
            if st.tool_opts.stroke_enabled && st.tool_opts.stroke_width > 0.0 {
                group_items.push(ShapeItem::Stroke {
                    uid: stroke_uid,
                    name: "Stroke 1".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: Property::new(stroke_uid + 1, "Color", "ADBE Vector Stroke Color", PropValue::Color(st.tool_opts.stroke_color)),
                    opacity: Property::new(stroke_uid + 2, "Opacity", "ADBE Vector Stroke Opacity", PropValue::Scalar(100.0)),
                    width: Property::new(stroke_uid + 3, "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(st.tool_opts.stroke_width as f64)),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    miter_limit: Property::new(stroke_uid + 4, "Miter Limit", "ADBE Vector Stroke Miter Limit", PropValue::Scalar(4.0)),
                    dashes: Vec::new(),
                    dash_offset: Property::new(stroke_uid + 5, "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
                });
            }

            let mut layer = Layer::new_shape(uid, format!("{} Layer {next_idx}", kind.label()), cw, ch, dur);
            layer.transform.position.value = PropValue::Vec3([center_x, center_y, 0.0]);
            layer.solid_size = Some([w.round() as u32, h.round() as u32]);
            layer.shapes.push(ShapeItem::Group {
                uid: grp_uid,
                name: "Group 1".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                items: group_items,
                transform: ShapeTransform::default(),
            });

            if let Some(comp) = st.active_comp_mut() {
                comp.layers.insert(0, layer);
                st.session.selected_layers = vec![uid];
                st.session.history.push_snapshot(format!("Draw {}", kind.label()), before);
                st.session.dirty = true;
                st.mark_dirty();
                st.notify(format!("Created {} Layer ({:.0}×{:.0})", kind.label(), w, h));
            }
        }
    }
}
