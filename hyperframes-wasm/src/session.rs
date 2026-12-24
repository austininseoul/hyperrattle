//! Undoable editing session shared by the wasm bindings and native tests.
//!
//! The HTML string is the only source of truth: every edit produces new HTML, which is parsed and
//! compiled once before it replaces the current state, so a failed edit changes nothing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use rattlefx_engine::compositor::{RenderBackend, RenderOptions, RenderQuality};
use rattlefx_engine::effects::find_effect;
use rattlefx_engine::effects::presets::builtin_presets;
use rattlefx_engine::effects::types::EffectSpec;
use rattlefx_engine::export::decode_image_bytes;
use rattlefx_engine::model::{ImageF32, Project, ProjectItem, PropValue};
use rattlefx_engine::session::StudioSession;
use serde_json::{Value, json};

use crate::bridge::sync::diff_to_patches;
use crate::bridge::value::prop_to_json;
use crate::bridge::{
    Assets, BridgeError, Compiled, CompositionDocument, HfEffectSpec, HfElement, HfElementKind, HfKeyframeSpec,
    HtmlPatchOp, apply_patch_to_html, compile_document, lint_html, parse_html,
};
use crate::export::{ExportSpec, Exporter, lottie};
use crate::geometry::LayerGeometry;
use crate::outline::outline_text;
use crate::temporal;

const HISTORY_LIMIT: usize = 200;

/// One committed revision of the document.
struct State {
    html: Rc<str>,
    doc: CompositionDocument,
    compiled: Compiled,
}

impl State {
    fn build(html: Rc<str>, assets: &Assets) -> Result<Self, BridgeError> {
        let doc = parse_html(&html)?;
        let compiled = compile_document(&doc, assets)?;
        Ok(Self { html, doc, compiled })
    }
}

/// Render-ready copies of the live project, built on first use after each revision.
#[derive(Default)]
struct RenderCache {
    normal: Option<Rc<StudioSession>>,
    bypassed: Option<Rc<StudioSession>>,
}

enum ExportJob {
    Frames { exporter: Exporter, scene: Rc<StudioSession>, comp_id: u64, scale: f32 },
    /// Formats written from the project or HTML in one step.
    Bytes { bytes: Vec<u8>, done: bool },
}

/// Straight-alpha sRGB RGBA8.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct Session {
    state: State,
    assets: Assets,
    revision: u32,
    undo: VecDeque<Rc<str>>,
    redo: Vec<Rc<str>>,
    /// Key of the last edit; `None` once an undo, redo or load ended the gesture.
    coalesce: Option<String>,
    cache: RenderCache,
    /// Runs engine commands. Lives as long as the session so clipboard, selection and
    /// preferences carry over between commands; its project is only populated during `exec`.
    studio: StudioSession,
    export: Option<ExportJob>,
    export_warnings: Vec<String>,
}

impl Session {
    pub fn new(html: &str) -> Result<Self, BridgeError> {
        let assets = Assets::new();
        let state = State::build(html.into(), &assets)?;
        Ok(Self {
            state,
            assets,
            revision: 1,
            undo: VecDeque::new(),
            redo: Vec::new(),
            coalesce: None,
            cache: RenderCache::default(),
            studio: StudioSession::new(),
            export: None,
            export_warnings: Vec::new(),
        })
    }

    // ---- State -----------------------------------------------------------------------------

    pub fn html(&self) -> &str {
        &self.state.html
    }

