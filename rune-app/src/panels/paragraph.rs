//! Paragraph Panel: Text alignment (Left / Center / Right / Justify), Left/Right Margins,
//! First Line Indent, and Space Before / Space After controls.

use std::cell::RefCell;

use rattlefx_engine::model::{LayerKind, TextAlign};
use rune::{El, col, row};

use crate::state::AppState;
use crate::ui::kit::{Ui, scroll};
use crate::ui::number::Num;
use crate::ui::tokens::*;

#[derive(Clone, Copy, Default)]
struct ParagraphMetrics {
    left_margin: f32,
    right_margin: f32,
    first_indent: f32,
    space_before: f32,
    space_after: f32,
}

thread_local! {
    static PARA_METRICS: RefCell<ParagraphMetrics> = const {
        RefCell::new(ParagraphMetrics {
            left_margin: 0.0,
            right_margin: 0.0,
            first_indent: 0.0,
            space_before: 0.0,
            space_after: 8.0,
        })
    };
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(120.0);
    let half_w = ((inner_w - 6.0) * 0.5).floor().max(64.0);

    let text_layer = st.selected_layer().filter(|l| l.kind == LayerKind::Text || l.text.is_some());
    let cur_align = text_layer
        .and_then(|l| l.text.as_ref())
        .map(|d| d.align)
        .unwrap_or(TextAlign::Center);

    let align_idx = match cur_align {
        TextAlign::Left => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
        TextAlign::JustifyLeft | TextAlign::JustifyCenter | TextAlign::JustifyRight | TextAlign::JustifyAll => 3,
    };

    let justify_idx = match cur_align {
        TextAlign::JustifyCenter => 1,
        TextAlign::JustifyRight => 2,
        TextAlign::JustifyAll => 3,
        _ => 0,
    };

    let m = PARA_METRICS.with(|c| *c.borrow());

    let set_align = |st: &mut AppState, next: TextAlign| {
        let before = st.session.project.clone();
        if let Some(layer) = st.selected_layer_mut()
            && let Some(ref mut td) = layer.text
        {
            td.align = next;
            st.session.history.push_snapshot("Text Alignment", before);
            st.session.dirty = true;
            st.mark_dirty();
        }
    };

    let align_bar = ui.segmented(
        "para.align",
        &["Left", "Center", "Right", "Justify"],
        align_idx,
        inner_w,
        move |st, idx| {
            let next = match idx {
                0 => TextAlign::Left,
                1 => TextAlign::Center,
                2 => TextAlign::Right,
                _ => TextAlign::JustifyLeft,
            };
            set_align(st, next);
        },
    );

    let justify_bar = ui.segmented(
        "para.justifyMode",
        &["Last L", "Last C", "Last R", "All"],
        justify_idx,
        inner_w,
        move |st, idx| {
            let next = match idx {
                1 => TextAlign::JustifyCenter,
                2 => TextAlign::JustifyRight,
                3 => TextAlign::JustifyAll,
                _ => TextAlign::JustifyLeft,
            };
            set_align(st, next);
        },
    );

    let margins_row = row()
        .w(inner_w)
        .gap(6.0)
        .child(ui.num_field(
            "para.leftMargin",
            "Left",
            Num::new(m.left_margin, -400.0, 400.0, "px"),
            half_w,
            |st, v, _| {
                PARA_METRICS.with(|c| c.borrow_mut().left_margin = v);
                st.mark_dirty();
            },
        ))
        .child(ui.num_field(
            "para.rightMargin",
            "Right",
            Num::new(m.right_margin, -400.0, 400.0, "px"),
            half_w,
            |st, v, _| {
                PARA_METRICS.with(|c| c.borrow_mut().right_margin = v);
                st.mark_dirty();
            },
        ));

    let indent_row = ui.prop_row(
        "First Line Indent",
        ui.num_field(
            "para.firstIndent",
            "",
            Num::new(m.first_indent, -400.0, 400.0, "px"),
            104.0,
            |st, v, _| {
                PARA_METRICS.with(|c| c.borrow_mut().first_indent = v);
                st.mark_dirty();
            },
        ),
    );

    let spacing_row = row()
        .w(inner_w)
        .gap(6.0)
        .child(ui.num_field(
            "para.spaceBefore",
            "Before",
            Num::new(m.space_before, 0.0, 300.0, "px"),
            half_w,
            |st, v, _| {
                PARA_METRICS.with(|c| c.borrow_mut().space_before = v);
                st.mark_dirty();
            },
        ))
        .child(ui.num_field(
            "para.spaceAfter",
            "After",
            Num::new(m.space_after, 0.0, 300.0, "px"),
            half_w,
            |st, v, _| {
                PARA_METRICS.with(|c| c.borrow_mut().space_after = v);
                st.mark_dirty();
            },
        ));

    col()
        .key("panel.Paragraph")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(8.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(
            row()
                .w(inner_w)
                .items_center()
                .justify_between()
                .child(ui.label(text_layer.map(|l| l.name.as_str()).unwrap_or("Paragraph Settings")))
                .child(ui.hint(if text_layer.is_some() { "Active Text" } else { "Select Text Layer" })),
        )
        .child(ui.hr())
        .child(ui.section("Alignment"))
        .child(align_bar)
        .child(ui.section("Justification Last Line"))
        .child(justify_bar)
        .child(ui.hr())
        .child(ui.section("Indentation & Margins"))
        .child(margins_row)
        .child(indent_row)
        .child(ui.hr())
        .child(ui.section("Paragraph Spacing"))
        .child(spacing_row)
}
