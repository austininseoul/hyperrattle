//! RattleFX `StudioSession`: live project state, undo/redo history, `IoPolicy` confinement,
//! unified command dispatcher, and live compositor wiring (308 effects + JS expressions + 3D shadows).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use std::sync::atomic::AtomicU64;
use crate::compositor::{frame_state_fingerprint, render_comp_frame_to_yuv_with_plan};
use crate::compositor::{RenderOptions, build_batch_render_plan, render_comp_frame, render_comp_frame_with_plan, render_comp_frames_batch};
use crate::effects::{EffectContext, apply_effect, builtin_presets, effect_catalog};
use crate::expr::evaluate_expression;
use crate::io_policy::IoPolicy;
use crate::model::{
    Comp, FrameRate, History, ImageF32, Layer, OutputFormat, Project, ProjectItem, PropValue,
    Property, RenderFrame,
};
use crate::render3d::CameraView;
use crate::script::ScriptUiWindowDescriptor;
use crate::showcase::{ShowcaseKind, build_showcase};

/// Guide line metadata stored in viewer session state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerGuide {
    pub orientation: String,
    pub position: f64,
    pub percent: bool,
}

/// Snapshot of the latest render queue progress for polling via `renderQueue.progress`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RenderProgressSnapshot {
    pub active: bool,
    pub item_id: Option<u64>,
    pub comp_name: String,
    pub frame_index: u64,
    pub total_frames: u64,
    pub percent: f64,
    pub fps: f64,
    pub eta_seconds: f64,
    pub last_item: Option<Value>,
}

/// Background job entry tracked for `jobs.list`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackgroundJob {
    pub id: u64,
    pub kind: String,
    pub status: String,
    pub progress: f32,
    pub message: String,
}

/// Session-level UI / viewer / timeline / workspace state driven by commands and Rune UI.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionUiState {
    pub workspace: String,
    pub theme: String,
    pub active_tool: String,
    pub zoom: Option<f32>,
    pub pan: [f32; 2],
    pub grid: bool,
    pub rulers: bool,
    pub guides_visible: bool,
    pub guides_locked: bool,
    pub safe_margins: bool,
    pub transparency_grid: bool,
    pub snapping: bool,
    pub snapping_edges_extended: bool,
    pub snapping_collapsed_features: bool,
    pub channel: String,
    pub channel_colorized: bool,
    pub exposure_stops: f32,
    pub show_snapshot: bool,
    pub fast_preview_mode: String,
    pub region_of_interest: Option<[f32; 4]>,
    pub view_layout: u8,
    pub active_pane: u8,
    pub pane_views: [String; 4],
    pub guides: Vec<ViewerGuide>,
    pub timeline_columns: Vec<String>,
    pub timeline_hidden_columns: Vec<String>,
    pub timeline_column_widths: HashMap<String, f32>,
    pub timeline_source_name: bool,
    pub timeline_search: String,
    pub graph_editor: bool,
    pub graph_mode: String,
    pub project_columns: Vec<String>,
    pub project_column_widths: HashMap<String, f32>,
    pub flowchart_layers: bool,
    pub flowchart_effects: bool,
    pub flowchart_solids: bool,
    pub flowchart_direction: String,
    pub playback_loop: String,
    pub playback_speed: f64,
    pub audio_muted: bool,
    pub open_panels: Vec<String>,
    pub floating_panels: HashMap<String, [f32; 4]>,
    pub saved_workspaces: Vec<String>,
    pub shape_tool_creates_shape: bool,
}

impl Default for SessionUiState {
    fn default() -> Self {
        Self {
            workspace: "Default".to_string(),
            theme: "Dark".to_string(),
            active_tool: "Selection".to_string(),
            zoom: None,
            pan: [0.0, 0.0],
            grid: false,
            rulers: false,
            guides_visible: true,
            guides_locked: false,
            safe_margins: false,
            transparency_grid: false,
            snapping: false,
            snapping_edges_extended: true,
            snapping_collapsed_features: true,
            channel: "rgb".to_string(),
            channel_colorized: false,
            exposure_stops: 0.0,
            show_snapshot: false,
            fast_preview_mode: "off".to_string(),
            region_of_interest: None,
            view_layout: 1,
            active_pane: 0,
            pane_views: [
                "ActiveCamera".to_string(),
                "Top".to_string(),
                "Front".to_string(),
                "Custom1".to_string(),
            ],
            guides: Vec::new(),
            timeline_columns: vec![
                "av".into(),
                "label".into(),
                "num".into(),
                "name".into(),
                "switches".into(),
                "modes".into(),
                "parent".into(),
                "in".into(),
                "out".into(),
                "duration".into(),
                "stretch".into(),
                "comment".into(),
            ],
            timeline_hidden_columns: vec!["in".into(), "out".into(), "duration".into(), "stretch".into(), "comment".into()],
            timeline_column_widths: HashMap::new(),
            timeline_source_name: false,
            timeline_search: String::new(),
            graph_editor: false,
            graph_mode: "speed".to_string(),
            project_columns: vec![
                "name".into(),
                "type".into(),
                "size".into(),
                "duration".into(),
                "fps".into(),
                "path".into(),
                "comment".into(),
            ],
            project_column_widths: HashMap::new(),
            flowchart_layers: true,
            flowchart_effects: true,
            flowchart_solids: true,
            flowchart_direction: "lr".to_string(),
            playback_loop: "loop".to_string(),
            playback_speed: 1.0,
            audio_muted: false,
            open_panels: vec![
                "Project".into(),
                "Composition".into(),
                "Timeline".into(),
                "EffectControls".into(),
                "EffectsPresets".into(),
                "Preview".into(),
                "Info".into(),
            ],
            floating_panels: HashMap::new(),
            saved_workspaces: vec![
                "Default".into(),
                "Animation".into(),
                "Effects".into(),
                "Minimal".into(),
                "Motion Tracking".into(),
                "Paint".into(),
                "Text".into(),
                "Small Screen".into(),
            ],
            shape_tool_creates_shape: true,
        }
    }
}

/// Complete live RattleFX editing session shared by the Rune GPU UI, CLI, MCP server, and Control channel.
pub struct StudioSession {
    pub project: Project,
    pub history: History,
    pub io: IoPolicy,
    pub current_time: f64,
    pub selected_layers: Vec<u64>,
    pub selected_properties: Vec<u64>,
    pub active_camera_view: CameraView,
    pub resolution_scale: f32,
    pub render_quality: crate::compositor::RenderQuality,
    pub render_backend: crate::gpu::RenderBackend,
    pub show_wireframes: bool,
    pub playing: bool,
    pub dirty: bool,
    pub last_render_ms: f64,
    pub active_preset_count: usize,
    pub render_cancel: Arc<AtomicBool>,
    pub last_audio_levels_db: [f32; 2],
    pub last_audio_peaks_db: [f32; 2],
    pub console_log: Vec<String>,

    pub(crate) clipboard_layers: Vec<Layer>,
    pub(crate) clipboard_expression: Option<String>,
    pub(crate) clipboard_text: Option<String>,
    pub(crate) snapshot_frame: Option<ImageF32>,
    pub(crate) script_windows: Vec<ScriptUiWindowDescriptor>,
    pub(crate) prefs: HashMap<String, Value>,
    pub(crate) shortcuts: HashMap<String, String>,
    pub(crate) ui_state: SessionUiState,
    pub(crate) render_progress: RenderProgressSnapshot,
    pub(crate) jobs: Vec<BackgroundJob>,
    pub(crate) next_job_id: u64,
    pub(crate) frame_cache: FrameCache,
}

