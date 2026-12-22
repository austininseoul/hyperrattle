//! Bottom status bar (comp resolution, timecode, FPS, last render ms, tool hint, status) and floating toasts.

use rune::{El, row, text};

use super::Areas;
use crate::state::Rect;
use crate::ui::kit::Ui;
use crate::ui::measure;
use crate::ui::motion;
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let st = ui.s;

    let comp_info = if let Some(c) = st.active_comp() {
        format!(
            "{} · {}×{} · {:.2} fps · {} layers",
            c.name,
            c.width,
            c.height,
            c.frame_rate.as_f64(),
            c.layers.len()
        )
    } else {
        "No Active Composition".to_string()
    };

    let tc = st.timecode_string();
    let frame_idx = st.current_frame_index();
    let render_ms = st.session.last_render_ms;
    let bpc = st.session.project.bits_per_channel;
    let hint = measure::fit(st.tool.hint(), (r.w * 0.34).max(120.0), 11.0, 450.0);

    row()
        .key("shell.statusbar")
        .w(r.w)
        .h(r.h)
        .px(10.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(text(comp_info).font(TY_SMALL_MED).color(t.text2))
                .child(ui.vr())
                .child(text(format!("{tc} (f{frame_idx})")).font(TY_CODE_SM).color(t.accent_text))
                .child(ui.vr())
                .child(text(format!("{bpc} bpc · {:.1} ms", render_ms)).font(TY_CODE_SM).color(t.text3)),
        )
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(text(hint).font(TY_SMALL).color(t.text3))
                .child(ui.vr())
                .child(text(measure::fit(&st.status_message, 260.0, 11.0, 450.0)).font(TY_SMALL).color(t.text2)),
        )
}

/// Optional floating toast banner near bottom-right of the stage.
pub fn toasts(ui: &Ui<'_>, a: &Areas) -> Option<El> {
    let (msg, _) = ui.s.toast.as_ref()?;
    let t = ui.t;
    let w = (measure::med(msg) + 28.0).clamp(160.0, 420.0);
    let h = 32.0;
    let x = (a.status.right() - w - 16.0).max(16.0);
    let y = (a.status.y - h - 12.0).max(48.0);

    Some(motion::toast(
        row()
            .key("shell.toast")
            .absolute(x.round(), y.round())
            .size(w, h)
            .px(12.0)
            .radius(8.0)
            .items_center()
            .fill(t.raised)
            .border(1.0, t.accent)
            .shadow(8.0, 24.0, t.shadow)
            .inert()
            .child(text(msg.clone()).font(TY_MED).color(t.text)),
    ))
}
