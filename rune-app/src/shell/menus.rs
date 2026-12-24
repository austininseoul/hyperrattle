//! Top-level After Effects / EffectCraft menu bar (`File`, `Edit`, `Composition`, `Layer`,
//! `Effect`, `Animation`, `View`, `Window`, `Help`) and dropdown popovers.

use rattlefx_engine::showcase::ShowcaseKind;
use rune::{Cursor, El, Tx, col, el, row, text};
use serde_json::json;

use crate::hyperframes::HfCommand;
use crate::state::{AppState, DialogKind, PanelId, WorkspaceKind};
use crate::ui::kit::{Ui, scroll};
use crate::ui::measure;
use crate::ui::motion;
use crate::ui::tokens::*;

#[derive(Default)]
pub struct MenuState {
    pub open: Option<usize>,
    pub anchor_x: f32,
}

impl MenuState {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    pub fn open_by_name(&mut self, name: &str) {
        self.open = TOP_MENUS.iter().position(|m| m.label == name);
    }
}

#[derive(Clone, Copy)]
enum MenuAction {
    Cmd(&'static str),
    Dialog(DialogKind),
    Panel(PanelId),
    Workspace(WorkspaceKind),
    Showcase(ShowcaseKind),
    ApplyEffect(&'static str),
    HyperFrames(HfCommand),
    Sep,
}

#[derive(Clone, Copy)]
struct MenuItem {
    label: &'static str,
    shortcut: &'static str,
    action: MenuAction,
}

struct TopMenu {
    label: &'static str,
    items: &'static [MenuItem],
}

const fn item(label: &'static str, shortcut: &'static str, action: MenuAction) -> MenuItem {
    MenuItem { label, shortcut, action }
}

const SEP: MenuItem = MenuItem { label: "", shortcut: "", action: MenuAction::Sep };

const fn hf(command: HfCommand) -> MenuItem {
    item(command.label(), command.shortcut(), MenuAction::HyperFrames(command))
}

const TOP_MENUS: &[TopMenu] = &[
    TopMenu {
        label: "File",
        items: &[
            item("Home Screen", "", MenuAction::Cmd("ui.home")),
            item("New Project", "", MenuAction::Cmd("ui.newProject")),
            SEP,
            hf(HfCommand::Open),
            hf(HfCommand::Save),
            hf(HfCommand::SaveAs),
            hf(HfCommand::ToggleLive),
            SEP,
            item("Showcase: Animated Title", "", MenuAction::Showcase(ShowcaseKind::AnimatedTitle)),
            item("Showcase: 3D Particle Burst", "", MenuAction::Showcase(ShowcaseKind::ParticleBurst)),
            item("Showcase: 3D Cards + Soft Shadows", "", MenuAction::Showcase(ShowcaseKind::Scene3DShadows)),
            item("Showcase: Vector Lottie Badge", "", MenuAction::Showcase(ShowcaseKind::LottieBadge)),
            SEP,
            item("Export / Render Composition…", "Ctrl+Alt+E", MenuAction::Dialog(DialogKind::Export)),
            item("Export Lottie / dotLottie…", "", MenuAction::Dialog(DialogKind::LottieExport)),
            SEP,
            item("Preferences…", "", MenuAction::Dialog(DialogKind::Preferences)),
        ],
    },
    TopMenu {
        label: "Edit",
        items: &[
            item("Undo", "Ctrl+Z", MenuAction::Cmd("edit.undo")),
            item("Redo", "Ctrl+Shift+Z", MenuAction::Cmd("edit.redo")),
            SEP,
            item("Duplicate Layer", "Ctrl+D", MenuAction::Cmd("layer.duplicate")),
            item("Split Layer at CTI", "Ctrl+Shift+D", MenuAction::Cmd("layer.split")),
            item("Delete Selected", "Del", MenuAction::Cmd("layer.delete")),
            SEP,
            item("Quick Apply & Commands…", "Ctrl+K", MenuAction::Dialog(DialogKind::CommandPalette)),
            item("Keyboard Shortcuts…", "", MenuAction::Dialog(DialogKind::Shortcuts)),
        ],
    },
    TopMenu {
        label: "Composition",
        items: &[
            item("New Composition…", "Ctrl+N", MenuAction::Dialog(DialogKind::NewComp)),
            item("Composition Settings…", "Ctrl+Shift+K", MenuAction::Dialog(DialogKind::CompSettings)),
            SEP,
            item("Add to Render Queue", "Ctrl+M", MenuAction::Cmd("renderQueue.addComp")),
            item("Pre-compose Selected…", "Ctrl+Shift+C", MenuAction::Cmd("comp.precompose")),
            SEP,
            item("Trim Comp to Work Area", "", MenuAction::Cmd("comp.trimToWorkArea")),
            item("Comp Flowchart", "Tab", MenuAction::Panel(PanelId::Flowchart)),
        ],
    },
    TopMenu {
        label: "Layer",
        items: &[
            item("New Solid…", "Ctrl+Y", MenuAction::Dialog(DialogKind::SolidSettings)),
            item("New Shape Layer", "", MenuAction::Cmd("layer.newShape")),
            item("New Text Layer", "Ctrl+Alt+Shift+T", MenuAction::Cmd("layer.newText")),
            item("New Null Object", "", MenuAction::Cmd("layer.newNull")),
            item("New Adjustment Layer", "", MenuAction::Cmd("layer.newAdjustment")),
            item("New Camera…", "", MenuAction::Dialog(DialogKind::CameraSettings)),
            item("New Light…", "", MenuAction::Dialog(DialogKind::LightSettings)),
            SEP,
            item("Toggle 3D Layer", "", MenuAction::Cmd("layer.toggle3d")),
            item("Layer Styles…", "", MenuAction::Dialog(DialogKind::LayerStyle)),
            item("Separate Dimensions", "", MenuAction::Cmd("layer.separateDimensions")),
            item("Center Anchor Point", "", MenuAction::Cmd("layer.centerAnchor")),
        ],
    },
    TopMenu {
        label: "Effect",
        items: &[
            item("Blur & Sharpen · Gaussian Blur", "", MenuAction::ApplyEffect("ec.blur.gaussian")),
            item("Blur & Sharpen · Radial Blur", "", MenuAction::ApplyEffect("ec.blur.radial")),
            item("Stylize · Glow", "", MenuAction::ApplyEffect("ec.stylize.glow")),
            item("Perspective · Drop Shadow", "", MenuAction::ApplyEffect("ec.perspective.dropshadow")),
            SEP,
            item("Color Correction · Curves", "", MenuAction::ApplyEffect("ec.color.curves")),
            item("Color Correction · Levels", "", MenuAction::ApplyEffect("ec.color.levels")),
            item("Color Correction · Hue/Saturation", "", MenuAction::ApplyEffect("ec.color.huesat")),
            item("Color Correction · Lumetri Color", "", MenuAction::ApplyEffect("ec.color.lumetri")),
            SEP,
            item("Generate · Gradient Ramp", "", MenuAction::ApplyEffect("ec.gen.ramp")),
            item("Generate · Light Burst", "", MenuAction::ApplyEffect("ec.gen.lightburst")),
            item("Simulation · CC Particle World", "", MenuAction::ApplyEffect("ec.sim.ccparticleworld")),
            item("Keying · Keylight", "", MenuAction::ApplyEffect("ec.key.keylight")),
            SEP,
            item("Browse All 308 Effects…", "", MenuAction::Panel(PanelId::EffectsPresets)),
        ],
    },
    TopMenu {
        label: "Animation",
        items: &[
            item("Easy Ease", "F9", MenuAction::Cmd("keyframe.easyEase")),
            item("Easy Ease In", "Shift+F9", MenuAction::Cmd("keyframe.easyEaseIn")),
            item("Easy Ease Out", "Ctrl+Shift+F9", MenuAction::Cmd("keyframe.easyEaseOut")),
            item("Toggle Hold Keyframe", "", MenuAction::Cmd("keyframe.toggleHold")),
            SEP,
            item("Keyframe Velocity…", "", MenuAction::Dialog(DialogKind::KeyframeVelocity)),
            item("Keyframe Interpolation…", "", MenuAction::Dialog(DialogKind::KeyframeInterpolation)),
            SEP,
            item("Toggle Graph Editor", "Shift+F3", MenuAction::Cmd("ui.graphEditor.toggle")),
        ],
    },
    TopMenu {
        label: "View",
        items: &[
            item("Toggle Safe Margins", "'", MenuAction::Cmd("viewer.toggleSafeMargins")),
            item("Toggle Grid", "", MenuAction::Cmd("viewer.toggleGrid")),
            item("Toggle Rulers", "Ctrl+R", MenuAction::Cmd("viewer.toggleRulers")),
            item("Toggle Transparency Grid", "", MenuAction::Cmd("viewer.toggleCheckerboard")),
            SEP,
            item("Cycle Theme Palette", "", MenuAction::Cmd("ui.palette.toggle")),
            item("Mini-Flowchart Overlay", "Tab", MenuAction::Cmd("ui.miniFlowchart.toggle")),
        ],
    },
    TopMenu {
        label: "Window",
        items: &[
            item("Workspace: Default", "", MenuAction::Workspace(WorkspaceKind::Default)),
            item("Workspace: Animation", "", MenuAction::Workspace(WorkspaceKind::Animation)),
            item("Workspace: Effects", "", MenuAction::Workspace(WorkspaceKind::Effects)),
            item("Workspace: 3D", "", MenuAction::Workspace(WorkspaceKind::ThreeD)),
            item("Workspace: Render", "", MenuAction::Workspace(WorkspaceKind::Render)),
            item("All Workspaces…", "", MenuAction::Dialog(DialogKind::Workspaces)),
            SEP,
            item("Project", "", MenuAction::Panel(PanelId::Project)),
            item("Effect Controls", "", MenuAction::Panel(PanelId::EffectControls)),
            item("Effects & Presets", "", MenuAction::Panel(PanelId::EffectsPresets)),
            item("Timeline", "", MenuAction::Panel(PanelId::Timeline)),
            item("Render Queue", "", MenuAction::Panel(PanelId::RenderQueue)),
            item("Audio", "", MenuAction::Panel(PanelId::Audio)),
            item("Character", "", MenuAction::Panel(PanelId::Character)),
            item("Paragraph", "", MenuAction::Panel(PanelId::Paragraph)),
            item("Align", "", MenuAction::Panel(PanelId::Align)),
            item("Flowchart", "", MenuAction::Panel(PanelId::Flowchart)),
            item("Console", "", MenuAction::Panel(PanelId::Console)),
        ],
    },
    TopMenu {
        label: "Help",
        items: &[
            item("Keyboard Shortcuts…", "", MenuAction::Dialog(DialogKind::Shortcuts)),
            item("Quick Apply Commands…", "Ctrl+K", MenuAction::Dialog(DialogKind::CommandPalette)),
            SEP,
            item("About RattleFX…", "", MenuAction::Dialog(DialogKind::About)),
        ],
    },
];

/// Renders the horizontal menu bar buttons embedded in the titlebar.
pub fn bar(ui: &Ui<'_>, start_x: f32) -> El {
    let t = ui.t;
    let mut x = start_x;
    let mut out = row().gap(2.0).items_center();

    for (idx, menu) in TOP_MENUS.iter().enumerate() {
        let open = ui.s.menus.open == Some(idx);
        let w = (measure::ty(menu.label) + 14.0).ceil();
        let anchor_x = x;
        x += w + 2.0;

        out = out.child(
            row()
                .key(format!("menu.{}", menu.label))
                .role("menuitem")
                .h(24.0)
                .w(w)
                .radius(4.0)
                .center()
                .fill(if open { t.selection } else { rune::Color::TRANSPARENT })
                .hover(if open { t.selection } else { t.hover })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    if st.menus.open == Some(idx) {
                        st.menus.close();
                    } else {
                        st.menus.open = Some(idx);
                        st.menus.anchor_x = anchor_x;
                    }
                })
                .child(text(menu.label.to_string()).font(TY).color(if open { t.accent_text } else { t.text2 })),
        );
    }

