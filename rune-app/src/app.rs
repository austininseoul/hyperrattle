//! `AppState` application controller: session commands, playback loop, stage rendering,
//! showcase loading, workspace switching, and panel activation.

use std::cell::Cell;
use std::time::Duration;

use rattlefx_engine::model::{ColorSpace, PropValue, Timecode};
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;
use rune::{Pixels, Tx};
use serde_json::{Value, json};

use crate::render;
use crate::shell::menus::MenuState;
use crate::state::{
    AppState, CurveWidgetState, DialogFormState, DialogKind, DockLayout, DragState,
    GradientWidgetState, HistogramBins, LevelsWidgetState, PanelId, RecentProject, RevealKind,
    TimelineUiState, ToolId, ToolOptionsState, ViewerUiState, WorkspaceKind,
};
use crate::ui::kit::{ControlState, TextEditBox};
use crate::ui::tokens::Palette;

pub use crate::state::AppState as State;

impl AppState {
    /// Initializes RattleFX with the flagship Animated Title showcase ready to edit.
    pub fn new(headless: bool) -> Self {
        let mut session = StudioSession::with_showcase(ShowcaseKind::AnimatedTitle);
        session.resolution_scale = if headless { 0.5 } else { 0.5 };
        session.current_time = 1.25;
        let first_layer = session.active_comp().and_then(|c| c.layers.first()).map(|l| l.uid);
        if let Some(uid) = first_layer {
            session.selected_layers = vec![uid];
        }

        let mut timeline = TimelineUiState::default();
        if let Some(uid) = first_layer {
            timeline.open_layers.insert(uid);
        }

        let recent_projects = vec![
            RecentProject {
                name: "RattleFX Flagship Title.ecproj".into(),
                path: "Showcase / Animated Title".into(),
                resolution: "1920 × 1080".into(),
                fps: "30 fps".into(),
                showcase: Some(ShowcaseKind::AnimatedTitle),
            },
            RecentProject {
                name: "Supernova Particle Burst.ecproj".into(),
                path: "Showcase / Particle Burst".into(),
                resolution: "1920 × 1080".into(),
                fps: "30 fps".into(),
                showcase: Some(ShowcaseKind::ParticleBurst),
            },
            RecentProject {
                name: "3D Studio Cards & Soft Shadows.ecproj".into(),
                path: "Showcase / 3D Shadows".into(),
                resolution: "1920 × 1080".into(),
                fps: "30 fps".into(),
                showcase: Some(ShowcaseKind::Scene3DShadows),
            },
            RecentProject {
                name: "Vector Lottie Badge.ecproj".into(),
                path: "Showcase / Lottie Badge".into(),
                resolution: "1080 × 1080".into(),
                fps: "60 fps".into(),
                showcase: Some(ShowcaseKind::LottieBadge),
            },
        ];

        let mut st = Self {
            session,
            hyperframes: Default::default(),
            palette: Palette::Dark,
            workspace: WorkspaceKind::Default,
            dock: DockLayout::for_workspace(WorkspaceKind::Default),
            tool: ToolId::Selection,
            tool_opts: ToolOptionsState::default(),
            dialog: None,
            dialog_forms: DialogFormState::default(),
            timeline,
            viewer: ViewerUiState::default(),
            controls: ControlState::default(),
            menus: MenuState::default(),
            drag: DragState::None,
            home: false,
            win: Cell::new([1440.0, 900.0]),
            stage_pixels: Pixels::new(),
            stage_size: [0, 0],
            stage_frame: None,
            stage_dirty: true,
            stage_histogram: HistogramBins::default(),
            curve_widget: CurveWidgetState::default(),
            levels_widget: LevelsWidgetState::default(),
            gradient_widget: GradientWidgetState::default(),
            effects_search: TextEditBox::default(),
            project_search: TextEditBox::default(),
            palette_search: TextEditBox::default(),
            console_input: TextEditBox::default(),
            status_message: "Ready — Press Space to preview, Ctrl+K for Quick Apply".into(),
            toast: None,
            recent_projects,
            double_key: None,
            clock: 0.0,
            last_playback_tick: 0.0,
            loop_playback: true,
            preview_fps: 30.0,
            reduce_motion: false,
            mini_flowchart: false,
            active_layer_viewer_id: None,
            active_footage_viewer_id: None,
        };
        st.render_stage_pixels();
        st
    }

