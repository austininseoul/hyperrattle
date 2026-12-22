//! Root RattleFX studio window layout: Titlebar, Horizontal Tool Bar, Left Dock, Center Stage/Tabs,
//! Right Dock (upper + lower), Full-Width Bottom Timeline, Status Bar, Dialogs, Menus, and Home Screen.

use rune::{Cx, El, el};
use rune_kit::Kit;

use crate::state::{AppState, PanelId, Rect};
use crate::ui::Ui;
use crate::ui::tokens::size;

pub mod dock;
pub mod frame;
pub mod home;
pub mod menus;
pub mod stage;
pub mod statusbar;
pub mod tabs;
pub mod titlebar;
pub mod toolbar;

pub use menus::MenuState;

/// Computed logical window rectangles for every studio region.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Areas {
    pub title: Rect,
    pub toolbar: Rect,
    pub left: Rect,
    pub center_tabs: Rect,
    pub center_body: Rect,
    pub right: Rect,
    pub bottom: Rect,
    pub status: Rect,
}

/// Computes non-overlapping layout rectangles for the current window size and dock state.
pub fn areas(s: &AppState) -> Areas {
    let [w, h] = s.win.get();
    let w = w.max(640.0);
    let h = h.max(480.0);
    let mut a = Areas::default();

    a.title = Rect::new(0.0, 0.0, w, size::TITLE_H);
    a.status = Rect::new(0.0, h - size::STATUS_H, w, size::STATUS_H);

    if s.home {
        a.center_body = Rect::new(0.0, size::TITLE_H, w, (h - size::TITLE_H - size::STATUS_H).max(1.0));
        return a;
    }

    a.toolbar = Rect::new(0.0, a.title.bottom(), w, size::TOOLBAR_H);
    let work_top = a.toolbar.bottom();
    let work_h = (a.status.y - work_top).max(120.0);

    let bottom_h = if s.dock.bottom_open {
        s.dock.bottom_h.clamp(160.0, (work_h * 0.56).max(180.0))
    } else {
        0.0
    };
    let upper_h = (work_h - bottom_h).max(120.0);
    a.bottom = Rect::new(0.0, work_top + upper_h, w, bottom_h);

    let left_w = if s.dock.left_open {
        size::LEFT_DOCK_W.min(w * 0.28)
    } else {
        0.0
    };
    let right_w = if s.dock.right_open || s.dock.right_lower_open {
        size::RIGHT_DOCK_W.min(w * 0.28)
    } else {
        0.0
    };
    let center_w = (w - left_w - right_w).max(240.0);

    a.left = Rect::new(0.0, work_top, left_w, upper_h);
    a.center_tabs = Rect::new(left_w, work_top, center_w, size::TABS_H);
    a.center_body = Rect::new(left_w, a.center_tabs.bottom(), center_w, (upper_h - size::TABS_H).max(80.0));
    a.right = Rect::new(left_w + center_w, work_top, right_w, upper_h);

    a
}

pub fn stage_rect(s: &AppState) -> Rect {
    areas(s).center_body
}

/// Positions `e` at rectangle `r` in absolute window coordinates.
pub fn at(r: Rect, e: El) -> El {
    el().absolute(r.x.round(), r.y.round()).size(r.w.round(), r.h.round()).child(e)
}

/// Root Rune view function for RattleFX.
pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let (w, h) = cx.window_size();
    s.win.set([w, h]);
    if s.reduce_motion {
        cx.reduced_motion(true);
    }
    let kit = Kit::neutral(s.palette.theme().dark);
    let mut ui = Ui::new(s, &kit, [w, h]);
    ui.moves = !s.reduce_motion && !cx.is_reduced_motion() && cx.window_focused();

    let a = areas(s);
    let mut root = el().key("root").w_full().h_full().fill(ui.t.stage);

    if s.home {
        root = root.child(at(a.center_body, home::view(&ui, a.center_body)));
    } else {
        // Center content first
        let center_el = if s.dock.center_active == PanelId::Composition {
            stage::view(&ui, a.center_body)
        } else {
            crate::panels::view_panel(&ui, s.dock.center_active, a.center_body.w, a.center_body.h)
        };
        root = root
            .child(at(a.center_body, center_el))
            .child(at(a.center_tabs, tabs::center_tabs(&ui, a.center_tabs)));

        if a.left.w > 0.0 {
            root = root.child(at(a.left, dock::left(&ui, a.left)));
        }
        if a.right.w > 0.0 {
            root = root.child(at(a.right, dock::right(&ui, a.right)));
        }
        if a.bottom.h > 0.0 {
            root = root.child(at(a.bottom, dock::bottom(&ui, a.bottom)));
        }
        root = root.child(at(a.toolbar, toolbar::view(&ui, a.toolbar)));

        // Optional Mini-Flowchart floating overlay (Tab key)
        if s.mini_flowchart {
            let fw = 420.0_f32.min(a.center_body.w - 24.0).max(260.0);
            let fh = 210.0_f32.min(a.center_body.h - 24.0).max(140.0);
            let fx = a.center_body.x + (a.center_body.w - fw) * 0.5;
            let fy = a.center_body.y + 18.0;
            root = root.child(ui.card(
                "mini.flowchart",
                [fx, fy],
                [fw, fh],
                6.0,
                crate::panels::view_panel(&ui, PanelId::Flowchart, fw - 12.0, fh - 12.0),
            ));
        }
    }

    root = root
        .child(at(a.title, titlebar::view(&ui, a.title)))
        .child(at(a.status, statusbar::view(&ui, a.status)));

    if let Some(d) = frame::view(&ui) {
        root = root.child(d);
    }
    if let Some(toast) = statusbar::toasts(&ui, &a) {
        root = root.child(toast);
    }
    if let Some(menu) = menus::view(&ui) {
        root = root.child(menu);
    }
    for overlay in ui.take_overlays() {
        root = root.child(overlay);
    }

    root
}