    out
}

/// Renders the currently open menu dropdown overlay, if any.
pub fn view(ui: &Ui<'_>) -> Option<El> {
    let idx = ui.s.menus.open?;
    let menu = TOP_MENUS.get(idx)?;
    let t = ui.t;
    let [win_w, win_h] = ui.win;

    let menu_w = 248.0_f32;
    let rows_h: f32 = menu.items.iter().map(|i| if matches!(i.action, MenuAction::Sep) { 9.0 } else { size::MENU_ROW_H }).sum();
    let menu_h = (rows_h + 10.0).min(win_h - size::TITLE_H - 16.0);
    let x = ui.s.menus.anchor_x.clamp(8.0, (win_w - menu_w - 8.0).max(8.0));
    let y = size::TITLE_H + 2.0;

    let mut list = col().w(menu_w - 10.0);
    for (row_i, item) in menu.items.iter().enumerate() {
        let mut label = item.label;
        if let MenuAction::HyperFrames(command) = item.action {
            if !HfCommand::ALL.contains(&command) {
                continue;
            }
            if command == HfCommand::ToggleLive {
                label = if ui.s.hyperframes.live { "HyperFrames Live Sync: On" } else { "HyperFrames Live Sync: Off" };
            }
        }
        if matches!(item.action, MenuAction::Sep) {
            list = list.child(
                el().w(menu_w - 10.0)
                    .h(9.0)
                    .child(el().absolute(6.0, 4.0).size(menu_w - 22.0, 1.0).fill(t.line)),
            );
            continue;
        }
        let action = item.action;
        list = list.child(
            row()
                .key(format!("menu.{}.{row_i}", menu.label))
                .role("menuitem")
                .w(menu_w - 10.0)
                .h(size::MENU_ROW_H)
                .px(8.0)
                .radius(4.0)
                .items_center()
                .justify_between()
                .hover(t.selection)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState, tx: &mut Tx| {
                    st.menus.close();
                    match action {
                        MenuAction::HyperFrames(command) => st.run_hyperframes(command, tx),
                        _ => run_menu_action(st, action),
                    }
                })
                .child(text(label.to_string()).font(TY).color(t.text))
                .child(text(item.shortcut.to_string()).font(TY_SMALL).color(t.text3)),
        );
    }

    let backdrop = motion::layer(
        el().key("menu.backdrop")
            .absolute(0.0, 0.0)
            .size(win_w, win_h)
            .hit()
            .on_press(|st: &mut AppState| st.menus.close()),
    );

    let card = motion::surface(
        col()
            .key(format!("menu.dropdown.{}", menu.label))
            .role("menu")
            .absolute(x.round(), y.round())
            .size(menu_w, menu_h)
            .padding(5.0)
            .radius(size::R_POPOVER)
            .fill(t.raised)
            .border(1.0, t.line_strong)
            .shadow(12.0, 32.0, t.shadow)
            .scroll(scroll())
            .hit()
            .on_press(|_: &mut AppState| {})
            .child(list),
    );

    Some(backdrop.child(card))
}

