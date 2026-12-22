//! Interactive Composition & Layer Hierarchy Flowchart Panel:
//! LR/TB layout toggle, Show Layers / Effects / Solids filter toggles, and clickable nodes
//! connecting Active Comp -> Layers -> Precomps & Effects with crisp connector lines.

use std::cell::RefCell;

use rattlefx_engine::model::LayerKind;
use rune::{Cursor, El, LineCap, Shape, canvas, col, el, row, text};

use crate::state::{AppState, PanelId};
use crate::ui::kit::{Look, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;

#[derive(Clone, Copy)]
struct FlowchartPrefs {
    lr: bool,
    show_layers: bool,
    show_effects: bool,
    show_solids: bool,
}

thread_local! {
    static FLOW_PREFS: RefCell<FlowchartPrefs> = const {
        RefCell::new(FlowchartPrefs {
            lr: true,
            show_layers: true,
            show_effects: true,
            show_solids: true,
        })
    };
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let prefs = FLOW_PREFS.with(|p| *p.borrow());

    let bar_h = 30.0_f32;
    let toggle_pill = |key: &str, lbl: &str, on: bool| -> El {
        row()
            .key(key.to_string())
            .role("button")
            .h(22.0)
            .px(7.0)
            .radius(4.0)
            .center()
            .fill(if on { t.selection } else { t.control })
            .hover(if on { t.selection } else { t.control_hover })
            .border(1.0, if on { alpha(t.accent, 0.5) } else { t.line })
            .cursor(Cursor::Pointer)
            .hit()
            .child(text(lbl.to_string()).font(TY_SMALL_MED).color(if on { t.accent_text } else { t.text2 }))
    };

    let toolbar = row()
        .w(w)
        .h(bar_h)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            row()
                .gap(5.0)
                .items_center()
                .child(toggle_pill("flow.dir", if prefs.lr { "Layout: LR" } else { "Layout: TB" }, true).on_press(|_: &mut AppState| {
                    FLOW_PREFS.with(|p| p.borrow_mut().lr = !p.borrow().lr);
                }))
                .child(toggle_pill("flow.layers", "Layers", prefs.show_layers).on_press(|_: &mut AppState| {
                    FLOW_PREFS.with(|p| p.borrow_mut().show_layers = !p.borrow().show_layers);
                }))
                .child(toggle_pill("flow.effects", "Effects", prefs.show_effects).on_press(|_: &mut AppState| {
                    FLOW_PREFS.with(|p| p.borrow_mut().show_effects = !p.borrow().show_effects);
                }))
                .child(toggle_pill("flow.solids", "Solids", prefs.show_solids).on_press(|_: &mut AppState| {
                    FLOW_PREFS.with(|p| p.borrow_mut().show_solids = !p.borrow().show_solids);
                })),
        )
        .child(
            ui.icon_btn_sm("flow.comp", &crate::ui::icons::COMP, "Return to Composition Viewer", Look::Idle)
                .on_press(|st: &mut AppState| {
                    st.mini_flowchart = false;
                    st.dock.center_active = PanelId::Composition;
                }),
        );

    let canvas_h = (h - bar_h).max(80.0);
    let Some(comp) = st.active_comp() else {
        return col()
            .key("panel.Flowchart")
            .w(w)
            .h(h)
            .fill(t.stage)
            .child(toolbar)
            .child(ui.empty("No Composition", "Create or open a composition to inspect its node graph.", None));
    };

    // Collect visible layer nodes
    let layers: Vec<_> = if prefs.show_layers {
        comp.layers
            .iter()
            .filter(|l| prefs.show_solids || l.kind != LayerKind::Solid)
            .collect()
    } else {
        Vec::new()
    };

    let node_w = 152.0_f32;
    let node_h = 36.0_f32;
    let sub_w = 136.0_f32;
    let sub_h = 26.0_f32;
    let pad_x = 18.0_f32;
    let pad_y = 18.0_f32;

    let mut lines = Shape::new();
    let mut nodes: Vec<El> = Vec::new();

    let (graph_w, graph_h) = if prefs.lr {
        // Left-to-Right: [Comp] -> [Layers column] -> [Effects / Precomps column]
        let row_gap = 12.0_f32;
        let layer_count = layers.len().max(1);
        let total_h = (layer_count as f32 * (node_h + row_gap) + pad_y * 2.0).max(canvas_h);
        let comp_x = pad_x;
        let comp_y = (total_h * 0.5 - node_h * 0.5).max(pad_y);
        let layer_x = comp_x + node_w + 44.0;
        let sub_x = layer_x + node_w + 42.0;

        // Comp root node
        let comp_id = comp.id;
        nodes.push(
            col()
                .key(format!("flow.comp.{comp_id}"))
                .absolute(comp_x, comp_y)
                .size(node_w, node_h + 6.0)
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(t.raised)
                .border(1.5, t.accent)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.session.project.active_comp_id = Some(comp_id);
                    st.dock.center_active = PanelId::Composition;
                    st.mark_dirty();
                })
                .child(text(measure::fit(&comp.name, node_w - 16.0, 12.0, 600.0)).font(TY_SEMI).color(t.text))
                .child(text(format!("{}×{} · {:.0}fps", comp.width, comp.height, comp.frame_rate.as_f64())).font(TY_SMALL).color(t.accent_text)),
        );

        let mut max_x = layer_x + node_w + pad_x;
        let mut max_y = total_h;

        for (i, layer) in layers.iter().enumerate() {
            let ly = pad_y + i as f32 * (node_h + row_gap);
            let selected = st.session.selected_layers.contains(&layer.uid);
            let uid = layer.uid;
            let lcol = label_color(layer.label);

            // Orthogonal connector from Comp right edge -> Layer left edge
            let mid_x = (comp_x + node_w + layer_x) * 0.5;
            lines = lines.stroke_with(
                vec![[comp_x + node_w, comp_y + 21.0], [mid_x, comp_y + 21.0], [mid_x, ly + node_h * 0.5], [layer_x, ly + node_h * 0.5]],
                false,
                1.2,
                LineCap::Round,
                if selected { t.accent } else { t.line_strong },
            );

            nodes.push(
                row()
                    .key(format!("flow.layer.{uid}"))
                    .absolute(layer_x, ly)
                    .size(node_w, node_h)
                    .px(7.0)
                    .gap(6.0)
                    .radius(5.0)
                    .items_center()
                    .fill(if selected { t.selection } else { t.raised })
                    .hover(t.hover)
                    .border(1.0, if selected { t.accent } else { t.line_strong })
                    .cursor(Cursor::Pointer)
                    .hit()
                    .on_press(move |st: &mut AppState| {
                        st.session.selected_layers = vec![uid];
                    })
                    .child(el().size(4.0, node_h - 10.0).radius(2.0).fill(lcol))
                    .child(
                        col()
                            .gap(1.0)
                            .child(text(measure::fit(&layer.name, node_w - 28.0, 11.0, 500.0)).font(TY_SMALL_MED).color(t.text))
                            .child(
                                text(format!(
                                    "#{}{}",
                                    i + 1,
                                    if layer.is_3d { " · 3D" } else { "" }
                                ))
                                .font(TY_CODE_SM)
                                .color(t.text3),
                            ),
                    ),
            );

            // Sub-nodes: Precomp source comp or Effects stack
            let mut sub_y = ly;
            if layer.kind == LayerKind::Precomp
                && let Some(src_id) = layer.source_id
            {
                let sub_name = st
                    .session
                    .project
                    .comp_by_id(src_id)
                    .map(|c| c.name.as_str())
                    .unwrap_or("Precomp");
                lines = lines.line([layer_x + node_w, ly + node_h * 0.5], [sub_x, sub_y + sub_h * 0.5], 1.2, LineCap::Round, t.accent_text);
                nodes.push(
                    row()
                        .key(format!("flow.precomp.{uid}.{src_id}"))
                        .absolute(sub_x, sub_y)
                        .size(sub_w, sub_h)
                        .px(7.0)
                        .radius(4.0)
                        .items_center()
                        .fill(t.control)
                        .border(1.0, alpha(t.accent, 0.6))
                        .cursor(Cursor::Pointer)
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            st.session.project.active_comp_id = Some(src_id);
                            st.mark_dirty();
                        })
                        .child(text(format!("Comp: {}", measure::fit(sub_name, sub_w - 46.0, 11.0, 500.0))).font(TY_SMALL_MED).color(t.accent_text)),
                );
                max_x = max_x.max(sub_x + sub_w + pad_x);
                sub_y += sub_h + 4.0;
            }

            if prefs.show_effects {
                for (fi, fx) in layer.effects.iter().take(2).enumerate() {
                    let fx_y = sub_y + fi as f32 * (sub_h + 4.0);
                    let fx_mid = (layer_x + node_w + sub_x) * 0.5;
                    lines = lines.stroke_with(
                        vec![[layer_x + node_w, ly + node_h * 0.5], [fx_mid, ly + node_h * 0.5], [fx_mid, fx_y + sub_h * 0.5], [sub_x, fx_y + sub_h * 0.5]],
                        false,
                        1.0,
                        LineCap::Round,
                        alpha(t.warn, 0.7),
                    );
                    nodes.push(
                        row()
                            .key(format!("flow.fx.{uid}.{}", fx.uid))
                            .absolute(sub_x, fx_y)
                            .size(sub_w, sub_h)
                            .px(7.0)
                            .radius(4.0)
                            .items_center()
                            .fill(t.control)
                            .hover(t.control_hover)
                            .border(1.0, alpha(t.warn, 0.45))
                            .cursor(Cursor::Pointer)
                            .hit()
                            .on_press(move |st: &mut AppState| {
                                st.session.selected_layers = vec![uid];
                                st.focus_panel(PanelId::EffectControls);
                            })
                            .child(text(format!("FX · {}", measure::fit(&fx.name, sub_w - 36.0, 11.0, 450.0))).font(TY_SMALL).color(t.text2)),
                    );
                    max_x = max_x.max(sub_x + sub_w + pad_x);
                    max_y = max_y.max(fx_y + sub_h + pad_y);
                }
            }
        }
        (max_x.max(w), max_y.max(canvas_h))
    } else {
        // Top-to-Bottom layout: [Comp] above [Layers row] above [Effects]
        let col_gap = 12.0_f32;
        let total_w = (layers.len().max(1) as f32 * (node_w + col_gap) + pad_x * 2.0).max(w);
        let comp_x = (total_w * 0.5 - node_w * 0.5).max(pad_x);
        let comp_y = pad_y;
        let layer_y = comp_y + node_h + 44.0;
        let fx_y = layer_y + node_h + 36.0;

        let comp_id = comp.id;
        nodes.push(
            col()
                .key(format!("flow.tb.comp.{comp_id}"))
                .absolute(comp_x, comp_y)
                .size(node_w, node_h + 6.0)
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(t.raised)
                .border(1.5, t.accent)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.session.project.active_comp_id = Some(comp_id);
                    st.dock.center_active = PanelId::Composition;
                })
                .child(text(measure::fit(&comp.name, node_w - 16.0, 12.0, 600.0)).font(TY_SEMI).color(t.text))
                .child(text(format!("{}×{} · {} layers", comp.width, comp.height, comp.layers.len())).font(TY_SMALL).color(t.accent_text)),
        );

        let mut max_h = layer_y + node_h + pad_y;
        for (i, layer) in layers.iter().enumerate() {
            let lx = pad_x + i as f32 * (node_w + col_gap);
            let selected = st.session.selected_layers.contains(&layer.uid);
            let uid = layer.uid;
            let mid_y = (comp_y + node_h + 6.0 + layer_y) * 0.5;
            lines = lines.stroke_with(
                vec![[comp_x + node_w * 0.5, comp_y + node_h + 6.0], [comp_x + node_w * 0.5, mid_y], [lx + node_w * 0.5, mid_y], [lx + node_w * 0.5, layer_y]],
                false,
                1.2,
                LineCap::Round,
                if selected { t.accent } else { t.line_strong },
            );
            nodes.push(
                row()
                    .key(format!("flow.tb.layer.{uid}"))
                    .absolute(lx, layer_y)
                    .size(node_w, node_h)
                    .px(7.0)
                    .gap(6.0)
                    .radius(5.0)
                    .items_center()
                    .fill(if selected { t.selection } else { t.raised })
                    .border(1.0, if selected { t.accent } else { t.line_strong })
                    .cursor(Cursor::Pointer)
                    .hit()
                    .on_press(move |st: &mut AppState| st.session.selected_layers = vec![uid])
                    .child(el().size(4.0, node_h - 10.0).radius(2.0).fill(label_color(layer.label)))
                    .child(text(measure::fit(&layer.name, node_w - 28.0, 11.0, 500.0)).font(TY_SMALL_MED).color(t.text)),
            );

            if prefs.show_effects && !layer.effects.is_empty() {
                lines = lines.line([lx + node_w * 0.5, layer_y + node_h], [lx + node_w * 0.5, fx_y], 1.0, LineCap::Round, alpha(t.warn, 0.7));
                nodes.push(
                    row()
                        .key(format!("flow.tb.fx.{uid}"))
                        .absolute(lx + 8.0, fx_y)
                        .size(sub_w, sub_h)
                        .px(7.0)
                        .radius(4.0)
                        .items_center()
                        .fill(t.control)
                        .border(1.0, alpha(t.warn, 0.45))
                        .cursor(Cursor::Pointer)
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            st.session.selected_layers = vec![uid];
                            st.focus_panel(PanelId::EffectControls);
                        })
                        .child(text(format!("{} effect(s)", layer.effects.len())).font(TY_SMALL).color(t.text2)),
                );
                max_h = max_h.max(fx_y + sub_h + pad_y);
            }
        }
        (total_w, max_h.max(canvas_h))
    };

    let mut graph = el().w(graph_w).h(graph_h).fill(t.stage).child(el().w(graph_w).h(graph_h).inert().child(canvas(lines)));
    for node in nodes {
        graph = graph.child(node);
    }

    col()
        .key("panel.Flowchart")
        .w(w)
        .h(h)
        .fill(t.stage)
        .child(toolbar)
        .child(el().w(w).h(canvas_h).scroll(scroll()).child(graph))
}
