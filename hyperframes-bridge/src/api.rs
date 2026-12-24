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
use rattlefx_engine::export::{
    ExrWriteOptions, GifOptions, WebmVideoCodec, encode_gif, encode_jpeg, encode_mov_prores,
    encode_mp4_av1, encode_mp4_h264, encode_mp4_hevc, encode_png, encode_webm, write_exr_image,
};
use rattlefx_engine::lottie::export_comp_to_dotlottie;
use rattlefx_engine::model::{FrameRate, ImageF32, Project};
use rattlefx_engine::session::StudioSession;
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
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            time_secs: 0.0,
            start_secs: 0.0,
            end_secs: None,
            fps: None,
            render_options: RenderOptions::default(),
        }
    }
}

pub fn parse_html(html: &str, _base_dir: Option<&Path>) -> Result<CompositionDocument, BridgeError> {
    if html.trim().is_empty() {
        return Err(BridgeError::new("empty-html", "Input HTML is empty"));
    }
    Ok(CompositionDocument {
        composition_id: "main".to_string(),
        width: 1920,
        height: 1080,
        fps: 30.0,
        duration: 5.0,
        resolution_preset: "landscape".to_string(),
        background: "#10141c".to_string(),
        elements: Vec::new(),
        variables: BTreeMap::new(),
        frame_tokens: BTreeMap::new(),
        diagnostics: Vec::new(),
        raw_html: html.to_string(),
    })
}

pub fn compile_to_rattlefx(doc: &CompositionDocument) -> Result<Project, BridgeError> {
    let mut project = Project::new(&doc.composition_id);
    let _ = project.set_bits_per_channel(32);
    let fps = FrameRate::from_f64(doc.fps.max(1.0));
    project.create_comp(
        &doc.composition_id,
        doc.width.max(16),
        doc.height.max(16),
        fps,
        doc.duration.max(0.1),
    );
    Ok(project)
}

pub fn compile_html_to_project(
    html: &str,
    base_dir: Option<&Path>,
) -> Result<(CompositionDocument, Project), BridgeError> {
    let doc = parse_html(html, base_dir)?;
    let project = compile_to_rattlefx(&doc)?;
    Ok((doc, project))
}

pub fn apply_patch_to_html(html: &str, _op: &HtmlPatchOp) -> Result<String, BridgeError> {
    Ok(html.to_string())
}

pub fn project_to_html(project: &Project, existing_html: Option<&str>) -> Result<String, BridgeError> {
    if let Some(h) = existing_html {
        return Ok(h.to_string());
    }
    let (w, h, dur) = project
        .active_comp()
        .map(|c| (c.width, c.height, c.duration))
        .unwrap_or((1920, 1080, 5.0));
    Ok(format!(
        "<!doctype html>\n<html>\n<body>\n<div id=\"stage\" data-composition-id=\"{}\" data-width=\"{w}\" data-height=\"{h}\" data-duration=\"{dur}\"></div>\n</body>\n</html>\n",
        project.name
    ))
}

pub fn lint_html(html: &str, base_dir: Option<&Path>) -> Vec<HfDiagnostic> {
    match parse_html(html, base_dir) {
        Ok(doc) => doc.diagnostics,
        Err(err) => vec![HfDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: err.code,
            message: err.message,
            element_id: None,
            attribute: None,
            span: None,
        }],
    }
}

pub fn render_html_frame(
    html: &str,
    base_dir: Option<&Path>,
    time_secs: f64,
    opts: RenderOptions,
) -> Result<ImageF32, BridgeError> {
    let (_doc, project) = compile_html_to_project(html, base_dir)?;
    let mut session = StudioSession::new();
    session.project = project;
    let comp_id = session
        .active_comp()
        .map(|c| c.id)
        .ok_or_else(|| BridgeError::new("no-comp", "No active composition"))?;
    let frame = session
        .render_frame_at(comp_id, time_secs, &opts)
        .map_err(|e| BridgeError::new("render-error", e))?;
    Ok(frame.color)
}