fn run_menu_action(st: &mut AppState, action: MenuAction) {
    match action {
        // HyperFrames commands need `Tx` and are dispatched by the row's press handler.
        MenuAction::Sep | MenuAction::HyperFrames(_) => {}
        MenuAction::Cmd("viewer.toggleSafeMargins") => st.viewer.safe_margins = !st.viewer.safe_margins,
        MenuAction::Cmd("viewer.toggleGrid") => st.viewer.grid = !st.viewer.grid,
        MenuAction::Cmd("viewer.toggleRulers") => st.viewer.rulers = !st.viewer.rulers,
        MenuAction::Cmd("viewer.toggleCheckerboard") => {
            st.viewer.transparency_grid = !st.viewer.transparency_grid;
            st.refresh_stage_display();
        }
        MenuAction::Cmd(id) => st.run_command(id, json!({})),
        MenuAction::Dialog(d) => st.open_dialog(d),
        MenuAction::Panel(p) => st.focus_panel(p),
        MenuAction::Workspace(w) => st.set_workspace(w),
        MenuAction::Showcase(kind) => st.open_showcase(kind),
        MenuAction::ApplyEffect(fx_id) => {
            st.run_command("effect.add", json!({ "effect_id": fx_id }));
            st.focus_panel(PanelId::EffectControls);
        }
    }
}