    /// Loads one of the 4 flagship interactive showcases and renders the initial frame.
    pub fn open_showcase(&mut self, kind: ShowcaseKind) {
        self.hyperframes.unlink();
        self.session = StudioSession::with_showcase(kind);
        self.session.resolution_scale = 0.5;
        self.session.current_time = match kind {
            ShowcaseKind::AnimatedTitle => 1.25,
            ShowcaseKind::ParticleBurst => 1.5,
            ShowcaseKind::Scene3DShadows => 1.0,
            ShowcaseKind::LottieBadge => 1.0,
        };
        self.viewer.camera_view = self.session.active_camera_view;
        self.viewer.show_wireframes = self.session.show_wireframes;
        self.viewer.fit = true;
        self.viewer.pan = [0.0, 0.0];
        self.timeline.open_layers.clear();
        self.timeline.revealed_filter = None;
        self.timeline.revealed_extra.clear();
        if let Some(uid) = self.session.active_comp().and_then(|c| c.layers.first()).map(|l| l.uid) {
            self.session.selected_layers = vec![uid];
            self.timeline.open_layers.insert(uid);
        }
        self.home = false;
        self.dialog = None;
        self.stage_dirty = true;
        self.render_stage_pixels();
        let label = match kind {
            ShowcaseKind::AnimatedTitle => "Loaded Showcase: Animated Title",
            ShowcaseKind::ParticleBurst => "Loaded Showcase: 3D Particle Burst",
            ShowcaseKind::Scene3DShadows => "Loaded Showcase: 3D Intersecting Cards + Soft Shadows",
            ShowcaseKind::LottieBadge => "Loaded Showcase: Vector Lottie Badge",
        };
        self.notify(label);
    }

    /// Creates a clean blank project with one 1920x1080 30fps composition.
    pub fn new_blank_project(&mut self) {
        self.hyperframes.unlink();
        self.session = StudioSession::new();
        self.session.resolution_scale = 0.5;
        self.home = false;
        self.dialog = None;
        self.timeline.open_layers.clear();
        self.stage_dirty = true;
        self.render_stage_pixels();
        self.notify("Created New Project");
    }

    /// Re-renders the active composition frame into `self.stage_pixels` & updates the histogram.
    pub fn render_stage_pixels(&mut self) {
        self.session.active_camera_view = self.viewer.camera_view;
        self.session.show_wireframes = self.viewer.show_wireframes;
        let assume_linear = matches!(self.session.project.color_space, ColorSpace::Linear | ColorSpace::AcesCg);
        match self.session.render_current_frame() {
            Ok(frame) => {
                let w = frame.color.width;
                let h = frame.color.height;
                let (pixels, hist) = render::image_to_pixels(
                    &frame.color,
                    self.viewer.channel,
                    self.viewer.exposure,
                    self.viewer.transparency_grid,
                    assume_linear,
                );
                self.stage_pixels = pixels;
                self.stage_size = [w, h];
                self.stage_histogram = hist;
                self.stage_frame = Some(frame);
                self.stage_dirty = false;
            }
            Err(e) => {
                self.status_message = format!("Render error: {e}");
                self.stage_dirty = false;
            }
        }
    }

    /// Re-applies display transforms (exposure, channel, checkerboard) without re-compositing.
    pub fn refresh_stage_display(&mut self) {
        if let Some(frame) = &self.stage_frame {
            let assume_linear = matches!(self.session.project.color_space, ColorSpace::Linear | ColorSpace::AcesCg);
            let (pixels, hist) = render::image_to_pixels(
                &frame.color,
                self.viewer.channel,
                self.viewer.exposure,
                self.viewer.transparency_grid,
                assume_linear,
            );
            self.stage_pixels = pixels;
            self.stage_histogram = hist;
        } else {
            self.render_stage_pixels();
        }
    }

    pub fn mark_dirty(&mut self) {
        self.stage_dirty = true;
        self.render_stage_pixels();
    }

