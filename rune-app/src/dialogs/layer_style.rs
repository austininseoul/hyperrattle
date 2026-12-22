//! Layer Styles Dialog: All 9 Layer Styles toggles & parameters + Comp Global Light (Angle & Altitude).

use rattlefx_engine::model::{
    BevelStyle, BevelTechnique, BlendMode, GlowSource, GlowTechnique, GradientKind, GradientStop,
    LayerStyle, PropValue, Property, StrokePosition,
};
use rune::{El, col, row};

use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Edit, Ui};
use crate::ui::number::Num;

const STYLE_NAMES: [&str; 9] = [
    "Drop Shadow",
    "Inner Shadow",
    "Outer Glow",
    "Inner Glow",
    "Bevel and Emboss",
    "Satin",
    "Color Overlay",
    "Gradient Overlay",
    "Stroke",
];

fn default_style(idx: usize, base_uid: u64) -> LayerStyle {
    let p = |off: u64, name: &str, v: PropValue| Property::new(base_uid + off, name, name, v);
    match idx {
        0 => LayerStyle::DropShadow {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: p(1, "Color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            opacity: p(2, "Opacity", PropValue::Scalar(75.0)),
            use_global_light: true,
            angle: p(3, "Angle", PropValue::Scalar(120.0)),
            distance: p(4, "Distance", PropValue::Scalar(14.0)),
            spread: p(5, "Spread", PropValue::Scalar(0.0)),
            size: p(6, "Size", PropValue::Scalar(18.0)),
            noise: p(7, "Noise", PropValue::Scalar(0.0)),
            layer_knocks_out: true,
        },
        1 => LayerStyle::InnerShadow {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: p(1, "Color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            opacity: p(2, "Opacity", PropValue::Scalar(65.0)),
            use_global_light: true,
            angle: p(3, "Angle", PropValue::Scalar(120.0)),
            distance: p(4, "Distance", PropValue::Scalar(8.0)),
            choke: p(5, "Choke", PropValue::Scalar(0.0)),
            size: p(6, "Size", PropValue::Scalar(12.0)),
            noise: p(7, "Noise", PropValue::Scalar(0.0)),
        },
        2 => LayerStyle::OuterGlow {
            enabled: true,
            blend_mode: BlendMode::Screen,
            opacity: p(1, "Opacity", PropValue::Scalar(80.0)),
            noise: p(2, "Noise", PropValue::Scalar(0.0)),
            color: p(3, "Color", PropValue::Color([0.29, 0.68, 1.0, 1.0])),
            technique: GlowTechnique::Softer,
            spread: p(4, "Spread", PropValue::Scalar(10.0)),
            size: p(5, "Size", PropValue::Scalar(24.0)),
            range: p(6, "Range", PropValue::Scalar(50.0)),
            jitter: p(7, "Jitter", PropValue::Scalar(0.0)),
        },
        3 => LayerStyle::InnerGlow {
            enabled: true,
            blend_mode: BlendMode::Screen,
            opacity: p(1, "Opacity", PropValue::Scalar(70.0)),
            noise: p(2, "Noise", PropValue::Scalar(0.0)),
            color: p(3, "Color", PropValue::Color([1.0, 0.92, 0.65, 1.0])),
            technique: GlowTechnique::Softer,
            source: GlowSource::Edge,
            choke: p(4, "Choke", PropValue::Scalar(0.0)),
            size: p(5, "Size", PropValue::Scalar(16.0)),
            range: p(6, "Range", PropValue::Scalar(50.0)),
            jitter: p(7, "Jitter", PropValue::Scalar(0.0)),
        },
        4 => LayerStyle::BevelEmboss {
            enabled: true,
            style: BevelStyle::InnerBevel,
            technique: BevelTechnique::Smooth,
            depth: p(1, "Depth", PropValue::Scalar(100.0)),
            direction_up: true,
            size: p(2, "Size", PropValue::Scalar(8.0)),
            soften: p(3, "Soften", PropValue::Scalar(2.0)),
            use_global_light: true,
            angle: p(4, "Angle", PropValue::Scalar(120.0)),
            altitude: p(5, "Altitude", PropValue::Scalar(30.0)),
            highlight_mode: BlendMode::Screen,
            highlight_color: p(6, "Highlight Color", PropValue::Color([1.0, 1.0, 1.0, 1.0])),
            highlight_opacity: p(7, "Highlight Opacity", PropValue::Scalar(75.0)),
            shadow_mode: BlendMode::Multiply,
            shadow_color: p(8, "Shadow Color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            shadow_opacity: p(9, "Shadow Opacity", PropValue::Scalar(65.0)),
        },
        5 => LayerStyle::Satin {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: p(1, "Color", PropValue::Color([0.1, 0.15, 0.35, 1.0])),
            opacity: p(2, "Opacity", PropValue::Scalar(50.0)),
            angle: p(3, "Angle", PropValue::Scalar(19.0)),
            distance: p(4, "Distance", PropValue::Scalar(11.0)),
            size: p(5, "Size", PropValue::Scalar(14.0)),
            invert: true,
        },
        6 => LayerStyle::ColorOverlay {
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: p(1, "Color", PropValue::Color([0.29, 0.62, 1.0, 1.0])),
            opacity: p(2, "Opacity", PropValue::Scalar(85.0)),
        },
        7 => LayerStyle::GradientOverlay {
            enabled: true,
            blend_mode: BlendMode::Normal,
            opacity: p(1, "Opacity", PropValue::Scalar(85.0)),
            kind: GradientKind::Linear,
            stops: vec![
                GradientStop { offset: 0.0, color: [0.16, 0.36, 0.88, 1.0] },
                GradientStop { offset: 1.0, color: [0.85, 0.35, 0.78, 1.0] },
            ],
            angle: p(2, "Angle", PropValue::Scalar(90.0)),
            scale: p(3, "Scale", PropValue::Scalar(100.0)),
            offset: p(4, "Offset", PropValue::Vec2([0.0, 0.0])),
            reverse: false,
            align_with_layer: true,
        },
        _ => LayerStyle::Stroke {
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: p(1, "Color", PropValue::Color([1.0, 1.0, 1.0, 1.0])),
            size: p(2, "Size", PropValue::Scalar(4.0)),
            position: StrokePosition::Outside,
            opacity: p(3, "Opacity", PropValue::Scalar(100.0)),
        },
    }
}

fn style_matches_idx(style: &LayerStyle, idx: usize) -> bool {
    matches!(
        (style, idx),
        (LayerStyle::DropShadow { .. }, 0)
            | (LayerStyle::InnerShadow { .. }, 1)
            | (LayerStyle::OuterGlow { .. }, 2)
            | (LayerStyle::InnerGlow { .. }, 3)
            | (LayerStyle::BevelEmboss { .. }, 4)
            | (LayerStyle::Satin { .. }, 5)
            | (LayerStyle::ColorOverlay { .. }, 6)
            | (LayerStyle::GradientOverlay { .. }, 7)
            | (LayerStyle::Stroke { .. }, 8)
    )
}

fn set_style_enabled(style: &mut LayerStyle, on: bool) {
    match style {
        LayerStyle::DropShadow { enabled, .. }
        | LayerStyle::InnerShadow { enabled, .. }
        | LayerStyle::OuterGlow { enabled, .. }
        | LayerStyle::InnerGlow { enabled, .. }
        | LayerStyle::BevelEmboss { enabled, .. }
        | LayerStyle::Satin { enabled, .. }
        | LayerStyle::ColorOverlay { enabled, .. }
        | LayerStyle::GradientOverlay { enabled, .. }
        | LayerStyle::Stroke { enabled, .. } => *enabled = on,
    }
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let w = (DialogKind::LayerStyle.size()[0] - 28.0).max(280.0);
    let half = ((w - 8.0) * 0.5).floor();

    let (gl_angle, gl_alt) = st
        .active_comp()
        .map(|c| (c.global_light.angle as f32, c.global_light.altitude as f32))
        .unwrap_or((120.0, 30.0));

    let Some(layer) = st.selected_layer() else {
        return col()
            .w(w)
            .gap(10.0)
            .child(ui.empty("No Layer Selected", "Select a layer in the Timeline to configure Layer Styles.", None))
            .child(row().w(w).justify_end().child(ui.btn("dlg.ls.close", "Close", Button::Primary).on_press(|st: &mut AppState| st.close_dialog())));
    };

    let time = st.session.current_time;
    let mut list = col().w(w).gap(6.0);

    for (idx, name) in STYLE_NAMES.iter().enumerate() {
        let existing = layer.layer_styles.iter().find(|s| style_matches_idx(s, idx));
        let is_on = existing.is_some_and(LayerStyle::enabled);

        let mut card = col()
            .w(w)
            .px(8.0)
            .py(4.0)
            .gap(4.0)
            .radius(5.0)
            .fill(if is_on { t.control } else { t.panel })
            .border(1.0, if is_on { t.line_strong } else { t.line })
            .child(ui.switch_row(format!("dlg.ls.toggle.{idx}"), name, is_on, move |st, on| {
                let before = st.session.project.clone();
                let uid_base = st.session.project.alloc_uid() * 16;
                if let Some(l) = st.selected_layer_mut() {
                    if let Some(existing) = l.layer_styles.iter_mut().find(|s| style_matches_idx(s, idx)) {
                        set_style_enabled(existing, on);
                    } else if on {
                        l.layer_styles.push(default_style(idx, uid_base));
                    }
                    st.session.history.push_snapshot(format!("Layer Style: {}", STYLE_NAMES[idx]), before);
                    st.session.dirty = true;
                    st.mark_dirty();
                }
            }));

        if let Some(style) = existing.filter(|s| s.enabled()) {
            let p_w = ((w - 28.0) * 0.5).floor().max(80.0);
            let opacity = style.property_by_name("opacity").and_then(|p| p.eval_at(time).as_f64()).unwrap_or(75.0) as f32;
            let size_val = style
                .property_by_name("size")
                .or_else(|| style.property_by_name("scale"))
                .and_then(|p| p.eval_at(time).as_f64())
                .unwrap_or(14.0) as f32;
            let size_prop = if idx == 7 { "scale" } else { "size" };
            let size_lbl = if idx == 7 { "Scale" } else { "Size" };

            card = card.child(
                row()
                    .w(w - 16.0)
                    .gap(6.0)
                    .child(ui.num_field(
                        &format!("dlg.ls.{idx}.op"),
                        "Opacity",
                        Num::percent(opacity),
                        p_w,
                        move |st, v, ed| {
                            let before = (ed == Edit::End).then(|| st.session.project.clone());
                            if let Some(l) = st.selected_layer_mut()
                                && let Some(s) = l.layer_styles.iter_mut().find(|s| style_matches_idx(s, idx))
                                && let Some(prop) = s.property_by_name_mut("opacity")
                            {
                                prop.value = PropValue::Scalar(v as f64);
                            }
                            if let Some(prev) = before {
                                st.session.history.push_snapshot("Layer Style Opacity", prev);
                            }
                            st.mark_dirty();
                        },
                    ))
                    .child(ui.num_field(
                        &format!("dlg.ls.{idx}.sz"),
                        size_lbl,
                        Num::new(size_val, 0.0, 200.0, if idx == 7 { "%" } else { "px" }),
                        p_w,
                        move |st, v, ed| {
                            let before = (ed == Edit::End).then(|| st.session.project.clone());
                            if let Some(l) = st.selected_layer_mut()
                                && let Some(s) = l.layer_styles.iter_mut().find(|s| style_matches_idx(s, idx))
                                && let Some(prop) = s.property_by_name_mut(size_prop)
                            {
                                prop.value = PropValue::Scalar(v as f64);
                            }
                            if let Some(prev) = before {
                                st.session.history.push_snapshot("Layer Style Size", prev);
                            }
                            st.mark_dirty();
                        },
                    )),
            );
        }

        list = list.child(card);
    }

    col()
        .w(w)
        .gap(8.0)
        .child(
            row()
                .w(w)
                .items_center()
                .justify_between()
                .child(ui.label(format!("Layer: {}", layer.name)))
                .child(ui.badge(&format!("{} active", layer.layer_styles.iter().filter(|s| s.enabled()).count()), t.accent_text, t.selection)),
        )
        .child(ui.section("Composition Global Light"))
        .child(
            row()
                .w(w)
                .gap(8.0)
                .child(ui.num_field(
                    "dlg.ls.glAngle",
                    "Angle",
                    Num::new(gl_angle, -180.0, 180.0, "°"),
                    half,
                    |st, v, ed| {
                        let before = (ed == Edit::End).then(|| st.session.project.clone());
                        if let Some(c) = st.active_comp_mut() {
                            c.global_light.angle = v as f64;
                        }
                        if let Some(prev) = before {
                            st.session.history.push_snapshot("Global Light Angle", prev);
                        }
                        st.mark_dirty();
                    },
                ))
                .child(ui.num_field(
                    "dlg.ls.glAlt",
                    "Altitude",
                    Num::new(gl_alt, 0.0, 90.0, "°"),
                    half,
                    |st, v, ed| {
                        let before = (ed == Edit::End).then(|| st.session.project.clone());
                        if let Some(c) = st.active_comp_mut() {
                            c.global_light.altitude = v as f64;
                        }
                        if let Some(prev) = before {
                            st.session.history.push_snapshot("Global Light Altitude", prev);
                        }
                        st.mark_dirty();
                    },
                )),
        )
        .child(ui.hr())
        .child(ui.section("Layer Styles (All 9)"))
        .child(list)
        .child(ui.hr())
        .child(
            row()
                .w(w)
                .justify_end()
                .child(ui.btn("dlg.ls.done", "Done", Button::Primary).on_press(|st: &mut AppState| st.close_dialog())),
        )
}
