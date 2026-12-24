//! RattleFX Home Screen: New Project, Open Project, Recent Projects, and 4 Interactive Showcase Templates.

use rattlefx_engine::showcase::ShowcaseKind;
use rune::{Color, Cursor, El, Tx, col, el, row, text};

use crate::hyperframes::HfCommand;
use crate::state::{AppState, DialogKind, Rect};
use crate::ui::icons;
use crate::ui::kit::{Button, Ui, alpha, scroll};
use crate::ui::tokens::*;

struct ShowcaseCard {
    kind: ShowcaseKind,
    key: &'static str,
    title: &'static str,
    subtitle: &'static str,
    spec: &'static str,
    accent: Color,
    tag: &'static str,
}

const SHOWCASES: &[ShowcaseCard] = &[
    ShowcaseCard {
        kind: ShowcaseKind::AnimatedTitle,
        key: "home.showcase.animatedTitle",
        title: "Animated Title",
        subtitle: "Kinetic RATTLEFX typography with Text Animator range easing, Glow, Drop Shadow & accent vector bar.",
        spec: "1920 × 1080 · 30 fps · 5s",
        accent: hex(0x4a9eff),
        tag: "TEXT & GLOW",
    },
    ShowcaseCard {
        kind: ShowcaseKind::ParticleBurst,
        key: "home.showcase.particleBurst",
        title: "3D Particle Burst",
        subtitle: "CC Particle World luminous emitter + Radial Light Burst + HDR Glow over radial studio backdrop.",
        spec: "1920 × 1080 · 30 fps · 5s",
        accent: hex(0xf59e0b),
        tag: "SIMULATION",
    },
    ShowcaseCard {
        kind: ShowcaseKind::Scene3DShadows,
        key: "home.showcase.scene3d",
        title: "3D Cards + Soft Shadows",
        subtitle: "Intersecting 3D cards lit by a Spot Light with ray-traced soft floor shadows & Two-Node Camera.",
        spec: "1920 × 1080 · 30 fps · 5s",
        accent: hex(0xa855f7),
        tag: "3D & LIGHTS",
    },
    ShowcaseCard {
        kind: ShowcaseKind::LottieBadge,
        key: "home.showcase.lottieBadge",
        title: "Vector Lottie Badge",
        subtitle: "Parametric Shape Layer badge with Trim Paths, Repeater, Easy Ease curves & Lottie JSON export.",
        spec: "1080 × 1080 · 60 fps · 4s",
        accent: hex(0x10b981),
        tag: "LOTTIE VECTOR",
    },
];

