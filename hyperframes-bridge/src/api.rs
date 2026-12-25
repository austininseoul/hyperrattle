//! Frozen public API contract for `hyperframes-bridge`.
//!
//! Shared across Track 2 (`hyperframes-bridge`), Track 3 (`hyperframes-cli`,
//! `hyperframes-server`, `packages/hyperframes-sdk`), and Track 4
//! (`hyperframes-wasm`, `web-studio`, `rune-app`).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use rattlefx_engine::compositor::RenderOptions;
use rattlefx_engine::model::{ImageF32, Project};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeError {
    pub code: String,
    pub message: String,
}

impl BridgeError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for BridgeError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HfElementKind {
    Video,
    Image,
    Text,
    Audio,
    Shape,
    Svg,
    Lottie,
    Composition,
    Camera,
    Light,
    Adjustment,
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HfDiagnostic {
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub element_id: Option<String>,
    #[serde(default)]
    pub attribute: Option<String>,
    #[serde(default)]
    pub span: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HfRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HfEffectSpec {
    pub effect_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HfKeyframeSpec {
    pub property: String,
    pub time: f64,
    pub value: Value,
    #[serde(default)]
    pub easing: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HfElementStyle {
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_size: Option<f64>,
    #[serde(default)]
    pub font_weight: Option<u32>,
    #[serde(default)]
    pub text_align: Option<String>,
    #[serde(default)]
    pub border_radius: Option<f64>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub rotation: Option<f64>,
    #[serde(default)]
    pub scale_x: Option<f64>,
    #[serde(default)]
    pub scale_y: Option<f64>,
    #[serde(default)]
    pub blend_mode: Option<String>,
    #[serde(default)]
    pub css_raw: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HfElement {
    pub id: String,
    pub hf_id: String,
    pub tag: String,
    pub kind: HfElementKind,
    pub name: String,
    pub start: f64,
    pub duration: f64,
    pub track_index: i32,
    #[serde(default)]
    pub track_kind: Option<String>,
    #[serde(default)]
    pub trim_start: f64,
    #[serde(default = "default_one")]
    pub playback_rate: f64,
    #[serde(default = "default_one")]
    pub volume: f64,
    #[serde(default)]
    pub rect: HfRect,
    #[serde(default)]
    pub style: HfElementStyle,
    #[serde(default)]
    pub vfx_effects: Vec<HfEffectSpec>,
    #[serde(default)]
    pub keyframes: Vec<HfKeyframeSpec>,
    #[serde(default)]
    pub expressions: BTreeMap<String, String>,
    #[serde(default)]
    pub mask_path: Option<String>,
    #[serde(default)]
    pub mask_mode: Option<String>,
    #[serde(default)]
    pub track_matte: Option<String>,
    #[serde(default)]
    pub is_3d: bool,
    #[serde(default)]
    pub pos_z: f64,
    #[serde(default)]
    pub rot_xyz: [f64; 3],
    #[serde(default)]
    pub casts_shadows: bool,
    #[serde(default = "default_true")]
    pub accepts_shadows: bool,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub src: Option<String>,
    #[serde(default)]
    pub svg_markup: Option<String>,
    #[serde(default)]
    pub html_span: (usize, usize),
    /// Id of the nearest ancestor present in `CompositionDocument::elements`.
    #[serde(default)]
    pub parent: Option<String>,
    /// `true` when the element authored its own timing (`data-start` / `data-duration`), i.e. it is a
    /// Studio clip. Untimed elements inherit the window of their nearest timed ancestor.
    #[serde(default)]
    pub timed: bool,
    /// Laid-out text runs belonging directly to this element (stage coordinates, untransformed).
    #[serde(default)]
    pub lines: Vec<HfTextLine>,
    /// Decoded `data-layer-style` entries.
    #[serde(default)]
    pub layer_styles: Vec<Value>,
    /// Remaining authored attributes (`data-*`, `href`, SVG geometry, ...), entity-decoded.
    #[serde(default)]
    pub attrs: BTreeMap<String, String>,
}

/// One laid-out run of text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HfTextLine {
    pub text: String,
    pub x: f64,
    pub baseline: f64,
    pub width: f64,
}

fn default_one() -> f64 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompositionDocument {
    pub composition_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
    pub resolution_preset: String,
    pub background: String,
    pub elements: Vec<HfElement>,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub frame_tokens: BTreeMap<String, String>,
    #[serde(default)]
    pub diagnostics: Vec<HfDiagnostic>,
    pub raw_html: String,
    /// Directory against which relative asset paths resolve.
    #[serde(default)]
    pub base_dir: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HtmlPatchOp {
    SetTiming {
        element_id: String,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        duration: Option<f64>,
        #[serde(default)]
        track_index: Option<i32>,
    },
    SetTransform {
        element_id: String,
        #[serde(default)]
        x: Option<f64>,
        #[serde(default)]
        y: Option<f64>,
        #[serde(default)]
        width: Option<f64>,
        #[serde(default)]
        height: Option<f64>,
        #[serde(default)]
        rotation: Option<f64>,
        #[serde(default)]
        scale_x: Option<f64>,
        #[serde(default)]
        scale_y: Option<f64>,
        #[serde(default)]
        opacity: Option<f64>,
    },
    SetText {
        element_id: String,
        text: String,
    },
    SetStyle {
        element_id: String,
        property: String,
        value: String,
    },
    AddEffect {
        element_id: String,
        effect: HfEffectSpec,
    },
    UpdateEffectParam {
        element_id: String,
        effect_index: usize,
        param: String,
        value: Value,
    },
    RemoveEffect {
        element_id: String,
        effect_index: usize,
    },
    SetBlendMode {
        element_id: String,
        blend_mode: String,
    },
    AddKeyframe {
        element_id: String,
        keyframe: HfKeyframeSpec,
    },
    RemoveKeyframe {
        element_id: String,
        property: String,
        time: f64,
    },
    SetExpression {
        element_id: String,
        property: String,
        expression: Option<String>,
    },
    AddElement {
        html_snippet: String,
    },
    DeleteElement {
        element_id: String,
    },
    SetVariable {
        name: String,
        value: String,
    },
    SetCompositionMeta {
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        fps: Option<f64>,
        #[serde(default)]
        duration: Option<f64>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportFormat {
    Png,
    Jpeg,
    Exr,
    Mp4H264,
    Mp4Hevc,
    Mp4Av1,
    MovProRes,
    WebmVp9,
    Gif,
    Lottie,
    Ecproj,
    Html,
}

impl ExportFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "exr" => Some(Self::Exr),
            "mp4" | "h264" | "mp4-h264" => Some(Self::Mp4H264),
            "hevc" | "h265" | "mp4-hevc" => Some(Self::Mp4Hevc),
            "av1" | "mp4-av1" => Some(Self::Mp4Av1),
            "mov" | "prores" | "mov-prores" => Some(Self::MovProRes),
            "webm" | "vp9" | "webm-vp9" => Some(Self::WebmVp9),
            "gif" => Some(Self::Gif),
            "lottie" => Some(Self::Lottie),
            "ecproj" => Some(Self::Ecproj),
            "html" => Some(Self::Html),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub time_secs: f64,
    pub start_secs: f64,
    pub end_secs: Option<f64>,
    pub fps: Option<f64>,
    pub render_options: RenderOptions,
    pub encode: rattlefx_engine::export::VideoEncodeConfig,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            time_secs: 0.0,
            start_secs: 0.0,
            end_secs: None,
            fps: None,
            render_options: RenderOptions::default(),
            encode: rattlefx_engine::export::VideoEncodeConfig::default(),
        }
    }
}

/// Parses HyperFrames HTML into a laid-out, animated composition document.
pub fn parse_html(html: &str, base_dir: Option<&Path>) -> Result<CompositionDocument, BridgeError> {
    crate::parser::document::parse_document(html, base_dir)
}

/// Parses HTML while enforcing `io` confinement on sub-compositions and media probes.
pub fn parse_html_with_io(
    html: &str,
    base_dir: Option<&Path>,
    io: &rattlefx_engine::io_policy::IoPolicy,
) -> Result<CompositionDocument, BridgeError> {
    crate::parser::document::parse_document_with_cache_and_io(html, base_dir, None, io)
}

/// Compiles a composition document into a native 32-bit RattleFX project.
pub fn compile_to_rattlefx(doc: &CompositionDocument) -> Result<Project, BridgeError> {
    crate::compiler::compile(doc).map(|(project, _)| project)
}

/// Parses and compiles; compile diagnostics are appended to `CompositionDocument::diagnostics`.
pub fn compile_html_to_project(
    html: &str,
    base_dir: Option<&Path>,
) -> Result<(CompositionDocument, Project), BridgeError> {
    let mut doc = parse_html(html, base_dir)?;
    let (project, diagnostics) = crate::compiler::compile(&doc)?;
    doc.diagnostics.extend(diagnostics);
    Ok((doc, project))
}

/// Applies one Studio edit surgically; untouched bytes are preserved exactly.
pub fn apply_patch_to_html(html: &str, op: &HtmlPatchOp) -> Result<String, BridgeError> {
    crate::patch::apply_patch(html, op)
}

/// Writes project state back into `existing_html`, or emits a canonical HyperFrames document.
pub fn project_to_html(project: &Project, existing_html: Option<&str>) -> Result<String, BridgeError> {
    crate::patch::emit_html(project, existing_html)
}

/// Checks HyperFrames and HyperRattle authoring rules.
pub fn lint_html(html: &str, base_dir: Option<&Path>) -> Vec<HfDiagnostic> {
    crate::lint::lint(html, base_dir)
}

/// Renders one frame in linear-light HDR.
pub fn render_html_frame(
    html: &str,
    base_dir: Option<&Path>,
    time_secs: f64,
    opts: RenderOptions,
) -> Result<ImageF32, BridgeError> {
    crate::render::render_frame(html, base_dir, time_secs, &opts)
}

/// Renders and encodes a still, movie, or project file.
pub fn render_html_to_bytes(
    html: &str,
    base_dir: Option<&Path>,
    format: ExportFormat,
    opts: ExportOptions,
) -> Result<Vec<u8>, BridgeError> {
    crate::render::render_to_bytes(html, base_dir, format, &opts)
}