/// Interactive-viewer RAM cache (After Effects' "green bar"): finished frames keyed by a hash of
/// the full serialized project + comp + time + render options, so revisiting a frame while
/// scrubbing, looping a RAM preview or repainting the viewer is a memcpy instead of a re-render.
/// Any edit changes the project hash, so stale frames can never be served. Bounded by the
/// `memory.ramCacheMb` preference (oldest frames evicted first; `0` disables caching).
#[derive(Default)]
pub struct FrameCache {
    entries: std::collections::VecDeque<(u64, RenderFrame, usize)>,
    bytes: usize,
    pub hits: u64,
    pub misses: u64,
}

impl FrameCache {
    fn frame_bytes(f: &RenderFrame) -> usize {
        f.color.data.len() * 4
            + f.depth.as_ref().map_or(0, |d| d.len() * 4)
            + f.object_ids.as_ref().map_or(0, |d| d.len() * 4)
            + f.normals.as_ref().map_or(0, |d| d.len() * 12)
            + f.extra_channels.values().map(|v| v.len() * 4).sum::<usize>()
    }

    fn get(&mut self, key: u64) -> Option<RenderFrame> {
        let pos = self.entries.iter().position(|(k, _, _)| *k == key)?;
        // Move to the back (most recently used).
        let entry = self.entries.remove(pos)?;
        let frame = entry.1.clone();
        self.entries.push_back(entry);
        Some(frame)
    }

    fn insert(&mut self, key: u64, frame: &RenderFrame, cap_bytes: usize) {
        let size = Self::frame_bytes(frame);
        if cap_bytes == 0 || size > cap_bytes {
            return;
        }
        while self.bytes + size > cap_bytes {
            let Some((_, _, sz)) = self.entries.pop_front() else { break };
            self.bytes -= sz;
        }
        self.entries.push_back((key, frame.clone(), size));
        self.bytes += size;
    }

    /// Drops every cached frame.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    /// Number of cached frames.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no frames are cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Bytes currently held by cached frames.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

impl Default for StudioSession {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioSession {
    /// Creates a default studio session with a single 1920x1080 30fps 10s "Main" composition.
    pub fn new() -> Self {
        Self::with_io(IoPolicy::unrestricted())
    }

    /// Creates a studio session loaded with one of the 4 built-in flagship showcases.
    pub fn with_showcase(kind: ShowcaseKind) -> Self {
        let mut session = Self::with_io(IoPolicy::unrestricted());
        session.project = build_showcase(kind);
        session.current_time = kind.default_preview_time();
        session.dirty = false;
        if let Some(comp) = session.project.active_comp()
            && let Some(first) = comp.layers.first()
        {
            session.selected_layers = vec![first.uid];
        }
        session.log(format!("Loaded flagship showcase: {}", kind.display_name()));
        session
    }

    /// Creates a default studio session bound to the given [`IoPolicy`].
    pub fn with_io(io: IoPolicy) -> Self {
        let mut project = Project::new("Untitled Project");
        project.create_comp("Main", 1920, 1080, FrameRate::FPS_30, 10.0);
        let preset_count = builtin_presets().len();

        let mut prefs = HashMap::new();
        prefs.insert("autoSave.enabled".to_string(), json!(true));
        prefs.insert("autoSave.intervalMinutes".to_string(), json!(5));
        prefs.insert("memory.ramCacheMb".to_string(), json!(2048));
        prefs.insert("display.hardwareAccelerate".to_string(), json!(true));
        prefs.insert("footage.autoReload".to_string(), json!(false));

        Self {
            project,
            history: History::default(),
            io,
            current_time: 0.0,
            selected_layers: Vec::new(),
            selected_properties: Vec::new(),
            active_camera_view: CameraView::ActiveCamera,
            resolution_scale: 1.0,
            render_quality: crate::compositor::RenderQuality::Full,
            render_backend: crate::gpu::RenderBackend::Auto,
            show_wireframes: false,
            playing: false,
            dirty: false,
            last_render_ms: 0.0,
            active_preset_count: preset_count,
            render_cancel: Arc::new(AtomicBool::new(false)),
            last_audio_levels_db: [-60.0, -60.0],
            last_audio_peaks_db: [-60.0, -60.0],
            console_log: vec!["RattleFX Engine initialized (308 HDR effects, 84 presets)".to_string()],
            clipboard_layers: Vec::new(),
            clipboard_expression: None,
            clipboard_text: None,
            snapshot_frame: None,
            script_windows: Vec::new(),
            prefs,
            shortcuts: HashMap::new(),
            ui_state: SessionUiState::default(),
            render_progress: RenderProgressSnapshot::default(),
            jobs: Vec::new(),
            next_job_id: 1,
            frame_cache: FrameCache::default(),
        }
    }

    /// Appends a diagnostic message to the session console log (bounded to 500 entries).
    pub fn log(&mut self, msg: impl Into<String>) {
        self.console_log.push(msg.into());
        if self.console_log.len() > 500 {
            let extra = self.console_log.len() - 500;
            self.console_log.drain(0..extra);
        }
    }

    /// Returns a reference to the currently active composition.
    pub fn active_comp(&self) -> Option<&Comp> {
        self.project.active_comp()
    }

    /// Returns a mutable reference to the currently active composition.
    pub fn active_comp_mut(&mut self) -> Option<&mut Comp> {
        self.project.active_comp_mut()
    }

    /// Dispatches any of the 450+ engine & studio commands by ID with JSON parameters.
    ///
    /// Mutating commands automatically push one undo snapshot on success; failed commands
    /// roll back any partial edits so document and history remain unchanged.
    pub fn dispatch(&mut self, id: &str, params: Value) -> Result<Value, String> {
        crate::commands::dispatch(self, id, params)
    }

    /// Returns the complete catalog of 450+ commands with labels, menus, shortcuts, and JSON schemas.
    pub fn command_catalog() -> Vec<CommandSpec> {
        crate::commands::command_catalog()
    }

    /// Renders the active composition at `self.current_time`, recording `self.last_render_ms`.
    pub fn render_current_frame(&mut self) -> Result<RenderFrame, String> {
        let comp = self
            .active_comp()
            .ok_or_else(|| "No active composition to render".to_string())?;
        let comp_id = comp.id;
        let opts = RenderOptions {
            resolution_scale: self.resolution_scale,
            camera_view: self.active_camera_view,
            draft_3d: comp.draft_3d,
            motion_blur: comp.motion_blur_enabled,
            show_wireframes: self.show_wireframes,
            eval_expressions: true,
            quality: self.render_quality,
            backend: self.render_backend,
        };
        let started = Instant::now();
        let cap_bytes = self.prefs.get("memory.ramCacheMb").and_then(Value::as_u64).unwrap_or(2048) as usize * 1024 * 1024;
        let key = (cap_bytes > 0).then(|| self.frame_cache_key(comp_id, self.current_time, &opts)).flatten();
        if let Some(k) = key
            && let Some(frame) = self.frame_cache.get(k)
        {
            self.frame_cache.hits += 1;
            self.last_render_ms = started.elapsed().as_secs_f64() * 1000.0;
            return Ok(frame);
        }
        let frame = self.render_frame_at(comp_id, self.current_time, &opts)?;
        if let Some(k) = key {
            self.frame_cache.misses += 1;
            self.frame_cache.insert(k, &frame, cap_bytes);
        }
        self.last_render_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(frame)
    }