    /// Dispatches a StudioSession command ID and refreshes the stage.
    pub fn run_command(&mut self, id: &str, params: Value) {
        // Intercept UI-only commands first.
        match id {
            "ui.home" => {
                self.home = !self.home;
                return;
            }
            "ui.newProject" => {
                self.new_blank_project();
                return;
            }
            "ui.palette.toggle" => {
                self.palette = self.palette.next();
                self.notify(format!("Theme: {}", self.palette.label()));
                return;
            }
            "ui.dialog.newComp" => {
                self.open_dialog(DialogKind::NewComp);
                return;
            }
            "ui.dialog.compSettings" => {
                self.open_dialog(DialogKind::CompSettings);
                return;
            }
            "ui.dialog.solidSettings" => {
                self.open_dialog(DialogKind::SolidSettings);
                return;
            }
            "ui.dialog.cameraSettings" => {
                self.open_dialog(DialogKind::CameraSettings);
                return;
            }
            "ui.dialog.lightSettings" => {
                self.open_dialog(DialogKind::LightSettings);
                return;
            }
            "ui.dialog.keyframeVelocity" => {
                self.open_dialog(DialogKind::KeyframeVelocity);
                return;
            }
            "ui.dialog.keyframeInterpolation" => {
                self.open_dialog(DialogKind::KeyframeInterpolation);
                return;
            }
            "ui.dialog.layerStyle" => {
                self.open_dialog(DialogKind::LayerStyle);
                return;
            }
            "ui.dialog.export" => {
                self.open_dialog(DialogKind::Export);
                return;
            }
            "ui.dialog.lottie" => {
                self.open_dialog(DialogKind::LottieExport);
                return;
            }
            "ui.dialog.shortcuts" => {
                self.open_dialog(DialogKind::Shortcuts);
                return;
            }
            "ui.dialog.preferences" => {
                self.open_dialog(DialogKind::Preferences);
                return;
            }
            "ui.dialog.commandPalette" => {
                self.open_dialog(DialogKind::CommandPalette);
                return;
            }
            "ui.dialog.workspaces" => {
                self.open_dialog(DialogKind::Workspaces);
                return;
            }
            "ui.dialog.about" => {
                self.open_dialog(DialogKind::About);
                return;
            }
            "ui.graphEditor.toggle" => {
                self.timeline.graph_editor = !self.timeline.graph_editor;
                self.notify(if self.timeline.graph_editor { "Graph Editor: On" } else { "Graph Editor: Off" });
                return;
            }
            "ui.miniFlowchart.toggle" => {
                self.mini_flowchart = !self.mini_flowchart;
                return;
            }
            "edit.undo" => {
                self.undo();
                return;
            }
            "edit.redo" => {
                self.redo();
                return;
            }
            _ => {}
        }

        match self.session.dispatch(id, params) {
            Ok(_) => {
                self.stage_dirty = true;
                self.render_stage_pixels();
                self.status_message = format!("Executed {id}");
            }
            Err(e) => {
                self.notify(format!("{id}: {e}"));
            }
        }
    }

    pub fn undo(&mut self) {
        match self.session.undo() {
            Ok(label) => {
                self.stage_dirty = true;
                self.render_stage_pixels();
                self.notify(format!("Undo: {label}"));
            }
            Err(e) => self.notify(e),
        }
    }

    pub fn redo(&mut self) {
        match self.session.redo() {
            Ok(label) => {
                self.stage_dirty = true;
                self.render_stage_pixels();
                self.notify(format!("Redo: {label}"));
            }
            Err(e) => self.notify(e),
        }
    }

    pub fn set_workspace(&mut self, kind: WorkspaceKind) {
        self.workspace = kind;
        self.dock = DockLayout::for_workspace(kind);
        self.home = false;
        self.notify(format!("Workspace: {}", kind.label()));
    }

    /// Activates a panel tab in whichever dock slot hosts it (opening the dock if collapsed).
    pub fn focus_panel(&mut self, panel: PanelId) {
        self.home = false;
        if panel == PanelId::Timeline {
            self.dock.bottom_open = true;
            return;
        }
        if self.dock.left_tabs.contains(&panel) {
            self.dock.left_open = true;
            self.dock.left_active = panel;
        } else if self.dock.center_tabs.contains(&panel) {
            self.dock.center_active = panel;
        } else if self.dock.right_tabs.contains(&panel) {
            self.dock.right_open = true;
            self.dock.right_active = panel;
        } else if self.dock.right_lower_tabs.contains(&panel) {
            self.dock.right_lower_open = true;
            self.dock.right_lower_active = panel;
        } else {
            self.dock.right_tabs.push(panel);
            self.dock.right_open = true;
            self.dock.right_active = panel;
        }
    }

