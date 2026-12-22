//! About RattleFX Dialog: Version, pure Anthropic Rattle core + 383 AnTT theorems,
//! 308 built-in HDR effects, Rune GPU UI, and Apache-2.0 attribution.

use rune::{El, col, row, text};

use crate::state::{AppState, DialogKind};
use crate::ui::icons;
use crate::ui::kit::{Button, Ui, alpha};
use crate::ui::tokens::*;

pub fn view(ui: &Ui<'_>) -> El {
    let t = ui.t;
    let w = (DialogKind::About.size()[0] - 28.0).max(260.0);

    let stat = |label: &str, value: &str| -> El {
        row()
            .w(w)
            .h(21.0)
            .items_center()
            .justify_between()
            .child(text(label.to_string()).font(TY_SMALL).color(t.text3))
            .child(text(value.to_string()).font(TY_CODE_SM).color(t.text))
    };

    col()
        .w(w)
        .gap(8.0)
        .child(
            row()
                .w(w)
                .gap(10.0)
                .items_center()
                .child(
                    row()
                        .size(40.0, 40.0)
                        .radius(9.0)
                        .center()
                        .fill(t.selection)
                        .border(1.0, alpha(t.accent, 0.55))
                        .child(ui.icon(&icons::SPARKLES, 22.0, t.accent_text)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(text("RattleFX Studio".to_string()).font(TY_HEAD).color(t.text))
                        .child(text("v0.1.0 · Motion Graphics & VFX Compositor".to_string()).font(TY_SMALL).color(t.accent_text)),
                ),
        )
        .child(ui.hr())
        .child(stat("Core Architecture", "Pure Anthropic Rattle (10 crates)"))
        .child(stat("Formal Verification", "383 AnTT Mathematical Theorems"))
        .child(stat("Built-in Effects", "308 32-bit Float HDR + 84 Presets"))
        .child(stat("Compositor & 3D", "38 Blend Modes · Ray-Traced Shadows"))
        .child(stat("Scripting & Web", "JS Expressions · ExtendScript · Lottie"))
        .child(stat("GPU UI Framework", "Rune UI · #![forbid(unsafe_code)]"))
        .child(stat("License", "Apache-2.0 (Pure-Rust, Zero FFmpeg)"))
        .child(ui.hr())
        .child(
            row()
                .w(w)
                .items_center()
                .justify_between()
                .child(ui.hint("Press Esc to close"))
                .child(ui.btn("dlg.about.ok", "Close", Button::Primary).on_press(|st: &mut AppState| st.close_dialog())),
        )
}