    /// Viewer RAM-cache key: hash of the serialized project + comp + time + render options.
    fn frame_cache_key(&self, comp_id: u64, time: f64, opts: &RenderOptions) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let bytes = serde_json::to_vec(&self.project).ok()?;
        bytes.hash(&mut h);
        // Decoded footage is `serde(skip)`: fold in its presence + dimensions too.
        for item in &self.project.items {
            if let ProjectItem::Footage(f) = item
                && let Some(img) = &f.cached_image
            {
                (f.id, img.width, img.height, img.data.len()).hash(&mut h);
            }
        }
        comp_id.hash(&mut h);
        time.to_bits().hash(&mut h);
        format!("{opts:?}").hash(&mut h);
        Some(h.finish())
    }

    /// Viewer RAM cache statistics `(frames, bytes, hits, misses)`.
    pub fn frame_cache_stats(&self) -> (usize, usize, u64, u64) {
        (self.frame_cache.len(), self.frame_cache.bytes(), self.frame_cache.hits, self.frame_cache.misses)
    }

    /// Purges the viewer RAM cache.
    pub fn purge_frame_cache(&mut self) {
        self.frame_cache.clear();
    }

    /// Renders composition `comp_id` at `time` (seconds), wiring all 308 built-in HDR effects
    /// and the sandboxed JavaScript expression evaluator live into the compositor.
    pub fn render_frame_at(
        &self,
        comp_id: u64,
        time: f64,
        opts: &RenderOptions,
    ) -> Result<RenderFrame, String> {
        if self.project.comp_by_id(comp_id).is_none() {
            return Err(format!("Composition {comp_id} not found"));
        }
        let effect_runner = |effect_id: &str,
                             params: &HashMap<String, PropValue>,
                             input: &ImageF32,
                             ctx: &EffectContext<'_>|
         -> ImageF32 { apply_effect(effect_id, params, input, ctx) };

        let expr_eval = |project: &Project,
                         comp: &Comp,
                         layer: &Layer,
                         prop: &Property,
                         t: f64|
         -> Option<PropValue> {
            let code = prop.expression.as_deref()?;
            evaluate_expression(code, project, comp, layer, prop, t).ok()
        };

        Ok(render_comp_frame(
            &self.project,
            comp_id,
            time,
            opts,
            &effect_runner,
            Some(&expr_eval),
        ))
    }

    /// Renders multiple timestamps in parallel across CPU cores while sharing a single
    /// static-layer rasterization cache across the whole batch.
    pub fn render_frames_batch(
        &self,
        comp_id: u64,
        times: &[f64],
        opts: &RenderOptions,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<RenderFrame>, String> {
        if self.project.comp_by_id(comp_id).is_none() {
            return Err(format!("Composition {comp_id} not found"));
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("cancelled".to_string());
        }
        let effect_runner = |effect_id: &str,
                             params: &HashMap<String, PropValue>,
                             input: &ImageF32,
                             ctx: &EffectContext<'_>|
         -> ImageF32 { apply_effect(effect_id, params, input, ctx) };
        let expr_eval = |project: &Project,
                         comp: &Comp,
                         layer: &Layer,
                         prop: &Property,
                         t: f64|
         -> Option<PropValue> {
            let code = prop.expression.as_deref()?;
            evaluate_expression(code, project, comp, layer, prop, t).ok()
        };
        if cancel.is_none() {
            return Ok(render_comp_frames_batch(
                &self.project,
                comp_id,
                times,
                opts,
                &effect_runner,
                Some(&expr_eval),
                false,
            ));
        }
        use rayon::prelude::*;
        let plan = if times.len() > 1 {
            Some(build_batch_render_plan(&self.project, comp_id, times, opts, &effect_runner, Some(&expr_eval), false))
        } else {
            None
        };
        times
            .par_iter()
            .map(|&t| {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err("cancelled".to_string());
                }
                Ok(render_comp_frame_with_plan(
                    &self.project,
                    comp_id,
                    t,
                    opts,
                    &effect_runner,
                    Some(&expr_eval),
                    plan.as_ref(),
                    false,
                    None,
                ))
            })
            .collect()
    }

    /// Streaming parallel render-and-encode for H.264 MP4: renders each frame across CPU cores,
    /// immediately encodes it to a compressed IDR access unit, and drops the float frame buffer
    /// immediately so peak RAM stays O(cores) instead of O(frames).
    pub fn render_mp4_h264_streaming(
        &self,
        comp_id: u64,
        times: &[f64],
        fps: f64,
        audio: Option<&crate::model::AudioClip>,
        opts: &RenderOptions,
        cancel: Option<&AtomicBool>,
    ) -> Result<(Vec<u8>, u32, u32, f64, f64), String> {
        self.render_mp4_h264_streaming_with_config(
            comp_id,
            times,
            fps,
            audio,
            opts,
            &crate::export::VideoEncodeConfig::default(),
            cancel,
        )
    }

    /// Streaming parallel render-and-encode for H.264 MP4 with explicit rate control (`--crf`, `--bitrate`, `--preset`, `--intra-only`).
    #[allow(clippy::too_many_arguments)]
    pub fn render_mp4_h264_streaming_with_config(
        &self,
        comp_id: u64,
        times: &[f64],
        fps: f64,
        audio: Option<&crate::model::AudioClip>,
        opts: &RenderOptions,
        encode_cfg: &crate::export::VideoEncodeConfig,
        cancel: Option<&AtomicBool>,
    ) -> Result<(Vec<u8>, u32, u32, f64, f64), String> {
        render_video_streaming_project(
            &self.project,
            comp_id,
            times,
            fps,
            audio,
            opts,
            encode_cfg,
            StreamingVideoFormat::H264,
            cancel,
        )
    }

    /// Streaming parallel render-and-encode for any video/animation format with bounded RAM and all-cores GOP parallelism.
    #[allow(clippy::too_many_arguments)]
    pub fn render_video_streaming_with_config(
        &self,
        comp_id: u64,
        times: &[f64],
        fps: f64,
        audio: Option<&crate::model::AudioClip>,
        opts: &RenderOptions,
        encode_cfg: &crate::export::VideoEncodeConfig,
        format: StreamingVideoFormat,
        cancel: Option<&AtomicBool>,
    ) -> Result<(Vec<u8>, u32, u32, f64, f64), String> {
        render_video_streaming_project(
            &self.project,
            comp_id,
            times,
            fps,
            audio,
            opts,
            encode_cfg,
            format,
            cancel,
        )
    }

    /// Undoes the most recent mutating command, returning the undone action label.
    pub fn undo(&mut self) -> Result<String, String> {
        let label = self
            .history
            .undo_label()
            .ok_or_else(|| "Nothing to undo".to_string())?
            .to_string();
        let current = self.project.clone();
        if let Some(prev) = self.history.undo(current) {
            self.project = prev;
            self.dirty = true;
            self.prune_selection();
            Ok(label)
        } else {
            Err("Nothing to undo".to_string())
        }
    }

