//! ExtendScript (`.jsx`) preprocessor (`#include`, `//@include`, `#includepath`, `#target`,
//! `#targetengine`, `#strict`) and pure-Rust ExtendScript Object Model runtime backed by
//! [`Project`], [`IoPolicy`], and [`ScriptUiStore`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::expr::builtins::{js_to_prop_value, prop_value_to_js};
use crate::expr::eval::{EvalConfig, EvalError, Evaluator, HostBridge, HostObj, JsObject, JsValue};
use crate::expr::parser::parse_program;
use crate::io_policy::IoPolicy;
use crate::model::{
    BezierPath, BlendMode, EffectInstance, FolderItem, FrameRate, KeyInterp, KeyframeEase, Layer, LightKind, Mask, OutputFormat, Project,
    ProjectItem, PropValue, Property, RenderQueueItem, RenderStatus, ShapeItem,
};

use super::scriptui::{ScriptUiBounds, ScriptUiOrientation, ScriptUiStore, ScriptUiWindowDescriptor};

/// Maximum `#include` and `$.evalFile` nesting depth (per ExtendScript parity spec).
pub const MAX_INCLUDE_DEPTH: usize = 32;
/// Maximum simultaneous scheduled tasks per script via `app.scheduleTask`.
pub const MAX_SCHEDULED_TASKS: usize = 64;
/// Minimum task delay enforced by `app.scheduleTask` (milliseconds).
pub const MIN_TASK_DELAY_MS: u64 = 50;

/// One task scheduled via `app.scheduleTask(code, delayMs, repeat)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledTask {
    pub id: u64,
    pub code: String,
    pub delay_ms: u64,
    pub repeat: bool,
    pub cancelled: bool,
}

/// Complete result returned by [`run_script`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptRunResult {
    /// Final evaluated expression value serialized as JSON.
    pub return_value: serde_json::Value,
    /// Lines printed via `$.writeln` / `$.write`.
    pub output: Vec<String>,
    /// Messages passed to `alert(...)`.
    pub alerts: Vec<String>,
    /// Serializable ScriptUI window trees created during execution (for Rune UI & control channel).
    pub windows: Vec<ScriptUiWindowDescriptor>,
    /// Tasks scheduled via `app.scheduleTask` (respecting min 50ms delay and max 64 limit).
    pub scheduled_tasks: Vec<ScheduledTask>,
    /// Undo group names opened via `app.beginUndoGroup`.
    pub undo_groups: Vec<String>,
    /// Files resolved via `#include` / `//@include` or `$.evalFile`.
    pub included_files: Vec<PathBuf>,
    /// Essential Graphics properties exported via `addToMotionGraphicsTemplate*`.
    pub essential_graphics: Vec<(String, String)>,
}

/// Executes an ExtendScript (`.jsx`) program against `project`, gated by `io`.
pub fn run_script(code: &str, project: &mut Project, io: &IoPolicy, script_dir: Option<&Path>) -> Result<ScriptRunResult, String> {
    let project_dir = project.file_path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
    let mut pre = Preprocessor::new(io, project_dir.as_deref());
    let preprocessed = pre.preprocess_root(code, script_dir)?;

    let program = parse_program(&preprocessed.source).map_err(|e| {
        if let Some((file, line)) = preprocessed.line_map.get((e.span.line as usize).saturating_sub(1)) {
            format!("Syntax error in {file}:{line}:{}: {}", e.span.col, e.message)
        } else {
            e.to_string()
        }
    })?;

    let mut eval = Evaluator::new(EvalConfig::script_default());
    let mut host = ScriptHost::new(project, io, script_dir.map(Path::to_path_buf), project_dir, preprocessed.included_files);
    host.install_globals(&mut eval);

    let result = eval.exec_program(&program, &mut host).map_err(|e| e.to_string())?;
    let return_value = result.to_json();

    Ok(ScriptRunResult {
        return_value,
        output: host.output,
        alerts: host.alerts,
        windows: host.ui.descriptors(),
        scheduled_tasks: host.tasks,
        undo_groups: host.undo_groups,
        included_files: host.included_files,
        essential_graphics: host.essential_graphics,
    })
}

// ---------------------------------------------------------------------------
// ExtendScript Preprocessor (#include, //@include, #includepath, #target, #targetengine, #strict)
// ---------------------------------------------------------------------------

struct Preprocessed {
    source: String,
    line_map: Vec<(String, u32)>,
    included_files: Vec<PathBuf>,
}

struct Preprocessor<'a> {
    io: &'a IoPolicy,
    project_dir: Option<PathBuf>,
    include_paths: Vec<PathBuf>,
    seen: HashSet<PathBuf>,
    included_files: Vec<PathBuf>,
}

impl<'a> Preprocessor<'a> {
    fn new(io: &'a IoPolicy, project_dir: Option<&Path>) -> Self {
        Self {
            io,
            project_dir: project_dir.map(Path::to_path_buf),
            include_paths: Vec::new(),
            seen: HashSet::new(),
            included_files: Vec::new(),
        }
    }

    fn preprocess_root(&mut self, code: &str, script_dir: Option<&Path>) -> Result<Preprocessed, String> {
        let mut out = String::with_capacity(code.len());
        let mut line_map = Vec::new();
        self.process_source(code, "<script>", script_dir, 0, &mut out, &mut line_map)?;
        Ok(Preprocessed { source: out, line_map, included_files: std::mem::take(&mut self.included_files) })
    }

    fn process_source(
        &mut self,
        src: &str,
        file_label: &str,
        cur_dir: Option<&Path>,
        depth: usize,
        out: &mut String,
        line_map: &mut Vec<(String, u32)>,
    ) -> Result<(), String> {
        if depth > MAX_INCLUDE_DEPTH {
            return Err(format!("Maximum #include nesting depth ({MAX_INCLUDE_DEPTH}) exceeded at {file_label}"));
        }
        let clean = src.strip_prefix('\u{FEFF}').unwrap_or(src);
        for (idx, raw_line) in clean.lines().enumerate() {
            let line_no = (idx + 1) as u32;
            let trimmed = raw_line.trim();
            if let Some(directive) = parse_directive(trimmed) {
                match directive {
                    Directive::Ignored => {
                        out.push('\n');
                        line_map.push((file_label.to_string(), line_no));
                    }
                    Directive::IncludePath(spec) => {
                        for seg in split_include_paths(&spec) {
                            let s = seg.trim().trim_matches('"').trim_matches('\'');
                            if s.is_empty() {
                                continue;
                            }
                            let p = PathBuf::from(s);
                            let resolved = if p.is_absolute() {
                                p
                            } else if let Some(base) = cur_dir {
                                base.join(p)
                            } else {
                                p
                            };
                            self.include_paths.push(resolved);
                        }
                        out.push('\n');
                        line_map.push((file_label.to_string(), line_no));
                    }
                    Directive::Include(target) => {
                        if depth + 1 > MAX_INCLUDE_DEPTH {
                            return Err(format!("Maximum #include nesting depth ({MAX_INCLUDE_DEPTH}) exceeded at {file_label}:{line_no}"));
                        }
                        let (resolved_path, content) = self
                            .load_include(&target, cur_dir)
                            .map_err(|e| format!("{file_label}:{line_no}: #include \"{target}\" failed: {e}"))?;
                        let canonical_key = std::fs::canonicalize(&resolved_path).unwrap_or_else(|_| resolved_path.clone());
                        if self.seen.insert(canonical_key) {
                            self.included_files.push(resolved_path.clone());
                            let child_label = resolved_path.display().to_string();
                            let child_dir = resolved_path.parent().map(Path::to_path_buf);
                            self.process_source(&content, &child_label, child_dir.as_deref(), depth + 1, out, line_map)?;
                        } else {
                            // Already included once — skip duplicate.
                            out.push('\n');
                            line_map.push((file_label.to_string(), line_no));
                        }
                    }
                }
            } else {
                out.push_str(raw_line);
                out.push('\n');
                line_map.push((file_label.to_string(), line_no));
            }
        }
        Ok(())
    }

    fn load_include(&self, target: &str, cur_dir: Option<&Path>) -> Result<(PathBuf, String), String> {
        let target_path = Path::new(target);
        let mut candidates = Vec::new();
        if target_path.is_absolute() {
            candidates.push(target_path.to_path_buf());
        } else {
            if let Some(dir) = cur_dir {
                candidates.push(dir.join(target_path));
            }
            for inc in &self.include_paths {
                candidates.push(inc.join(target_path));
            }
            if let Some(ref pdir) = self.project_dir {
                candidates.push(pdir.join(target_path));
            }
            if candidates.is_empty() {
                candidates.push(target_path.to_path_buf());
            }
        }

        let mut last_err = format!("Include file '{target}' not found");
        for cand in candidates {
            // Check IoPolicy BEFORE any filesystem probe!
            let checked = match self.io.check_read(&cand) {
                Ok(p) => p,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            };
            if checked.is_file() {
                let text = self.io.read_to_string(&checked)?;
                return Ok((checked, text));
            }
        }
        Err(last_err)
    }
}

enum Directive {
    Include(String),
    IncludePath(String),
    Ignored,
}


/// Split an ExtendScript `#includepath` list on `;` or Unix `:` while preserving
/// Windows drive prefixes like `C:\foo` or `C:/foo`.
fn split_include_paths(spec: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for semi_part in spec.split(';') {
        let bytes = semi_part.as_bytes();
        let mut start = 0usize;
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b':' {
                let seg = semi_part[start..i].trim().trim_matches('"').trim_matches('\'');
                let stripped = seg.strip_prefix("\\\\?\\").unwrap_or(seg);
                let is_drive_letter = stripped.len() == 1
                    && stripped.as_bytes()[0].is_ascii_alphabetic()
                    && i + 1 < bytes.len()
                    && (bytes[i + 1] == b'\\' || bytes[i + 1] == b'/');
                if !is_drive_letter {
                    out.push(&semi_part[start..i]);
                    start = i + 1;
                }
            }
            i += 1;
        }
        out.push(&semi_part[start..]);
    }
    out
}

fn parse_directive(trimmed: &str) -> Option<Directive> {
    let rest = if let Some(r) = trimmed.strip_prefix('#') {
        r.trim_start()
    } else {
        trimmed.strip_prefix("//@")?.trim_start()
    };

    if let Some(arg) = rest.strip_prefix("includepath").filter(|s| s.is_empty() || s.starts_with(char::is_whitespace)) {
        return Some(Directive::IncludePath(unquote_directive_arg(arg)));
    }
    if let Some(arg) = rest.strip_prefix("include").filter(|s| s.is_empty() || s.starts_with(char::is_whitespace) || s.starts_with('"') || s.starts_with('\'') || s.starts_with('<')) {
        return Some(Directive::Include(unquote_directive_arg(arg)));
    }
    if rest.starts_with("targetengine") || rest.starts_with("target") || rest.starts_with("strict") {
        return Some(Directive::Ignored);
    }
    None
}

fn unquote_directive_arg(arg: &str) -> String {
    let s = arg.trim().trim_end_matches(';').trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('<') && s.ends_with('>')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

// ---------------------------------------------------------------------------
// ExtendScript Host Bridge
// ---------------------------------------------------------------------------

const FN_ALERT: u32 = 1000;
const FN_CONFIRM: u32 = 1001;
const FN_PROMPT: u32 = 1002;
const FN_CTOR_WINDOW: u32 = 1010;
const FN_CTOR_FILE: u32 = 1011;
const FN_CTOR_FOLDER: u32 = 1012;
const FN_CTOR_KEYFRAME_EASE: u32 = 1013;
const FN_CTOR_TEXT_DOC: u32 = 1014;
const FN_CTOR_SHAPE: u32 = 1015;
const FN_CTOR_BRIDGETALK: u32 = 1016;

struct OpenFileState {
    path: PathBuf,
    mode: String,
    read_buf: String,
    read_pos: usize,
    write_buf: String,
    is_open: bool,
}

struct ScriptHost<'a> {
    project: &'a mut Project,
    io: &'a IoPolicy,
    script_dir: Option<PathBuf>,
    project_dir: Option<PathBuf>,
    ui: ScriptUiStore,
    ui_callbacks: HashMap<(u64, u64, String), JsValue>,
    output: Vec<String>,
    alerts: Vec<String>,
    tasks: Vec<ScheduledTask>,
    next_task_id: u64,
    undo_groups: Vec<String>,
    settings: HashMap<(String, String), String>,
    included_files: Vec<PathBuf>,
    essential_graphics: Vec<(String, String)>,
    eval_file_depth: usize,
    files: HashMap<u64, OpenFileState>,
    next_file_id: u64,
}

