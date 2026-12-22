//! Named UI scenes for headless visual verification & automated screenshots via `tools/ui-harness`.
//!
//! 9 scenes covering every flagship view:
//! `main`, `graph_editor`, `particles`, `scene_3d`, `render_queue`, `home`, `effect_controls`,
//! `flowchart`, and `light_theme`.

use rattlefx_engine::render3d::CameraView;
use rattlefx_engine::showcase::ShowcaseKind;
use serde_json::json;

use crate::state::{AppState, GraphEditorMode, PanelId, RevealKind, WorkspaceKind};
use crate::ui::tokens::Palette;

pub fn all() -> &'static [(&'static str, fn(&mut AppState))] {
    &[
        ("main", main_scene),
        ("graph_editor", graph_editor_scene),
        ("particles", particles_scene),
        ("scene_3d", scene_3d_scene),
        ("render_queue", render_queue_scene),
        ("home", home_scene),
        ("effect_controls", effect_controls_scene),
        ("flowchart", flowchart_scene),
        ("light_theme", light_theme_scene),
    ]
}

fn main_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::Default);
    st.open_showcase(ShowcaseKind::AnimatedTitle);
    st.timeline.graph_editor = false;
    st.viewer.safe_margins = true;
}

fn graph_editor_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::Animation);
    st.open_showcase(ShowcaseKind::AnimatedTitle);
    st.timeline.graph_editor = true;
    st.timeline.graph_mode = GraphEditorMode::Value;
    st.timeline.revealed_filter = Some(RevealKind::Animated);
    st.dock.bottom_h = 350.0;
}

fn particles_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::Effects);
    st.open_showcase(ShowcaseKind::ParticleBurst);
    st.dock.left_active = PanelId::EffectControls;
    st.dock.right_active = PanelId::EffectsPresets;
}

fn scene_3d_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::ThreeD);
    st.open_showcase(ShowcaseKind::Scene3DShadows);
    st.viewer.camera_view = CameraView::Custom1;
    st.viewer.show_wireframes = false;
    st.render_stage_pixels();
}

fn render_queue_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::Render);
    st.open_showcase(ShowcaseKind::LottieBadge);
    st.run_command("renderQueue.addComp", json!({}));
    st.focus_panel(PanelId::RenderQueue);
}

fn home_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.home = true;
    st.dialog = None;
}

fn effect_controls_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::Effects);
    st.open_showcase(ShowcaseKind::AnimatedTitle);
    st.dock.left_active = PanelId::EffectControls;
    st.dock.right_active = PanelId::EffectsPresets;
}

fn flowchart_scene(st: &mut AppState) {
    st.palette = Palette::Dark;
    st.set_workspace(WorkspaceKind::Default);
    st.open_showcase(ShowcaseKind::Scene3DShadows);
    st.focus_panel(PanelId::Flowchart);
}

fn light_theme_scene(st: &mut AppState) {
    st.palette = Palette::Light;
    st.set_workspace(WorkspaceKind::Default);
    st.open_showcase(ShowcaseKind::LottieBadge);
    st.timeline.graph_editor = false;
}
