//! Project Bin Panel: active item preview header, search & sort bar,
//! hierarchical Comp / Folder / Solid / Footage list, and creation/management footer.

#![forbid(unsafe_code)]

use std::collections::HashSet;

use rattlefx_engine::model::{FootageKind, Layer, ProjectItem, Timecode};
use rune::{Color, Cursor, El, Icon, col, el, icon, row, text};
use serde_json::json;

use crate::state::{AppState, DialogKind, PanelId};
use crate::ui::icons;
use crate::ui::kit::{Button, Look, Ui, alpha, scroll};
use crate::ui::measure;
use crate::ui::tokens::*;

const FOLDER_PREFIX: &str = "proj.folder.";
const SELECTED_ITEM_PREFIX: &str = "proj.sel.";
const SORT_KEY_PREFIX: &str = "proj.sort.";

fn active_sort(st: &AppState) -> &'static str {
    for mode in ["name", "type", "size", "duration", "fps"] {
        if st.timeline.open_groups.contains(&format!("{SORT_KEY_PREFIX}{mode}")) {
            return mode;
        }
    }
    "name"
}

fn set_sort(st: &mut AppState, mode: &str) {
    for m in ["name", "type", "size", "duration", "fps"] {
        st.timeline.open_groups.remove(&format!("{SORT_KEY_PREFIX}{m}"));
    }
    st.timeline.open_groups.insert(format!("{SORT_KEY_PREFIX}{mode}"));
    let sort_by = match mode {
        "type" => "kind",
        _ => "name",
    };
    st.run_command("project.sort", json!({ "by": sort_by }));
}

fn selected_project_item_id(st: &AppState) -> Option<u64> {
    for k in &st.timeline.open_groups {
        if let Some(rest) = k.strip_prefix(SELECTED_ITEM_PREFIX)
            && let Ok(id) = rest.parse::<u64>()
        {
            if st.session.project.item_by_id(id).is_some() {
                return Some(id);
            }
        }
    }
    st.session.project.active_comp_id
}

fn set_selected_project_item(st: &mut AppState, id: u64) {
    st.timeline.open_groups.retain(|k| !k.starts_with(SELECTED_ITEM_PREFIX));
    st.timeline.open_groups.insert(format!("{SELECTED_ITEM_PREFIX}{id}"));
}

fn item_icon(item: &ProjectItem) -> &'static Icon {
    match item {
        ProjectItem::Comp(_) => &icons::COMP,
        ProjectItem::Folder(_) => &icons::PROJECT,
        ProjectItem::Solid(_) => &icons::SOLID_LAYER,
        ProjectItem::Footage(f) => match f.kind {
            FootageKind::Audio => &icons::AUDIO,
            FootageKind::Vector => &icons::STAR,
            FootageKind::Model3D => &icons::CUBE_3D,
            _ => &icons::LAYERS,
        },
    }
}

fn item_label_index(item: &ProjectItem) -> u8 {
    match item {
        ProjectItem::Comp(c) => c.label,
        ProjectItem::Folder(f) => f.label,
        ProjectItem::Solid(s) => s.label,
        ProjectItem::Footage(f) => f.label,
    }
}

fn item_size_str(item: &ProjectItem) -> String {
    match item {
        ProjectItem::Comp(c) => format!("{}×{}", c.width, c.height),
        ProjectItem::Solid(s) => format!("{}×{}", s.width, s.height),
        ProjectItem::Footage(f) if f.width > 0 && f.height > 0 => format!("{}×{}", f.width, f.height),
        ProjectItem::Folder(f) => format!("{} items", f.children.len()),
        ProjectItem::Footage(_) => "—".into(),
    }
}

fn item_duration_str(item: &ProjectItem) -> String {
    match item {
        ProjectItem::Comp(c) => Timecode::from_seconds(c.duration, c.frame_rate, false).format(),
        ProjectItem::Footage(f) if f.duration > 0.0 => Timecode::from_seconds(f.duration, f.frame_rate, false).format(),
        _ => "—".into(),
    }
}

