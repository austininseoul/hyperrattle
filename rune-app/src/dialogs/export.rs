//! Quick Export / Add to Render Queue Dialog covering all 17 `OutputFormat` codecs & sequences.

use std::path::PathBuf;

use rattlefx_engine::model::{OutputFormat, RenderQueueItem};
use rune::{Cursor, El, col, row, text};

use super::dialog_footer;
use crate::state::{AppState, DialogKind, PanelId};
use crate::ui::kit::{Button, Ui};
use crate::ui::number::Num;
use crate::ui::tokens::*;

fn update_path_extension(path: &str, ext: &str) -> String {
    let p = PathBuf::from(path.trim());
    if path.trim().is_empty() {
        return format!("/tmp/rattlefx_render.{ext}");
    }
    p.with_extension(ext).display().to_string()
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::Export.size()[0] - 28.0).max(280.0);

    let mut fmt_grid = row().w(w).gap(4.0).flex_wrap();
    for (idx, fmt) in OutputFormat::ALL.iter().enumerate() {
        let fmt = *fmt;
        let on = f.export_format == fmt;
        fmt_grid = fmt_grid.child(
            row()
                .key(format!("dlg.exp.fmt.{idx}"))
                .h(24.0)
                .px(8.0)
                .radius(4.0)
                .center()
                .fill(if on { t.selection } else { t.control })
                .hover(if on { t.selection } else { t.control_hover })
                .border(1.0, if on { t.accent } else { t.line })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.dialog_forms.export_format = fmt;
                    let next_path = update_path_extension(&st.dialog_forms.export_path.0.text, fmt.extension());
                    st.dialog_forms.export_path.0 = rune::TextEdit::new(next_path);
                })
                .child(text(fmt.name().to_string()).font(TY_SMALL_MED).color(if on { t.accent_text } else { t.text2 })),
        );
    }

    let fmt = f.export_format;
    let meta_badges = row()
        .gap(6.0)
        .items_center()
        .child(ui.badge(&format!(".{}", fmt.extension()), t.accent_text, t.selection))
        .child(ui.badge(if fmt.supports_alpha() { "RGBA Alpha" } else { "RGB" }, t.text2, t.control))
        .child(ui.badge(
            if fmt.is_sequence() {
                "Image Sequence"
            } else if fmt.is_audio_only() {
                "Audio Only"
            } else {
                "Pure-Rust Codec"
            },
            t.ok,
            t.control,
        ));

    let confirm = ui
        .btn("dlg.exp.addQueue", "Add to Render Queue", Button::Primary)
        .on_press(|st: &mut AppState| {
            let Some(comp_id) = st.active_comp().map(|c| c.id) else {
                st.notify("No active composition to export");
                return;
            };
            let fmt = st.dialog_forms.export_format;
            let raw_path = st.dialog_forms.export_path.0.text.trim();
            let path = if raw_path.is_empty() {
                format!("/tmp/rattlefx_render.{}", fmt.extension())
            } else {
                raw_path.to_string()
            };
            let quality = st.dialog_forms.export_quality;

            let before = st.session.project.clone();
            let rq_id = st.session.project.alloc_uid();
            let mut item = RenderQueueItem::new(rq_id, comp_id, path.clone(), fmt);
            if let Some(om) = item.output_modules.first_mut() {
                om.quality = quality;
            }
            st.session.project.render_queue.push(item);
            st.session.history.push_snapshot("Add to Render Queue", before);
            st.session.dirty = true;
            st.close_dialog();
            st.focus_panel(PanelId::RenderQueue);
            st.notify(format!("Queued {} -> {path}", fmt.name()));
        });

    col()
        .w(w)
        .gap(9.0)
        .child(ui.section("Output Format (All 17 Pure-Rust Formats)"))
        .child(fmt_grid)
        .child(meta_badges)
        .child(ui.section("Output Destination Path"))
        .child(ui.input(
            "dlg.exp.path",
            &f.export_path.0,
            "/tmp/rattlefx_render.mp4",
            w,
            |st: &mut AppState| &mut st.dialog_forms.export_path.0,
        ))
        .child(ui.slider(
            "dlg.exp.quality",
            "Codec Quality",
            Num::new(f.export_quality as f32, 10.0, 100.0, "%"),
            90.0,
            w,
            |st, v, _| st.dialog_forms.export_quality = v.round().clamp(1.0, 100.0) as u8,
        ))
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm))
}
