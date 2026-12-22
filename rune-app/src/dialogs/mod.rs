//! Modal Dialogs dispatcher routing all 15 `DialogKind` variants inside `shell/frame.rs`.

use rune::{El, row};

use crate::state::{AppState, DialogKind};
use crate::ui::kit::{Button, Ui};

pub mod about;
pub mod camera_light;
pub mod export;
pub mod interpolation;
pub mod layer_style;
pub mod lottie;
pub mod new_comp;
pub mod palette;
pub mod prefs;
pub mod shortcuts;
pub mod solid;
pub mod velocity;
pub mod workspace;

/// Renders the dialog body content for any of the 15 [`DialogKind`] variants.
pub fn view_dialog(ui: &Ui<'_>, dialog: DialogKind) -> El {
    match dialog {
        DialogKind::NewComp => new_comp::view(ui, false),
        DialogKind::CompSettings => new_comp::view(ui, true),
        DialogKind::SolidSettings => solid::view(ui),
        DialogKind::KeyframeVelocity => velocity::view(ui),
        DialogKind::KeyframeInterpolation => interpolation::view(ui),
        DialogKind::CameraSettings => camera_light::view_camera(ui),
        DialogKind::LightSettings => camera_light::view_light(ui),
        DialogKind::LayerStyle => layer_style::view(ui),
        DialogKind::Export => export::view(ui),
        DialogKind::LottieExport => lottie::view(ui),
        DialogKind::Shortcuts => shortcuts::view(ui),
        DialogKind::Preferences => prefs::view(ui),
        DialogKind::CommandPalette => palette::view(ui),
        DialogKind::Workspaces => workspace::view(ui),
        DialogKind::About => about::view(ui),
    }
}

/// Standard modal action footer with Escape hint, Cancel button, and Primary confirm button.
pub(crate) fn dialog_footer(ui: &Ui<'_>, w: f32, confirm_btn: El) -> El {
    row()
        .w(w)
        .items_center()
        .justify_between()
        .child(ui.hint("Esc to cancel"))
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    ui.btn("dlg.cancel", "Cancel", Button::Secondary)
                        .on_press(|st: &mut AppState| st.close_dialog()),
                )
                .child(confirm_btn),
        )
}