    /// Redoes the most recently undone command, returning the redone action label.
    pub fn redo(&mut self) -> Result<String, String> {
        let label = self
            .history
            .redo_label()
            .ok_or_else(|| "Nothing to redo".to_string())?
            .to_string();
        let current = self.project.clone();
        if let Some(next) = self.history.redo(current) {
            self.project = next;
            self.dirty = true;
            self.prune_selection();
            Ok(label)
        } else {
            Err("Nothing to redo".to_string())
        }
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Returns a structured JSON overview of the project, active composition, layers, and render queue.
    pub fn summary_json(&self) -> Value {
        let comps: Vec<Value> = self
            .project
            .comps()
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "width": c.width,
                    "height": c.height,
                    "fps": c.frame_rate.as_f64(),
                    "duration": c.duration,
                    "layerCount": c.layers.len(),
                    "active": self.project.active_comp_id == Some(c.id),
                })
            })
            .collect();

        let active_comp = self.active_comp().map(|c| {
            let layers: Vec<Value> = c
                .layers
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    json!({
                        "index": i + 1,
                        "uid": l.uid,
                        "name": l.name,
                        "kind": l.kind.name(),
                        "enabled": l.enabled,
                        "is3d": l.is_3d,
                        "inPoint": l.in_point,
                        "outPoint": l.out_point,
                        "effectCount": l.effects.len(),
                        "maskCount": l.masks.len(),
                        "parentId": l.parent_id,
                    })
                })
                .collect();
            json!({
                "id": c.id,
                "name": c.name,
                "width": c.width,
                "height": c.height,
                "fps": c.frame_rate.as_f64(),
                "duration": c.duration,
                "workAreaStart": c.work_area_start,
                "workAreaDuration": c.work_area_duration,
                "bgColor": c.bg_color,
                "layers": layers,
            })
        });

        json!({
            "project": {
                "name": self.project.name,
                "filePath": self.project.file_path.as_ref().map(|p| p.display().to_string()),
                "schemaVersion": self.project.schema_version,
                "bitsPerChannel": self.project.bits_per_channel,
                "colorSpace": self.project.color_space.name(),
                "itemCount": self.project.items.len(),
                "compCount": comps.len(),
                "renderQueueCount": self.project.render_queue.len(),
                "dirty": self.dirty,
            },
            "comps": comps,
            "activeComp": active_comp,
            "currentTime": self.current_time,
            "selectedLayers": self.selected_layers,
            "canUndo": self.can_undo(),
            "canRedo": self.can_redo(),
            "undoLabel": self.history.undo_label(),
            "redoLabel": self.history.redo_label(),
        })
    }

    /// Returns capabilities metadata (version, effect/command/preset counts, export formats, parity summary).
    pub fn capabilities_json(&self) -> Value {
        let formats: Vec<Value> = OutputFormat::ALL
            .iter()
            .map(|f| {
                json!({
                    "name": f.name(),
                    "extension": f.extension(),
                    "sequence": f.is_sequence(),
                    "audioOnly": f.is_audio_only(),
                    "alpha": f.supports_alpha(),
                })
            })
            .collect();

        json!({
            "app": "RattleFX",
            "version": env!("CARGO_PKG_VERSION"),
            "engine": "rattlefx-engine",
            "commandCount": Self::command_catalog().len(),
            "effectCount": effect_catalog().len(),
            "presetCount": self.active_preset_count,
            "blendModeCount": crate::model::BlendMode::ALL.len(),
            "exportFormats": formats,
            "confined": self.io.is_confined(),
            "features": {
                "hdr32bpc": true,
                "rayTracedSoftShadows": true,
                "jsExpressions": true,
                "extendScript": true,
                "lottieRoundTrip": true,
                "aepImportExport": true,
                "pureRustCodecs": true,
                "mcpStdio": true,
                "tcpControlChannel": true,
            }
        })
    }

    /// Resolves a composition reference (`id` u64, `name` string, or `None` -> active comp).
    pub fn resolve_comp_id(&self, comp_ref: Option<&Value>) -> Result<u64, String> {
        match comp_ref {
            None | Some(Value::Null) => self
                .active_comp()
                .map(|c| c.id)
                .ok_or_else(|| "No active composition".to_string()),
            Some(Value::Number(n)) => {
                let id = n.as_u64().ok_or_else(|| "Invalid composition id".to_string())?;
                if self.project.comp_by_id(id).is_some() {
                    Ok(id)
                } else {
                    Err(format!("Composition {id} not found"))
                }
            }
            Some(Value::String(name)) => {
                if let Ok(id) = name.parse::<u64>()
                    && self.project.comp_by_id(id).is_some()
                {
                    return Ok(id);
                }
                self.project
                    .comp_by_name(name)
                    .map(|c| c.id)
                    .ok_or_else(|| format!("Composition '{name}' not found"))
            }
            _ => Err("Invalid 'comp' reference: expected id or name".to_string()),
        }
    }

    /// Resolves a layer reference (`uid` u64, 1-based index, `name` string, or `None` -> first selected layer).
    pub fn resolve_layer_uid(&self, comp_id: u64, layer_ref: Option<&Value>) -> Result<u64, String> {
        let comp = self
            .project
            .comp_by_id(comp_id)
            .ok_or_else(|| format!("Composition {comp_id} not found"))?;
        match layer_ref {
            None | Some(Value::Null) => {
                for &sel in &self.selected_layers {
                    if comp.layer_by_id(sel).is_some() {
                        return Ok(sel);
                    }
                }
                comp.layers
                    .first()
                    .map(|l| l.uid)
                    .ok_or_else(|| "No layer specified and composition has no layers".to_string())
            }
            Some(Value::Number(n)) => {
                let raw = n.as_u64().ok_or_else(|| "Invalid layer reference".to_string())?;
                if comp.layer_by_id(raw).is_some() {
                    return Ok(raw);
                }
                // Fallback: 1-based layer index
                if raw >= 1 && (raw as usize) <= comp.layers.len() {
                    return Ok(comp.layers[raw as usize - 1].uid);
                }
                Err(format!("Layer {raw} not found in composition '{}'", comp.name))
            }
            Some(Value::String(name)) => {
                if let Some(l) = comp.layer_by_name(name) {
                    return Ok(l.uid);
                }
                if let Some(l) = comp.layers.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
                    return Ok(l.uid);
                }
                if let Ok(raw) = name.parse::<u64>() {
                    if comp.layer_by_id(raw).is_some() {
                        return Ok(raw);
                    }
                    if raw >= 1 && (raw as usize) <= comp.layers.len() {
                        return Ok(comp.layers[raw as usize - 1].uid);
                    }
                }
                Err(format!("Layer '{name}' not found in composition '{}'", comp.name))
            }
            _ => Err("Invalid 'layer' reference: expected uid, index, or name".to_string()),
        }
    }

    /// Removes stale layer UIDs from `selected_layers` after deletions or undo/redo.
    pub(crate) fn prune_selection(&mut self) {
        if let Some(comp) = self.project.active_comp() {
            let valid: Vec<u64> = self
                .selected_layers
                .iter()
                .copied()
                .filter(|uid| comp.layer_by_id(*uid).is_some())
                .collect();
            self.selected_layers = valid;
        } else {
            self.selected_layers.clear();
        }
    }

    /// Resets the cooperative render cancellation flag.
    pub fn reset_render_cancel(&self) {
        self.render_cancel.store(false, Ordering::Relaxed);
    }

    /// Requests cancellation of any active render queue run.
    pub fn request_render_cancel(&self) {
        self.render_cancel.store(true, Ordering::Relaxed);
    }

    /// Returns a read-only view of the session's UI/viewport metadata.
    pub fn ui_state(&self) -> &SessionUiState {
        &self.ui_state
    }
}

