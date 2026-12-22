//! Dual-Tab Console Panel:
//! - Tab 1: **Expression Editor** — property picker, enable switch, editable expression box,
//!   Expression Language Menu quick-insert snippets (`wiggle(2, 30)`, `loopOut("cycle")`,
//!   `time * 90`, `thisComp.layer(1)`), and live syntax / evaluation readout via `rattlefx_engine::expr`.
//! - Tab 2: **ExtendScript `.jsx` Console** — script editor, Run Script button via
//!   `rattlefx_engine::script::run_script`, quick templates, and scrollable output log.

use std::cell::{Cell, RefCell};

use rattlefx_engine::expr::evaluate_expression;
use rattlefx_engine::model::{Layer, Property};
use rattlefx_engine::script::run_script;
use rune::{Cursor, El, col, row, text};

use crate::state::AppState;
use crate::ui::kit::{Button, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConsoleTab {
    Expression,
    ExtendScript,
}

const EXPR_PROPS: [&str; 5] = ["Position", "Scale", "Rotation", "Opacity", "Anchor Point"];

const EXPR_SNIPPETS: [(&str, &str); 6] = [
    ("wiggle", "wiggle(2, 30)"),
    ("loopOut", "loopOut(\"cycle\")"),
    ("time*90", "time * 90"),
    ("layer(1)", "thisComp.layer(1).transform.position"),
    ("sin wave", "value + [0, Math.sin(time * 4) * 28]"),
    ("posterize", "posterizeTime(12); wiggle(3, 18)"),
];

const JSX_SNIPPETS: [(&str, &str); 3] = [
    (
        "Log Layers",
        "var c = app.project.activeItem; $.writeln(c.name + ': ' + c.numLayers + ' layers'); c.numLayers;",
    ),
    (
        "Add Solid",
        "var c = app.project.activeItem; c.layers.addSolid([0.15, 0.35, 0.72], 'Script Solid', c.width, c.height, 1, c.duration); $.writeln('Added Script Solid');",
    ),
    (
        "Wiggle Pos",
        "var c = app.project.activeItem; if (c.numLayers > 0) { c.layer(1).property('Transform').property('Position').expression = 'wiggle(2, 24)'; $.writeln('Applied wiggle'); }",
    ),
];

thread_local! {
    static ACTIVE_TAB: Cell<ConsoleTab> = const { Cell::new(ConsoleTab::Expression) };
    static EXPR_PROP_IDX: Cell<usize> = const { Cell::new(0) };
    static ALT_BUFFER: RefCell<String> = const { RefCell::new(String::new()) };
}

fn target_prop<'a>(layer: &'a Layer, idx: usize) -> &'a Property {
    match idx {
        1 => &layer.transform.scale,
        2 => &layer.transform.z_rotation,
        3 => &layer.transform.opacity,
        4 => &layer.transform.anchor_point,
        _ => &layer.transform.position,
    }
}

fn target_prop_mut<'a>(layer: &'a mut Layer, idx: usize) -> &'a mut Property {
    match idx {
        1 => &mut layer.transform.scale,
        2 => &mut layer.transform.z_rotation,
        3 => &mut layer.transform.opacity,
        4 => &mut layer.transform.anchor_point,
        _ => &mut layer.transform.position,
    }
}

fn switch_tab(st: &mut AppState, next: ConsoleTab) {
    let prev = ACTIVE_TAB.with(Cell::get);
    if prev == next {
        return;
    }
    ACTIVE_TAB.with(|t| t.set(next));
    ALT_BUFFER.with(|buf| {
        let mut b = buf.borrow_mut();
        let next_text = if b.is_empty() {
            if next == ConsoleTab::Expression {
                let idx = EXPR_PROP_IDX.with(Cell::get);
                st.selected_layer()
                    .and_then(|l| target_prop(l, idx).expression.clone())
                    .unwrap_or_else(|| "wiggle(2, 30)".to_string())
            } else {
                JSX_SNIPPETS[0].1.to_string()
            }
        } else {
            b.clone()
        };
        *b = st.console_input.0.text.clone();
        st.console_input.0 = rune::TextEdit::new(next_text);
    });
}

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let inner_w = (w - size::PAD * 2.0).max(140.0);
    let tab = ACTIVE_TAB.with(Cell::get);
    let tab_idx = if tab == ConsoleTab::Expression { 0 } else { 1 };

    let tabs = ui.segmented(
        "console.tabs",
        &["Expression Editor", "ExtendScript .jsx"],
        tab_idx,
        inner_w,
        |st, i| {
            switch_tab(st, if i == 0 { ConsoleTab::Expression } else { ConsoleTab::ExtendScript });
        },
    );

    let body = match tab {
        ConsoleTab::Expression => view_expression_tab(ui, inner_w),
        ConsoleTab::ExtendScript => view_extendscript_tab(ui, inner_w),
    };

    col()
        .key("panel.Console")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .gap(8.0)
        .fill(t.panel)
        .scroll(scroll())
        .child(tabs)
        .child(body)
}