fn item_fps_str(item: &ProjectItem) -> String {
    match item {
        ProjectItem::Comp(c) => format!("{:.2}", c.frame_rate.as_f64()),
        ProjectItem::Footage(f) if f.duration > 0.0 => format!("{:.2}", f.frame_rate.as_f64()),
        _ => "—".into(),
    }
}

fn add_item_to_active_comp(st: &mut AppState, item_id: u64) {
    let Some(item) = st.session.project.item_by_id(item_id).cloned() else { return };
    let Some(active_id) = st.session.project.active_comp_id else {
        st.notify("No active composition");
        return;
    };
    let (cw, ch, dur) = match st.session.project.comp_by_id(active_id) {
        Some(c) => (c.width, c.height, c.duration),
        None => return,
    };

    let uid = st.session.project.alloc_uid();
    let new_layer = match item {
        ProjectItem::Comp(c) => {
            if c.id == active_id {
                st.notify("Cannot nest a composition inside itself");
                return;
            }
            Layer::new_precomp(uid, c.name, c.id, cw, ch, c.duration.min(dur).max(0.5))
        }
        ProjectItem::Solid(s) => Layer::new_solid(uid, s.name, s.width, s.height, s.color, dur),
        ProjectItem::Footage(f) => Layer::new_footage(uid, f.name, f.id, cw, ch, if f.duration > 0.0 { f.duration } else { dur }),
        ProjectItem::Folder(_) => {
            st.notify("Select a Comp, Solid, or Footage item to add to timeline");
            return;
        }
    };

    let before = st.session.project.clone();
    let layer_name = new_layer.name.clone();
    if let Some(comp) = st.session.project.comp_by_id_mut(active_id) {
        comp.layers.insert(0, new_layer);
        st.session.history.push_snapshot(format!("Add {layer_name} to Comp"), before);
        st.session.selected_layers = vec![uid];
        st.mark_dirty();
        st.notify(format!("Added '{layer_name}' to active comp"));
    }
}

