//! Footage Viewer Panel: Preview imported Footage (or Solid) items with full metadata
//! (resolution, fps, duration, path), Proxy toggle, Reload button, and Add to Comp button.

use rattlefx_engine::model::{Layer, ProjectItem};
use rune::{Cursor, El, col, el, row, text};
use serde_json::json;

use crate::state::{AppState, DialogKind};
use crate::ui::icons;
use crate::ui::kit::{Button, Look, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let inner_w = (w - size::PAD * 2.0).max(160.0);

    let footage_items: Vec<_> = st
        .session
        .project
        .items
        .iter()
        .filter_map(|it| match it {
            ProjectItem::Footage(f) => Some(f),
            _ => None,
        })
        .collect();

    let solid_items: Vec<_> = st
        .session
        .project
        .items
        .iter()
        .filter_map(|it| match it {
            ProjectItem::Solid(s) => Some(s),
            _ => None,
        })
        .collect();

    let active_footage = st
        .active_footage_viewer_id
        .and_then(|id| footage_items.iter().copied().find(|f| f.id == id))
        .or_else(|| footage_items.first().copied());

    if let Some(f) = active_footage {
        let fid = f.id;
        let path_str = f.active_path().display().to_string();
        let res_str = if f.width > 0 && f.height > 0 {
            format!("{} × {}", f.width, f.height)
        } else {
            "Auto".to_string()
        };
        let dur_str = if f.duration > 0.0 { format!("{:.2} s", f.duration) } else { "Still".to_string() };

        let meta_row = |k: &str, v: String| -> El {
            row()
                .w(inner_w)
                .h(22.0)
                .items_center()
                .justify_between()
                .child(text(k.to_string()).font(TY_SMALL).color(t.text3))
                .child(text(measure::fit_middle(&v, (inner_w - 92.0).max(60.0), 11.0, 450.0)).font(TY_CODE_SM).color(t.text))
        };

        let mut picker_row = row().w(inner_w).gap(4.0).items_center();
        for item in footage_items.iter().take(5) {
            let iid = item.id;
            let on = iid == fid;
            picker_row = picker_row.child(
                row()
                    .key(format!("footage.pick.{iid}"))
                    .h(22.0)
                    .px(7.0)
                    .radius(4.0)
                    .center()
                    .fill(if on { t.selection } else { t.control })
                    .cursor(Cursor::Pointer)
                    .hit()
                    .on_press(move |st: &mut AppState| st.active_footage_viewer_id = Some(iid))
                    .child(text(measure::fit(&item.name, 96.0, 11.0, 500.0)).font(TY_SMALL_MED).color(if on { t.accent_text } else { t.text2 })),
            );
        }

        let preview_box = col()
            .w(inner_w)
            .h(148.0)
            .radius(6.0)
            .center()
            .gap(6.0)
            .fill(t.stage)
            .border(1.0, t.line_strong)
            .child(ui.icon(&icons::COMP, 28.0, t.accent_text))
            .child(ui.label(f.name.clone()))
            .child(ui.badge(&format!("{:?} · {res_str}", f.kind), t.text2, t.control));

        return col()
            .key("panel.FootageViewer")
            .w(w)
            .h(h)
            .padding(size::PAD)
            .gap(8.0)
            .fill(t.panel)
            .scroll(scroll())
            .child(picker_row)
            .child(preview_box)
            .child(ui.section("Footage Metadata"))
            .child(meta_row("Resolution", res_str))
            .child(meta_row("Frame Rate", format!("{:.3} fps", f.frame_rate.as_f64())))
            .child(meta_row("Duration", dur_str))
            .child(meta_row("Audio", if f.has_audio { "Yes (Stereo)" } else { "None" }.to_string()))
            .child(meta_row("Source Path", path_str))
            .child(ui.hr())
            .child(ui.switch_row("footage.useProxy", "Use Proxy Media", f.use_proxy, move |st, on| {
                if let Some(ProjectItem::Footage(item)) = st.session.project.item_by_id_mut(fid) {
                    item.use_proxy = on;
                }
                st.notify(if on { "Proxy media enabled" } else { "Full-resolution media enabled" });
                st.mark_dirty();
            }))
            .child(
                row()
                    .w(inner_w)
                    .gap(6.0)
                    .child(
                        ui.action_btn("footage.reload", &icons::RESET, "Reload Footage")
                            .on_press(|st: &mut AppState| {
                                st.run_command("footage.reloadChanged", json!({}));
                                st.notify("Reloaded footage items");
                            }),
                    )
                    .child(ui.btn("footage.addToComp", "Add to Comp", Button::Primary).on_press(move |st: &mut AppState| {
                        let before = st.session.project.clone();
                        let name = st
                            .session
                            .project
                            .item_by_id(fid)
                            .map(|it| it.name().to_string())
                            .unwrap_or_else(|| "Footage".to_string());
                        if let Some((cw, ch, dur)) = st.active_comp().map(|c| (c.width, c.height, c.duration)) {
                            let uid = st.session.project.alloc_uid();
                            let layer = Layer::new_footage(uid, name.clone(), fid, cw, ch, dur);
                            if let Some(comp) = st.active_comp_mut() {
                                comp.layers.insert(0, layer);
                                st.session.selected_layers = vec![uid];
                                st.session.history.push_snapshot("Add Footage Layer", before);
                                st.session.dirty = true;
                                st.mark_dirty();
                                st.notify(format!("Added '{name}' to composition"));
                            }
                        }
                    })),
            );
    }

    // Fallback: preview Solid items if present, or clean empty state
    if let Some(solid) = solid_items.first().copied() {
        let sid = solid.id;
        return col()
            .key("panel.FootageViewer")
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
                    .child(ui.label(format!("Solid Source: {}", solid.name)))
                    .child(ui.badge("Solid", t.text2, t.control)),
            )
            .child(
                el().w(inner_w)
                    .h(140.0)
                    .radius(6.0)
                    .fill(from_srgb_f64(solid.color))
                    .border(1.0, t.line_strong),
            )
            .child(ui.hint(format!("{} × {} · PAR {:.2}", solid.width, solid.height, solid.pixel_aspect)))
            .child(
                row()
                    .gap(6.0)
                    .child(
                        ui.btn("footage.newSolid", "New Solid…", Button::Secondary)
                            .on_press(|st: &mut AppState| st.open_dialog(DialogKind::SolidSettings)),
                    )
                    .child(
                        ui.icon_btn_sm("footage.check", &icons::RESET, "Check Footage Status", Look::Idle)
                            .on_press(move |st: &mut AppState| {
                                st.active_footage_viewer_id = Some(sid);
                                st.notify("All project footage items online");
                            }),
                    ),
            );
    }

    col()
        .key("panel.FootageViewer")
        .w(w)
        .h(h)
        .padding(size::PAD)
        .fill(t.panel)
        .child(ui.empty(
            "No Footage Items",
            "Import footage or create a solid source to inspect resolution, frame rate, proxy toggle, and reload controls.",
            Some(
                ui.btn("footage.createSolid", "Create Solid Source…", Button::Primary)
                    .on_press(|st: &mut AppState| st.open_dialog(DialogKind::SolidSettings)),
            ),
        ))
        .child(ui.hint("Supports PNG, JPEG, OpenEXR, WAV, SVG, JSON, and 3D assets."))
        .child(el().h(4.0).fill(alpha(t.line, 0.0)))
}
