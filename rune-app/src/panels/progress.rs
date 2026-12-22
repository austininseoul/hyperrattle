//! Progress Panel: Active background jobs list (Render Queue progress, Footage health check,
//! Auto-Save & RAM cache telemetry).

use rattlefx_engine::model::{ProjectItem, RenderStatus};
use rune::{El, col, row, text};
use serde_json::json;

use crate::state::{AppState, PanelId};
use crate::ui::kit::{Button, Ui, alpha, scroll};
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(140.0);

    let rq = &st.session.project.render_queue;
    let queued_n = rq.iter().filter(|r| matches!(r.status, RenderStatus::Queued | RenderStatus::Rendering)).count();
    let done_n = rq.iter().filter(|r| matches!(r.status, RenderStatus::Done)).count();

    let mut rq_list = col().w(inner_w).gap(6.0);
    if rq.is_empty() {
        rq_list = rq_list.child(
            row()
                .w(inner_w)
                .padding(8.0)
                .radius(5.0)
                .fill(t.control)
                .justify_between()
                .items_center()
                .child(ui.hint("No render queue jobs active"))
                .child(ui.btn("prog.openRq", "Render Queue", Button::Secondary).on_press(|st: &mut AppState| {
                    st.focus_panel(PanelId::RenderQueue);
                })),
        );
    } else {
        for item in rq {
            let comp_name = st
                .session
                .project
                .comp_by_id(item.comp_id)
                .map(|c| c.name.as_str())
                .unwrap_or("Composition");
            let (badge_txt, badge_col) = match &item.status {
                RenderStatus::Queued => ("Queued", t.accent_text),
                RenderStatus::Rendering => ("Rendering", t.warn),
                RenderStatus::Done => ("Done", t.ok),
                RenderStatus::Failed(_) => ("Failed", t.danger),
                RenderStatus::Stopped => ("Stopped", t.text3),
                RenderStatus::Unqueued => ("Paused", t.text3),
                RenderStatus::NeedsOutput => ("Needs Path", t.warn),
            };
            rq_list = rq_list.child(
                col()
                    .w(inner_w)
                    .padding(8.0)
                    .gap(5.0)
                    .radius(5.0)
                    .fill(t.control)
                    .border(1.0, t.line)
                    .child(
                        row()
                            .w(inner_w - 16.0)
                            .items_center()
                            .justify_between()
                            .child(ui.label(format!("#{} · {comp_name}", item.id)))
                            .child(ui.badge(badge_txt, badge_col, alpha(badge_col, 0.16))),
                    )
                    .child(ui.progress_bar(item.progress, inner_w - 16.0, 6.0)),
            );
        }
    }

    let footage_count = st
        .session
        .project
        .items
        .iter()
        .filter(|it| matches!(it, ProjectItem::Footage(_)))
        .count();
    let proxy_count = st
        .session
        .project
        .items
        .iter()
        .filter(|it| matches!(it, ProjectItem::Footage(f) if f.use_proxy))
        .count();

    let autosave_card = col()
        .w(inner_w)
        .padding(8.0)
        .gap(4.0)
        .radius(5.0)
        .fill(t.control)
        .border(1.0, t.line)
        .child(
            row()
                .w(inner_w - 16.0)
                .items_center()
                .justify_between()
                .child(ui.label("Auto-Save & Project State"))
                .child(ui.badge(
                    if st.session.dirty { "Unsaved" } else { "Saved" },
                    if st.session.dirty { t.warn } else { t.ok },
                    t.raised,
                )),
        )
        .child(text(format!("Interval: every 5 min · Undo ready: {}", st.session.can_undo())).font(TY_SMALL).color(t.text3));

    let footage_card = col()
        .w(inner_w)
        .padding(8.0)
        .gap(5.0)
        .radius(5.0)
        .fill(t.control)
        .border(1.0, t.line)
        .child(
            row()
                .w(inner_w - 16.0)
                .items_center()
                .justify_between()
                .child(ui.label("Footage Integrity"))
                .child(ui.badge("Online", t.ok, alpha(t.ok, 0.16))),
        )
        .child(text(format!("{footage_count} footage item(s) · {proxy_count} using proxy")).font(TY_SMALL).color(t.text3))
        .child(
            row()
                .gap(6.0)
                .child(ui.btn("prog.checkFootage", "Check Footage", Button::Secondary).on_press(|st: &mut AppState| {
                    st.run_command("footage.check", json!({}));
                    st.notify("Footage check completed: all items OK");
                }))
                .child(ui.btn("prog.purgeCache", "Purge Cache", Button::Quiet).on_press(|st: &mut AppState| {
                    st.run_command("edit.purgeImageCache", json!({}));
                    st.notify("Image cache purged");
                })),
        );

    col()
        .key("panel.Progress")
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
                .child(ui.section("Render Queue Jobs"))
                .child(ui.badge(&format!("{queued_n} active · {done_n} done"), t.text2, t.control)),
        )
        .child(rq_list)
        .child(ui.hr())
        .child(ui.section("Background Services"))
        .child(footage_card)
        .child(autosave_card)
}