fn preview_header(ui: &Ui<'_>, w: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let sel_id = selected_project_item_id(st);
    let sel_item = sel_id.and_then(|id| st.session.project.item_by_id(id));
    let bpc = st.session.project.bits_per_channel;
    let cs = st.session.project.color_space.name();

    let (title, line1, line2, thumb_el) = match sel_item {
        Some(ProjectItem::Comp(c)) => {
            let is_active = st.session.project.active_comp_id == Some(c.id);
            let tc = Timecode::from_seconds(c.duration, c.frame_rate, false).format();
            let thumb = if is_active {
                ui.thumb(&st.stage_pixels, 68.0, 44.0)
            } else {
                row()
                    .size(68.0, 44.0)
                    .radius(3.0)
                    .center()
                    .fill(from_srgb_f64(c.bg_color))
                    .border(1.0, t.line_strong)
                    .child(icon(&icons::COMP, 18.0).color(t.text2))
            };
            (
                c.name.clone(),
                format!("{}×{} · {:.2} fps · {}", c.width, c.height, c.frame_rate.as_f64(), tc),
                format!("{} layers · {bpc}-bpc {cs}", c.layers.len()),
                thumb,
            )
        }
        Some(ProjectItem::Solid(s)) => (
            s.name.clone(),
            format!("Solid · {}×{}", s.width, s.height),
            format!("{bpc}-bpc {cs}"),
            el().size(68.0, 44.0)
                .radius(3.0)
                .fill(from_srgb_f64(s.color))
                .border(1.0, t.line_strong),
        ),
        Some(ProjectItem::Footage(f)) => {
            let tc = if f.duration > 0.0 {
                Timecode::from_seconds(f.duration, f.frame_rate, false).format()
            } else {
                "Still".into()
            };
            (
                f.name.clone(),
                format!("{}×{} · {:.2} fps · {tc}", f.width, f.height, f.frame_rate.as_f64()),
                format!("{:?} · {}", f.kind, measure::fit_middle(&f.path.display().to_string(), (w - 102.0).max(80.0), 11.0, 450.0)),
                row()
                    .size(68.0, 44.0)
                    .radius(3.0)
                    .center()
                    .fill(t.control)
                    .border(1.0, t.line_strong)
                    .child(icon(item_icon(&ProjectItem::Footage(f.clone())), 18.0).color(t.accent_text)),
            )
        }
        Some(ProjectItem::Folder(f)) => (
            f.name.clone(),
            format!("Folder · {} items", f.children.len()),
            format!("Project: {} ({bpc}-bpc {cs})", st.session.project.name),
            row()
                .size(68.0, 44.0)
                .radius(3.0)
                .center()
                .fill(t.control)
                .border(1.0, t.line_strong)
                .child(icon(&icons::PROJECT, 20.0).color(t.accent_text)),
        ),
        None => (
            st.session.project.name.clone(),
            format!("{} project items", st.session.project.items.len()),
            format!("{bpc}-bpc {cs}"),
            row()
                .size(68.0, 44.0)
                .radius(3.0)
                .center()
                .fill(t.control)
                .border(1.0, t.line_strong)
                .child(icon(&icons::PROJECT, 18.0).color(t.text3)),
        ),
    };

    let info_w = (w - 92.0).max(80.0);
    row()
        .key("project.previewHeader")
        .w(w)
        .h(64.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(thumb_el)
        .child(
            col()
                .w(info_w)
                .gap(2.0)
                .child(text(measure::fit(&title, info_w, 12.0, 600.0)).font(TY_SEMI).color(t.text))
                .child(text(measure::fit(&line1, info_w, 11.0, 450.0)).font(TY_SMALL).color(t.text2))
                .child(text(measure::fit(&line2, info_w, 11.0, 450.0)).font(TY_SMALL).color(t.text3)),
        )
}

/// Renders the Project Bin panel.
pub fn view(ui: &Ui<'_>, w: f32, h: f32) -> El {
    let t = ui.t;
    let st = ui.s;
    let query = st.project_search.0.text.trim().to_ascii_lowercase();
    let sel_id = selected_project_item_id(st);
    let sort_mode = active_sort(st);

    // Search + sort toolbar
    let clear_w = if query.is_empty() { 0.0 } else { 24.0 };
    let search_w = (w - 16.0 - clear_w - 4.0).max(80.0);
    let mut search_bar = row()
        .w(w)
        .h(32.0)
        .px(8.0)
        .gap(4.0)
        .items_center()
        .fill(t.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ui.input("project.search", &st.project_search.0, "Search project bin…", search_w, |st| &mut st.project_search.0));

    if !query.is_empty() {
        search_bar = search_bar.child(
            ui.icon_btn_sm("project.search.clear", &icons::CLOSE, "Clear Search", Look::Idle).on_press(|st: &mut AppState| {
                st.project_search.0.text.clear();
            }),
        );
    }

    // Column headers (adaptive widths)
    let compact = w < 310.0;
    let type_w = if compact { 44.0 } else { 52.0 };
    let size_w = if compact { 58.0 } else { 68.0 };
    let dur_w = if compact { 0.0 } else { 66.0 };
    let fps_w = if compact { 0.0 } else { 38.0 };
    let name_w = (w - 16.0 - type_w - size_w - dur_w - fps_w).max(84.0);

    let col_hdr = |label: &'static str, mode: &'static str, cw: f32| -> El {
        let active = sort_mode == mode;
        row()
            .key(format!("project.col.{mode}"))
            .w(cw)
            .h(22.0)
            .items_center()
            .cursor(Cursor::Pointer)
            .hover(t.hover)
            .hit()
            .on_press(move |st: &mut AppState| set_sort(st, mode))
            .child(text(label.to_string()).font(TY_SMALL_MED).color(if active { t.accent_text } else { t.text3 }))
    };

    let mut cols_header = row()
        .w(w)
        .h(22.0)
        .px(8.0)
        .items_center()
        .fill(t.chrome)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(col_hdr("Name", "name", name_w))
        .child(col_hdr("Type", "type", type_w))
        .child(col_hdr("Size", "size", size_w));
    if dur_w > 0.0 {
        cols_header = cols_header.child(col_hdr("Duration", "duration", dur_w));
    }
    if fps_w > 0.0 {
        cols_header = cols_header.child(col_hdr("FPS", "fps", fps_w));
    }

    // Build hierarchical order: collect child IDs inside folders so root items don't duplicate them
    let mut folder_children: HashSet<u64> = HashSet::new();
    for item in &st.session.project.items {
        if let ProjectItem::Folder(f) = item {
            for &cid in &f.children {
                folder_children.insert(cid);
            }
        }
    }

    let mut visible_rows: Vec<(usize, &ProjectItem)> = Vec::new();
    let matches_query = |it: &ProjectItem| -> bool {
        if query.is_empty() {
            return true;
        }
        it.name().to_ascii_lowercase().contains(&query) || it.kind_name().to_ascii_lowercase().contains(&query)
    };

    if query.is_empty() {
        for item in &st.session.project.items {
            if folder_children.contains(&item.id()) {
                continue;
            }
            visible_rows.push((0, item));
            if let ProjectItem::Folder(folder) = item {
                let open = !st.timeline.open_groups.contains(&format!("{FOLDER_PREFIX}{}.closed", folder.id));
                if open {
                    for &cid in &folder.children {
                        if let Some(child) = st.session.project.item_by_id(cid) {
                            visible_rows.push((1, child));
                        }
                    }
                }
            }
        }
    } else {
        for item in &st.session.project.items {
            if matches_query(item) {
                visible_rows.push((0, item));
            }
        }
    }

    // Apply local visual sort when sorting by size/duration/fps
    match sort_mode {
        "size" => visible_rows.sort_by_key(|(depth, it)| (*depth, item_size_str(it))),
        "duration" => visible_rows.sort_by_key(|(depth, it)| (*depth, item_duration_str(it))),
        "fps" => visible_rows.sort_by_key(|(depth, it)| (*depth, item_fps_str(it))),
        "type" => visible_rows.sort_by_key(|(depth, it)| (*depth, it.kind_name())),
        _ => {}
    }

    let mut list = col().w(w);
    if visible_rows.is_empty() {
        list = list.child(ui.empty(
            "No Matching Items",
            "Create a new composition, folder, or solid to populate the project bin.",
            Some(ui.btn("project.empty.newComp", "New Composition", Button::Primary).on_press(|st: &mut AppState| {
                st.open_dialog(DialogKind::NewComp);
            })),
        ));
    } else {
        for (idx, (depth, item)) in visible_rows.iter().enumerate() {
            let id = item.id();
            let is_comp = matches!(item, ProjectItem::Comp(_));
            let is_folder = matches!(item, ProjectItem::Folder(_));
            let is_active_comp = is_comp && st.session.project.active_comp_id == Some(id);
            let is_selected = sel_id == Some(id);
            let indent = (*depth as f32) * 14.0;
            let zebra = if idx % 2 == 1 { alpha(t.chrome, 0.32) } else { Color::TRANSPARENT };
            let bg = if is_selected { t.selection } else { zebra };

            let folder_key = format!("{FOLDER_PREFIX}{id}.closed");
            let folder_open = !st.timeline.open_groups.contains(&folder_key);

            let mut name_cell = row().w(name_w).h(24.0).gap(4.0).items_center();
            if indent > 0.0 {
                name_cell = name_cell.child(el().w(indent).h(1.0));
            }
            if is_folder {
                let fk = folder_key.clone();
                name_cell = name_cell.child(
                    row()
                        .key(format!("project.folder.{id}.twirl"))
                        .size(14.0, 14.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hit()
                        .on_press(move |st: &mut AppState| {
                            if !st.timeline.open_groups.remove(&fk) {
                                st.timeline.open_groups.insert(fk.clone());
                            }
                        })
                        .child(icon(if folder_open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 11.0).color(t.text3)),
                );
            }
            name_cell = name_cell
                .child(ui.label_dot(item_label_index(item), 8.0))
                .child(icon(item_icon(item), 13.0).color(if is_active_comp { t.accent_text } else { t.text2 }));

            let text_budget = (name_w - indent - 42.0 - if is_folder { 18.0 } else { 0.0 }).max(32.0);
            name_cell = name_cell.child(
                text(measure::fit(item.name(), text_budget, 12.0, if is_active_comp { 600.0 } else { 450.0 }))
                    .font(if is_active_comp { TY_SEMI } else { TY })
                    .color(if is_active_comp { t.accent_text } else { t.text }),
            );

            // Quick add-to-comp action button on non-folder items
            let mut row_el = row()
                .key(format!("project.item.{id}"))
                .w(w)
                .h(26.0)
                .px(8.0)
                .items_center()
                .fill(bg)
                .hover(if is_selected { t.selection } else { t.hover })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    let double = st.controls.is_double(&format!("project.item.{id}"));
                    set_selected_project_item(st, id);
                    let kind = st.session.project.item_by_id(id).map(ProjectItem::kind_name);
                    match kind {
                        Some("Comp") => {
                            st.session.project.active_comp_id = Some(id);
                            st.session.selected_layers.clear();
                            if let Some(first_uid) = st.active_comp().and_then(|c| c.layers.first()).map(|l| l.uid) {
                                st.session.selected_layers = vec![first_uid];
                            }
                            st.mark_dirty();
                            if double {
                                st.focus_panel(PanelId::Composition);
                            }
                        }
                        Some("Footage") => {
                            st.active_footage_viewer_id = Some(id);
                            if double {
                                add_item_to_active_comp(st, id);
                            }
                        }
                        Some("Solid") => {
                            if double {
                                add_item_to_active_comp(st, id);
                            }
                        }
                        Some("Folder") => {
                            let fk = format!("{FOLDER_PREFIX}{id}.closed");
                            if !st.timeline.open_groups.remove(&fk) {
                                st.timeline.open_groups.insert(fk);
                            }
                        }
                        _ => {}
                    }
                })
                .child(name_cell)
                .child(
                    row()
                        .w(type_w)
                        .items_center()
                        .child(text(item.kind_name().to_string()).font(TY_SMALL).color(t.text3)),
                )
                .child(
                    row()
                        .w(size_w)
                        .items_center()
                        .justify_between()
                        .child(text(measure::fit(&item_size_str(item), size_w - 20.0, 11.0, 450.0)).font(TY_CODE_SM).color(t.text2))
                        .child(if !is_folder && !is_active_comp {
                            ui.icon_btn_sm(format!("project.item.{id}.add"), &icons::PLUS, "Add to Active Comp", Look::Idle)
                                .on_press(move |st: &mut AppState| add_item_to_active_comp(st, id))
                        } else {
                            el().size(18.0, 18.0)
                        }),
                );

            if dur_w > 0.0 {
                row_el = row_el.child(
                    row()
                        .w(dur_w)
                        .items_center()
                        .child(text(measure::fit(&item_duration_str(item), dur_w - 4.0, 11.0, 450.0)).font(TY_CODE_SM).color(t.text3)),
                );
            }
            if fps_w > 0.0 {
                row_el = row_el.child(
                    row()
                        .w(fps_w)
                        .items_center()
                        .child(text(item_fps_str(item)).font(TY_CODE_SM).color(t.text3)),
                );
            }

            list = list.child(row_el);
        }
    }

    // Footer toolbar: New Comp, New Folder, Import/Solid, Interpret, Bit-depth, Delete
    let bpc_label = format!("{} bpc", st.session.project.bits_per_channel);
    let footer = row()
        .key("project.footer")
        .w(w)
        .h(30.0)
        .px(6.0)
        .gap(3.0)
        .items_center()
        .justify_between()
        .fill(t.chrome)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(
            row()
                .gap(2.0)
                .items_center()
                .child(
                    ui.icon_btn_sm("project.btn.newComp", &icons::COMP, "New Composition (Ctrl+N)", Look::Idle)
                        .on_press(|st: &mut AppState| st.open_dialog(DialogKind::NewComp)),
                )
                .child(
                    ui.icon_btn_sm("project.btn.newFolder", &icons::PROJECT, "New Folder", Look::Idle)
                        .on_press(|st: &mut AppState| st.run_command("project.newFolder", json!({}))),
                )
                .child(
                    ui.icon_btn_sm("project.btn.import", &icons::SOLID_LAYER, "New Solid / Import Asset", Look::Idle)
                        .on_press(|st: &mut AppState| st.open_dialog(DialogKind::SolidSettings)),
                )
                .child(
                    ui.icon_btn_sm("project.btn.interpret", &icons::SETTINGS, "Interpret Footage / Comp Settings", Look::Idle)
                        .on_press(move |st: &mut AppState| {
                            if let Some(id) = sel_id {
                                match st.session.project.item_by_id(id) {
                                    Some(ProjectItem::Footage(_)) => {
                                        st.run_command("project.interpretFootage", json!({ "id": id, "fps": 30.0 }));
                                        st.notify("Interpreted footage at 30.00 fps");
                                    }
                                    Some(ProjectItem::Comp(_)) => {
                                        st.session.project.active_comp_id = Some(id);
                                        st.open_dialog(DialogKind::CompSettings);
                                    }
                                    _ => st.open_dialog(DialogKind::CompSettings),
                                }
                            } else {
                                st.open_dialog(DialogKind::CompSettings);
                            }
                        }),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(
                    row()
                        .key("project.btn.bpc")
                        .role("button")
                        .h(20.0)
                        .px(6.0)
                        .radius(4.0)
                        .center()
                        .fill(t.control)
                        .hover(t.control_hover)
                        .cursor(Cursor::Pointer)
                        .help("Cycle Project Color Depth (8 / 16 / 32 bpc)")
                        .hit()
                        .on_press(|st: &mut AppState| {
                            let next = match st.session.project.bits_per_channel {
                                8 => 16,
                                16 => 32,
                                _ => 8,
                            };
                            st.run_command("project.setBitsPerChannel", json!({ "bits": next }));
                            st.notify(format!("Project Color Depth: {next}-bpc"));
                        })
                        .child(text(bpc_label).font(TY_CODE_SM).color(t.accent_text)),
                )
                .child(
                    ui.icon_btn_sm(
                        "project.btn.delete",
                        &icons::TRASH,
                        "Delete Selected Item",
                        Look::enabled(sel_id.is_some() && st.session.project.items.len() > 1),
                    )
                    .on_press(move |st: &mut AppState| {
                        if let Some(id) = sel_id
                            && st.session.project.items.len() > 1
                        {
                            st.run_command("project.deleteItem", json!({ "id": id }));
                        }
                    }),
                ),
        );

    let list_h = (h - 64.0 - 32.0 - 22.0 - 30.0).max(40.0);
    col()
        .key("panel.Project")
        .w(w)
        .h(h)
        .fill(t.panel)
        .child(preview_header(ui, w))
        .child(search_bar)
        .child(cols_header)
        .child(col().key("project.list").w(w).h(list_h).scroll(scroll()).child(list))
        .child(footer)
}
