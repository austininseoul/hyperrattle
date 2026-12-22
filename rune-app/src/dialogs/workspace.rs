//! Workspaces Manager Dialog: Switch between all 10 studio workspace layouts,
//! reset the current layout, save workspace changes, or toggle docks.

use rune::{Cursor, El, col, row, text};
use serde_json::json;

use crate::state::{AppState, DialogKind, DockLayout, WorkspaceKind};
use crate::ui::kit::{Button, Ui, alpha, scroll};
use crate::ui::tokens::*;

fn workspace_desc(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Default => "Balanced Project, Stage, Timeline, Preview & Effects",
        WorkspaceKind::Standard => "Classic After Effects multi-dock studio layout",
        WorkspaceKind::Animation => "Expanded Timeline & Graph Editor for keyframing",
        WorkspaceKind::Effects => "Effect Controls + Effects & Presets side-by-side",
        WorkspaceKind::EssentialGraphics => "Typography, Character, Paragraph & Templates",
        WorkspaceKind::Text => "Focused Character, Paragraph & Align panels",
        WorkspaceKind::Paint => "Layer Viewer front-and-center for Brush & Roto",
        WorkspaceKind::ThreeD => "3D Stage, Flowchart & Camera/Light inspector",
        WorkspaceKind::Render => "Render Queue & Progress monitors prioritized",
        WorkspaceKind::Minimal => "Distraction-free full-width Stage & Timeline",
    }
}

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let st = ui.s;
    let w = (DialogKind::Workspaces.size()[0] - 28.0).max(260.0);

    let mut list = col().w(w).gap(4.0);
    for (idx, wk) in WorkspaceKind::ALL.iter().enumerate() {
        let wk = *wk;
        let active = st.workspace == wk;
        list = list.child(
            row()
                .key(format!("dlg.ws.item.{idx}"))
                .w(w)
                .h(38.0)
                .px(10.0)
                .radius(5.0)
                .items_center()
                .justify_between()
                .fill(if active { t.selection } else { t.panel })
                .hover(if active { t.selection } else { t.hover })
                .border(1.0, if active { alpha(t.accent, 0.55) } else { t.line })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    st.set_workspace(wk);
                })
                .child(
                    col()
                        .gap(1.0)
                        .child(text(wk.label().to_string()).font(TY_MED).color(if active { t.accent_text } else { t.text }))
                        .child(text(workspace_desc(wk).to_string()).font(TY_SMALL).color(t.text3)),
                )
                .child(if active {
                    ui.badge("Active", t.accent_text, t.control)
                } else {
                    ui.hint("Switch")
                }),
        );
    }

    col()
        .w(w)
        .gap(9.0)
        .child(col().w(w).h(216.0).scroll(scroll()).child(list))
        .child(ui.hr())
        .child(
            row()
                .w(w)
                .items_center()
                .justify_between()
                .child(
                    row()
                        .gap(6.0)
                        .child(ui.btn("dlg.ws.reset", "Reset Layout", Button::Secondary).on_press(|st: &mut AppState| {
                            let wk = st.workspace;
                            st.dock = DockLayout::for_workspace(wk);
                            st.notify(format!("Reset '{}' workspace", wk.label()));
                        }))
                        .child(ui.btn("dlg.ws.save", "Save Layout", Button::Secondary).on_press(|st: &mut AppState| {
                            st.run_command("window.saveWorkspace", json!({}));
                            st.notify(format!("Saved '{}' workspace", st.workspace.label()));
                        })),
                )
                .child(ui.btn("dlg.ws.done", "Done", Button::Primary).on_press(|st: &mut AppState| st.close_dialog())),
        )
}