pub fn view(ui: &Ui<'_>, r: Rect) -> El {
    let t = ui.t;
    let content_w = (r.w - 64.0).clamp(640.0, 1080.0);

    // Top Hero Header
    let hero = row()
        .w(content_w)
        .padding(20.0)
        .radius(12.0)
        .fill(t.panel)
        .border(1.0, t.line_strong)
        .items_center()
        .justify_between()
        .child(
            col()
                .gap(6.0)
                .child(
                    row()
                        .gap(10.0)
                        .items_center()
                        .child(
                            row()
                                .size(34.0, 34.0)
                                .radius(8.0)
                                .center()
                                .fill(t.accent)
                                .child(text("RFX").font(TY_SEMI).color(t.on_accent)),
                        )
                        .child(text("RattleFX Studio").font(TY_HEAD).color(t.text))
                        .child(ui.badge("32-bit Float HDR", t.accent_text, t.selection)),
                )
                .child(text("Motion graphics, 3D compositing, 308 built-in effects, and Lottie vector studio.").font(TY).color(t.text2)),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    ui.btn("home.newProject", "New Project", Button::Primary)
                        .on_press(|st: &mut AppState| st.new_blank_project()),
                )
                .child(
                    ui.btn("home.newComp", "New Composition…", Button::Secondary)
                        .on_press(|st: &mut AppState| {
                            st.home = false;
                            st.open_dialog(DialogKind::NewComp);
                        }),
                )
                .child(
                    ui.btn("home.openHtml", HfCommand::Open.label(), Button::Secondary)
                        .on_press(|st: &mut AppState, tx: &mut Tx| st.run_hyperframes(HfCommand::Open, tx)),
                )
                .child(
                    ui.btn("home.resume", "Return to Studio", Button::Quiet)
                        .on_press(|st: &mut AppState| st.home = false),
                ),
        );

    // 4 Interactive Showcase Template Cards
    let card_w = ((content_w - 36.0) / 4.0).floor().max(180.0);
    let mut cards_row = row().w(content_w).gap(12.0);
    for sc in SHOWCASES {
        let kind = sc.kind;
        let card = col()
            .key(sc.key)
            .role("button")
            .w(card_w)
            .padding(14.0)
            .gap(10.0)
            .radius(10.0)
            .fill(t.panel)
            .hover(t.raised)
            .border(1.0, t.line_strong)
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(move |st: &mut AppState| st.open_showcase(kind))
            .child(
                // Stylized visual header strip representing the showcase aesthetic
                el().w(card_w - 28.0)
                    .h(72.0)
                    .radius(6.0)
                    .fill(alpha(sc.accent, if t.dark { 0.22 } else { 0.16 }))
                    .border(1.0, alpha(sc.accent, 0.45))
                    .child(
                        row()
                            .absolute(10.0, 10.0)
                            .child(ui.badge(sc.tag, t.text, alpha(t.raised, 0.85))),
                    )
                    .child(
                        row()
                            .absolute(10.0, 44.0)
                            .gap(5.0)
                            .items_center()
                            .child(ui.icon(&icons::SPARKLES, 14.0, sc.accent))
                            .child(text(sc.spec.to_string()).font(TY_CODE_SM).color(t.text2)),
                    ),
            )
            .child(text(sc.title.to_string()).font(TY_TITLE).color(t.text))
            .child(ui.paragraph(sc.subtitle, card_w - 28.0));
        cards_row = cards_row.child(card);
    }

    // Recent Projects List
    let mut recent_list = col()
        .w(content_w)
        .radius(10.0)
        .fill(t.panel)
        .border(1.0, t.line_strong);
    recent_list = recent_list.child(
        row()
            .w(content_w)
            .h(34.0)
            .px(14.0)
            .items_center()
            .justify_between()
            .fill(t.chrome)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(text("Recent Projects").font(TY_SEMI).color(t.text))
            .child(ui.hint("Click any project to open")),
    );

    for (idx, item) in ui.s.recent_projects.iter().enumerate() {
        let showcase = item.showcase;
        recent_list = recent_list.child(
            row()
                .key(format!("home.recent.{idx}"))
                .w(content_w)
                .h(38.0)
                .px(14.0)
                .items_center()
                .justify_between()
                .hover(t.hover)
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    if let Some(kind) = showcase {
                        st.open_showcase(kind);
                    } else {
                        st.home = false;
                    }
                })
                .child(
                    row()
                        .gap(10.0)
                        .items_center()
                        .child(ui.icon(&icons::COMP, 15.0, t.accent_text))
                        .child(text(item.name.clone()).font(TY_MED).color(t.text))
                        .child(text(item.path.clone()).font(TY_SMALL).color(t.text3)),
                )
                .child(
                    row()
                        .gap(12.0)
                        .items_center()
                        .child(text(item.resolution.clone()).font(TY_CODE_SM).color(t.text2))
                        .child(text(item.fps.clone()).font(TY_CODE_SM).color(t.text3)),
                ),
        );
    }

    col()
        .key("shell.home")
        .w(r.w)
        .h(r.h)
        .padding(28.0)
        .gap(18.0)
        .items_center()
        .fill(t.stage)
        .scroll(scroll())
        .child(hero)
        .child(
            col()
                .w(content_w)
                .gap(8.0)
                .child(text("Interactive Showcase Templates").font(TY_TITLE).color(t.text))
                .child(cards_row),
        )
        .child(recent_list)
}