fn view_expression_tab(ui: &Ui<'_>, inner_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let prop_idx = EXPR_PROP_IDX.with(Cell::get);

    let Some(comp) = st.active_comp() else {
        return ui.empty("No Active Comp", "Open a composition to edit JavaScript expressions.", None);
    };
    let Some(layer) = st.selected_layer() else {
        return ui.empty("No Layer Selected", "Select a layer in the Timeline to attach expressions.", None);
    };

    let prop = target_prop(layer, prop_idx);
    let code_to_eval = if !st.console_input.0.text.trim().is_empty() {
        st.console_input.0.text.as_str()
    } else {
        prop.expression.as_deref().unwrap_or("")
    };

    let eval_status = if code_to_eval.trim().is_empty() {
        (t.text3, "No expression — pick a snippet or type JS".to_string())
    } else {
        match evaluate_expression(code_to_eval, &st.session.project, comp, layer, prop, st.session.current_time) {
            Ok(val) => (t.ok, format!("OK => {val:?}")),
            Err(err) => (t.danger, format!("ERR: {err}")),
        }
    };

    let prop_opts: Vec<String> = EXPR_PROPS.iter().map(|s| (*s).to_string()).collect();

    let mut chips_row1 = row().w(inner_w).gap(4.0).flex_wrap();
    for (ci, (label, snippet)) in EXPR_SNIPPETS.iter().enumerate() {
        let snip = *snippet;
        chips_row1 = chips_row1.child(
            row()
                .key(format!("expr.snip.{ci}"))
                .h(22.0)
                .px(7.0)
                .radius(4.0)
                .center()
                .fill(t.control)
                .hover(t.control_hover)
                .border(1.0, t.line)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.console_input.0 = rune::TextEdit::new(snip.to_string());
                })
                .child(text((*label).to_string()).font(TY_CODE_SM).color(t.accent_text)),
        );
    }

    let enabled = prop.expression_enabled && prop.expression.is_some();

    col()
        .w(inner_w)
        .gap(7.0)
        .child(
            row()
                .w(inner_w)
                .items_center()
                .justify_between()
                .child(ui.label(format!("{} · {}", layer.name, EXPR_PROPS[prop_idx])))
                .child(ui.badge(if enabled { "Active" } else { "Idle" }, if enabled { t.ok } else { t.text3 }, t.control)),
        )
        .child(ui.select_inline(
            "expr.propSelect",
            &prop_opts,
            Some(prop_idx),
            inner_w,
            |st, idx| {
                EXPR_PROP_IDX.with(|c| c.set(idx));
                if let Some(code) = st.selected_layer().and_then(|l| target_prop(l, idx).expression.clone()) {
                    st.console_input.0 = rune::TextEdit::new(code);
                }
            },
        ))
        .child(ui.input(
            "expr.editor",
            &st.console_input.0,
            "wiggle(2, 30)",
            inner_w,
            |st: &mut AppState| &mut st.console_input.0,
        ))
        .child(
            row()
                .w(inner_w)
                .gap(6.0)
                .child(ui.btn("expr.apply", "Apply Expression", Button::Primary).on_press(move |st: &mut AppState| {
                    let code = st.console_input.0.text.trim().to_string();
                    let before = st.session.project.clone();
                    if let Some(layer) = st.selected_layer_mut() {
                        let p = target_prop_mut(layer, prop_idx);
                        if code.is_empty() {
                            p.expression = None;
                            p.expression_enabled = false;
                        } else {
                            p.expression = Some(code.clone());
                            p.expression_enabled = true;
                        }
                        st.session.history.push_snapshot("Set Expression", before);
                        st.session.dirty = true;
                        st.mark_dirty();
                        st.notify(format!("Applied expression to {}", EXPR_PROPS[prop_idx]));
                    }
                }))
                .child(ui.btn("expr.clear", "Remove", Button::Secondary).on_press(move |st: &mut AppState| {
                    let before = st.session.project.clone();
                    if let Some(layer) = st.selected_layer_mut() {
                        let p = target_prop_mut(layer, prop_idx);
                        p.expression = None;
                        p.expression_enabled = false;
                        st.console_input.0 = rune::TextEdit::new("");
                        st.session.history.push_snapshot("Remove Expression", before);
                        st.session.dirty = true;
                        st.mark_dirty();
                        st.notify("Expression removed");
                    }
                })),
        )
        .child(
            row()
                .w(inner_w)
                .px(8.0)
                .py(5.0)
                .radius(4.0)
                .fill(t.stage)
                .border(1.0, alpha(eval_status.0, 0.45))
                .child(text(measure::fit(&eval_status.1, inner_w - 16.0, 11.0, 450.0)).font(TY_CODE_SM).color(eval_status.0)),
        )
        .child(ui.section("Expression Language Menu"))
        .child(chips_row1)
}