impl<'a> ScriptHost<'a> {
    fn new(
        project: &'a mut Project,
        io: &'a IoPolicy,
        script_dir: Option<PathBuf>,
        project_dir: Option<PathBuf>,
        included_files: Vec<PathBuf>,
    ) -> Self {
        Self {
            project,
            io,
            script_dir,
            project_dir,
            ui: ScriptUiStore::new(),
            ui_callbacks: HashMap::new(),
            output: Vec::new(),
            alerts: Vec::new(),
            tasks: Vec::new(),
            next_task_id: 1,
            undo_groups: Vec::new(),
            settings: HashMap::new(),
            included_files,
            essential_graphics: Vec::new(),
            eval_file_depth: 0,
            files: HashMap::new(),
            next_file_id: 1,
        }
    }

    fn install_globals(&self, eval: &mut Evaluator) {
        eval.define_global("app", JsValue::Host(HostObj::new("App", 0, 0, "")));
        eval.define_global("$", JsValue::Host(HostObj::new("Dollar", 0, 0, "")));
        eval.define_global("BridgeTalk", JsValue::Host(HostObj::new("BridgeTalkCtor", 0, 0, "")));
        eval.define_global("Window", JsValue::host_fn(FN_CTOR_WINDOW, "Window"));
        eval.define_global("File", JsValue::host_fn(FN_CTOR_FILE, "File"));
        eval.define_global("Folder", JsValue::host_fn(FN_CTOR_FOLDER, "Folder"));
        eval.define_global("KeyframeEase", JsValue::host_fn(FN_CTOR_KEYFRAME_EASE, "KeyframeEase"));
        eval.define_global("TextDocument", JsValue::host_fn(FN_CTOR_TEXT_DOC, "TextDocument"));
        eval.define_global("Shape", JsValue::host_fn(FN_CTOR_SHAPE, "Shape"));
        eval.define_global("alert", JsValue::host_fn(FN_ALERT, "alert"));
        eval.define_global("confirm", JsValue::host_fn(FN_CONFIRM, "confirm"));
        eval.define_global("prompt", JsValue::host_fn(FN_PROMPT, "prompt"));

        // Standard AE enum namespaces
        let mut interp = JsObject::new();
        interp.set("LINEAR", JsValue::Number(6612.0));
        interp.set("BEZIER", JsValue::Number(6613.0));
        interp.set("HOLD", JsValue::Number(6614.0));
        eval.define_global("KeyframeInterpolationType", JsValue::object(interp));

        let mut light_type = JsObject::new();
        light_type.set("PARALLEL", JsValue::Number(4412.0));
        light_type.set("SPOT", JsValue::Number(4413.0));
        light_type.set("POINT", JsValue::Number(4414.0));
        light_type.set("AMBIENT", JsValue::Number(4415.0));
        eval.define_global("LightType", JsValue::object(light_type));

        let mut rq_status = JsObject::new();
        rq_status.set("QUEUED", JsValue::Number(3015.0));
        rq_status.set("UNQUEUED", JsValue::Number(3013.0));
        rq_status.set("RENDERING", JsValue::Number(3016.0));
        rq_status.set("DONE", JsValue::Number(3019.0));
        rq_status.set("ERR_STOPPED", JsValue::Number(3018.0));
        eval.define_global("RQItemStatus", JsValue::object(rq_status));

        let mut blend = JsObject::new();
        for (i, m) in BlendMode::ALL.iter().enumerate() {
            let key = m.name().to_ascii_uppercase().replace(' ', "_");
            blend.set(key, JsValue::Number((5212 + i) as f64));
        }
        eval.define_global("BlendingMode", JsValue::object(blend));
    }

    fn resolve_prop_ref(&self, comp_id: u64, layer_uid: u64, spec: &str) -> Option<&Property> {
        let layer = self.project.comp_by_id(comp_id)?.layer_by_id(layer_uid)?;
        resolve_script_prop(layer, spec)
    }

    fn resolve_prop_mut(&mut self, comp_id: u64, layer_uid: u64, spec: &str) -> Option<&mut Property> {
        let layer = self.project.comp_by_id_mut(comp_id)?.layer_by_id_mut(layer_uid)?;
        resolve_script_prop_mut(layer, spec)
    }

    fn resolve_layer_child_script(&self, comp_id: u64, layer_uid: u64, selector: &JsValue) -> Result<JsValue, EvalError> {
        let layer = self
            .project
            .comp_by_id(comp_id)
            .and_then(|c| c.layer_by_id(layer_uid))
            .ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;

        match selector {
            JsValue::Number(n) => {
                let idx = n.round() as usize;
                let grp = match idx {
                    1 => "Masks",
                    2 => "Effects",
                    3 => "Transform",
                    4 => "Audio",
                    5 => "Material Options",
                    _ => return Err(EvalError::Runtime(format!("Layer property index {idx} not found"))),
                };
                Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, grp)))
            }
            JsValue::String(s) => {
                let norm = normalize_key(s);
                match norm.as_str() {
                    "transform" | "adbetransformgroup" => Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Transform"))),
                    "effects" | "effect" | "adbeeffectparade" => Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Effects"))),
                    "masks" | "mask" | "adbemaskparade" => Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Masks"))),
                    "text" | "adbetextproperties" => Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Text"))),
                    "contents" | "shapes" | "adberootvectorsgroup" => Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Contents"))),
                    "materialoptions" | "material" | "adbematerialoptionsgroup" => {
                        Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Material Options")))
                    }
                    "cameraoptions" | "camera" | "adbecameraoptionsgroup" => {
                        Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Camera Options")))
                    }
                    "lightoptions" | "light" | "adbelightoptionsgroup" => {
                        Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Light Options")))
                    }
                    "audio" | "adbeaudiogroup" => Ok(JsValue::Host(HostObj::new("PropGroup", comp_id, layer_uid, "Audio"))),
                    "timeremap" | "timeremapping" | "adbetimeremapping" => Ok(JsValue::Host(HostObj::new("Property", comp_id, layer_uid, "timeremap"))),
                    _ => {
                        if let Some(spec) = transform_spec_by_name(&norm) {
                            return Ok(JsValue::Host(HostObj::new("Property", comp_id, layer_uid, spec)));
                        }
                        if layer.property_by_path(s).is_some() {
                            return Ok(JsValue::Host(HostObj::new("Property", comp_id, layer_uid, format!("path:{s}"))));
                        }
                        Err(EvalError::Runtime(format!("Property '{s}' not found on layer '{}'", layer.name)))
                    }
                }
            }
            other => Err(EvalError::Runtime(format!("Invalid property selector: {}", other.to_js_string()))),
        }
    }

    fn resolve_group_child_script(&self, comp_id: u64, layer_uid: u64, group: &str, selector: &JsValue) -> Result<JsValue, EvalError> {
        let layer = self
            .project
            .comp_by_id(comp_id)
            .and_then(|c| c.layer_by_id(layer_uid))
            .ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;

        match group {
            "Transform" => {
                let spec = match selector {
                    JsValue::Number(n) => format!("transform:{}", n.round().clamp(1.0, 11.0) as usize),
                    JsValue::String(s) => transform_spec_by_name(&normalize_key(s))
                        .ok_or_else(|| EvalError::Runtime(format!("Transform property '{s}' not found")))?
                        .to_string(),
                    _ => return Err(EvalError::Runtime("Invalid transform property selector".to_string())),
                };
                Ok(JsValue::Host(HostObj::new("Property", comp_id, layer_uid, spec)))
            }
            "Effects" => {
                let idx = match selector {
                    JsValue::Number(n) => {
                        let i = n.round() as i64;
                        if i < 1 || (i as usize) > layer.effects.len() {
                            return Err(EvalError::Runtime(format!("Effect index {i} out of range (1..={})", layer.effects.len())));
                        }
                        (i - 1) as usize
                    }
                    JsValue::String(s) => {
                        let key = normalize_key(s);
                        layer
                            .effects
                            .iter()
                            .position(|e| e.name == *s || e.effect_id == *s || normalize_key(&e.name) == key || normalize_key(&e.effect_id) == key)
                            .ok_or_else(|| EvalError::Runtime(format!("Effect '{s}' not found")))?
                    }
                    _ => return Err(EvalError::Runtime("Invalid effect selector".to_string())),
                };
                Ok(JsValue::Host(HostObj::new("Effect", comp_id, layer_uid, idx.to_string())))
            }
            "Masks" => {
                let idx = match selector {
                    JsValue::Number(n) => {
                        let i = n.round() as i64;
                        if i < 1 || (i as usize) > layer.masks.len() {
                            return Err(EvalError::Runtime(format!("Mask index {i} out of range (1..={})", layer.masks.len())));
                        }
                        (i - 1) as usize
                    }
                    JsValue::String(s) => {
                        let key = normalize_key(s);
                        layer
                            .masks
                            .iter()
                            .position(|m| m.name == *s || normalize_key(&m.name) == key)
                            .ok_or_else(|| EvalError::Runtime(format!("Mask '{s}' not found")))?
                    }
                    _ => return Err(EvalError::Runtime("Invalid mask selector".to_string())),
                };
                Ok(JsValue::Host(HostObj::new("Mask", comp_id, layer_uid, idx.to_string())))
            }
            "Text" => Ok(JsValue::Host(HostObj::new("Property", comp_id, layer_uid, "text:source"))),
            "Audio" => Ok(JsValue::Host(HostObj::new("Property", comp_id, layer_uid, "audio:levels"))),
            "Contents" => {
                let idx = match selector {
                    JsValue::Number(n) => {
                        let i = n.round() as i64;
                        if i < 1 || (i as usize) > layer.shapes.len() {
                            return Err(EvalError::Runtime(format!("Shape index {i} out of range")));
                        }
                        (i - 1) as usize
                    }
                    JsValue::String(s) => {
                        let key = normalize_key(s);
                        layer
                            .shapes
                            .iter()
                            .position(|sh| normalize_key(sh.name()) == key)
                            .ok_or_else(|| EvalError::Runtime(format!("Shape '{s}' not found")))?
                    }
                    _ => return Err(EvalError::Runtime("Invalid shape selector".to_string())),
                };
                let shape_name = layer.shapes[idx].name().to_string();
                Ok(JsValue::Host(HostObj::new("ShapeGroup", comp_id, layer_uid, format!("Contents.{shape_name}"))))
            }
            _ => Err(EvalError::Runtime(format!("Group '{group}' has no child matching selector"))),
        }
    }

    fn add_property_to_group(&mut self, comp_id: u64, layer_uid: u64, group: &str, match_or_name: &str) -> Result<JsValue, EvalError> {
        let uid = self.project.alloc_uid();
        let p_uid = self.project.alloc_uid();
        let p_uid2 = self.project.alloc_uid();
        let p_uid3 = self.project.alloc_uid();

        let layer = self
            .project
            .comp_by_id_mut(comp_id)
            .and_then(|c| c.layer_by_id_mut(layer_uid))
            .ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;

        match group {
            "Effects" => {
                let eff = create_default_effect(uid, p_uid, p_uid2, p_uid3, match_or_name);
                let idx = layer.effects.len();
                layer.effects.push(eff);
                Ok(JsValue::Host(HostObj::new("Effect", comp_id, layer_uid, idx.to_string())))
            }
            "Masks" => {
                let idx = layer.masks.len();
                let name = format!("Mask {}", idx + 1);
                layer.masks.push(Mask::new(uid, name, BezierPath::rect(0.0, 0.0, 100.0, 100.0)));
                Ok(JsValue::Host(HostObj::new("Mask", comp_id, layer_uid, idx.to_string())))
            }
            "Contents" => {
                let item = create_default_shape_item(uid, p_uid, p_uid2, p_uid3, match_or_name);
                let shape_name = item.name().to_string();
                layer.shapes.push(item);
                Ok(JsValue::Host(HostObj::new("ShapeGroup", comp_id, layer_uid, format!("Contents.{shape_name}"))))
            }
            _ => Err(EvalError::Runtime(format!("Cannot addProperty('{match_or_name}') to group '{group}'"))),
        }
    }

    fn eval_file_helper(&mut self, eval: &mut Evaluator, path_arg: &str) -> Result<JsValue, EvalError> {
        if self.eval_file_depth >= MAX_INCLUDE_DEPTH {
            return Err(EvalError::Runtime(format!("Maximum $.evalFile nesting depth ({MAX_INCLUDE_DEPTH}) exceeded")));
        }
        let target = Path::new(path_arg);
        let mut candidates = Vec::new();
        if target.is_absolute() {
            candidates.push(target.to_path_buf());
        } else {
            if let Some(ref sdir) = self.script_dir {
                candidates.push(sdir.join(target));
            }
            if let Some(ref pdir) = self.project_dir {
                candidates.push(pdir.join(target));
            }
            if candidates.is_empty() {
                candidates.push(target.to_path_buf());
            }
        }

        let mut loaded: Option<(PathBuf, String)> = None;
        let mut last_err = format!("File '{path_arg}' not found");
        for cand in candidates {
            let checked = match self.io.check_read(&cand) {
                Ok(p) => p,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            };
            if checked.is_file() {
                let content = self.io.read_to_string(&checked).map_err(EvalError::Runtime)?;
                loaded = Some((checked, content));
                break;
            }
        }
        let (resolved_path, content) = loaded.ok_or(EvalError::Runtime(last_err))?;
        self.included_files.push(resolved_path.clone());

        let child_dir = resolved_path.parent().map(Path::to_path_buf);
        let mut pre = Preprocessor::new(self.io, self.project_dir.as_deref());
        let prep = pre.preprocess_root(&content, child_dir.as_deref()).map_err(EvalError::Runtime)?;
        self.included_files.extend(prep.included_files);

        let sub_prog = parse_program(&prep.source).map_err(|e| {
            EvalError::Runtime(format!("Syntax error in {}:{}:{}: {}", resolved_path.display(), e.span.line, e.span.col, e.message))
        })?;

        let prev_dir = self.script_dir.clone();
        self.script_dir = child_dir;
        self.eval_file_depth += 1;
        let res = eval.exec_program(&sub_prog, self);
        self.eval_file_depth -= 1;
        self.script_dir = prev_dir;
        res
    }

    fn trigger_ui_callback(&mut self, eval: &mut Evaluator, win_id: u64, node_id: u64, event: &str) -> Result<JsValue, EvalError> {
        let Some(cb) = self.ui_callbacks.get(&(win_id, node_id, event.to_string())).cloned() else {
            return Ok(JsValue::Undefined);
        };
        let this_widget = JsValue::Host(HostObj::new("ScriptUI", win_id, node_id, ""));
        eval.invoke_value(&cb, &this_widget, &[], self)
    }
}