/// Bilinearly scales an [`ImageF32`] so its longest side is at most `max_side` (if `max_side > 0`).
pub fn scale_image_max_side(img: &ImageF32, max_side: u32) -> ImageF32 {
    if max_side == 0 || img.is_empty() {
        return img.clone();
    }
    let longest = img.width.max(img.height);
    if longest <= max_side {
        return img.clone();
    }
    let scale = max_side as f32 / longest as f32;
    let out_w = ((img.width as f32) * scale).round().max(1.0) as u32;
    let out_h = ((img.height as f32) * scale).round().max(1.0) as u32;
    let mut out = ImageF32::new(out_w, out_h);
    let sx = img.width as f32 / out_w as f32;
    let sy = img.height as f32 / out_h as f32;
    for y in 0..out_h {
        let src_y = (y as f32 + 0.5) * sy - 0.5;
        for x in 0..out_w {
            let src_x = (x as f32 + 0.5) * sx - 0.5;
            out.set_pixel(x, y, img.sample_bilinear_clamped(src_x, src_y));
        }
    }
    out
}

/// Composes a multi-frame contact-sheet [`ImageF32`] from `frames`, returning `(sheet, columns, rows, cell_w, cell_h)`.
pub fn build_contact_sheet(
    frames: &[ImageF32],
    columns: Option<u32>,
    labels: Option<&[String]>,
    max_side: u32,
) -> Result<(ImageF32, u32, u32, u32, u32), String> {
    if frames.is_empty() {
        return Err("Contact sheet requires at least one frame".to_string());
    }
    let n = frames.len() as u32;
    let cols = columns.unwrap_or_else(|| (n as f64).sqrt().ceil() as u32).clamp(1, n);
    let rows = n.div_ceil(cols);

    let first_w = frames[0].width.max(1);
    let first_h = frames[0].height.max(1);

    let (cell_w, cell_h) = if max_side > 0 {
        let raw_w = first_w * cols;
        let raw_h = first_h * rows;
        let longest = raw_w.max(raw_h);
        if longest > max_side {
            let s = max_side as f32 / longest as f32;
            (
                ((first_w as f32) * s).round().max(16.0) as u32,
                ((first_h as f32) * s).round().max(16.0) as u32,
            )
        } else {
            (first_w, first_h)
        }
    } else {
        (first_w, first_h)
    };

    let sheet_w = cell_w * cols;
    let sheet_h = cell_h * rows;
    let mut sheet = ImageF32::filled(sheet_w, sheet_h, [0.06, 0.06, 0.08, 1.0]);

    for (idx, frame) in frames.iter().enumerate() {
        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        let ox = col * cell_w;
        let oy = row * cell_h;

        let sx = frame.width as f32 / cell_w as f32;
        let sy = frame.height as f32 / cell_h as f32;
        for y in 0..cell_h {
            let src_y = (y as f32 + 0.5) * sy - 0.5;
            for x in 0..cell_w {
                let src_x = (x as f32 + 0.5) * sx - 0.5;
                let px = frame.sample_bilinear_clamped(src_x, src_y);
                sheet.set_pixel(ox + x, oy + y, px);
            }
        }

        // Draw subtle 1px border & optional corner badge strip when labels are requested
        for x in 0..cell_w {
            sheet.set_pixel(ox + x, oy, [0.22, 0.24, 0.30, 1.0]);
        }
        for y in 0..cell_h {
            sheet.set_pixel(ox, oy + y, [0.22, 0.24, 0.30, 1.0]);
        }
        if let Some(lbls) = labels
            && let Some(lbl) = lbls.get(idx)
            && !lbl.is_empty()
        {
            draw_tiny_label(&mut sheet, ox + 4, oy + 4, lbl);
        }
    }

    Ok((sheet, cols, rows, cell_w, cell_h))
}

/// Minimal 3x5 bitmap label renderer for contact-sheet timestamps (ASCII digits, `.`, `s`, `:`, `-`).
fn draw_tiny_label(img: &mut ImageF32, x0: u32, y0: u32, text: &str) {
    let char_w = 4u32;
    let pad = 2u32;
    let bg_w = (text.len() as u32 * char_w + pad * 2).min(img.width.saturating_sub(x0));
    let bg_h = (7 + pad * 2).min(img.height.saturating_sub(y0));
    for dy in 0..bg_h {
        for dx in 0..bg_w {
            let cur = img.get_pixel((x0 + dx) as i32, (y0 + dy) as i32);
            img.set_pixel(
                x0 + dx,
                y0 + dy,
                [cur[0] * 0.25, cur[1] * 0.25, cur[2] * 0.25, 1.0],
            );
        }
    }
    for (ci, ch) in text.chars().enumerate() {
        let bits: [u8; 5] = match ch {
            '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
            '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
            '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
            '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
            '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
            '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
            '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
            '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
            '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
            '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
            '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
            ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
            '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
            's' | 'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
            'f' | 'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
            _ => [0b000, 0b000, 0b000, 0b000, 0b000],
        };
        let cx = x0 + pad + (ci as u32) * char_w;
        for (ry, row_bits) in bits.iter().enumerate() {
            for rx in 0..3u32 {
                if (row_bits >> (2 - rx)) & 1 == 1 {
                    img.set_pixel(cx + rx, y0 + pad + ry as u32, [0.98, 0.98, 0.98, 1.0]);
                }
            }
        }
    }
}


/// Video and animation formats supported by the streaming all-cores render-and-encode pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamingVideoFormat {
    H264,
    Hevc,
    Av1,
    WebmVp9,
    ProRes,
    ProRes4444,
    Gif,
}