pub fn render_html_to_bytes(
    html: &str,
    base_dir: Option<&Path>,
    format: ExportFormat,
    opts: ExportOptions,
) -> Result<Vec<u8>, BridgeError> {
    let (doc, project) = compile_html_to_project(html, base_dir)?;
    match format {
        ExportFormat::Html => return project_to_html(&project, Some(html)).map(String::into_bytes),
        ExportFormat::Ecproj => {
            return serde_json::to_vec_pretty(&project)
                .map_err(|e| BridgeError::new("encode-error", e.to_string()));
        }
        ExportFormat::Lottie => {
            let comp = project
                .active_comp()
                .ok_or_else(|| BridgeError::new("no-comp", "No active composition"))?;
            return export_comp_to_dotlottie(comp, Some(&project))
                .map(|(bytes, _warnings)| bytes)
                .map_err(|e| BridgeError::new("lottie-error", e));
        }
        _ => {}
    }

    let mut session = StudioSession::new();
    session.project = project;
    let comp_id = session
        .active_comp()
        .map(|c| c.id)
        .ok_or_else(|| BridgeError::new("no-comp", "No active composition"))?;

    match format {
        ExportFormat::Png => {
            let frame = session
                .render_frame_at(comp_id, opts.time_secs, &opts.render_options)
                .map_err(|e| BridgeError::new("render-error", e))?;
            encode_png(&frame.color).map_err(|e| BridgeError::new("encode-error", e))
        }
        ExportFormat::Jpeg => {
            let frame = session
                .render_frame_at(comp_id, opts.time_secs, &opts.render_options)
                .map_err(|e| BridgeError::new("render-error", e))?;
            encode_jpeg(&frame.color, 92).map_err(|e| BridgeError::new("encode-error", e))
        }
        ExportFormat::Exr => {
            let frame = session
                .render_frame_at(comp_id, opts.time_secs, &opts.render_options)
                .map_err(|e| BridgeError::new("render-error", e))?;
            write_exr_image(&frame.color, &ExrWriteOptions::default())
                .map_err(|e| BridgeError::new("encode-error", e))
        }
        ExportFormat::Mp4H264
        | ExportFormat::Mp4Hevc
        | ExportFormat::Mp4Av1
        | ExportFormat::MovProRes
        | ExportFormat::WebmVp9
        | ExportFormat::Gif => {
            let fps = opts.fps.unwrap_or(doc.fps).max(1.0);
            let start = opts.start_secs.max(0.0);
            let end = opts.end_secs.unwrap_or(doc.duration).max(start + (1.0 / fps));
            let frame_count = (((end - start) * fps).ceil() as usize).max(1);
            let mut frames = Vec::with_capacity(frame_count);
            for i in 0..frame_count {
                let t = start + (i as f64) / fps;
                let frame = session
                    .render_frame_at(comp_id, t, &opts.render_options)
                    .map_err(|e| BridgeError::new("render-error", e))?;
                frames.push(frame.color);
            }
            match format {
                ExportFormat::Mp4H264 => {
                    encode_mp4_h264(&frames, None, fps).map_err(|e| BridgeError::new("encode-error", e))
                }
                ExportFormat::Mp4Hevc => {
                    encode_mp4_hevc(&frames, None, fps).map_err(|e| BridgeError::new("encode-error", e))
                }
                ExportFormat::Mp4Av1 => {
                    encode_mp4_av1(&frames, None, fps).map_err(|e| BridgeError::new("encode-error", e))
                }
                ExportFormat::MovProRes => {
                    encode_mov_prores(&frames, None, fps, false).map_err(|e| BridgeError::new("encode-error", e))
                }
                ExportFormat::WebmVp9 => encode_webm(&frames, None, fps, WebmVideoCodec::Vp9)
                    .map_err(|e| BridgeError::new("encode-error", e)),
                ExportFormat::Gif => encode_gif(&frames, &GifOptions::default())
                    .map_err(|e| BridgeError::new("encode-error", e)),
                _ => Err(BridgeError::new("unsupported", "Unsupported export format")),
            }
        }
        ExportFormat::Html | ExportFormat::Ecproj | ExportFormat::Lottie => {
            Err(BridgeError::new("unreachable", "Handled above"))
        }
    }
}