impl HostBridge for ScriptHost<'_> {
    fn call_native(&mut self, _eval: &mut Evaluator, fn_id: u32, _this_val: &JsValue, args: &[JsValue]) -> Result<JsValue, EvalError> {
        match fn_id {
            FN_ALERT => {
                let msg = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                self.alerts.push(msg);
                Ok(JsValue::Undefined)
            }
            FN_CONFIRM => {
                let msg = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                self.alerts.push(msg);
                Ok(JsValue::Bool(true))
            }
            FN_PROMPT => {
                let default_val = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                Ok(JsValue::String(default_val))
            }
            FN_CTOR_WINDOW => {
                let type_or_res = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "palette".to_string());
                let title = args.get(1).and_then(|v| if matches!(v, JsValue::Undefined | JsValue::Null) { None } else { Some(v.to_js_string()) });
                let bounds = args.get(2).and_then(|v| v.as_num_vec()).and_then(|vec| ScriptUiBounds::from_slice(&vec));
                let resizeable = args
                    .get(3)
                    .and_then(|v| if let JsValue::Object(o) = v { o.borrow().get("resizeable").map(|b| b.is_truthy()) } else { None })
                    .unwrap_or(false);
                let (win_id, root_id) = self.ui.create_window(&type_or_res, title.as_deref(), bounds, resizeable).map_err(EvalError::Runtime)?;
                Ok(JsValue::Host(HostObj::new("ScriptUI", win_id, root_id, "window")))
            }
            FN_CTOR_FILE => {
                let path = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let id = self.next_file_id;
                self.next_file_id += 1;
                self.files.insert(
                    id,
                    OpenFileState {
                        path: PathBuf::from(&path),
                        mode: String::new(),
                        read_buf: String::new(),
                        read_pos: 0,
                        write_buf: String::new(),
                        is_open: false,
                    },
                );
                Ok(JsValue::Host(HostObj::new("File", id, 0, path)))
            }
            FN_CTOR_FOLDER => {
                let path = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                Ok(JsValue::Host(HostObj::new("Folder", 0, 0, path)))
            }
            FN_CTOR_KEYFRAME_EASE => {
                let speed = args.first().map(|v| v.to_number()).unwrap_or(0.0);
                let influence = args.get(1).map(|v| v.to_number()).unwrap_or(33.333333);
                let mut o = JsObject::new();
                o.set("speed", JsValue::Number(speed));
                o.set("influence", JsValue::Number(influence));
                Ok(JsValue::object(o))
            }
            FN_CTOR_TEXT_DOC => {
                let text = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let mut o = JsObject::new();
                o.set("text", JsValue::String(text));
                o.set("fontSize", JsValue::Number(72.0));
                o.set("font", JsValue::String("Sans".to_string()));
                o.set("fillColor", JsValue::from_f64_slice(&[1.0, 1.0, 1.0]));
                o.set("tracking", JsValue::Number(0.0));
                Ok(JsValue::object(o))
            }
            FN_CTOR_SHAPE => {
                let mut o = JsObject::new();
                o.set("vertices", JsValue::array(Vec::new()));
                o.set("inTangents", JsValue::array(Vec::new()));
                o.set("outTangents", JsValue::array(Vec::new()));
                o.set("closed", JsValue::Bool(true));
                Ok(JsValue::object(o))
            }
            FN_CTOR_BRIDGETALK => Ok(JsValue::Host(HostObj::new("BridgeTalk", 0, 0, ""))),
            _ => Err(EvalError::Runtime(format!("Unknown script function id {fn_id}"))),
        }
    }

    fn get_host_prop(&mut self, _eval: &mut Evaluator, obj: &HostObj, key: &str) -> Result<Option<JsValue>, EvalError> {
        match obj.tag {
            "App" => {
                let val = match key {
                    "version" => JsValue::String("0.1.0".to_string()),
                    "buildName" => JsValue::String("RattleFX 0.1.0".to_string()),
                    "language" => JsValue::String("en_US".to_string()),
                    "project" => JsValue::Host(HostObj::new("Project", 0, 0, "")),
                    "settings" => JsValue::Host(HostObj::new("Settings", 0, 0, "")),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Project" => {
                let val = match key {
                    "items" => JsValue::Host(HostObj::new("Items", 0, 0, "")),
                    "numItems" => JsValue::Number(self.project.items.len() as f64),
                    "activeItem" => self
                        .project
                        .active_comp()
                        .map(|c| JsValue::Host(HostObj::new("CompItem", c.id, 0, "")))
                        .unwrap_or(JsValue::Null),
                    "renderQueue" => JsValue::Host(HostObj::new("RenderQueue", 0, 0, "")),
                    "bitsPerChannel" => JsValue::Number(self.project.bits_per_channel as f64),
                    "file" => self
                        .project
                        .file_path
                        .as_ref()
                        .map(|p| JsValue::Host(HostObj::new("File", 0, 0, p.display().to_string())))
                        .unwrap_or(JsValue::Null),
                    "selection" => {
                        let items: Vec<JsValue> = self
                            .project
                            .active_comp()
                            .map(|c| vec![JsValue::Host(HostObj::new("CompItem", c.id, 0, ""))])
                            .unwrap_or_default();
                        JsValue::array(items)
                    }
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Items" => {
                if key == "length" {
                    return Ok(Some(JsValue::Number(self.project.items.len() as f64)));
                }
                if let Ok(idx) = key.parse::<usize>()
                    && idx >= 1
                    && idx <= self.project.items.len()
                {
                    return Ok(Some(project_item_to_host(&self.project.items[idx - 1])));
                }
                Ok(None)
            }
            "CompItem" => {
                let Some(comp) = self.project.comp_by_id(obj.id) else {
                    return Ok(None);
                };
                let val = match key {
                    "id" => JsValue::Number(comp.id as f64),
                    "name" => JsValue::String(comp.name.clone()),
                    "width" => JsValue::Number(comp.width as f64),
                    "height" => JsValue::Number(comp.height as f64),
                    "pixelAspect" => JsValue::Number(comp.pixel_aspect),
                    "duration" => JsValue::Number(comp.duration),
                    "frameRate" => JsValue::Number(comp.frame_rate.as_f64()),
                    "frameDuration" => JsValue::Number(comp.frame_rate.frame_duration()),
                    "bgColor" => JsValue::from_f64_slice(&comp.bg_color[..3]),
                    "workAreaStart" => JsValue::Number(comp.work_area_start),
                    "workAreaDuration" => JsValue::Number(comp.work_area_duration),
                    "numLayers" => JsValue::Number(comp.layers.len() as f64),
                    "layers" => JsValue::Host(HostObj::new("Layers", comp.id, 0, "")),
                    "typeName" => JsValue::String("Composition".to_string()),
                    "comment" => JsValue::String(comp.comment.clone()),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "FolderItem" | "FootageItem" | "SolidItem" => {
                let Some(it) = self.project.item_by_id(obj.id) else {
                    return Ok(None);
                };
                let val = match key {
                    "id" => JsValue::Number(it.id() as f64),
                    "name" => JsValue::String(it.name().to_string()),
                    "typeName" => JsValue::String(it.kind_name().to_string()),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Layers" => {
                let Some(comp) = self.project.comp_by_id(obj.id) else {
                    return Ok(None);
                };
                if key == "length" {
                    return Ok(Some(JsValue::Number(comp.layers.len() as f64)));
                }
                if let Ok(idx) = key.parse::<usize>()
                    && idx >= 1
                    && idx <= comp.layers.len()
                {
                    return Ok(Some(JsValue::Host(HostObj::new("Layer", comp.id, comp.layers[idx - 1].uid, ""))));
                }
                Ok(None)
            }
            "Layer" => {
                let Some(comp) = self.project.comp_by_id(obj.id) else {
                    return Ok(None);
                };
                let Some(pos) = comp.layers.iter().position(|l| l.uid == obj.sub_id) else {
                    return Ok(None);
                };
                let layer = &comp.layers[pos];
                let val = match key {
                    "name" => JsValue::String(layer.name.clone()),
                    "index" => JsValue::Number((pos + 1) as f64),
                    "enabled" => JsValue::Bool(layer.enabled),
                    "solo" => JsValue::Bool(layer.solo),
                    "locked" => JsValue::Bool(layer.locked),
                    "shy" => JsValue::Bool(layer.shy),
                    "threeDLayer" => JsValue::Bool(layer.is_3d),
                    "adjustmentLayer" => JsValue::Bool(layer.adjustment_layer),
                    "guideLayer" => JsValue::Bool(layer.guide_layer),
                    "motionBlur" => JsValue::Bool(layer.motion_blur),
                    "inPoint" => JsValue::Number(layer.in_point),
                    "outPoint" => JsValue::Number(layer.out_point),
                    "startTime" => JsValue::Number(layer.start_time),
                    "stretch" => JsValue::Number(layer.time_stretch),
                    "label" => JsValue::Number(layer.label as f64),
                    "comment" => JsValue::String(layer.comment.clone()),
                    "parent" => layer
                        .parent_id
                        .map(|pid| JsValue::Host(HostObj::new("Layer", comp.id, pid, "")))
                        .unwrap_or(JsValue::Null),
                    "transform" => JsValue::Host(HostObj::new("PropGroup", comp.id, layer.uid, "Transform")),
                    "effect" => JsValue::Host(HostObj::new("PropGroup", comp.id, layer.uid, "Effects")),
                    "mask" => JsValue::Host(HostObj::new("PropGroup", comp.id, layer.uid, "Masks")),
                    "anchorPoint" => JsValue::Host(HostObj::new("Property", comp.id, layer.uid, "transform:1")),
                    "position" => JsValue::Host(HostObj::new("Property", comp.id, layer.uid, "transform:2")),
                    "scale" => JsValue::Host(HostObj::new("Property", comp.id, layer.uid, "transform:6")),
                    "rotation" => JsValue::Host(HostObj::new("Property", comp.id, layer.uid, "transform:10")),
                    "opacity" => JsValue::Host(HostObj::new("Property", comp.id, layer.uid, "transform:11")),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "PropGroup" => {
                let Some(layer) = self.project.comp_by_id(obj.id).and_then(|c| c.layer_by_id(obj.sub_id)) else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(obj.aux.clone()),
                    "numProperties" => {
                        let count = match obj.aux.as_str() {
                            "Effects" => layer.effects.len(),
                            "Masks" => layer.masks.len(),
                            "Transform" => 11,
                            "Contents" => layer.shapes.len(),
                            _ => 0,
                        };
                        JsValue::Number(count as f64)
                    }
                    _ => {
                        if obj.aux == "Transform"
                            && let Some(spec) = transform_spec_by_name(&normalize_key(key))
                        {
                            JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, spec))
                        } else {
                            return Ok(None);
                        }
                    }
                };
                Ok(Some(val))
            }
            "Effect" => {
                let eff_idx: usize = obj.aux.parse().ok().unwrap_or(usize::MAX);
                let Some(eff) = self
                    .project
                    .comp_by_id(obj.id)
                    .and_then(|c| c.layer_by_id(obj.sub_id))
                    .and_then(|l| l.effects.get(eff_idx))
                else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(eff.name.clone()),
                    "matchName" => JsValue::String(eff.effect_id.clone()),
                    "enabled" | "active" => JsValue::Bool(eff.enabled),
                    "numProperties" => JsValue::Number(eff.params.len() as f64),
                    "propertyIndex" => JsValue::Number((eff_idx + 1) as f64),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Mask" => {
                let mask_idx: usize = obj.aux.parse().ok().unwrap_or(usize::MAX);
                let Some(mask) = self
                    .project
                    .comp_by_id(obj.id)
                    .and_then(|c| c.layer_by_id(obj.sub_id))
                    .and_then(|l| l.masks.get(mask_idx))
                else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(mask.name.clone()),
                    "inverted" => JsValue::Bool(mask.inverted),
                    "locked" => JsValue::Bool(mask.locked),
                    "maskPath" => JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("mask:{mask_idx}:0"))),
                    "maskFeather" => JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("mask:{mask_idx}:1"))),
                    "maskOpacity" => JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("mask:{mask_idx}:2"))),
                    "maskExpansion" => JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("mask:{mask_idx}:3"))),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Property" => {
                let Some(prop) = self.resolve_prop_ref(obj.id, obj.sub_id, &obj.aux) else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(prop.name.clone()),
                    "matchName" => JsValue::String(prop.match_name.clone()),
                    "value" => prop_value_to_js(&prop.value),
                    "numKeys" => JsValue::Number(prop.keyframes.len() as f64),
                    "expression" => JsValue::String(prop.expression.clone().unwrap_or_default()),
                    "expressionEnabled" => JsValue::Bool(prop.expression_enabled),
                    "canSetExpression" => JsValue::Bool(true),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "RenderQueue" => {
                let val = match key {
                    "items" => JsValue::Host(HostObj::new("RenderQueueItems", 0, 0, "")),
                    "numItems" => JsValue::Number(self.project.render_queue.len() as f64),
                    "rendering" => JsValue::Bool(false),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "RenderQueueItems" => {
                if key == "length" {
                    return Ok(Some(JsValue::Number(self.project.render_queue.len() as f64)));
                }
                if let Ok(idx) = key.parse::<usize>()
                    && idx >= 1
                    && idx <= self.project.render_queue.len()
                {
                    let id = self.project.render_queue[idx - 1].id;
                    return Ok(Some(JsValue::Host(HostObj::new("RenderQueueItem", id, 0, ""))));
                }
                Ok(None)
            }
            "RenderQueueItem" => {
                let Some(rq) = self.project.render_queue.iter().find(|r| r.id == obj.id) else {
                    return Ok(None);
                };
                let val = match key {
                    "comp" => JsValue::Host(HostObj::new("CompItem", rq.comp_id, 0, "")),
                    "numOutputModules" => JsValue::Number(rq.output_modules.len() as f64),
                    "status" => JsValue::Number(match rq.status {
                        RenderStatus::Queued => 3015.0,
                        RenderStatus::Unqueued => 3013.0,
                        RenderStatus::Rendering => 3016.0,
                        RenderStatus::Done => 3019.0,
                        _ => 3018.0,
                    }),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "OutputModule" => {
                let Some(rq) = self.project.render_queue.iter().find(|r| r.id == obj.id) else {
                    return Ok(None);
                };
                let Some(om) = rq.output_modules.get(obj.sub_id as usize) else {
                    return Ok(None);
                };
                let val = match key {
                    "name" => JsValue::String(om.name.clone()),
                    "file" => JsValue::Host(HostObj::new("File", 0, 0, om.output_path.display().to_string())),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Dollar" => {
                let val = match key {
                    "os" => JsValue::String(std::env::consts::OS.to_string()),
                    "version" => JsValue::String("4.5.6".to_string()),
                    "fileName" => JsValue::String(
                        self.script_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "<script>".to_string()),
                    ),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "BridgeTalkCtor" => {
                let val = match key {
                    "appName" => JsValue::String("rattlefx".to_string()),
                    "appVersion" => JsValue::String("0.1.0".to_string()),
                    "appSpecifier" => JsValue::String("rattlefx-0.1.0".to_string()),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "ScriptUI" => {
                let Some(node) = self.ui.node(obj.id, obj.sub_id) else {
                    return Ok(None);
                };
                if let Some(child_id) = node.find_named_child(key) {
                    return Ok(Some(JsValue::Host(HostObj::new("ScriptUI", obj.id, child_id, ""))));
                }
                let val = match key {
                    "text" | "title" => JsValue::String(node.text.clone()),
                    "type" => JsValue::String(node.kind.as_type_str().to_string()),
                    "name" => node.name.as_ref().map(|s| JsValue::String(s.clone())).unwrap_or(JsValue::Undefined),
                    "value" => {
                        if matches!(node.kind, super::scriptui::ScriptUiKind::Checkbox | super::scriptui::ScriptUiKind::RadioButton) {
                            JsValue::Bool(node.checked)
                        } else {
                            JsValue::Number(node.value)
                        }
                    }
                    "minvalue" => JsValue::Number(node.min_value),
                    "maxvalue" => JsValue::Number(node.max_value),
                    "enabled" => JsValue::Bool(node.enabled),
                    "visible" => JsValue::Bool(node.visible),
                    "orientation" => JsValue::String(node.orientation.as_str().to_string()),
                    "spacing" => JsValue::Number(node.spacing),
                    "margins" => JsValue::from_f64_slice(&node.margins),
                    "helpTip" => JsValue::String(node.help_tip.clone()),
                    "items" => JsValue::array(node.items.iter().map(|s| JsValue::String(s.clone())).collect()),
                    "selection" => match node.selection {
                        Some(idx) => {
                            let mut sel = JsObject::new();
                            sel.set("index", JsValue::Number(idx as f64));
                            sel.set("text", JsValue::String(node.items.get(idx).cloned().unwrap_or_default()));
                            JsValue::object(sel)
                        }
                        None => JsValue::Null,
                    },
                    "children" => {
                        let list: Vec<JsValue> =
                            node.children.iter().map(|c| JsValue::Host(HostObj::new("ScriptUI", obj.id, c.id, ""))).collect();
                        JsValue::array(list)
                    }
                    "layout" => JsValue::Host(HostObj::new("ScriptUILayout", obj.id, obj.sub_id, "")),
                    "window" => {
                        let root_id = self.ui.window(obj.id).map(|w| w.root.id).unwrap_or(obj.sub_id);
                        JsValue::Host(HostObj::new("ScriptUI", obj.id, root_id, "window"))
                    }
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "File" => {
                let path = self.files.get(&obj.id).map(|f| f.path.clone()).unwrap_or_else(|| PathBuf::from(&obj.aux));
                let val = match key {
                    "fsName" | "fullName" => JsValue::String(path.display().to_string()),
                    "name" => JsValue::String(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    "exists" => JsValue::Bool(self.io.check_read(&path).is_ok_and(|p| p.exists())),
                    "parent" => JsValue::Host(HostObj::new(
                        "Folder",
                        0,
                        0,
                        path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
                    )),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            "Folder" => {
                let path = PathBuf::from(&obj.aux);
                let val = match key {
                    "fsName" | "fullName" => JsValue::String(path.display().to_string()),
                    "name" => JsValue::String(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    "exists" => JsValue::Bool(self.io.check_read(&path).is_ok_and(|p| p.is_dir())),
                    _ => return Ok(None),
                };
                Ok(Some(val))
            }
            _ => Ok(None),
        }
    }

    fn set_host_prop(&mut self, _eval: &mut Evaluator, obj: &HostObj, key: &str, value: JsValue) -> Result<bool, EvalError> {
        match obj.tag {
            "Project" => {
                if key == "bitsPerChannel" {
                    let bpc = value.to_number().round() as u8;
                    self.project.set_bits_per_channel(bpc).map_err(EvalError::Runtime)?;
                    return Ok(true);
                }
                Ok(false)
            }
            "CompItem" => {
                let Some(comp) = self.project.comp_by_id_mut(obj.id) else {
                    return Ok(false);
                };
                match key {
                    "name" => comp.name = value.to_js_string(),
                    "width" => comp.width = (value.to_number().max(1.0)) as u32,
                    "height" => comp.height = (value.to_number().max(1.0)) as u32,
                    "pixelAspect" => comp.pixel_aspect = value.to_number().max(0.01),
                    "duration" => comp.duration = value.to_number().max(0.01),
                    "frameRate" => comp.frame_rate = FrameRate::from_f64(value.to_number()),
                    "workAreaStart" => comp.work_area_start = value.to_number().max(0.0),
                    "workAreaDuration" => comp.work_area_duration = value.to_number().max(0.0),
                    "bgColor" => {
                        if let Some(v) = value.as_num_vec() {
                            comp.bg_color = [
                                v.first().copied().unwrap_or(0.0),
                                v.get(1).copied().unwrap_or(0.0),
                                v.get(2).copied().unwrap_or(0.0),
                                v.get(3).copied().unwrap_or(1.0),
                            ];
                        }
                    }
                    "comment" => comp.comment = value.to_js_string(),
                    _ => return Ok(false),
                }
                Ok(true)
            }
            "Layer" => {
                let Some(layer) = self.project.comp_by_id_mut(obj.id).and_then(|c| c.layer_by_id_mut(obj.sub_id)) else {
                    return Ok(false);
                };
                match key {
                    "name" => layer.name = value.to_js_string(),
                    "enabled" => layer.enabled = value.is_truthy(),
                    "solo" => layer.solo = value.is_truthy(),
                    "locked" => layer.locked = value.is_truthy(),
                    "shy" => layer.shy = value.is_truthy(),
                    "threeDLayer" => layer.is_3d = value.is_truthy(),
                    "adjustmentLayer" => layer.adjustment_layer = value.is_truthy(),
                    "guideLayer" => layer.guide_layer = value.is_truthy(),
                    "motionBlur" => layer.motion_blur = value.is_truthy(),
                    "inPoint" => layer.in_point = value.to_number(),
                    "outPoint" => layer.out_point = value.to_number(),
                    "startTime" => layer.start_time = value.to_number(),
                    "stretch" => layer.time_stretch = value.to_number(),
                    "label" => layer.label = value.to_number().clamp(0.0, 16.0) as u8,
                    "comment" => layer.comment = value.to_js_string(),
                    "parent" => {
                        layer.parent_id = match value {
                            JsValue::Host(h) if h.tag == "Layer" => Some(h.sub_id),
                            _ => None,
                        };
                    }
                    _ => return Ok(false),
                }
                Ok(true)
            }
            "Effect" => {
                let eff_idx: usize = obj.aux.parse().ok().unwrap_or(usize::MAX);
                let Some(eff) = self
                    .project
                    .comp_by_id_mut(obj.id)
                    .and_then(|c| c.layer_by_id_mut(obj.sub_id))
                    .and_then(|l| l.effects.get_mut(eff_idx))
                else {
                    return Ok(false);
                };
                match key {
                    "name" => eff.name = value.to_js_string(),
                    "enabled" => eff.enabled = value.is_truthy(),
                    _ => return Ok(false),
                }
                Ok(true)
            }
            "Property" => {
                let Some(prop) = self.resolve_prop_mut(obj.id, obj.sub_id, &obj.aux) else {
                    return Ok(false);
                };
                match key {
                    "expression" => {
                        let s = value.to_js_string();
                        if s.is_empty() {
                            prop.expression = None;
                            prop.expression_enabled = false;
                        } else {
                            prop.expression = Some(s);
                            prop.expression_enabled = true;
                        }
                        Ok(true)
                    }
                    "expressionEnabled" => {
                        prop.expression_enabled = value.is_truthy();
                        Ok(true)
                    }
                    _ => Ok(false),
                }
            }
            "OutputModule" => {
                if key == "file" {
                    let path_str = match value {
                        JsValue::Host(h) if h.tag == "File" => h.aux,
                        other => other.to_js_string(),
                    };
                    if let Some(om) = self
                        .project
                        .render_queue
                        .iter_mut()
                        .find(|r| r.id == obj.id)
                        .and_then(|r| r.output_modules.get_mut(obj.sub_id as usize))
                    {
                        om.output_path = PathBuf::from(path_str);
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            "ScriptUI" => {
                if matches!(key, "onClick" | "onChange" | "onChanging" | "onResize" | "onResizing" | "onDraw" | "onShow" | "onClose") {
                    self.ui.set_callback_flag(obj.id, obj.sub_id, key);
                    self.ui_callbacks.insert((obj.id, obj.sub_id, key.to_string()), value);
                    return Ok(true);
                }
                let Some(node) = self.ui.node_mut(obj.id, obj.sub_id) else {
                    return Ok(false);
                };
                match key {
                    "text" | "title" => {
                        let t = value.to_js_string();
                        node.text = t.clone();
                        if obj.aux == "window"
                            && let Some(w) = self.ui.window_mut(obj.id)
                        {
                            w.title = t;
                        }
                    }
                    "value" => {
                        if let JsValue::Bool(b) = value {
                            node.checked = b;
                            node.value = if b { 1.0 } else { 0.0 };
                        } else {
                            let n = value.to_number();
                            node.value = n;
                            node.checked = n != 0.0;
                        }
                    }
                    "minvalue" => node.min_value = value.to_number(),
                    "maxvalue" => node.max_value = value.to_number(),
                    "enabled" => node.enabled = value.is_truthy(),
                    "visible" => node.visible = value.is_truthy(),
                    "orientation" => node.orientation = ScriptUiOrientation::from_str_loose(&value.to_js_string()),
                    "spacing" => node.spacing = value.to_number(),
                    "margins" => {
                        if let Some(v) = value.as_num_vec() {
                            if v.len() == 4 {
                                node.margins = [v[0], v[1], v[2], v[3]];
                            } else if v.len() == 1 {
                                node.margins = [v[0]; 4];
                            }
                        }
                    }
                    "alignChildren" => {
                        if let JsValue::Array(arr) = value {
                            let b = arr.borrow();
                            if let Some(a) = b.first() {
                                node.align_children[0] = a.to_js_string();
                            }
                            if let Some(c) = b.get(1) {
                                node.align_children[1] = c.to_js_string();
                            }
                        } else {
                            let s = value.to_js_string();
                            node.align_children = [s.clone(), s];
                        }
                    }
                    "preferredSize" | "size" => {
                        if let Some(v) = value.as_num_vec()
                            && v.len() >= 2
                        {
                            node.preferred_size = Some([v[0], v[1]]);
                        }
                    }
                    "bounds" => {
                        if let Some(v) = value.as_num_vec() {
                            node.bounds = ScriptUiBounds::from_slice(&v);
                        }
                    }
                    "selection" => {
                        if matches!(value, JsValue::Null | JsValue::Undefined) {
                            node.selection = None;
                        } else {
                            let idx = value.to_number().max(0.0) as usize;
                            node.selection = Some(idx);
                        }
                    }
                    "helpTip" => node.help_tip = value.to_js_string(),
                    _ => return Ok(false),
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn call_host_obj(&mut self, _eval: &mut Evaluator, obj: &HostObj, args: &[JsValue], is_new: bool) -> Result<JsValue, EvalError> {
        match obj.tag {
            "BridgeTalkCtor" if is_new => Ok(JsValue::Host(HostObj::new("BridgeTalk", 0, 0, ""))),
            "Layer" => {
                let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                self.resolve_layer_child_script(obj.id, obj.sub_id, &sel)
            }
            "PropGroup" => {
                let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                self.resolve_group_child_script(obj.id, obj.sub_id, &obj.aux, &sel)
            }
            "Effect" => {
                let eff_idx: usize = obj.aux.parse().map_err(|_| EvalError::Runtime("Invalid effect handle".to_string()))?;
                let layer = self
                    .project
                    .comp_by_id(obj.id)
                    .and_then(|c| c.layer_by_id(obj.sub_id))
                    .ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;
                let eff = layer.effects.get(eff_idx).ok_or_else(|| EvalError::Runtime("Effect not found".to_string()))?;
                let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                let p_idx = match sel {
                    JsValue::Number(n) => {
                        let i = n.round() as i64;
                        if i < 1 || (i as usize) > eff.params.len() {
                            return Err(EvalError::Runtime(format!("Effect param index {i} out of range")));
                        }
                        (i - 1) as usize
                    }
                    JsValue::String(s) => {
                        let key = normalize_key(&s);
                        eff.params
                            .iter()
                            .position(|p| p.name == s || p.match_name == s || normalize_key(&p.name) == key || normalize_key(&p.match_name) == key)
                            .ok_or_else(|| EvalError::Runtime(format!("Effect param '{s}' not found")))?
                    }
                    _ => return Err(EvalError::Runtime("Invalid effect param selector".to_string())),
                };
                Ok(JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("effect:{eff_idx}:{p_idx}"))))
            }
            "Mask" => {
                let mask_idx: usize = obj.aux.parse().map_err(|_| EvalError::Runtime("Invalid mask handle".to_string()))?;
                let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                let p_idx = match sel {
                    JsValue::Number(n) => (n.round() as usize).saturating_sub(1).min(3),
                    JsValue::String(s) => match normalize_key(&s).as_str() {
                        "maskpath" | "path" | "shape" => 0,
                        "maskfeather" | "feather" => 1,
                        "maskopacity" | "opacity" => 2,
                        "maskexpansion" | "expansion" | "offset" => 3,
                        _ => return Err(EvalError::Runtime(format!("Mask property '{s}' not found"))),
                    },
                    _ => return Err(EvalError::Runtime("Invalid mask property selector".to_string())),
                };
                Ok(JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("mask:{mask_idx}:{p_idx}"))))
            }
            "ShapeGroup" => {
                let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let full_path = format!("{}.{sel}", obj.aux);
                Ok(JsValue::Host(HostObj::new("Property", obj.id, obj.sub_id, format!("path:{full_path}"))))
            }
            _ => Err(EvalError::Runtime(format!("Object '{}' is not callable", obj.tag))),
        }
    }

    fn call_host_method(&mut self, eval: &mut Evaluator, obj: &HostObj, method: &str, args: &[JsValue]) -> Result<Option<JsValue>, EvalError> {
        match obj.tag {
            "App" => match method {
                "beginUndoGroup" => {
                    let name = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "Script Action".to_string());
                    self.undo_groups.push(name);
                    Ok(Some(JsValue::Undefined))
                }
                "endUndoGroup" | "activate" | "beginSuppressDialogs" | "endSuppressDialogs" => Ok(Some(JsValue::Undefined)),
                "executeCommand" => Ok(Some(JsValue::Bool(false))),
                "newProject" => {
                    *self.project = Project::new("Untitled Project");
                    Ok(Some(JsValue::Host(HostObj::new("Project", 0, 0, ""))))
                }
                "scheduleTask" => {
                    let active_count = self.tasks.iter().filter(|t| !t.cancelled).count();
                    if active_count >= MAX_SCHEDULED_TASKS {
                        return Err(EvalError::Runtime(format!(
                            "app.scheduleTask limit exceeded: maximum {MAX_SCHEDULED_TASKS} pending tasks allowed"
                        )));
                    }
                    let code = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let raw_delay = args.get(1).map(|v| v.to_number().max(0.0) as u64).unwrap_or(MIN_TASK_DELAY_MS);
                    let delay_ms = raw_delay.max(MIN_TASK_DELAY_MS);
                    let repeat = args.get(2).map(|v| v.is_truthy()).unwrap_or(false);
                    let id = self.next_task_id;
                    self.next_task_id += 1;
                    self.tasks.push(ScheduledTask { id, code, delay_ms, repeat, cancelled: false });
                    Ok(Some(JsValue::Number(id as f64)))
                }
                "cancelTask" => {
                    let id = args.first().map(|v| v.to_number() as u64).unwrap_or(0);
                    if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
                        t.cancelled = true;
                    }
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "Settings" => match method {
                "haveSetting" => {
                    let k = (
                        args.first().map(|v| v.to_js_string()).unwrap_or_default(),
                        args.get(1).map(|v| v.to_js_string()).unwrap_or_default(),
                    );
                    Ok(Some(JsValue::Bool(self.settings.contains_key(&k))))
                }
                "getSetting" => {
                    let k = (
                        args.first().map(|v| v.to_js_string()).unwrap_or_default(),
                        args.get(1).map(|v| v.to_js_string()).unwrap_or_default(),
                    );
                    Ok(Some(JsValue::String(self.settings.get(&k).cloned().unwrap_or_default())))
                }
                "saveSetting" => {
                    let k = (
                        args.first().map(|v| v.to_js_string()).unwrap_or_default(),
                        args.get(1).map(|v| v.to_js_string()).unwrap_or_default(),
                    );
                    let v = args.get(2).map(|v| v.to_js_string()).unwrap_or_default();
                    self.settings.insert(k, v);
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "Project" => match method {
                "item" => {
                    let idx = args.first().map(|v| v.to_number().round() as i64).unwrap_or(0);
                    if idx < 1 || (idx as usize) > self.project.items.len() {
                        return Err(EvalError::Runtime(format!("Project item index {idx} out of range")));
                    }
                    Ok(Some(project_item_to_host(&self.project.items[(idx - 1) as usize])))
                }
                _ => Ok(None),
            },
            "Items" => match method {
                "addComp" => {
                    let name = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "Comp 1".to_string());
                    let w = args.get(1).map(|v| v.to_number().max(1.0) as u32).unwrap_or(1920);
                    let h = args.get(2).map(|v| v.to_number().max(1.0) as u32).unwrap_or(1080);
                    let pa = args.get(3).map(|v| v.to_number().max(0.01)).unwrap_or(1.0);
                    let dur = args.get(4).map(|v| v.to_number().max(0.01)).unwrap_or(10.0);
                    let fps = FrameRate::from_f64(args.get(5).map(|v| v.to_number()).unwrap_or(30.0));
                    let id = self.project.create_comp(name, w, h, fps, dur);
                    if let Some(c) = self.project.comp_by_id_mut(id) {
                        c.pixel_aspect = pa;
                    }
                    self.project.active_comp_id = Some(id);
                    Ok(Some(JsValue::Host(HostObj::new("CompItem", id, 0, ""))))
                }
                "addFolder" => {
                    let name = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "Folder".to_string());
                    let id = self.project.alloc_uid();
                    self.project.add_item(ProjectItem::Folder(FolderItem { id, name, children: Vec::new(), comment: String::new(), label: 2 }));
                    Ok(Some(JsValue::Host(HostObj::new("FolderItem", id, 0, ""))))
                }
                "item" => {
                    let idx = args.first().map(|v| v.to_number().round() as i64).unwrap_or(0);
                    if idx < 1 || (idx as usize) > self.project.items.len() {
                        return Err(EvalError::Runtime(format!("Item index {idx} out of range")));
                    }
                    Ok(Some(project_item_to_host(&self.project.items[(idx - 1) as usize])))
                }
                _ => Ok(None),
            },
            "CompItem" => match method {
                "layer" => {
                    let comp = self.project.comp_by_id(obj.id).ok_or_else(|| EvalError::Runtime("Comp not found".to_string()))?;
                    let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                    let layer = match sel {
                        JsValue::Number(n) => {
                            let i = n.round() as i64;
                            if i < 1 || (i as usize) > comp.layers.len() {
                                return Err(EvalError::Runtime(format!("Layer index {i} out of range")));
                            }
                            &comp.layers[(i - 1) as usize]
                        }
                        JsValue::String(name) => comp.layer_by_name(&name).ok_or_else(|| EvalError::Runtime(format!("Layer '{name}' not found")))?,
                        _ => return Err(EvalError::Runtime("Invalid layer selector".to_string())),
                    };
                    Ok(Some(JsValue::Host(HostObj::new("Layer", comp.id, layer.uid, ""))))
                }
                "remove" => {
                    self.project.remove_item(obj.id);
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "Layers" => {
                let comp_id = obj.id;
                let (cw, ch, cdur) = self
                    .project
                    .comp_by_id(comp_id)
                    .map(|c| (c.width, c.height, c.duration))
                    .ok_or_else(|| EvalError::Runtime("Comp not found".to_string()))?;

                match method {
                    "byName" => {
                        let name = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        let res = self
                            .project
                            .comp_by_id(comp_id)
                            .and_then(|c| c.layer_by_name(&name))
                            .map(|l| JsValue::Host(HostObj::new("Layer", comp_id, l.uid, "")))
                            .unwrap_or(JsValue::Null);
                        Ok(Some(res))
                    }
                    "addSolid" => {
                        let col = args.first().and_then(|v| v.as_num_vec()).unwrap_or_else(|| vec![1.0, 1.0, 1.0]);
                        let rgba = [
                            col.first().copied().unwrap_or(0.0),
                            col.get(1).copied().unwrap_or(0.0),
                            col.get(2).copied().unwrap_or(0.0),
                            col.get(3).copied().unwrap_or(1.0),
                        ];
                        let name = args.get(1).map(|v| v.to_js_string()).unwrap_or_else(|| "Solid".to_string());
                        let w = args.get(2).map(|v| v.to_number().max(1.0) as u32).unwrap_or(cw);
                        let h = args.get(3).map(|v| v.to_number().max(1.0) as u32).unwrap_or(ch);
                        let dur = args.get(5).and_then(|v| if matches!(v, JsValue::Undefined) { None } else { Some(v.to_number()) }).unwrap_or(cdur);
                        let uid = self.project.alloc_uid();
                        let mut layer = Layer::new_solid(uid, name, w, h, rgba, dur);
                        layer.transform.position.value = PropValue::Vec3([cw as f64 * 0.5, ch as f64 * 0.5, 0.0]);
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    "addText" | "addBoxText" => {
                        let (box_sz, txt) = if method == "addBoxText" {
                            let sz = args.first().and_then(|v| v.as_num_vec()).map(|v| [v.first().copied().unwrap_or(400.0), v.get(1).copied().unwrap_or(200.0)]);
                            let t = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                            (sz, t)
                        } else {
                            let t = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                            (None, t)
                        };
                        let uid = self.project.alloc_uid();
                        let layer_name = if txt.is_empty() { "Text Layer".to_string() } else { txt.clone() };
                        let mut layer = Layer::new_text(uid, layer_name, txt, cw, ch, cdur);
                        if let (Some(sz), Some(td)) = (box_sz, layer.text.as_mut()) {
                            td.box_size = Some(sz);
                        }
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    "addNull" => {
                        let dur = args.first().and_then(|v| if matches!(v, JsValue::Undefined) { None } else { Some(v.to_number()) }).unwrap_or(cdur);
                        let uid = self.project.alloc_uid();
                        let num = self.project.comp_by_id(comp_id).unwrap().layers.len() + 1;
                        let layer = Layer::new_null(uid, format!("Null {num}"), cw, ch, dur);
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    "addShape" => {
                        let uid = self.project.alloc_uid();
                        let num = self.project.comp_by_id(comp_id).unwrap().layers.len() + 1;
                        let layer = Layer::new_shape(uid, format!("Shape Layer {num}"), cw, ch, cdur);
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    "addCamera" => {
                        let name = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "Camera 1".to_string());
                        let uid = self.project.alloc_uid();
                        let mut layer = Layer::new_camera(uid, name, cw, ch, cdur);
                        if let Some(center) = args.get(1).and_then(|v| v.as_num_vec())
                            && let Some(ref mut cam) = layer.camera
                        {
                            cam.point_of_interest.value = PropValue::Vec3([
                                center.first().copied().unwrap_or(cw as f64 * 0.5),
                                center.get(1).copied().unwrap_or(ch as f64 * 0.5),
                                0.0,
                            ]);
                        }
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    "addLight" => {
                        let name = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "Light 1".to_string());
                        let uid = self.project.alloc_uid();
                        let mut layer = Layer::new_light(uid, name, LightKind::Point, cw, ch, cdur);
                        if let Some(center) = args.get(1).and_then(|v| v.as_num_vec()) {
                            layer.transform.position.value = PropValue::Vec3([
                                center.first().copied().unwrap_or(cw as f64 * 0.5),
                                center.get(1).copied().unwrap_or(ch as f64 * 0.5),
                                -500.0,
                            ]);
                        }
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    "add" => {
                        let Some(JsValue::Host(item_h)) = args.first() else {
                            return Err(EvalError::Runtime("layers.add() requires a CompItem or FootageItem".to_string()));
                        };
                        let dur = args.get(1).and_then(|v| if matches!(v, JsValue::Undefined) { None } else { Some(v.to_number()) }).unwrap_or(cdur);
                        let item_name = self.project.item_by_id(item_h.id).map(|i| i.name().to_string()).unwrap_or_else(|| "Item".to_string());
                        let uid = self.project.alloc_uid();
                        let layer = if item_h.tag == "CompItem" {
                            Layer::new_precomp(uid, item_name, item_h.id, cw, ch, dur)
                        } else {
                            Layer::new_footage(uid, item_name, item_h.id, cw, ch, dur)
                        };
                        self.project.comp_by_id_mut(comp_id).unwrap().layers.insert(0, layer);
                        Ok(Some(JsValue::Host(HostObj::new("Layer", comp_id, uid, ""))))
                    }
                    _ => Ok(None),
                }
            }
            "Layer" => match method {
                "property" => {
                    let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                    Ok(Some(self.resolve_layer_child_script(obj.id, obj.sub_id, &sel)?))
                }
                "effect" => {
                    let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                    Ok(Some(self.resolve_group_child_script(obj.id, obj.sub_id, "Effects", &sel)?))
                }
                "mask" => {
                    let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                    Ok(Some(self.resolve_group_child_script(obj.id, obj.sub_id, "Masks", &sel)?))
                }
                "duplicate" => {
                    let new_uid = self.project.alloc_uid();
                    let comp = self.project.comp_by_id_mut(obj.id).ok_or_else(|| EvalError::Runtime("Comp not found".to_string()))?;
                    let idx = comp.layers.iter().position(|l| l.uid == obj.sub_id).ok_or_else(|| EvalError::Runtime("Layer not found".to_string()))?;
                    let mut dup = comp.layers[idx].clone();
                    dup.uid = new_uid;
                    dup.name = format!("{} 2", dup.name);
                    comp.layers.insert(idx, dup);
                    Ok(Some(JsValue::Host(HostObj::new("Layer", obj.id, new_uid, ""))))
                }
                "remove" => {
                    if let Some(comp) = self.project.comp_by_id_mut(obj.id) {
                        comp.layers.retain(|l| l.uid != obj.sub_id);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "moveToBeginning" => {
                    if let Some(comp) = self.project.comp_by_id_mut(obj.id)
                        && let Some(idx) = comp.layers.iter().position(|l| l.uid == obj.sub_id)
                    {
                        let l = comp.layers.remove(idx);
                        comp.layers.insert(0, l);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "moveToEnd" => {
                    if let Some(comp) = self.project.comp_by_id_mut(obj.id)
                        && let Some(idx) = comp.layers.iter().position(|l| l.uid == obj.sub_id)
                    {
                        let l = comp.layers.remove(idx);
                        comp.layers.push(l);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "moveBefore" | "moveAfter" => {
                    if let Some(JsValue::Host(other)) = args.first()
                        && let Some(comp) = self.project.comp_by_id_mut(obj.id)
                        && let Some(src_i) = comp.layers.iter().position(|l| l.uid == obj.sub_id)
                    {
                        let l = comp.layers.remove(src_i);
                        if let Some(dst_i) = comp.layers.iter().position(|x| x.uid == other.sub_id) {
                            let pos = if method == "moveBefore" { dst_i } else { dst_i + 1 };
                            comp.layers.insert(pos, l);
                        } else {
                            comp.layers.push(l);
                        }
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "addToMotionGraphicsTemplate" | "addToMotionGraphicsTemplateAs" => {
                    let custom = args.get(1).map(|v| v.to_js_string()).unwrap_or_else(|| "Layer".to_string());
                    self.essential_graphics.push((format!("layer:{}", obj.sub_id), custom));
                    Ok(Some(JsValue::Bool(true)))
                }
                _ => Ok(None),
            },
            "PropGroup" => match method {
                "property" => {
                    let sel = args.first().cloned().unwrap_or(JsValue::Undefined);
                    Ok(Some(self.resolve_group_child_script(obj.id, obj.sub_id, &obj.aux, &sel)?))
                }
                "addProperty" => {
                    let name = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Some(self.add_property_to_group(obj.id, obj.sub_id, &obj.aux, &name)?))
                }
                _ => Ok(None),
            },
            "Effect" => match method {
                "property" => Ok(Some(self.call_host_obj(eval, obj, args, false)?)),
                "remove" => {
                    if let Ok(idx) = obj.aux.parse::<usize>()
                        && let Some(layer) = self.project.comp_by_id_mut(obj.id).and_then(|c| c.layer_by_id_mut(obj.sub_id))
                        && idx < layer.effects.len()
                    {
                        layer.effects.remove(idx);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "Mask" => match method {
                "property" => Ok(Some(self.call_host_obj(eval, obj, args, false)?)),
                "remove" => {
                    if let Ok(idx) = obj.aux.parse::<usize>()
                        && let Some(layer) = self.project.comp_by_id_mut(obj.id).and_then(|c| c.layer_by_id_mut(obj.sub_id))
                        && idx < layer.masks.len()
                    {
                        layer.masks.remove(idx);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "ShapeGroup" => match method {
                "property" => Ok(Some(self.call_host_obj(eval, obj, args, false)?)),
                _ => Ok(None),
            },
            "Property" => match method {
                "setValue" => {
                    let val = args.first().cloned().unwrap_or(JsValue::Undefined);
                    // Handle TextDocument object assigned to Source Text
                    let text_doc_update = if obj.aux == "text:source" {
                        if let JsValue::Object(ref o) = val {
                            let b = o.borrow();
                            Some((
                                b.get("text").map(|v| v.to_js_string()),
                                b.get("fontSize").map(|v| v.to_number()),
                                b.get("font").map(|v| v.to_js_string()),
                            ))
                        } else {
                            Some((Some(val.to_js_string()), None, None))
                        }
                    } else {
                        None
                    };
                    if let Some((txt, fs, font)) = text_doc_update
                        && let Some(layer) = self.project.comp_by_id_mut(obj.id).and_then(|c| c.layer_by_id_mut(obj.sub_id))
                        && let Some(ref mut td) = layer.text
                    {
                        if let Some(s) = txt {
                            td.text = s.clone();
                            td.source_text.value = PropValue::Text(s);
                        }
                        if let Some(sz) = fs {
                            td.font_size = sz;
                        }
                        if let Some(f) = font {
                            td.font_family = f;
                        }
                        return Ok(Some(JsValue::Undefined));
                    }
                    let prop = self
                        .resolve_prop_mut(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    let converted = js_to_prop_value(&val, &prop.value)?;
                    prop.value = converted;
                    Ok(Some(JsValue::Undefined))
                }
                "setValueAtTime" => {
                    let t = args.first().map(|v| v.to_number()).unwrap_or(0.0);
                    let val = args.get(1).cloned().unwrap_or(JsValue::Undefined);
                    let prop = self
                        .resolve_prop_mut(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    let converted = js_to_prop_value(&val, &prop.value)?;
                    prop.add_keyframe(t, converted);
                    Ok(Some(JsValue::Undefined))
                }
                "setValuesAtTimes" => {
                    let times = args.first().and_then(|v| v.as_num_vec()).unwrap_or_default();
                    let vals = match args.get(1) {
                        Some(JsValue::Array(a)) => a.borrow().clone(),
                        _ => Vec::new(),
                    };
                    let prop = self
                        .resolve_prop_mut(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    let template = prop.value.clone();
                    for (t, v) in times.into_iter().zip(vals) {
                        let converted = js_to_prop_value(&v, &template)?;
                        prop.add_keyframe(t, converted);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "valueAtTime" => {
                    let t = args.first().map(|v| v.to_number()).unwrap_or(0.0);
                    let prop = self
                        .resolve_prop_ref(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    Ok(Some(prop_value_to_js(&prop.eval_at(t))))
                }
                "removeKey" => {
                    let idx = args.first().map(|v| v.to_number().round() as usize).unwrap_or(0);
                    if idx >= 1
                        && let Some(prop) = self.resolve_prop_mut(obj.id, obj.sub_id, &obj.aux)
                    {
                        prop.remove_keyframe(idx - 1);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "keyTime" => {
                    let idx = args.first().map(|v| v.to_number().round() as usize).unwrap_or(0);
                    let prop = self
                        .resolve_prop_ref(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    let kf = prop
                        .keyframes
                        .get(idx.saturating_sub(1))
                        .ok_or_else(|| EvalError::Runtime(format!("Keyframe {idx} out of range")))?;
                    Ok(Some(JsValue::Number(kf.time)))
                }
                "keyValue" => {
                    let idx = args.first().map(|v| v.to_number().round() as usize).unwrap_or(0);
                    let prop = self
                        .resolve_prop_ref(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    let kf = prop
                        .keyframes
                        .get(idx.saturating_sub(1))
                        .ok_or_else(|| EvalError::Runtime(format!("Keyframe {idx} out of range")))?;
                    Ok(Some(prop_value_to_js(&kf.value)))
                }
                "nearestKeyIndex" => {
                    let t = args.first().map(|v| v.to_number()).unwrap_or(0.0);
                    let prop = self
                        .resolve_prop_ref(obj.id, obj.sub_id, &obj.aux)
                        .ok_or_else(|| EvalError::Runtime("Property not found".to_string()))?;
                    let idx = prop.nearest_key_index(t).map(|i| (i + 1) as f64).unwrap_or(0.0);
                    Ok(Some(JsValue::Number(idx)))
                }
                "setTemporalEaseAtKey" => {
                    let idx = args.first().map(|v| v.to_number().round() as usize).unwrap_or(1).saturating_sub(1);
                    let in_e = extract_ease(args.get(1));
                    let out_e = extract_ease(args.get(2)).or(in_e);
                    if let Some(prop) = self.resolve_prop_mut(obj.id, obj.sub_id, &obj.aux) {
                        prop.set_easy_ease(idx, in_e, out_e);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "setInterpolationTypeAtKey" => {
                    let idx = args.first().map(|v| v.to_number().round() as usize).unwrap_or(1).saturating_sub(1);
                    let in_t = code_to_interp(args.get(1).map(|v| v.to_number() as i32).unwrap_or(6612));
                    let out_t = args.get(2).map(|v| code_to_interp(v.to_number() as i32)).unwrap_or(in_t);
                    if let Some(prop) = self.resolve_prop_mut(obj.id, obj.sub_id, &obj.aux)
                        && let Some(kf) = prop.keyframes.get_mut(idx)
                    {
                        kf.in_interp = in_t;
                        kf.out_interp = out_t;
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "addToMotionGraphicsTemplate" | "addToMotionGraphicsTemplateAs" => {
                    let custom = args.get(1).map(|v| v.to_js_string()).unwrap_or_else(|| obj.aux.clone());
                    self.essential_graphics.push((obj.aux.clone(), custom));
                    Ok(Some(JsValue::Bool(true)))
                }
                _ => Ok(None),
            },
            "RenderQueue" => match method {
                "render" => {
                    for rq in &mut self.project.render_queue {
                        if rq.status == RenderStatus::Queued {
                            rq.status = RenderStatus::Done;
                            rq.progress = 1.0;
                        }
                    }
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "RenderQueueItems" => match method {
                "add" => {
                    let comp_id = match args.first() {
                        Some(JsValue::Host(h)) if h.tag == "CompItem" => h.id,
                        _ => return Err(EvalError::Runtime("renderQueue.items.add() requires a CompItem".to_string())),
                    };
                    let comp_name = self.project.comp_by_id(comp_id).map(|c| c.name.clone()).unwrap_or_else(|| "Output".to_string());
                    let id = self.project.alloc_uid();
                    let default_out = self.io.default_output(&format!("{comp_name}.mp4"));
                    self.project.render_queue.push(RenderQueueItem::new(id, comp_id, default_out, OutputFormat::H264Mp4));
                    Ok(Some(JsValue::Host(HostObj::new("RenderQueueItem", id, 0, ""))))
                }
                _ => Ok(None),
            },
            "RenderQueueItem" => match method {
                "outputModule" => {
                    let idx = args.first().map(|v| v.to_number().round() as usize).unwrap_or(1).saturating_sub(1);
                    Ok(Some(JsValue::Host(HostObj::new("OutputModule", obj.id, idx as u64, ""))))
                }
                "remove" => {
                    self.project.render_queue.retain(|r| r.id != obj.id);
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "OutputModule" => match method {
                "applyTemplate" => {
                    let name = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let tpl = self.project.output_module_templates.iter().find(|t| t.name.eq_ignore_ascii_case(&name)).cloned();
                    if let Some(tpl) = tpl
                        && let Some(om) = self
                            .project
                            .render_queue
                            .iter_mut()
                            .find(|r| r.id == obj.id)
                            .and_then(|r| r.output_modules.get_mut(obj.sub_id as usize))
                    {
                        let old_path = om.output_path.clone();
                        *om = tpl;
                        if om.output_path.as_os_str().is_empty() {
                            om.output_path = old_path;
                        }
                    }
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "Dollar" => match method {
                "writeln" => {
                    let line = args.iter().map(|v| v.to_js_string()).collect::<Vec<_>>().join("");
                    self.output.push(line);
                    Ok(Some(JsValue::Undefined))
                }
                "write" => {
                    let text = args.iter().map(|v| v.to_js_string()).collect::<Vec<_>>().join("");
                    if let Some(last) = self.output.last_mut() {
                        last.push_str(&text);
                    } else {
                        self.output.push(text);
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "evalFile" => {
                    let path_arg = match args.first() {
                        Some(JsValue::Host(h)) if h.tag == "File" => h.aux.clone(),
                        Some(v) => v.to_js_string(),
                        None => return Err(EvalError::Runtime("$.evalFile() requires a file path".to_string())),
                    };
                    Ok(Some(self.eval_file_helper(eval, &path_arg)?))
                }
                "gc" | "sleep" => Ok(Some(JsValue::Undefined)),
                _ => Ok(None),
            },
            "BridgeTalkCtor" => match method {
                "isRunning" => {
                    let app = args.first().map(|v| v.to_js_string().to_ascii_lowercase()).unwrap_or_default();
                    Ok(Some(JsValue::Bool(app == "rattlefx" || app.starts_with("rattlefx-"))))
                }
                _ => Ok(None),
            },
            "BridgeTalk" => match method {
                "send" => Err(EvalError::Runtime("BridgeTalk inter-application messaging is not supported".to_string())),
                _ => Ok(None),
            },
            "ScriptUI" => match method {
                "add" => {
                    let kind_or_res = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "statictext".to_string());
                    // Handle dropdownlist.add("item", "Label")
                    if kind_or_res.eq_ignore_ascii_case("item") {
                        let label = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                        if let Some(node) = self.ui.node_mut(obj.id, obj.sub_id) {
                            let idx = node.items.len();
                            node.items.push(label.clone());
                            let mut item_obj = JsObject::new();
                            item_obj.set("index", JsValue::Number(idx as f64));
                            item_obj.set("text", JsValue::String(label));
                            return Ok(Some(JsValue::object(item_obj)));
                        }
                    }
                    let bounds = args.get(1).and_then(|v| v.as_num_vec()).and_then(|v| ScriptUiBounds::from_slice(&v));
                    let (text, items) = match args.get(2) {
                        Some(JsValue::Array(arr)) => (None, Some(arr.borrow().iter().map(|v| v.to_js_string()).collect())),
                        Some(JsValue::Undefined) | Some(JsValue::Null) | None => (None, None),
                        Some(v) => (Some(v.to_js_string()), None),
                    };
                    let child_id = self
                        .ui
                        .add_child(obj.id, obj.sub_id, &kind_or_res, bounds, text.as_deref(), items)
                        .map_err(EvalError::Runtime)?;
                    // Handle slider 4-arg convenience form: add("slider", bounds, value, minvalue, maxvalue)
                    if kind_or_res.eq_ignore_ascii_case("slider")
                        && let Some(node) = self.ui.node_mut(obj.id, child_id)
                    {
                        if let Some(v) = args.get(2)
                            && !matches!(v, JsValue::Undefined | JsValue::Null)
                        {
                            node.value = v.to_number();
                        }
                        if let Some(mn) = args.get(3)
                            && !matches!(mn, JsValue::Undefined | JsValue::Null)
                        {
                            node.min_value = mn.to_number();
                        }
                        if let Some(mx) = args.get(4)
                            && !matches!(mx, JsValue::Undefined | JsValue::Null)
                        {
                            node.max_value = mx.to_number();
                        }
                    }
                    // Handle optional props object (`{ name: 'ok' }` etc.)
                    if let Some(JsValue::Object(props_obj)) = args.get(3)
                        && let Some(node) = self.ui.node_mut(obj.id, child_id)
                    {
                        let b = props_obj.borrow();
                        if let Some(n) = b.get("name") {
                            node.name = Some(n.to_js_string());
                        }
                        if let Some(JsValue::Array(its)) = b.get("items") {
                            node.items = its.borrow().iter().map(|v| v.to_js_string()).collect();
                        }
                    }
                    Ok(Some(JsValue::Host(HostObj::new("ScriptUI", obj.id, child_id, ""))))
                }
                "show" => {
                    if let Some(w) = self.ui.window_mut(obj.id) {
                        w.shown = true;
                        w.closed = false;
                    }
                    let _ = self.trigger_ui_callback(eval, obj.id, obj.sub_id, "onShow")?;
                    Ok(Some(JsValue::Number(1.0)))
                }
                "close" => {
                    if let Some(w) = self.ui.window_mut(obj.id) {
                        w.closed = true;
                        w.shown = false;
                    }
                    let _ = self.trigger_ui_callback(eval, obj.id, obj.sub_id, "onClose")?;
                    Ok(Some(JsValue::Undefined))
                }
                "hide" => {
                    if let Some(w) = self.ui.window_mut(obj.id) {
                        w.shown = false;
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "center" => {
                    if let Some(w) = self.ui.window_mut(obj.id) {
                        w.centered = true;
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "notify" => {
                    let event = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "onClick".to_string());
                    let res = self.trigger_ui_callback(eval, obj.id, obj.sub_id, &event)?;
                    Ok(Some(res))
                }
                "removeAll" => {
                    if let Some(node) = self.ui.node_mut(obj.id, obj.sub_id) {
                        node.items.clear();
                        node.selection = None;
                    }
                    Ok(Some(JsValue::Undefined))
                }
                "find" => {
                    let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let found = self.ui.node(obj.id, obj.sub_id).and_then(|n| {
                        n.items.iter().position(|s| s == &needle).map(|i| {
                            let mut o = JsObject::new();
                            o.set("index", JsValue::Number(i as f64));
                            o.set("text", JsValue::String(needle.clone()));
                            JsValue::object(o)
                        })
                    });
                    Ok(Some(found.unwrap_or(JsValue::Null)))
                }
                _ => Ok(None),
            },
            "ScriptUILayout" => match method {
                "layout" => Ok(Some(JsValue::Undefined)),
                "resize" => {
                    let _ = self.trigger_ui_callback(eval, obj.id, obj.sub_id, "onResize")?;
                    Ok(Some(JsValue::Undefined))
                }
                _ => Ok(None),
            },
            "File" => {
                let id = obj.id;
                match method {
                    "open" => {
                        let mode = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "r".to_string());
                        let path = self.files.get(&id).map(|f| f.path.clone()).unwrap_or_else(|| PathBuf::from(&obj.aux));
                        match mode.as_str() {
                            "r" => {
                                let content = self.io.read_to_string(&path).map_err(EvalError::Runtime)?;
                                if let Some(st) = self.files.get_mut(&id) {
                                    st.mode = mode;
                                    st.read_buf = content;
                                    st.read_pos = 0;
                                    st.is_open = true;
                                }
                                Ok(Some(JsValue::Bool(true)))
                            }
                            "w" | "a" => {
                                self.io.check_write(&path).map_err(EvalError::Runtime)?;
                                let existing = if mode == "a" { self.io.read_to_string(&path).unwrap_or_default() } else { String::new() };
                                if let Some(st) = self.files.get_mut(&id) {
                                    st.mode = mode;
                                    st.write_buf = existing;
                                    st.is_open = true;
                                }
                                Ok(Some(JsValue::Bool(true)))
                            }
                            _ => Err(EvalError::Runtime(format!("Unsupported File.open mode '{mode}'"))),
                        }
                    }
                    "read" => {
                        let Some(st) = self.files.get_mut(&id) else {
                            return Ok(Some(JsValue::String(String::new())));
                        };
                        let rem = st.read_buf[st.read_pos..].to_string();
                        st.read_pos = st.read_buf.len();
                        Ok(Some(JsValue::String(rem)))
                    }
                    "readln" => {
                        let Some(st) = self.files.get_mut(&id) else {
                            return Ok(Some(JsValue::String(String::new())));
                        };
                        let rem = &st.read_buf[st.read_pos..];
                        if let Some(nl) = rem.find('\n') {
                            let line = rem[..nl].trim_end_matches('\r').to_string();
                            st.read_pos += nl + 1;
                            Ok(Some(JsValue::String(line)))
                        } else {
                            let line = rem.to_string();
                            st.read_pos = st.read_buf.len();
                            Ok(Some(JsValue::String(line)))
                        }
                    }
                    "write" => {
                        let text = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        if let Some(st) = self.files.get_mut(&id) {
                            st.write_buf.push_str(&text);
                        }
                        Ok(Some(JsValue::Bool(true)))
                    }
                    "writeln" => {
                        let text = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        if let Some(st) = self.files.get_mut(&id) {
                            st.write_buf.push_str(&text);
                            st.write_buf.push('\n');
                        }
                        Ok(Some(JsValue::Bool(true)))
                    }
                    "close" => {
                        if let Some(st) = self.files.get_mut(&id)
                            && st.is_open
                        {
                            st.is_open = false;
                            if st.mode == "w" || st.mode == "a" {
                                let p = st.path.clone();
                                let data = st.write_buf.clone();
                                self.io.write_string(&p, &data).map_err(EvalError::Runtime)?;
                            }
                        }
                        Ok(Some(JsValue::Bool(true)))
                    }
                    "remove" => {
                        let path = self.files.get(&id).map(|f| f.path.clone()).unwrap_or_else(|| PathBuf::from(&obj.aux));
                        self.io.remove_file(&path).map_err(EvalError::Runtime)?;
                        Ok(Some(JsValue::Bool(true)))
                    }
                    _ => Ok(None),
                }
            }
            "Folder" => {
                let path = PathBuf::from(&obj.aux);
                match method {
                    "create" => {
                        self.io.create_dir_all(&path).map_err(EvalError::Runtime)?;
                        Ok(Some(JsValue::Bool(true)))
                    }
                    "getFiles" => {
                        let entries = self.io.read_dir(&path).map_err(EvalError::Runtime)?;
                        let list: Vec<JsValue> = entries
                            .into_iter()
                            .map(|p| {
                                if p.is_dir() {
                                    JsValue::Host(HostObj::new("Folder", 0, 0, p.display().to_string()))
                                } else {
                                    JsValue::Host(HostObj::new("File", 0, 0, p.display().to_string()))
                                }
                            })
                            .collect();
                        Ok(Some(JsValue::array(list)))
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers for Property Resolution, Match Names, Effects & Shapes
// ---------------------------------------------------------------------------

fn project_item_to_host(item: &ProjectItem) -> JsValue {
    match item {
        ProjectItem::Comp(c) => JsValue::Host(HostObj::new("CompItem", c.id, 0, "")),
        ProjectItem::Footage(f) => JsValue::Host(HostObj::new("FootageItem", f.id, 0, "")),
        ProjectItem::Folder(f) => JsValue::Host(HostObj::new("FolderItem", f.id, 0, "")),
        ProjectItem::Solid(s) => JsValue::Host(HostObj::new("SolidItem", s.id, 0, "")),
    }
}

fn transform_spec_by_name(norm: &str) -> Option<&'static str> {
    match norm {
        "anchorpoint" | "anchor" | "adbeanchorpoint" => Some("transform:1"),
        "position" | "pos" | "adbeposition" => Some("transform:2"),
        "xposition" | "positionx" | "adbeposition0" => Some("transform:3"),
        "yposition" | "positiony" | "adbeposition1" => Some("transform:4"),
        "zposition" | "positionz" | "adbeposition2" => Some("transform:5"),
        "scale" | "adbescale" => Some("transform:6"),
        "orientation" | "adbeorientation" => Some("transform:7"),
        "xrotation" | "rotationx" | "adberotatex" => Some("transform:8"),
        "yrotation" | "rotationy" | "adberotatey" => Some("transform:9"),
        "zrotation" | "rotationz" | "rotation" | "adberotatez" => Some("transform:10"),
        "opacity" | "adbeopacity" => Some("transform:11"),
        _ => None,
    }
}

fn resolve_script_prop<'a>(layer: &'a Layer, spec: &str) -> Option<&'a Property> {
    if spec == "text:source" {
        return layer.text.as_ref().map(|t| &t.source_text);
    }
    if spec == "audio:levels" {
        return Some(&layer.audio_levels);
    }
    if spec == "timeremap" {
        return layer.time_remap.as_ref();
    }
    if let Some(rest) = spec.strip_prefix("transform:") {
        return match rest.parse::<usize>().ok()? {
            1 => Some(&layer.transform.anchor_point),
            2 => Some(&layer.transform.position),
            3 => layer.transform.position_x.as_ref(),
            4 => layer.transform.position_y.as_ref(),
            5 => layer.transform.position_z.as_ref(),
            6 => Some(&layer.transform.scale),
            7 => Some(&layer.transform.orientation),
            8 => Some(&layer.transform.x_rotation),
            9 => Some(&layer.transform.y_rotation),
            10 => Some(&layer.transform.z_rotation),
            11 => Some(&layer.transform.opacity),
            _ => None,
        };
    }
    if let Some(rest) = spec.strip_prefix("effect:") {
        let mut it = rest.split(':');
        let e: usize = it.next()?.parse().ok()?;
        let p: usize = it.next()?.parse().ok()?;
        return layer.effects.get(e)?.params.get(p);
    }
    if let Some(rest) = spec.strip_prefix("mask:") {
        let mut it = rest.split(':');
        let m: usize = it.next()?.parse().ok()?;
        let p: usize = it.next()?.parse().ok()?;
        let mask = layer.masks.get(m)?;
        return match p {
            0 => Some(&mask.path),
            1 => Some(&mask.feather),
            2 => Some(&mask.opacity),
            3 => Some(&mask.expansion),
            _ => None,
        };
    }
    if let Some(path) = spec.strip_prefix("path:") {
        return layer.property_by_path(path);
    }
    layer.property_by_path(spec)
}

fn resolve_script_prop_mut<'a>(layer: &'a mut Layer, spec: &str) -> Option<&'a mut Property> {
    if spec == "text:source" {
        return layer.text.as_mut().map(|t| &mut t.source_text);
    }
    if spec == "audio:levels" {
        return Some(&mut layer.audio_levels);
    }
    if spec == "timeremap" {
        return layer.time_remap.as_mut();
    }
    if let Some(rest) = spec.strip_prefix("transform:") {
        return match rest.parse::<usize>().ok()? {
            1 => Some(&mut layer.transform.anchor_point),
            2 => Some(&mut layer.transform.position),
            3 => layer.transform.position_x.as_mut(),
            4 => layer.transform.position_y.as_mut(),
            5 => layer.transform.position_z.as_mut(),
            6 => Some(&mut layer.transform.scale),
            7 => Some(&mut layer.transform.orientation),
            8 => Some(&mut layer.transform.x_rotation),
            9 => Some(&mut layer.transform.y_rotation),
            10 => Some(&mut layer.transform.z_rotation),
            11 => Some(&mut layer.transform.opacity),
            _ => None,
        };
    }
    if let Some(rest) = spec.strip_prefix("effect:") {
        let mut it = rest.split(':');
        let e: usize = it.next()?.parse().ok()?;
        let p: usize = it.next()?.parse().ok()?;
        return layer.effects.get_mut(e)?.params.get_mut(p);
    }
    if let Some(rest) = spec.strip_prefix("mask:") {
        let mut it = rest.split(':');
        let m: usize = it.next()?.parse().ok()?;
        let p: usize = it.next()?.parse().ok()?;
        let mask = layer.masks.get_mut(m)?;
        return match p {
            0 => Some(&mut mask.path),
            1 => Some(&mut mask.feather),
            2 => Some(&mut mask.opacity),
            3 => Some(&mut mask.expansion),
            _ => None,
        };
    }
    if let Some(path) = spec.strip_prefix("path:") {
        return layer.property_by_path_mut(path);
    }
    layer.property_by_path_mut(spec)
}

fn create_default_effect(uid: u64, p1: u64, p2: u64, p3: u64, match_or_name: &str) -> EffectInstance {
    let key = normalize_key(match_or_name);
    match key.as_str() {
        "adbeslidercontrol" | "slidercontrol" => EffectInstance::new(
            uid,
            "ADBE Slider Control",
            "Slider Control",
            vec![Property::new(p1, "Slider", "ADBE Slider Control-0001", PropValue::Scalar(0.0))],
        ),
        "adbeanglecontrol" | "anglecontrol" => EffectInstance::new(
            uid,
            "ADBE Angle Control",
            "Angle Control",
            vec![Property::new(p1, "Angle", "ADBE Angle Control-0001", PropValue::Scalar(0.0))],
        ),
        "adbecheckboxcontrol" | "checkboxcontrol" => EffectInstance::new(
            uid,
            "ADBE Checkbox Control",
            "Checkbox Control",
            vec![Property::new(p1, "Checkbox", "ADBE Checkbox Control-0001", PropValue::Bool(false))],
        ),
        "adbecolorcontrol" | "colorcontrol" => EffectInstance::new(
            uid,
            "ADBE Color Control",
            "Color Control",
            vec![Property::new(p1, "Color", "ADBE Color Control-0001", PropValue::Color([1.0, 0.0, 0.0, 1.0]))],
        ),
        "adbepointcontrol" | "pointcontrol" => EffectInstance::new(
            uid,
            "ADBE Point Control",
            "Point Control",
            vec![Property::new(p1, "Point", "ADBE Point Control-0001", PropValue::Vec2([0.0, 0.0]))],
        ),
        "adbegaussianblur2" | "adbegaussianblur" | "gaussianblur" | "ecblurgaussian" => EffectInstance::new(
            uid,
            "ADBE Gaussian Blur 2",
            "Gaussian Blur",
            vec![
                Property::new(p1, "Blurriness", "ADBE Gaussian Blur 2-0001", PropValue::Scalar(0.0)),
                Property::new(p2, "Blur Dimensions", "ADBE Gaussian Blur 2-0002", PropValue::Enum(1)),
                Property::new(p3, "Repeat Edge Pixels", "ADBE Gaussian Blur 2-0003", PropValue::Bool(false)),
            ],
        ),
        "adbeglo2" | "glow" => EffectInstance::new(
            uid,
            "ADBE Glo2",
            "Glow",
            vec![
                Property::new(p1, "Glow Threshold", "ADBE Glo2-0002", PropValue::Scalar(60.0)),
                Property::new(p2, "Glow Radius", "ADBE Glo2-0003", PropValue::Scalar(10.0)),
                Property::new(p3, "Glow Intensity", "ADBE Glo2-0004", PropValue::Scalar(1.0)),
            ],
        ),
        "adbefill" | "fill" => EffectInstance::new(
            uid,
            "ADBE Fill",
            "Fill",
            vec![
                Property::new(p1, "Color", "ADBE Fill-0002", PropValue::Color([1.0, 0.0, 0.0, 1.0])),
                Property::new(p2, "Opacity", "ADBE Fill-0007", PropValue::Scalar(1.0)),
            ],
        ),
        _ => EffectInstance::new(
            uid,
            match_or_name,
            match_or_name,
            vec![Property::new(p1, "Amount", format!("{match_or_name}-0001"), PropValue::Scalar(0.0))],
        ),
    }
}

fn create_default_shape_item(uid: u64, p1: u64, p2: u64, p3: u64, match_or_name: &str) -> ShapeItem {
    let key = normalize_key(match_or_name);
    match key.as_str() {
        "adbevectorshaperect" | "rectangle" | "rect" => ShapeItem::Rect {
            uid,
            name: "Rectangle 1".to_string(),
            enabled: true,
            size: Property::new(p1, "Size", "ADBE Vector Rect Size", PropValue::Vec2([100.0, 100.0])),
            position: Property::new(p2, "Position", "ADBE Vector Rect Position", PropValue::Vec2([0.0, 0.0])),
            roundness: Property::new(p3, "Roundness", "ADBE Vector Rect Roundness", PropValue::Scalar(0.0)),
            reversed: false,
        },
        "adbevectorshapeellipse" | "ellipse" => ShapeItem::Ellipse {
            uid,
            name: "Ellipse 1".to_string(),
            enabled: true,
            size: Property::new(p1, "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([100.0, 100.0])),
            position: Property::new(p2, "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([0.0, 0.0])),
            reversed: false,
        },
        "adbevectorfilteroffset" | "offsetpaths" => ShapeItem::OffsetPaths {
            uid,
            name: "Offset Paths 1".to_string(),
            enabled: true,
            amount: Property::new(p1, "Amount", "ADBE Vector Offset Amount", PropValue::Scalar(10.0)),
            line_join: crate::model::LineJoin::Miter,
            miter_limit: Property::new(p2, "Miter Limit", "ADBE Vector Offset Miter Limit", PropValue::Scalar(4.0)),
            copies: Property::new(p3, "Copies", "ADBE Vector Offset Copies", PropValue::Scalar(1.0)),
            copy_offset: Property::new(p3.wrapping_add(1), "Copy Offset", "ADBE Vector Offset Copy Offset", PropValue::Scalar(0.0)),
        },
        "adbevectorfilterzigzag" | "zigzag" => ShapeItem::ZigZag {
            uid,
            name: "Zig Zag 1".to_string(),
            enabled: true,
            size: Property::new(p1, "Size", "ADBE Vector Zigzag Size", PropValue::Scalar(10.0)),
            ridges_per_segment: Property::new(p2, "Ridges per Segment", "ADBE Vector Zigzag Detail", PropValue::Scalar(5.0)),
            points: crate::model::ZigZagPoints::Corner,
        },
        "adbevectorgraphicfill" | "fill" => ShapeItem::Fill {
            uid,
            name: "Fill 1".to_string(),
            enabled: true,
            color: Property::new(p1, "Color", "ADBE Vector Fill Color", PropValue::Color([1.0, 0.0, 0.0, 1.0])),
            opacity: Property::new(p2, "Opacity", "ADBE Vector Fill Opacity", PropValue::Scalar(100.0)),
            fill_rule: crate::model::FillRule::NonZero,
            blend_mode: BlendMode::Normal,
        },
        _ => ShapeItem::Group {
            uid,
            name: if match_or_name.is_empty() { "Group 1".to_string() } else { match_or_name.to_string() },
            enabled: true,
            items: Vec::new(),
            transform: crate::model::ShapeTransform::default(),
            blend_mode: BlendMode::Normal,
        },
    }
}

fn extract_ease(arg: Option<&JsValue>) -> Option<KeyframeEase> {
    let val = arg?;
    let target = match val {
        JsValue::Array(arr) => arr.borrow().first().cloned()?,
        other => other.clone(),
    };
    if let JsValue::Object(o) = target {
        let b = o.borrow();
        let speed = b.get("speed").map(|v| v.to_number()).unwrap_or(0.0);
        let influence = b.get("influence").map(|v| v.to_number()).unwrap_or(33.333333);
        return Some(KeyframeEase::new(speed, influence));
    }
    None
}

fn code_to_interp(code: i32) -> KeyInterp {
    match code {
        6613 => KeyInterp::Bezier,
        6614 => KeyInterp::Hold,
        _ => KeyInterp::Linear,
    }
}

fn normalize_key(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

#[cfg(test)]
mod includepath_tests {
    use super::split_include_paths;

    #[test]
    fn split_include_paths_handles_unix_and_windows() {
        assert_eq!(split_include_paths("lib:shared/utils"), vec!["lib", "shared/utils"]);
        assert_eq!(
            split_include_paths(r"C:\work\lib;D:\shared\inc"),
            vec![r"C:\work\lib", r"D:\shared\inc"]
        );
        assert_eq!(
            split_include_paths("C:/work/lib:D:/shared/inc"),
            vec!["C:/work/lib", "D:/shared/inc"]
        );
        assert_eq!(
            split_include_paths(r"\\?\C:\work\lib;D:\shared"),
            vec![r"\\?\C:\work\lib", r"D:\shared"]
        );
    }
}