/// Renders and encodes `comp_id` directly from `&Project` (zero `Project::clone`) using decoupled
/// all-cores frame rendering and parallel GOP encoding with bounded peak memory.
#[allow(clippy::too_many_arguments)]
pub fn render_video_streaming_project(
    project: &Project,
    comp_id: u64,
    times: &[f64],
    fps: f64,
    audio: Option<&crate::model::AudioClip>,
    opts: &RenderOptions,
    encode_cfg: &crate::export::VideoEncodeConfig,
    format: StreamingVideoFormat,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<u8>, u32, u32, f64, f64), String> {
    use rayon::prelude::*;
    use std::time::Instant;
    use crate::export::h264_cavlc::H264Encoder;
    use crate::export::mux_mp4_h264_samples;

    let comp = project.comp_by_id(comp_id).ok_or_else(|| format!("Composition {comp_id} not found"))?;
    if times.is_empty() {
        return Err("No frames to encode".to_string());
    }
    let scale = opts.resolution_scale.clamp(0.05, 4.0);
    let out_w = ((comp.width as f32) * scale).round().max(1.0) as u32;
    let out_h = ((comp.height as f32) * scale).round().max(1.0) as u32;
    let qp: u8 = 22;

    let effect_runner = |effect_id: &str,
                         params: &HashMap<String, PropValue>,
                         input: &ImageF32,
                         ctx: &EffectContext<'_>|
     -> ImageF32 { apply_effect(effect_id, params, input, ctx) };
    let expr_eval = |project: &Project,
                     comp: &Comp,
                     layer: &Layer,
                     prop: &Property,
                     t: f64|
     -> Option<PropValue> {
        let code = prop.expression.as_deref()?;
        evaluate_expression(code, project, comp, layer, prop, t).ok()
    };

    let wall_start = Instant::now();
    let cache_start = Instant::now();
    let plan = if times.len() > 1 {
        Some(build_batch_render_plan(project, comp_id, times, opts, &effect_runner, Some(&expr_eval), false))
    } else {
        None
    };
    let cache_us = cache_start.elapsed().as_micros() as u64;

    if format == StreamingVideoFormat::Gif {
        use crate::export::gif::{GifOptions, GifPalette, encode_gif_indexed};
        let n = times.len();
        let sample_step = (n / 12).max(1);
        let sample_indices: Vec<usize> = (0..n).step_by(sample_step).collect();
        let r0 = Instant::now();
        let sample_frames: Result<Vec<(usize, Vec<u8>)>, String> = sample_indices
            .par_iter()
            .map_init(
                || Some(ImageF32::new(out_w, out_h)),
                |scratch, &idx| {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err("cancelled".to_string());
                    }
                    let frame = render_comp_frame_with_plan(
                        project,
                        comp_id,
                        times[idx],
                        opts,
                        &effect_runner,
                        Some(&expr_eval),
                        plan.as_ref(),
                        false,
                        scratch.take(),
                    );
                    let rgba = frame.color.to_rgba8();
                    *scratch = Some(frame.color);
                    Ok((idx, rgba))
                },
            )
            .collect();
        let sample_frames = sample_frames?;
        let mut render_ms = (cache_us as f64 / 1000.0) + r0.elapsed().as_secs_f64() * 1000.0;

        let p0 = Instant::now();
        let refs: Vec<&[u8]> = sample_frames.iter().map(|(_, v)| v.as_slice()).collect();
        let palette = GifPalette::from_rgba_samples(&refs);
        let sample_map: HashMap<usize, Vec<u8>> = sample_frames.into_iter().collect();
        let mut encode_ms = p0.elapsed().as_secs_f64() * 1000.0;

        // Quantize pre-rendered sample frames directly, render & quantize remaining frames in parallel.
        let r1 = Instant::now();
        let indexed: Result<Vec<Vec<u8>>, String> = (0..n)
            .into_par_iter()
            .map_init(
                || Some(ImageF32::new(out_w, out_h)),
                |scratch, idx| {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err("cancelled".to_string());
                    }
                    if let Some(rgba) = sample_map.get(&idx) {
                        let tmp = ImageF32::from_rgba8(out_w, out_h, rgba);
                        return Ok(palette.quantize_f32(&tmp));
                    }
                    let frame = render_comp_frame_with_plan(
                        project,
                        comp_id,
                        times[idx],
                        opts,
                        &effect_runner,
                        Some(&expr_eval),
                        plan.as_ref(),
                        false,
                        scratch.take(),
                    );
                    let q = palette.quantize_f32(&frame.color);
                    *scratch = Some(frame.color);
                    Ok(q)
                },
            )
            .collect();
        let indexed = indexed?;
        drop(sample_map);
        render_ms += r1.elapsed().as_secs_f64() * 1000.0;

        let e0 = Instant::now();
        let bytes = encode_gif_indexed(out_w, out_h, &palette, &indexed, &GifOptions { fps, ..GifOptions::default() })?;
        encode_ms += e0.elapsed().as_secs_f64() * 1000.0;
        return Ok((bytes, out_w, out_h, render_ms, encode_ms));
    }

    #[cfg(feature = "craft-codecs")]
    {
        use crate::export::craft_codecs::{
            CraftH264Stream, EncodedAv1Gop, EncodedGop, EncodedHevcGop, Yuv420Planes, encode_av1_gop,
            encode_h264_gop, encode_hevc_gop, encode_prores_frame_craft, encode_vp9_gop,
            mux_av1_gops, mux_h264_gops, mux_hevc_gops, mux_prores_packets_craft,
        };
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let two_sec = (fps * 2.0).round().clamp(24.0, 60.0) as usize;
        let yuv_bytes = ((out_w as usize) * (out_h as usize) * 3 / 2).max(1);
        let max_wave_frames = (256 * 1024 * 1024 / yuv_bytes).clamp(cores.clamp(16, 144), 144);

        let render_wave_yuvs = |wave_times: &[f64]| -> Result<Vec<Yuv420Planes>, String> {
            // Deduplicate identical hold frames (100% bit-exact) inside the wave.
            let mut unique_indices: Vec<usize> = Vec::with_capacity(wave_times.len());
            let mut map_to_unique: Vec<usize> = Vec::with_capacity(wave_times.len());
            if let Some(ref p) = plan {
                let mut seen: HashMap<(u64, u64), usize> = HashMap::with_capacity(wave_times.len());
                for (i, &t) in wave_times.iter().enumerate() {
                    if let Some(fp) = frame_state_fingerprint(project, comp_id, t, opts, p) {
                        if let Some(&uidx) = seen.get(&fp) {
                            map_to_unique.push(uidx);
                        } else {
                            let uidx = unique_indices.len();
                            seen.insert(fp, uidx);
                            unique_indices.push(i);
                            map_to_unique.push(uidx);
                        }
                    } else {
                        let uidx = unique_indices.len();
                        unique_indices.push(i);
                        map_to_unique.push(uidx);
                    }
                }
            } else {
                for i in 0..wave_times.len() {
                    unique_indices.push(i);
                    map_to_unique.push(i);
                }
            }

            let unique_yuvs: Result<Vec<Yuv420Planes>, String> = unique_indices
                .par_iter()
                .map_init(
                    || Some(ImageF32::new(out_w, out_h)),
                    |scratch, &orig_i| {
                        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                            return Err("cancelled".to_string());
                        }
                        let (yuv, buf) = render_comp_frame_to_yuv_with_plan(
                            project,
                            comp_id,
                            wave_times[orig_i],
                            opts,
                            &effect_runner,
                            Some(&expr_eval),
                            plan.as_ref(),
                            scratch.take(),
                        );
                        *scratch = Some(buf);
                        Ok(yuv)
                    },
                )
                .collect();
            let unique_yuvs = unique_yuvs?;
            if unique_yuvs.len() == wave_times.len() {
                return Ok(unique_yuvs);
            }
            Ok(map_to_unique.into_iter().map(|u| unique_yuvs[u].clone()).collect())
        };

        match format {
            StreamingVideoFormat::ProRes | StreamingVideoFormat::ProRes4444 => {
                let with_alpha = format == StreamingVideoFormat::ProRes4444;
                let render_cpu_us = AtomicU64::new(0);
                let encode_cpu_us = AtomicU64::new(0);
                let par_start = Instant::now();
                let packets: Result<Vec<Vec<u8>>, String> = times
                    .par_iter()
                    .map_init(
                        || Some(ImageF32::new(out_w, out_h)),
                        |scratch, &t| {
                            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                                return Err("cancelled".to_string());
                            }
                            let r0 = Instant::now();
                            let frame = render_comp_frame_with_plan(
                                project,
                                comp_id,
                                t,
                                opts,
                                &effect_runner,
                                Some(&expr_eval),
                                plan.as_ref(),
                                false,
                                scratch.take(),
                            );
                            render_cpu_us.fetch_add(r0.elapsed().as_micros() as u64, Ordering::Relaxed);
                            let e0 = Instant::now();
                            let pkt = encode_prores_frame_craft(&frame.color, out_w, out_h, with_alpha)?;
                            encode_cpu_us.fetch_add(e0.elapsed().as_micros() as u64, Ordering::Relaxed);
                            *scratch = Some(frame.color);
                            Ok(pkt)
                        },
                    )
                    .collect();
                let packets = packets?;
                let par_wall_ms = par_start.elapsed().as_secs_f64() * 1000.0;
                let mux0 = Instant::now();
                let bytes = mux_prores_packets_craft(out_w, out_h, fps, with_alpha, &packets, audio)?;
                let mux_ms = mux0.elapsed().as_secs_f64() * 1000.0;
                let r_cpu = render_cpu_us.load(Ordering::Relaxed) as f64;
                let e_cpu = encode_cpu_us.load(Ordering::Relaxed) as f64;
                let sum = (r_cpu + e_cpu).max(1.0);
                let render_ms = cache_us as f64 / 1000.0 + par_wall_ms * (r_cpu / sum);
                let encode_ms = mux_ms + par_wall_ms * (e_cpu / sum);
                return Ok((bytes, out_w, out_h, render_ms, encode_ms));
            }
            StreamingVideoFormat::Hevc | StreamingVideoFormat::Av1 | StreamingVideoFormat::WebmVp9 => {
                let gop_len = encode_cfg
                    .keyint
                    .map(|k| (k as usize).max(8))
                    .unwrap_or_else(|| times.len().div_ceil(cores).clamp(8, two_sec));
                let gop_slices: Vec<&[f64]> = times.chunks(gop_len).collect();
                let gops_per_wave = (max_wave_frames / gop_len.max(1)).max(1).min(cores.max(1));
                let mut render_total_ms = cache_us as f64 / 1000.0;
                let mut encode_total_ms = 0.0_f64;

                let mut hevc_gops: Vec<EncodedHevcGop> = Vec::new();
                let mut av1_gops: Vec<EncodedAv1Gop> = Vec::new();
                let mut vp9_packets: Vec<(Vec<u8>, bool)> = Vec::new();

                for wave in gop_slices.chunks(gops_per_wave) {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err("cancelled".to_string());
                    }
                    let wave_times: Vec<f64> = wave.iter().flat_map(|s| s.iter().copied()).collect();
                    let r0 = Instant::now();
                    let wave_yuvs = render_wave_yuvs(&wave_times)?;
                    render_total_ms += r0.elapsed().as_secs_f64() * 1000.0;

                    let mut slices: Vec<&[Yuv420Planes]> = Vec::with_capacity(wave.len());
                    let mut off = 0usize;
                    for s in wave {
                        slices.push(&wave_yuvs[off..off + s.len()]);
                        off += s.len();
                    }

                    let e0 = Instant::now();
                    match format {
                        StreamingVideoFormat::Hevc => {
                            let res: Result<Vec<EncodedHevcGop>, String> = slices
                                .par_iter()
                                .map(|s| encode_hevc_gop(out_w, out_h, fps, encode_cfg, s))
                                .collect();
                            hevc_gops.extend(res?);
                        }
                        StreamingVideoFormat::Av1 => {
                            let res: Result<Vec<EncodedAv1Gop>, String> = slices
                                .par_iter()
                                .map(|s| encode_av1_gop(out_w, out_h, fps, encode_cfg, s))
                                .collect();
                            av1_gops.extend(res?);
                        }
                        StreamingVideoFormat::WebmVp9 => {
                            let res: Result<Vec<Vec<(Vec<u8>, bool)>>, String> = slices
                                .par_iter()
                                .map(|s| encode_vp9_gop(out_w, out_h, fps, encode_cfg, s))
                                .collect();
                            for g in res? {
                                vp9_packets.extend(g);
                            }
                        }
                        _ => unreachable!(),
                    }
                    encode_total_ms += e0.elapsed().as_secs_f64() * 1000.0;
                }

                let m0 = Instant::now();
                let bytes = match format {
                    StreamingVideoFormat::Hevc => mux_hevc_gops(out_w, out_h, fps, &hevc_gops, audio)?,
                    StreamingVideoFormat::Av1 => mux_av1_gops(out_w, out_h, fps, &av1_gops, audio)?,
                    StreamingVideoFormat::WebmVp9 => crate::export::mux_webm_packets(
                        (out_w & !1).max(2),
                        (out_h & !1).max(2),
                        fps,
                        crate::export::WebmVideoCodec::Vp9,
                        &vp9_packets,
                        audio,
                    )?,
                    _ => unreachable!(),
                };
                encode_total_ms += m0.elapsed().as_secs_f64() * 1000.0;
                return Ok((bytes, out_w, out_h, render_total_ms, encode_total_ms));
            }
            StreamingVideoFormat::H264 if !encode_cfg.intra_only => {
                if encode_cfg.bframes == 0 && times.len() >= 16 {
                    let min_gop = if encode_cfg.bitrate_kbps.is_some() { 32 } else { 14 }.min(two_sec);
                    let gop_len = encode_cfg
                        .keyint
                        .map(|k| (k as usize).max(12))
                        .unwrap_or_else(|| times.len().div_ceil(cores).clamp(min_gop, two_sec));
                    let gop_slices: Vec<&[f64]> = times.chunks(gop_len).collect();
                    let gops_per_wave = (max_wave_frames / gop_len.max(1)).max(1).min(cores.max(1));
                    let mut all_gops: Vec<EncodedGop> = Vec::with_capacity(gop_slices.len());
                    let mut render_total_ms = cache_us as f64 / 1000.0;
                    let mut encode_total_ms = 0.0_f64;

                    for wave in gop_slices.chunks(gops_per_wave) {
                        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                            return Err("cancelled".to_string());
                        }
                        let wave_times: Vec<f64> = wave.iter().flat_map(|s| s.iter().copied()).collect();
                        let r0 = Instant::now();
                        let wave_yuvs = render_wave_yuvs(&wave_times)?;
                        render_total_ms += r0.elapsed().as_secs_f64() * 1000.0;

                        let mut slices: Vec<&[Yuv420Planes]> = Vec::with_capacity(wave.len());
                        let mut off = 0usize;
                        for s in wave {
                            slices.push(&wave_yuvs[off..off + s.len()]);
                            off += s.len();
                        }
                        let enc_threads = (cores / slices.len().max(1)).max(1);
                        let e0 = Instant::now();
                        let wave_res: Result<Vec<EncodedGop>, String> = slices
                            .par_iter()
                            .map(|s| encode_h264_gop(out_w, out_h, fps, encode_cfg, enc_threads, s))
                            .collect();
                        all_gops.extend(wave_res?);
                        encode_total_ms += e0.elapsed().as_secs_f64() * 1000.0;
                    }

                    let mux0 = Instant::now();
                    let bytes = mux_h264_gops(out_w, out_h, fps, &all_gops, audio)?;
                    encode_total_ms += mux0.elapsed().as_secs_f64() * 1000.0;
                    return Ok((bytes, out_w, out_h, render_total_ms, encode_total_ms));
                }

                let mut single_cfg = *encode_cfg;
                if single_cfg.bframes == 0 {
                    single_cfg.bframes = 2;
                }
                let mut stream = CraftH264Stream::new(out_w, out_h, fps, &single_cfg)?;
                let batch_len: usize = 32;
                let mut render_total_ms = cache_us as f64 / 1000.0;
                let mut encode_total_ms = 0.0_f64;
                let mut frame_idx: u64 = 0;

                for chunk in times.chunks(batch_len) {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err("cancelled".to_string());
                    }
                    let r0 = Instant::now();
                    let yuv_batch = render_wave_yuvs(chunk)?;
                    render_total_ms += r0.elapsed().as_secs_f64() * 1000.0;

                    let e0 = Instant::now();
                    for planes in &yuv_batch {
                        stream.encode_yuv420(planes, frame_idx)?;
                        frame_idx += 1;
                    }
                    encode_total_ms += e0.elapsed().as_secs_f64() * 1000.0;
                }
                let e_fin = Instant::now();
                let bytes = stream.finish(audio)?;
                encode_total_ms += e_fin.elapsed().as_secs_f64() * 1000.0;
                return Ok((bytes, out_w, out_h, render_total_ms, encode_total_ms));
            }
            StreamingVideoFormat::H264 | StreamingVideoFormat::Gif => {}
        }
    }

    #[cfg(not(feature = "craft-codecs"))]
    if format != StreamingVideoFormat::H264 {
        let r0 = Instant::now();
        let frames: Result<Vec<ImageF32>, String> = times
            .par_iter()
            .map(|&t| {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err("cancelled".to_string());
                }
                Ok(render_comp_frame_with_plan(
                    project,
                    comp_id,
                    t,
                    opts,
                    &effect_runner,
                    Some(&expr_eval),
                    plan.as_ref(),
                    false,
                    None,
                )
                .color)
            })
            .collect();
        let frames = frames?;
        let render_ms = cache_us as f64 / 1000.0 + r0.elapsed().as_secs_f64() * 1000.0;
        let e0 = Instant::now();
        let bytes = match format {
            StreamingVideoFormat::Hevc => crate::export::encode_mp4_hevc(&frames, audio, fps)?,
            StreamingVideoFormat::Av1 => crate::export::encode_mp4_av1(&frames, audio, fps)?,
            StreamingVideoFormat::WebmVp9 => crate::export::encode_webm(&frames, audio, fps, crate::export::WebmVideoCodec::Vp9)?,
            StreamingVideoFormat::ProRes => crate::export::encode_mov_prores(&frames, audio, fps, false)?,
            StreamingVideoFormat::ProRes4444 => crate::export::encode_mov_prores(&frames, audio, fps, true)?,
            StreamingVideoFormat::H264 | StreamingVideoFormat::Gif => unreachable!(),
        };
        let encode_ms = e0.elapsed().as_secs_f64() * 1000.0;
        return Ok((bytes, out_w, out_h, render_ms, encode_ms));
    }

    let _ = encode_cfg;
    let proto = H264Encoder::new(out_w, out_h, fps, qp);
    let sps = proto.sps().to_vec();
    let pps = proto.pps().to_vec();

    let render_cpu_us = AtomicU64::new(0);
    let encode_cpu_us = AtomicU64::new(0);

    // Deduplicate identical hold frames (by (state_fingerprint, odd_idr_parity)) and reuse
    // base_yuv dirty-rect rendering so intra-only skips both re-rendering and re-encoding holds.
    let mut unique_jobs: Vec<(usize, bool)> = Vec::with_capacity(times.len());
    let mut map_to_job: Vec<usize> = Vec::with_capacity(times.len());
    if let Some(ref p) = plan {
        let mut seen: HashMap<(u64, u64, bool), usize> = HashMap::with_capacity(times.len());
        for (idx, &t) in times.iter().enumerate() {
            let odd = (idx & 1) != 0;
            if let Some((h1, h2)) = frame_state_fingerprint(project, comp_id, t, opts, p) {
                if let Some(&jid) = seen.get(&(h1, h2, odd)) {
                    map_to_job.push(jid);
                } else {
                    let jid = unique_jobs.len();
                    seen.insert((h1, h2, odd), jid);
                    unique_jobs.push((idx, odd));
                    map_to_job.push(jid);
                }
            } else {
                let jid = unique_jobs.len();
                unique_jobs.push((idx, odd));
                map_to_job.push(jid);
            }
        }
    } else {
        for idx in 0..times.len() {
            unique_jobs.push((idx, (idx & 1) != 0));
            map_to_job.push(idx);
        }
    }

    let unique_nals: Result<Vec<Vec<u8>>, String> = unique_jobs
        .par_iter()
        .map_init(
            || (H264Encoder::new(out_w, out_h, fps, qp), Some(ImageF32::new(out_w, out_h))),
            |(enc, scratch), &(idx, odd)| {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err("cancelled".to_string());
                }
                let t0 = Instant::now();
                let (yuv, buf) = render_comp_frame_to_yuv_with_plan(
                    project,
                    comp_id,
                    times[idx],
                    opts,
                    &effect_runner,
                    Some(&expr_eval),
                    plan.as_ref(),
                    scratch.take(),
                );
                render_cpu_us.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);

                let t1 = Instant::now();
                let nal = enc.encode_yuv420(&yuv, odd);
                encode_cpu_us.fetch_add(t1.elapsed().as_micros() as u64, Ordering::Relaxed);
                *scratch = Some(buf);
                Ok(nal)
            },
        )
        .collect();
    let unique_nals = unique_nals?;
    let samples: Vec<Vec<u8>> = if unique_nals.len() == times.len() {
        unique_nals
    } else {
        map_to_job.into_iter().map(|j| unique_nals[j].clone()).collect()
    };

    let mux_start = Instant::now();
    let bytes = mux_mp4_h264_samples(out_w, out_h, fps, &sps, &pps, &samples, audio)?;
    let mux_us = mux_start.elapsed().as_micros() as u64;

    let total_wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
    let r_tot = render_cpu_us.load(Ordering::Relaxed) as f64;
    let e_tot = encode_cpu_us.load(Ordering::Relaxed) as f64;
    let par_wall_ms = (total_wall_ms - (cache_us + mux_us) as f64 / 1000.0).max(0.0);
    let sum = (r_tot + e_tot).max(1.0);
    let render_ms = cache_us as f64 / 1000.0 + par_wall_ms * (r_tot / sum);
    let encode_ms = mux_us as f64 / 1000.0 + par_wall_ms * (e_tot / sum);
    Ok((bytes, out_w, out_h, render_ms, encode_ms))
}