fn view_extendscript_tab(ui: &Ui<'_>, inner_w: f32) -> El {
    let t = ui.t;
    let st = ui.s;

    let mut snips = row().w(inner_w).gap(4.0).flex_wrap();
    for (i, (label, code)) in JSX_SNIPPETS.iter().enumerate() {
        let script_code = *code;
        snips = snips.child(
            row()
                .key(format!("jsx.snip.{i}"))
                .h(22.0)
                .px(7.0)
                .radius(4.0)
                .center()
                .fill(t.control)
                .hover(t.control_hover)
                .border(1.0, t.line)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.console_input.0 = rune::TextEdit::new(script_code.to_string());
                })
                .child(text((*label).to_string()).font(TY_SMALL_MED).color(t.accent_text)),
        );
    }

    let mut log_col = col().w(inner_w).padding(6.0).gap(3.0).radius(4.0).fill(t.stage).border(1.0, t.line);
    let total = st.session.console_log.len();
    let start = total.saturating_sub(14);
    for line in &st.session.console_log[start..] {
        let col_ink = if line.starts_with("ERR") || line.contains("error") || line.contains("Error") {
            t.danger
        } else if line.starts_with("=>") || line.starts_with("OK") {
            t.ok
        } else {
            t.text2
        };
        log_col = log_col.child(text(measure::fit(line, inner_w - 14.0, 11.0, 450.0)).font(TY_CODE_SM).color(col_ink));
    }

    col()
        .w(inner_w)
        .gap(7.0)
        .child(ui.section("ExtendScript (.jsx) Input"))
        .child(ui.input(
            "jsx.editor",
            &st.console_input.0,
            "$.writeln(app.project.activeItem.name);",
            inner_w,
            |st: &mut AppState| &mut st.console_input.0,
        ))
        .child(
            row()
                .w(inner_w)
                .gap(6.0)
                .child(ui.btn("jsx.run", "Run Script", Button::Primary).on_press(|st: &mut AppState| {
                    let code = st.console_input.0.text.trim().to_string();
                    if code.is_empty() {
                        st.notify("Enter ExtendScript code to run");
                        return;
                    }
                    let before = st.session.project.clone();
                    match run_script(&code, &mut st.session.project, &st.session.io, None) {
                        Ok(res) => {
                            for line in res.output {
                                st.session.log(line);
                            }
                            st.session.log(format!("=> {}", res.return_value));
                            st.session.history.push_snapshot("Run ExtendScript", before);
                            st.session.dirty = true;
                            st.mark_dirty();
                            st.notify("ExtendScript executed");
                        }
                        Err(err) => {
                            st.session.project = before;
                            st.session.log(format!("ERR: {err}"));
                            st.notify("ExtendScript error (see Console)");
                        }
                    }
                }))
                .child(ui.btn("jsx.clearLog", "Clear Log", Button::Secondary).on_press(|st: &mut AppState| {
                    st.session.console_log.clear();
                    st.session.log("Console cleared.");
                })),
        )
        .child(snips)
        .child(ui.section("Output Log"))
        .child(log_col)
}
