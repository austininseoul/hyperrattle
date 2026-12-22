//! Lottie JSON & dotLottie (`.lottie` ZIP) Export & Import Dialog with live compatibility
//! warnings preview.

use std::cell::Cell;
use std::path::PathBuf;

use rattlefx_engine::lottie::{
    export_comp_to_dotlottie, export_comp_to_lottie, import_dotlottie, import_lottie_json,
};
use rune::{El, col, row, text};

use super::dialog_footer;
use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui, alpha};
use crate::ui::measure;
use crate::ui::tokens::*;

thread_local! {
    static LOTTIE_MODE_IMPORT: Cell<bool> = const { Cell::new(false) };
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let f = &st.dialog_forms;
    let w = (DialogKind::LottieExport.size()[0] - 28.0).max(280.0);
    let import_mode = LOTTIE_MODE_IMPORT.with(Cell::get);

    // Compute live export preview & compatibility warnings for the active comp
    let (json_kb, warnings) = match st.active_comp() {
        Some(c) => {
            let rep = export_comp_to_lottie(c, Some(&st.session.project));
            (rep.json.len() as f32 / 1024.0, rep.warnings)
        }
        None => (0.0, vec!["No active composition selected".to_string()]),
    };

    let mut warn_box = col()
        .w(w)
        .padding(8.0)
        .gap(4.0)
        .radius(5.0)
        .fill(t.stage)
        .border(1.0, if warnings.is_empty() { alpha(t.ok, 0.45) } else { alpha(t.warn, 0.55) });

    if warnings.is_empty() {
        warn_box = warn_box.child(
            row()
                .gap(6.0)
                .items_center()
                .child(ui.badge("100% Compatible", t.ok, alpha(t.ok, 0.16)))
                .child(ui.hint(format!("Estimated payload: {json_kb:.1} KB"))),
        );
    } else {
        warn_box = warn_box.child(
            row()
                .w(w - 16.0)
                .justify_between()
                .items_center()
                .child(ui.badge(&format!("{} Warning(s)", warnings.len()), t.warn, alpha(t.warn, 0.18)))
                .child(ui.code(format!("{json_kb:.1} KB"), t.text3)),
        );
        for wmsg in warnings.iter().take(5) {
            warn_box = warn_box.child(text(measure::fit(wmsg, w - 20.0, 11.0, 450.0)).font(TY_SMALL).color(t.warn));
        }
        if warnings.len() > 5 {
            warn_box = warn_box.child(ui.hint(format!("… and {} more", warnings.len() - 5)));
        }
    }

    let confirm_btn = if import_mode {
        ui.btn("dlg.lottie.import", "Import Lottie", Button::Primary).on_press(|st: &mut AppState| {
            let raw = st.dialog_forms.lottie_path.0.text.trim().to_string();
            if raw.is_empty() {
                st.notify("Specify a .json or .lottie file path to import");
                return;
            }
            let path = PathBuf::from(&raw);
            let base_uid = st.session.project.next_uid.max(1);
            let res = if raw.ends_with(".lottie") {
                std::fs::read(&path)
                    .map_err(|e| format!("Read failed: {e}"))
                    .and_then(|bytes| import_dotlottie(&bytes, base_uid))
            } else {
                std::fs::read_to_string(&path)
                    .map_err(|e| format!("Read failed: {e}"))
                    .and_then(|txt| import_lottie_json(&txt, base_uid))
            };
            match res {
                Ok(rep) => {
                    let before = st.session.project.clone();
                    for pre in rep.precomps {
                        st.session.project.add_comp(pre);
                    }
                    let cid = st.session.project.add_comp(rep.comp);
                    st.session.project.active_comp_id = Some(cid);
                    st.session.history.push_snapshot("Import Lottie", before);
                    st.session.dirty = true;
                    st.close_dialog();
                    st.mark_dirty();
                    st.notify(format!("Imported Lottie ({} warning(s))", rep.warnings.len()));
                }
                Err(err) => {
                    st.notify(err);
                }
            }
        })
    } else {
        ui.btn("dlg.lottie.export", "Export Lottie", Button::Primary).on_press(|st: &mut AppState| {
            let Some(comp) = st.active_comp().cloned() else {
                st.notify("No active composition to export");
                return;
            };
            let as_dot = st.dialog_forms.lottie_dotlottie;
            let raw = st.dialog_forms.lottie_path.0.text.trim().to_string();
            let path = if raw.is_empty() {
                format!("/tmp/rattlefx_badge.{}", if as_dot { "lottie" } else { "json" })
            } else {
                raw
            };
            let result = if as_dot {
                export_comp_to_dotlottie(&comp, Some(&st.session.project)).and_then(|(bytes, warns)| {
                    std::fs::write(&path, bytes)
                        .map(|_| warns.len())
                        .map_err(|e| format!("Write failed: {e}"))
                })
            } else {
                let rep = export_comp_to_lottie(&comp, Some(&st.session.project));
                let payload = if st.dialog_forms.lottie_pretty {
                    serde_json::from_str::<serde_json::Value>(&rep.json)
                        .ok()
                        .and_then(|v| serde_json::to_string_pretty(&v).ok())
                        .unwrap_or(rep.json)
                } else {
                    rep.json
                };
                std::fs::write(&path, payload)
                    .map(|_| rep.warnings.len())
                    .map_err(|e| format!("Write failed: {e}"))
            };
            match result {
                Ok(wcount) => {
                    st.close_dialog();
                    st.notify(format!("Exported Lottie -> {path} ({wcount} warning(s))"));
                }
                Err(err) => st.notify(err),
            }
        })
    };

    col()
        .w(w)
        .gap(9.0)
        .child(ui.segmented(
            "dlg.lottie.mode",
            &["Export Lottie", "Import Lottie"],
            usize::from(import_mode),
            w,
            |_, i| LOTTIE_MODE_IMPORT.with(|c| c.set(i == 1)),
        ))
        .child(ui.section(if import_mode { "Source Lottie Path (.json / .lottie)" } else { "Destination Path" }))
        .child(ui.input(
            "dlg.lottie.path",
            &f.lottie_path.0,
            "/tmp/rattlefx_badge.json",
            w,
            |st: &mut AppState| &mut st.dialog_forms.lottie_path.0,
        ))
        .child(ui.switch_row(
            "dlg.lottie.dotlottie",
            "Package as dotLottie (.lottie ZIP Archive)",
            f.lottie_dotlottie,
            |st, on| {
                st.dialog_forms.lottie_dotlottie = on;
                let p = PathBuf::from(st.dialog_forms.lottie_path.0.text.trim())
                    .with_extension(if on { "lottie" } else { "json" })
                    .display()
                    .to_string();
                st.dialog_forms.lottie_path.0 = rune::TextEdit::new(p);
            },
        ))
        .child(ui.switch_row(
            "dlg.lottie.pretty",
            "Pretty-print JSON (Human Readable)",
            f.lottie_pretty,
            |st, on| st.dialog_forms.lottie_pretty = on,
        ))
        .child(ui.section("Compatibility Preview"))
        .child(warn_box)
        .child(ui.hr())
        .child(dialog_footer(ui, w, confirm_btn))
}