    pub fn open_dialog(&mut self, kind: DialogKind) {
        self.menus.close();
        self.controls.open_select = None;
        if kind == DialogKind::CompSettings
            && let Some((name, w, h, fps, dur, bg)) = self.active_comp().map(|c| {
                (c.name.clone(), c.width, c.height, c.frame_rate.as_f64() as f32, c.duration as f32, c.bg_color)
            })
        {
            self.dialog_forms.comp_name = TextEditBox(rune::TextEdit::new(name));
            self.dialog_forms.comp_width = w;
            self.dialog_forms.comp_height = h;
            self.dialog_forms.comp_fps = fps;
            self.dialog_forms.comp_duration = dur;
            self.dialog_forms.comp_bg = bg;
        }
        if kind == DialogKind::CommandPalette {
            self.palette_search = TextEditBox::default();
        }
        self.dialog = Some(kind);
    }

    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }

    pub fn set_time(&mut self, t: f64) {
        let dur = self.active_comp().map_or(10.0, |c| c.duration);
        self.session.current_time = t.clamp(0.0, dur.max(0.0));
        self.stage_dirty = true;
        self.render_stage_pixels();
    }

    pub fn step_frames(&mut self, delta: i64) {
        let fps = self.active_comp().map_or(30.0, |c| c.frame_rate.as_f64());
        let dt = delta as f64 / fps.max(1.0);
        self.set_time(self.session.current_time + dt);
    }

    pub fn toggle_play(&mut self, tx: Option<&mut Tx>) {
        self.session.playing = !self.session.playing;
        self.last_playback_tick = self.clock;
        if self.session.playing
            && let Some(tx) = tx
        {
            tx.wake_after(Duration::from_millis(33));
        }
    }

    pub fn stop_playback(&mut self) {
        self.session.playing = false;
        let start = self.active_comp().map_or(0.0, |c| c.work_area_start);
        self.set_time(start);
    }

    pub fn jump_keyframe(&mut self, next: bool) {
        let cur = self.session.current_time;
        let Some(comp) = self.active_comp() else { return };
        let mut times: Vec<f64> = Vec::new();
        for layer in &comp.layers {
            if !self.session.selected_layers.is_empty() && !self.session.selected_layers.contains(&layer.uid) {
                continue;
            }
            for prop in [
                &layer.transform.anchor_point,
                &layer.transform.position,
                &layer.transform.scale,
                &layer.transform.z_rotation,
                &layer.transform.opacity,
            ] {
                for kf in &prop.keyframes {
                    times.push(kf.time);
                }
            }
            for fx in &layer.effects {
                for p in &fx.params {
                    for kf in &p.keyframes {
                        times.push(kf.time);
                    }
                }
            }
        }
        times.sort_by(|a, b| a.total_cmp(b));
        let target = if next {
            times.into_iter().find(|&t| t > cur + 1e-4)
        } else {
            times.into_iter().rev().find(|&t| t < cur - 1e-4)
        };
        if let Some(t) = target {
            self.set_time(t);
        }
    }

    pub fn apply_reveal(&mut self, kind: RevealKind, additive: bool) {
        if additive {
            if self.timeline.revealed_filter == Some(kind) {
                self.timeline.revealed_filter = None;
            } else if !self.timeline.revealed_extra.remove(&kind) {
                self.timeline.revealed_extra.insert(kind);
            }
        } else if self.timeline.revealed_filter == Some(kind) && self.timeline.revealed_extra.is_empty() {
            self.timeline.revealed_filter = None;
        } else {
            self.timeline.revealed_filter = Some(kind);
            self.timeline.revealed_extra.clear();
        }
        for &uid in &self.session.selected_layers {
            self.timeline.open_layers.insert(uid);
        }
        self.notify(format!("Reveal: {}", kind.label()));
    }

    pub fn keyframe_transform_at_cti(&mut self, prop_name: &str) {
        let t = self.session.current_time;
        let selected = self.session.selected_layers.clone();
        let mut count = 0usize;
        if let Some(comp) = self.active_comp_mut() {
            for layer in &mut comp.layers {
                if !selected.contains(&layer.uid) {
                    continue;
                }
                let prop = match prop_name {
                    "anchor" => &mut layer.transform.anchor_point,
                    "position" => &mut layer.transform.position,
                    "scale" => &mut layer.transform.scale,
                    "rotation" => &mut layer.transform.z_rotation,
                    "opacity" => &mut layer.transform.opacity,
                    _ => continue,
                };
                let val = prop.eval_at(t);
                prop.add_keyframe(t, val);
                count += 1;
            }
        }
        if count > 0 {
            self.stage_dirty = true;
            self.render_stage_pixels();
            self.notify(format!("Added {prop_name} keyframe at {}", self.timecode_string()));
        }
    }

    pub fn nudge_selected_layers(&mut self, dx: f64, dy: f64) {
        let t = self.session.current_time;
        let selected = self.session.selected_layers.clone();
        let mut moved = false;
        if let Some(comp) = self.active_comp_mut() {
            for layer in &mut comp.layers {
                if !selected.contains(&layer.uid) || layer.locked {
                    continue;
                }
                let mut pos = layer.transform.position.eval_at(t).as_vec3().unwrap_or([0.0; 3]);
                pos[0] += dx;
                pos[1] += dy;
                if layer.transform.position.is_animated() {
                    layer.transform.position.add_keyframe(t, PropValue::Vec3(pos));
                } else {
                    layer.transform.position.value = PropValue::Vec3(pos);
                }
                moved = true;
            }
        }
        if moved {
            self.stage_dirty = true;
            self.render_stage_pixels();
        }
    }

    pub fn take_snapshot(&mut self) {
        self.viewer.snapshot_pixels = Some(self.stage_pixels.clone());
        self.notify("Snapshot captured");
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.status_message = s.clone();
        self.toast = Some((s, self.clock + 2.8));
    }

    pub fn timecode_string(&self) -> String {
        let fps = self.active_comp().map_or(rattlefx_engine::model::FrameRate::FPS_30, |c| c.frame_rate);
        Timecode::from_seconds(self.session.current_time, fps, false).format()
    }

    pub fn current_frame_index(&self) -> i64 {
        let fps = self.active_comp().map_or(rattlefx_engine::model::FrameRate::FPS_30, |c| c.frame_rate);
        fps.time_to_frame(self.session.current_time)
    }

    /// Periodic poll callback driven by Rune's event loop for RAM preview playback & toast expiry.
    pub fn poll(st: &mut AppState, now: f64, tx: &mut Tx) -> bool {
        st.clock = now;
        let mut changed = crate::hyperframes::poll(st, now, tx);

        if let Some((_, until)) = &st.toast
            && now >= *until
        {
            st.toast = None;
            changed = true;
        }

        if st.session.playing {
            let fps = st.active_comp().map_or(30.0, |c| c.frame_rate.as_f64()).max(1.0);
            let frame_dt = 1.0 / fps;
            let elapsed = (now - st.last_playback_tick).max(0.0);
            if elapsed >= frame_dt * 0.9 {
                st.last_playback_tick = now;
                let (wa_start, wa_end) = st.active_comp().map_or((0.0, 10.0), |c| {
                    (c.work_area_start, (c.work_area_start + c.work_area_duration).min(c.duration))
                });
                let mut next_t = st.session.current_time + frame_dt;
                if next_t >= wa_end {
                    if st.loop_playback {
                        next_t = wa_start;
                    } else {
                        next_t = wa_end;
                        st.session.playing = false;
                    }
                }
                st.session.current_time = next_t;
                st.render_stage_pixels();
                changed = true;
            }
            if st.session.playing {
                tx.wake_after(Duration::from_millis((1000.0 / fps).round().clamp(8.0, 50.0) as u64));
            }
        }

        changed
    }

    /// Convenience helper for applying a quick command with empty params.
    pub fn run_simple(&mut self, id: &str) {
        self.run_command(id, json!({}));
    }
}