    pub fn document(&self) -> &CompositionDocument {
        &self.state.doc
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// `HfDocument` in types.ts: the document without its HTML, which travels separately.
    pub fn document_json(&self) -> Result<Value, BridgeError> {
        let mut doc = serde_json::to_value(&self.state.doc).map_err(json_error)?;
        if let Some(map) = doc.as_object_mut() {
            map.remove("raw_html");
        }
        Ok(doc)
    }

    pub fn lint_json(&self) -> Result<Value, BridgeError> {
        serde_json::to_value(lint_html(&self.state.html)).map_err(json_error)
    }

    /// `EditResult` in types.ts.
    pub fn edit_result(&self) -> Result<Value, BridgeError> {
        Ok(json!({
            "html": &*self.state.html,
            "document": self.document_json()?,
            "revision": self.revision,
            "can_undo": self.can_undo(),
            "can_redo": self.can_redo(),
        }))
    }

    // ---- Edits -----------------------------------------------------------------------------

    /// Replaces the document and forgets the history. Registered assets stay available.
    pub fn load(&mut self, html: &str) -> Result<(), BridgeError> {
        let next = State::build(html.into(), &self.assets)?;
        self.replace_state(next);
        self.undo.clear();
        self.redo.clear();
        self.coalesce = None;
        self.studio.selected_layers.clear();
        Ok(())
    }

    /// Undoable whole-document edit.
    pub fn set_html(&mut self, html: &str, coalesce_key: &str) -> Result<(), BridgeError> {
        if *html == *self.state.html {
            return Ok(());
        }
        let next = State::build(html.into(), &self.assets)?;
        let merge = !coalesce_key.is_empty() && self.coalesce.as_deref() == Some(coalesce_key) && self.can_undo();
        let previous = self.replace_state(next);
        if !merge {
            if self.undo.len() == HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo.push_back(previous.html);
        }
        self.redo.clear();
        self.coalesce = Some(coalesce_key.to_owned());
        Ok(())
    }

    /// Applies all ops as one undo step, or none of them.
    pub fn apply_patches(&mut self, ops: &[HtmlPatchOp], coalesce_key: &str) -> Result<(), BridgeError> {
        let Some((first, rest)) = ops.split_first() else {
            return Ok(());
        };
        let mut html = apply_patch_to_html(&self.state.html, first)?;
        for op in rest {
            html = apply_patch_to_html(&html, op)?;
        }
        self.set_html(&html, coalesce_key)
    }

    /// Accepts one `PatchOp` or an array of them.
    pub fn apply_patches_json(&mut self, ops: &str, coalesce_key: &str) -> Result<(), BridgeError> {
        let value: Value = serde_json::from_str(ops).map_err(json_error)?;
        let ops = if value.is_array() {
            serde_json::from_value::<Vec<HtmlPatchOp>>(value)
        } else {
            serde_json::from_value::<HtmlPatchOp>(value).map(|op| vec![op])
        }
        .map_err(|e| BridgeError::new("invalid-patch", e.to_string()))?;
        self.apply_patches(&ops, coalesce_key)
    }

    pub fn apply_preset(&mut self, element_id: &str, preset_id: &str) -> Result<(), BridgeError> {
        let element = self
            .state
            .doc
            .elements
            .iter()
            .find(|e| e.id == element_id)
            .ok_or_else(|| BridgeError::new("unknown-element", format!("No element with id \"{element_id}\"")))?;
        let ops = preset_ops(element, preset_id)?;
        self.apply_patches(&ops, "")
    }

    pub fn undo(&mut self) -> Result<bool, BridgeError> {
        let Some(html) = self.undo.back().cloned() else {
            return Ok(false);
        };
        let next = State::build(html, &self.assets)?;
        self.undo.pop_back();
        let current = self.replace_state(next);
        self.redo.push(current.html);
        self.coalesce = None;
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool, BridgeError> {
        let Some(html) = self.redo.last().cloned() else {
            return Ok(false);
        };
        let next = State::build(html, &self.assets)?;
        self.redo.pop();
        let current = self.replace_state(next);
        self.undo.push_back(current.html);
        self.coalesce = None;
        Ok(true)
    }

    /// Installs a new revision, carrying the command selection over by element id because layer
    /// uids are reassigned by every compile.
    fn replace_state(&mut self, next: State) -> State {
        let old_layers = &self.state.compiled.layers;
        self.studio.selected_layers = self
            .studio
            .selected_layers
            .iter()
            .filter_map(|uid| {
                let (id, _) = old_layers.iter().find(|(_, u)| u == uid)?;
                layer_uid(&next.compiled, id)
            })
            .collect();
        self.revision = self.revision.wrapping_add(1);
        self.cache = RenderCache::default();
        std::mem::replace(&mut self.state, next)
    }

    // ---- Engine commands -------------------------------------------------------------------

    /// Runs an engine command on a copy of the live project and writes its changes back to the
    /// HTML as one undo step. Returns the command's result and the changes HTML cannot express.
    pub fn exec(&mut self, id: &str, params: Value) -> Result<(Value, Vec<String>), BridgeError> {
        match id {
            "edit.undo" => return Ok((json!({ "undone": self.undo()? }), Vec::new())),
            "edit.redo" => return Ok((json!({ "redone": self.redo()? }), Vec::new())),
            _ => {}
        }
        if let Some(reason) = unavailable_command(id, &params) {
            return Err(BridgeError::new("unavailable-command", format!("{id}: {reason}")));
        }
        let mut params = params;
        self.resolve_layer_params(&mut params);

        self.studio.project = self.state.compiled.project.clone();
        self.studio.project.active_comp_id = Some(self.state.compiled.comp_id);
        // Commands such as edit.delete act on the selection, never on a `layer` parameter.
        if let Some(uid) = params.get("layer").and_then(Value::as_u64) {
            self.studio.selected_layers = vec![uid];
        }
        let outcome = self.studio.dispatch(id, params);
        let after = std::mem::replace(&mut self.studio.project, Project::new(""));
        self.studio.history = Default::default();
        let result = outcome.map_err(|e| BridgeError::new("command-failed", e))?;

        let compiled = &self.state.compiled;
        let plan = diff_to_patches(&compiled.project, &after, compiled.comp_id, &self.state.doc, &compiled.layers);
        self.apply_patches(&plan.ops, "")?;
        Ok((result, plan.unsynced))
    }

    /// Lets callers name layers by HTML element id wherever the engine expects a layer reference.
    fn resolve_layer_params(&self, params: &mut Value) {
        const LAYER_KEYS: [&str; 7] = ["layer", "layers", "matteLayer", "parent", "sourceLayer", "uid", "uids"];
        let Some(map) = params.as_object_mut() else {
            return;
        };
        let resolve = |value: &mut Value| {
            if let Some(uid) = value.as_str().and_then(|id| layer_uid(&self.state.compiled, id)) {
                *value = json!(uid);
            }
        };
        for key in LAYER_KEYS {
            match map.get_mut(key) {
                Some(Value::Array(items)) => items.iter_mut().for_each(resolve),
                Some(value) => resolve(value),
                None => {}
            }
        }
    }

    // ---- Rendering -------------------------------------------------------------------------

    fn scene(&mut self) -> Rc<StudioSession> {
        let project = &self.state.compiled.project;
        self.cache.normal.get_or_insert_with(|| Rc::new(render_session(temporal::expand(outline_text(project))))).clone()
    }

    fn bypassed_scene(&mut self) -> Rc<StudioSession> {
        if let Some(scene) = &self.cache.bypassed {
            return scene.clone();
        }
        let mut project = outline_text(&self.state.compiled.project);
        for item in &mut project.items {
            if let ProjectItem::Comp(comp) = item {
                for layer in &mut comp.layers {
                    layer.effects_active = false;
                }
            }
        }
        self.cache.bypassed.insert(Rc::new(render_session(project))).clone()
    }

    pub fn render_image(&mut self, time: f64, scale: f64, draft: bool, bypass: bool) -> Result<ImageF32, BridgeError> {
        let scene = if bypass { self.bypassed_scene() } else { self.scene() };
        let quality = if draft { RenderQuality::Draft } else { RenderQuality::Full };
        render_scene(&scene, self.state.compiled.comp_id, time, clamp_scale(scale), quality)
    }

    /// The compositor works in straight-alpha, display-referred sRGB floats and `encode_png`
    /// quantises them as they are, so the canvas gets exactly the bytes a PNG export would hold.
    pub fn render_frame(&mut self, time: f64, scale: f64, draft: bool, bypass: bool) -> Result<Frame, BridgeError> {
        let image = self.render_image(time, scale, draft, bypass)?;
        Ok(Frame { width: image.width, height: image.height, pixels: image.to_rgba8() })
    }

    /// Evaluated boxes for the overlay, matching the frame rendered at `time`.
    pub fn layer_geometry(&self, time: f64) -> BTreeMap<String, LayerGeometry> {
        crate::geometry::layer_geometry(&self.state.doc, &self.state.compiled, clamp_time(time))
    }

    // ---- Assets ----------------------------------------------------------------------------

    /// Decodes an image for every element whose `src` is exactly `src`. Not an undoable edit.
    pub fn register_asset(&mut self, src: &str, bytes: &[u8]) -> Result<(), BridgeError> {
        let image = decode_image_bytes(bytes).map_err(|e| BridgeError::new("invalid-image", format!("{src}: {e}")))?;
        let previous = self.assets.insert(src.to_owned(), Arc::new(image));
        match State::build(self.state.html.clone(), &self.assets) {
            Ok(next) => {
                self.replace_state(next);
                Ok(())
            }
            Err(error) => {
                match previous {
                    Some(image) => self.assets.insert(src.to_owned(), image),
                    None => self.assets.remove(src),
                };
                Err(error)
            }
        }
    }

    /// Image sources that still need `register_asset`.
    pub fn missing_assets(&self) -> BTreeSet<&str> {
        self.state
            .doc
            .elements
            .iter()
            .filter(|e| e.kind == HfElementKind::Image)
            .filter_map(|e| e.src.as_deref())
            .filter(|src| !src.is_empty() && !self.assets.contains_key(*src))
            .collect()
    }

    // ---- Export ----------------------------------------------------------------------------

    /// Starts an export of the current revision, replacing any unfinished one. Later edits do not
    /// affect it. `end <= start` means the end of the composition. Returns the number of steps.
    pub fn export_begin(
        &mut self,
        format: &str,
        fps: f64,
        scale: f64,
        start: f64,
        end: f64,
        time: f64,
    ) -> Result<u32, BridgeError> {
        self.export = None;
        self.export_warnings.clear();
        let format = format.trim().to_ascii_lowercase();
        let job = match format.as_str() {
            "html" => ExportJob::Bytes { bytes: self.state.html.as_bytes().to_vec(), done: false },
            "ecproj" => ExportJob::Bytes {
                bytes: serde_json::to_vec_pretty(&self.state.compiled.project).map_err(json_error)?,
                done: false,
            },
            "lottie" => {
                let (bytes, warnings) = lottie::export(&self.state.doc, &self.state.compiled)?;
                self.export_warnings = warnings;
                ExportJob::Bytes { bytes, done: false }
            }
            _ => {
                let comp_id = self.state.compiled.comp_id;
                let comp = self.state.compiled.project.comp_by_id(comp_id).ok_or_else(no_comp)?;
                let doc = &self.state.doc;
                let scale = clamp_scale(scale);
                let start = clamp_time(start).min(doc.duration);
                let end = if end.is_finite() && end > start { end.min(doc.duration) } else { doc.duration };
                let fps = if fps.is_finite() && fps > 0.0 { fps } else { doc.fps };
                let spec = ExportSpec {
                    // Same rounding as the compositor, so frames arrive at exactly this size.
                    width: (comp.width as f32 * scale).round().max(1.0) as u32,
                    height: (comp.height as f32 * scale).round().max(1.0) as u32,
                    fps: fps.clamp(1.0, 240.0),
                    start,
                    end,
                    time: clamp_time(time),
                };
                let exporter = Exporter::begin(&format, spec)?;
                ExportJob::Frames { exporter, scene: self.scene(), comp_id, scale }
            }
        };
        let total = match &job {
            ExportJob::Frames { exporter, .. } => exporter.total(),
            ExportJob::Bytes { .. } => 1,
        };
        self.export = Some(job);
        Ok(total)
    }

    /// Renders and encodes the next frame. A failed step cancels the export.
    pub fn export_step(&mut self) -> Result<u32, BridgeError> {
        let result = match self.export.as_mut().ok_or_else(no_export)? {
            ExportJob::Bytes { done, .. } => {
                *done = true;
                Ok(1)
            }
            ExportJob::Frames { exporter, scene, comp_id, scale } => {
                if exporter.done() < exporter.total() {
                    exporter
                        .step(&mut |t| render_scene(scene, *comp_id, t, *scale, RenderQuality::Full))
                        .map(|()| exporter.done())
                } else {
                    Ok(exporter.done())
                }
            }
        };
        if result.is_err() {
            self.export = None;
        }
        result
    }

    pub fn export_finish(&mut self) -> Result<Vec<u8>, BridgeError> {
        let complete = match self.export.as_ref().ok_or_else(no_export)? {
            ExportJob::Frames { exporter, .. } => exporter.done() >= exporter.total(),
            ExportJob::Bytes { done, .. } => *done,
        };
        if !complete {
            return Err(BridgeError::new("export-incomplete", "The export still has steps to run"));
        }
        match self.export.take().ok_or_else(no_export)? {
            ExportJob::Frames { exporter, .. } => exporter.finish(),
            ExportJob::Bytes { bytes, .. } => Ok(bytes),
        }
    }

    /// What the last finished export could not represent.
    pub fn export_warnings(&self) -> &[String] {
        &self.export_warnings
    }

    pub fn export_cancel(&mut self) {
        self.export = None;
    }

    /// Whole composition in one call; stills use the first frame.
    pub fn export_bytes(&mut self, format: &str, fps: f64, scale: f64) -> Result<Vec<u8>, BridgeError> {
        let total = self.export_begin(format, fps, scale, 0.0, 0.0, 0.0)?;
        while self.export_step()? < total {}
        self.export_finish()
    }
}

fn json_error(error: serde_json::Error) -> BridgeError {
    BridgeError::new("invalid-json", error.to_string())
}

fn no_comp() -> BridgeError {
    BridgeError::new("no-comp", "The document compiled without a composition")
}

fn no_export() -> BridgeError {
    BridgeError::new("no-export", "No export is running")
}

fn layer_uid(compiled: &Compiled, element_id: &str) -> Option<u64> {
    compiled.layers.iter().find(|(id, _)| id == element_id).map(|(_, uid)| *uid)
}

fn clamp_scale(scale: f64) -> f32 {
    if scale.is_nan() { 1.0 } else { scale.clamp(0.05, 2.0) as f32 }
}

fn clamp_time(time: f64) -> f64 {
    if time.is_finite() { time.max(0.0) } else { 0.0 }
}

fn render_session(project: Project) -> StudioSession {
    let mut session = StudioSession::new();
    session.project = project;
    session
}

fn render_scene(
    scene: &StudioSession,
    comp_id: u64,
    time: f64,
    scale: f32,
    quality: RenderQuality,
) -> Result<ImageF32, BridgeError> {
    let comp = scene.project.comp_by_id(comp_id).ok_or_else(no_comp)?;
    let options = RenderOptions {
        resolution_scale: scale,
        draft_3d: comp.draft_3d,
        motion_blur: comp.motion_blur_enabled && quality == RenderQuality::Full,
        quality,
        backend: RenderBackend::Cpu,
        ..RenderOptions::default()
    };
    scene
        .render_frame_at(comp_id, clamp_time(time), &options)
        .map(|frame| frame.color)
        .map_err(|e| BridgeError::new("render-error", e))
}

/// Why a command cannot run here: `Instant::now` panics on wasm32, there is no file system, and
/// replacing the project would detach it from the HTML.
fn unavailable_command(id: &str, params: &Value) -> Option<&'static str> {
    const RENDER: &str = "rendering and the render queue are not available as commands, use Export";
    const FILES: &str = "file access is not available in the browser";
    const PROJECT: &str = "replacing the project is not available, load an HTML document instead";
    let has_path = params.get("path").is_some_and(|p| !p.is_null());
    match id {
        "file.info" | "file.projectSettings" | "file.consolidateFootage" | "file.reduceProject"
        | "file.removeUnusedFootage" | "file.removeProxy" | "file.runScript" => None,
        "file.importSvg" | "edit.pasteSvg" | "preset.import" | "preset.export" => has_path.then_some(FILES),
        "file.new" | "file.close" | "file.closeAll" | "app.openShowcase" => Some(PROJECT),
        "script.runFile" | "footage.relink" | "footage.reloadChanged" => Some(FILES),
        "view.takeSnapshot" | "comp.addToRenderQueue" | "comp.preRender" => Some(RENDER),
        _ if id.starts_with("render.") || id.starts_with("renderQueue.") || id.starts_with("comp.saveFrame") => {
            Some(RENDER)
        }
        _ if id.starts_with("file.") || id.starts_with("export.") => Some(FILES),
        _ => None,
    }
}

// ---- Presets -------------------------------------------------------------------------------

/// Expresses an engine preset in the HTML dialect: times are offset by the element's start,
/// position keys by its left/top, and scale/opacity percentages scale its static values.
fn preset_ops(element: &HfElement, preset_id: &str) -> Result<Vec<HtmlPatchOp>, BridgeError> {
    let preset = builtin_presets()
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or_else(|| BridgeError::new("unknown-preset", format!("No preset with id \"{preset_id}\"")))?;
    let unsupported = |path: &str| BridgeError::new("unsupported-preset", format!("{preset_id} animates {path}"));
    let element_id = || element.id.clone();
    let mut ops = Vec::new();

    let mut added: Vec<&'static EffectSpec> = Vec::new();
    for (effect_id, overrides) in &preset.effects {
        let spec = find_effect(effect_id).ok_or_else(|| unsupported(effect_id))?;
        let params = overrides
            .iter()
            .filter_map(|(name, value)| Some((param_id(spec, name)?.to_owned(), prop_to_json(value))))
            .collect();
        ops.push(HtmlPatchOp::AddEffect {
            element_id: element_id(),
            effect: HfEffectSpec {
                effect_id: spec.id.clone(),
                display_name: spec.name.clone(),
                enabled: true,
                params,
            },
        });
        added.push(spec);
    }
    // `vfx.<index>.<param>` for an engine path into one of the effects just added.
    let effect_property = |path: &str| {
        let (name, param) = path.strip_prefix("Effects.")?.rsplit_once('.')?;
        let index = added.iter().position(|spec| spec.name.eq_ignore_ascii_case(name))?;
        Some(format!("vfx.{}.{}", element.vfx_effects.len() + index, param_id(added[index], param)?))
    };

    for (path, code) in &preset.expressions {
        // The dialect has no expressions on effect parameters; a constant rate is two linear keys.
        if let Some(property) = effect_property(path) {
            let rate: f64 = code
                .strip_prefix("time * ")
                .and_then(|rate| rate.parse().ok())
                .ok_or_else(|| unsupported(path))?;
            for at in [0.0, element.duration] {
                ops.push(HtmlPatchOp::AddKeyframe {
                    element_id: element_id(),
                    keyframe: HfKeyframeSpec {
                        property: property.clone(),
                        time: element.start + at,
                        value: json!(rate * at),
                        easing: "linear".to_owned(),
                    },
                });
            }
            continue;
        }
        let property = match path.as_str() {
            "Transform.Position" => "position",
            "Transform.Scale" => "scale",
            "Transform.Rotation" => "rotation",
            "Transform.Opacity" => "opacity",
            _ => return Err(unsupported(path)),
        };
        ops.push(HtmlPatchOp::SetExpression {
            element_id: element_id(),
            property: property.to_owned(),
            expression: Some(offset_time(code, element.start)),
        });
    }

    for (path, keys) in &preset.keyframes {
        let mut push = |property: &str, at: f64, value: Value| {
            ops.push(HtmlPatchOp::AddKeyframe {
                element_id: element_id(),
                keyframe: HfKeyframeSpec {
                    property: property.to_owned(),
                    time: element.start + at,
                    value,
                    easing: "ease".to_owned(),
                },
            });
        };
        // A hidden or collapsed element would stay invisible if the preset multiplied by zero.
        let base = |v: Option<f64>| v.filter(|v| *v != 0.0).unwrap_or(1.0);
        match path.as_str() {
            "Transform.Opacity" => {
                let opacity = base(element.style.opacity);
                for (at, value) in keys {
                    let percent = scalar(value).ok_or_else(|| unsupported(path))?;
                    push("opacity", *at, json!(percent / 100.0 * opacity));
                }
            }
            "Transform.Rotation" => {
                let rotation = element.style.rotation.unwrap_or(0.0);
                for (at, value) in keys {
                    push("rotation", *at, json!(rotation + scalar(value).ok_or_else(|| unsupported(path))?));
                }
            }
            "Transform.Position" => {
                let offsets = keys
                    .iter()
                    .map(|(at, value)| Some((*at, xy(value)?)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| unsupported(path))?;
                for (axis, property, origin) in [(0, "x", element.rect.x), (1, "y", element.rect.y)] {
                    // Leave an axis the preset does not move free for the user's own keys.
                    if offsets.iter().any(|(_, offset)| offset[axis] != 0.0) {
                        for (at, offset) in &offsets {
                            push(property, *at, json!(origin + offset[axis]));
                        }
                    }
                }
            }
            "Transform.Scale" => {
                let (sx, sy) = (base(element.style.scale_x), base(element.style.scale_y));
                let split = sx != sy || element.keyframes.iter().any(|k| k.property.starts_with("scale_"));
                for (at, value) in keys {
                    let [x, y] = xy(value).ok_or_else(|| unsupported(path))?.map(|v| v / 100.0);
                    if split || x != y {
                        push("scale_x", *at, json!(x * sx));
                        push("scale_y", *at, json!(y * sy));
                    } else {
                        push("scale", *at, json!(x * sx));
                    }
                }
            }
            _ => {
                let property = effect_property(path).ok_or_else(|| unsupported(path))?;
                for (at, value) in keys {
                    push(&property, *at, prop_to_json(value));
                }
            }
        }
    }
    Ok(ops)
}

/// Resolves a preset's parameter name to the catalog id, ignoring case and punctuation like the engine.
fn param_id(spec: &'static EffectSpec, name: &str) -> Option<&'static str> {
    let fold = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let key = fold(name);
    spec.params
        .iter()
        .find(|p| p.id == name)
        .or_else(|| spec.params.iter().find(|p| fold(&p.id) == key || fold(&p.name) == key))
        .map(|p| p.id.as_str())
}

fn scalar(value: &PropValue) -> Option<f64> {
    match value {
        PropValue::Scalar(v) => Some(*v),
        _ => None,
    }
}

fn xy(value: &PropValue) -> Option<[f64; 2]> {
    match value {
        PropValue::Vec2(v) => Some(*v),
        PropValue::Vec3([x, y, _]) => Some([*x, *y]),
        PropValue::Scalar(v) => Some([*v, *v]),
        _ => None,
    }
}

/// Makes a preset expression run from the element's start: the `time` identifier becomes `(time - start)`.
fn offset_time(code: &str, start: f64) -> String {
    if start == 0.0 {
        return code.to_owned();
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out = String::with_capacity(code.len() + 16);
    let mut rest = code;
    while let Some(at) = rest.find("time") {
        let (before, tail) = rest.split_at(at);
        let after = &tail["time".len()..];
        out.push_str(before);
        if out.ends_with(|c| is_word(c) || c == '.') || after.starts_with(is_word) {
            out.push_str("time");
        } else {
            out.push_str(&format!("(time - {start})"));
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element() -> HfElement {
        serde_json::from_value(json!({
            "id": "title", "hf_id": "title", "tag": "div", "kind": "text", "name": "Title",
            "start": 2.0, "duration": 3.0, "track_index": 0,
            "rect": { "x": 100.0, "y": 50.0, "width": 400.0, "height": 80.0 },
            "style": { "opacity": 0.5 },
            "vfx_effects": [{ "effect_id": "ec.stylize.glow" }]
        }))
        .unwrap()
    }

    fn keys(ops: &[HtmlPatchOp]) -> Vec<(String, f64, Value)> {
        ops.iter()
            .filter_map(|op| match op {
                HtmlPatchOp::AddKeyframe { keyframe: k, .. } => Some((k.property.clone(), k.time, k.value.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn preset_keys_are_relative_to_the_element() {
        let ops = preset_ops(&element(), "preset.text.fade_up_words").unwrap();
        assert_eq!(
            keys(&ops),
            [
                ("opacity".to_owned(), 2.0, json!(0.0)),
                ("opacity".to_owned(), 2.6, json!(0.5)),
                ("y".to_owned(), 2.0, json!(86.0)),
                ("y".to_owned(), 2.6, json!(50.0)),
            ]
        );
    }

    #[test]
    fn preset_effect_keys_index_after_existing_effects() {
        let ops = preset_ops(&element(), "preset.text.typewriter").unwrap();
        assert!(matches!(&ops[0], HtmlPatchOp::AddEffect { effect, .. } if effect.params["wipe_angle"] == json!(-90.0)));
        assert_eq!(keys(&ops)[0], ("vfx.1.completion".to_owned(), 2.0, json!(100.0)));

        let ops = preset_ops(&element(), "preset.beh.tile_scroll_loop").unwrap();
        let phase = "vfx.1.phase".to_owned();
        assert_eq!(keys(&ops), [(phase.clone(), 2.0, json!(0.0)), (phase, 5.0, json!(270.0))]);
    }

    #[test]
    fn every_builtin_preset_maps_completely() {
        for preset in builtin_presets() {
            let ops = preset_ops(&element(), &preset.id).unwrap_or_else(|e| panic!("{}: {e}", preset.id));
            assert!(!ops.is_empty(), "{}", preset.id);
            for (id, overrides) in &preset.effects {
                let spec = find_effect(id).unwrap();
                for name in overrides.keys() {
                    assert!(param_id(spec, name).is_some(), "{}: {id} has no {name}", preset.id);
                }
            }
        }
        assert_eq!(preset_ops(&element(), "nope").unwrap_err().code, "unknown-preset");
    }

    #[test]
    fn offset_time_only_touches_the_time_identifier() {
        assert_eq!(
            offset_time("var t=time; runtime + timeline + layer.time + time*2", 1.5),
            "var t=(time - 1.5); runtime + timeline + layer.time + (time - 1.5)*2"
        );
        assert_eq!(offset_time("time * 2", 0.0), "time * 2");
    }

    #[test]
    fn commands_that_would_kill_wasm_are_refused() {
        for id in [
            "render.frame", "renderQueue.render", "comp.saveFrameAsPng", "view.takeSnapshot", "file.open", "file.save",
            "file.exportAep", "file.new", "script.runFile", "footage.reloadChanged", "comp.addToRenderQueue",
            "comp.preRender",
        ] {
            assert!(unavailable_command(id, &json!({})).is_some(), "{id}");
        }
        for id in ["layer.rename", "effect.add", "key.add", "file.info", "preset.import"] {
            assert!(unavailable_command(id, &json!({})).is_none(), "{id}");
        }
        assert!(unavailable_command("preset.import", &json!({ "path": "/x" })).is_some());
    }

    #[test]
    fn scale_and_time_survive_bad_numbers() {
        assert_eq!(clamp_scale(f64::NAN), 1.0);
        assert_eq!(clamp_scale(f64::INFINITY), 2.0);
        assert_eq!(clamp_scale(-1.0), 0.05);
        assert_eq!(clamp_time(f64::NAN), 0.0);
        assert_eq!(clamp_time(-3.0), 0.0);
    }
}
