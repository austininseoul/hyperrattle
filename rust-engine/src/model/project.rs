//! Project container, compositions, footage/folder/solid items, render queue with all 17 output
//! formats, versioned `.ecproj` JSON serialization with schema migrations, and snapshot undo/redo
//! history with nested undo grouping.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::image::{AudioClip, DecodedVideo, ImageF32};
use super::layer::{GlobalLight, Layer};
use super::time::{FrameRate, Marker};

/// Current `.ecproj` schema version.
pub const ECPROJ_SCHEMA_VERSION: u32 = 1;

/// Working color space of a RattleFX project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColorSpace {
    #[default]
    #[serde(rename = "sRGB", alias = "Srgb", alias = "srgb")]
    Srgb,
    #[serde(rename = "Linear", alias = "linear")]
    Linear,
    #[serde(rename = "ACEScg", alias = "AcesCg", alias = "acescg")]
    AcesCg,
    #[serde(rename = "Rec709", alias = "Rec.709", alias = "rec709")]
    Rec709,
}

impl ColorSpace {
    pub const ALL: [Self; 4] = [Self::Srgb, Self::Linear, Self::AcesCg, Self::Rec709];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Srgb => "sRGB",
            Self::Linear => "Linear",
            Self::AcesCg => "ACEScg",
            Self::Rec709 => "Rec.709",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match key.as_str() {
            "srgb" => Some(Self::Srgb),
            "linear" | "linearsrgb" => Some(Self::Linear),
            "acescg" => Some(Self::AcesCg),
            "rec709" | "bt709" => Some(Self::Rec709),
            _ => None,
        }
    }
}

/// Imported media item category.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FootageKind {
    #[default]
    Still,
    Video,
    Audio,
    Vector,
    Data,
    Model3D,
}

/// Imported footage, sequence, audio, vector, JSON/CSV data, or 3D model item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FootageItem {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub proxy_path: Option<PathBuf>,
    pub use_proxy: bool,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub frame_rate: FrameRate,
    pub is_sequence: bool,
    pub has_audio: bool,
    pub kind: FootageKind,
    #[serde(skip)]
    pub cached_image: Option<ImageF32>,
    #[serde(skip)]
    pub cached_audio: Option<AudioClip>,
    #[serde(skip)]
    pub cached_video: Option<Arc<DecodedVideo>>,
    pub data_json: Option<serde_json::Value>,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub label: u8,
    /// Optional PNG-encoded inline payload for virtual `mem://` still footage when saved to `.ecproj`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_png_b64: Option<String>,
}

impl FootageItem {
    pub fn new(id: u64, name: impl Into<String>, path: impl Into<PathBuf>, kind: FootageKind) -> Self {
        Self {
            id,
            name: name.into(),
            path: path.into(),
            proxy_path: None,
            use_proxy: false,
            width: 0,
            height: 0,
            duration: 0.0,
            frame_rate: FrameRate::FPS_30,
            is_sequence: false,
            has_audio: matches!(kind, FootageKind::Audio),
            kind,
            cached_image: None,
            cached_audio: None,
            cached_video: None,
            data_json: None,
            comment: String::new(),
            label: 3,
            embedded_png_b64: None,
        }
    }

    /// Returns the active path (proxy path if `use_proxy` is enabled and set, otherwise primary `path`).
    pub fn active_path(&self) -> &PathBuf {
        if self.use_proxy
            && let Some(ref p) = self.proxy_path
        {
            return p;
        }
        &self.path
    }
}

/// Organizational folder in the Project panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderItem {
    pub id: u64,
    pub name: String,
    pub children: Vec<u64>,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub label: u8,
}

/// Reusable solid source item in the Project panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolidItem {
    pub id: u64,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub pixel_aspect: f64,
    pub color: [f64; 4],
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub label: u8,
}

impl SolidItem {
    pub fn new(id: u64, name: impl Into<String>, width: u32, height: u32, color: [f64; 4]) -> Self {
        Self { id, name: name.into(), width, height, pixel_aspect: 1.0, color, comment: String::new(), label: 1 }
    }
}

/// A composition timeline with resolution, timing, motion blur, global light, markers, and layers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comp {
    pub id: u64,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub pixel_aspect: f64,
    pub frame_rate: FrameRate,
    pub duration: f64,
    pub bg_color: [f64; 4],
    pub work_area_start: f64,
    pub work_area_duration: f64,
    pub shutter_angle: f64,
    pub shutter_phase: f64,
    pub motion_blur_samples: u32,
    pub motion_blur_enabled: bool,
    pub draft_3d: bool,
    pub hide_shy_layers: bool,
    pub markers: Vec<Marker>,
    pub layers: Vec<Layer>,
    pub global_light: GlobalLight,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub label: u8,
}

impl Comp {
    /// Creates a new composition with standard broadcast defaults (180° shutter, -90° phase, 16 MB samples).
    pub fn new(id: u64, name: impl Into<String>, width: u32, height: u32, frame_rate: FrameRate, duration: f64) -> Self {
        Self {
            id,
            name: name.into(),
            width,
            height,
            pixel_aspect: 1.0,
            frame_rate,
            duration,
            bg_color: [0.0, 0.0, 0.0, 1.0],
            work_area_start: 0.0,
            work_area_duration: duration,
            shutter_angle: 180.0,
            shutter_phase: -90.0,
            motion_blur_samples: 16,
            motion_blur_enabled: false,
            draft_3d: false,
            hide_shy_layers: false,
            markers: Vec::new(),
            layers: Vec::new(),
            global_light: GlobalLight::default(),
            comment: String::new(),
            label: 4,
        }
    }

    /// Total integer frame count for this composition.
    pub fn total_frames(&self) -> u64 {
        (self.duration * self.frame_rate.as_f64()).round().max(1.0) as u64
    }

    /// True if any layer in this composition has the solo switch enabled.
    pub fn has_solo_layers(&self) -> bool {
        self.layers.iter().any(|l| l.solo)
    }

    pub fn layer_by_id(&self, uid: u64) -> Option<&Layer> {
        self.layers.iter().find(|l| l.uid == uid)
    }

    pub fn layer_by_id_mut(&mut self, uid: u64) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.uid == uid)
    }

    pub fn layer_by_name(&self, name: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.name == name)
    }

    pub fn layer_by_name_mut(&mut self, name: &str) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.name == name)
    }
}

/// Any item stored in the project bin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ProjectItem {
    Comp(Comp),
    Footage(FootageItem),
    Folder(FolderItem),
    Solid(SolidItem),
}

impl ProjectItem {
    pub fn id(&self) -> u64 {
        match self {
            Self::Comp(c) => c.id,
            Self::Footage(f) => f.id,
            Self::Folder(f) => f.id,
            Self::Solid(s) => s.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Comp(c) => &c.name,
            Self::Footage(f) => &f.name,
            Self::Folder(f) => &f.name,
            Self::Solid(s) => &s.name,
        }
    }

    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Comp(_) => "Comp",
            Self::Footage(_) => "Footage",
            Self::Folder(_) => "Folder",
            Self::Solid(_) => "Solid",
        }
    }
}

// ---------------------------------------------------------------------------
// Render Queue & Export Formats
// ---------------------------------------------------------------------------

/// All supported render/export output formats (17 total: 14 core EffectCraft outputs + Lottie/dotLottie).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutputFormat {
    #[default]
    H264Mp4,
    HevcMp4,
    Av1Mp4,
    ProResMov,
    UncompressedMov,
    WebmVp9,
    WebmAv1,
    PngSequence,
    JpegSequence,
    TiffSequence,
    ExrSequence,
    TgaSequence,
    AnimatedGif,
    Wav,
    Aiff,
    LottieJson,
    DotLottie,
}

impl OutputFormat {
    pub const ALL: [Self; 17] = [
        Self::H264Mp4,
        Self::HevcMp4,
        Self::Av1Mp4,
        Self::ProResMov,
        Self::UncompressedMov,
        Self::WebmVp9,
        Self::WebmAv1,
        Self::PngSequence,
        Self::JpegSequence,
        Self::TiffSequence,
        Self::ExrSequence,
        Self::TgaSequence,
        Self::AnimatedGif,
        Self::Wav,
        Self::Aiff,
        Self::LottieJson,
        Self::DotLottie,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::H264Mp4 => "H.264 MP4",
            Self::HevcMp4 => "HEVC MP4",
            Self::Av1Mp4 => "AV1 MP4",
            Self::ProResMov => "Apple ProRes MOV",
            Self::UncompressedMov => "Uncompressed MOV",
            Self::WebmVp9 => "WebM VP9",
            Self::WebmAv1 => "WebM AV1",
            Self::PngSequence => "PNG Sequence",
            Self::JpegSequence => "JPEG Sequence",
            Self::TiffSequence => "TIFF Sequence",
            Self::ExrSequence => "OpenEXR Sequence",
            Self::TgaSequence => "Targa Sequence",
            Self::AnimatedGif => "Animated GIF",
            Self::Wav => "WAV Audio",
            Self::Aiff => "AIFF Audio",
            Self::LottieJson => "Lottie JSON",
            Self::DotLottie => "dotLottie",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::H264Mp4 | Self::HevcMp4 | Self::Av1Mp4 => "mp4",
            Self::ProResMov | Self::UncompressedMov => "mov",
            Self::WebmVp9 | Self::WebmAv1 => "webm",
            Self::PngSequence => "png",
            Self::JpegSequence => "jpg",
            Self::TiffSequence => "tif",
            Self::ExrSequence => "exr",
            Self::TgaSequence => "tga",
            Self::AnimatedGif => "gif",
            Self::Wav => "wav",
            Self::Aiff => "aif",
            Self::LottieJson => "json",
            Self::DotLottie => "lottie",
        }
    }

    pub const fn is_sequence(self) -> bool {
        matches!(self, Self::PngSequence | Self::JpegSequence | Self::TiffSequence | Self::ExrSequence | Self::TgaSequence)
    }

    pub const fn is_audio_only(self) -> bool {
        matches!(self, Self::Wav | Self::Aiff)
    }

    pub const fn supports_alpha(self) -> bool {
        matches!(
            self,
            Self::ProResMov
                | Self::UncompressedMov
                | Self::WebmVp9
                | Self::PngSequence
                | Self::TiffSequence
                | Self::ExrSequence
                | Self::TgaSequence
                | Self::AnimatedGif
                | Self::LottieJson
                | Self::DotLottie
        )
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
        match key.as_str() {
            "h264" | "h264mp4" | "mp4" => Some(Self::H264Mp4),
            "hevc" | "hevcmp4" | "h265" | "h265mp4" => Some(Self::HevcMp4),
            "av1" | "av1mp4" => Some(Self::Av1Mp4),
            "prores" | "proresmov" | "appleproresmov" => Some(Self::ProResMov),
            "uncompressed" | "uncompressedmov" | "mov" => Some(Self::UncompressedMov),
            "webmvp9" | "vp9" | "webm" => Some(Self::WebmVp9),
            "webmav1" => Some(Self::WebmAv1),
            "png" | "pngsequence" => Some(Self::PngSequence),
            "jpg" | "jpeg" | "jpegsequence" => Some(Self::JpegSequence),
            "tif" | "tiff" | "tiffsequence" => Some(Self::TiffSequence),
            "exr" | "openexr" | "exrsequence" | "openexrsequence" => Some(Self::ExrSequence),
            "tga" | "targa" | "tgasequence" | "targasequence" => Some(Self::TgaSequence),
            "gif" | "animatedgif" => Some(Self::AnimatedGif),
            "wav" | "wavaudio" => Some(Self::Wav),
            "aif" | "aiff" | "aiffaudio" => Some(Self::Aiff),
            "lottie" | "lottiejson" => Some(Self::LottieJson),
            "dotlottie" => Some(Self::DotLottie),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RenderQuality {
    #[default]
    Best,
    Draft,
    Wireframe,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RenderResolution {
    #[default]
    Full,
    Half,
    Third,
    Quarter,
}

impl RenderResolution {
    pub const fn divisor(self) -> u32 {
        match self {
            Self::Full => 1,
            Self::Half => 2,
            Self::Third => 3,
            Self::Quarter => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum TimeSpan {
    #[default]
    WorkArea,
    LengthOfComp,
    Custom {
        start: f64,
        end: f64,
    },
}

/// Render queue item render settings (also reusable as named templates).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderSettings {
    pub name: String,
    pub quality: RenderQuality,
    pub resolution: RenderResolution,
    pub time_span: TimeSpan,
    pub frame_rate_override: Option<FrameRate>,
    pub motion_blur: Option<bool>,
    pub frame_blending: Option<bool>,
    pub skip_existing_files: bool,
    pub use_proxies: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self::best_settings()
    }
}

impl RenderSettings {
    pub fn best_settings() -> Self {
        Self {
            name: "Best Settings".to_string(),
            quality: RenderQuality::Best,
            resolution: RenderResolution::Full,
            time_span: TimeSpan::WorkArea,
            frame_rate_override: None,
            motion_blur: None,
            frame_blending: None,
            skip_existing_files: false,
            use_proxies: false,
        }
    }

    pub fn draft_settings() -> Self {
        Self {
            name: "Draft Settings".to_string(),
            quality: RenderQuality::Draft,
            resolution: RenderResolution::Half,
            time_span: TimeSpan::WorkArea,
            frame_rate_override: None,
            motion_blur: Some(false),
            frame_blending: Some(false),
            skip_existing_files: false,
            use_proxies: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PostRenderAction {
    #[default]
    None,
    Import,
    ImportAndReplaceUsage,
    SetProxy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutputChannels {
    #[default]
    Rgb,
    Alpha,
    RgbAlpha,
}

/// Output module configuration for one render queue destination (also reusable as named templates).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputModule {
    pub name: String,
    pub format: OutputFormat,
    pub output_path: PathBuf,
    pub channels: OutputChannels,
    pub color_space: Option<ColorSpace>,
    pub premultiplied: bool,
    pub include_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub quality: u8,
    pub bit_depth: u8,
    pub post_render_action: PostRenderAction,
}

impl Default for OutputModule {
    fn default() -> Self {
        Self::h264_default()
    }
}

impl OutputModule {
    pub fn h264_default() -> Self {
        Self {
            name: "High Quality H.264".to_string(),
            format: OutputFormat::H264Mp4,
            output_path: PathBuf::new(),
            channels: OutputChannels::Rgb,
            color_space: None,
            premultiplied: false,
            include_audio: true,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            quality: 90,
            bit_depth: 8,
            post_render_action: PostRenderAction::None,
        }
    }

    pub fn lossless_png_sequence() -> Self {
        Self {
            name: "PNG Sequence (RGBA)".to_string(),
            format: OutputFormat::PngSequence,
            output_path: PathBuf::new(),
            channels: OutputChannels::RgbAlpha,
            color_space: None,
            premultiplied: false,
            include_audio: false,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            quality: 100,
            bit_depth: 8,
            post_render_action: PostRenderAction::None,
        }
    }

    pub fn linear_exr_sequence() -> Self {
        Self {
            name: "OpenEXR 32-bit Linear".to_string(),
            format: OutputFormat::ExrSequence,
            output_path: PathBuf::new(),
            channels: OutputChannels::RgbAlpha,
            color_space: Some(ColorSpace::Linear),
            premultiplied: true,
            include_audio: false,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            quality: 100,
            bit_depth: 32,
            post_render_action: PostRenderAction::None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderStatus {
    #[default]
    Queued,
    Unqueued,
    Rendering,
    Done,
    Failed(String),
    Stopped,
    NeedsOutput,
}

/// One queued composition render job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderQueueItem {
    pub id: u64,
    pub comp_id: u64,
    pub status: RenderStatus,
    pub render_settings: RenderSettings,
    pub output_modules: Vec<OutputModule>,
    pub progress: f32,
    pub log_path: Option<PathBuf>,
    pub last_output: Option<PathBuf>,
}

impl RenderQueueItem {
    pub fn new(id: u64, comp_id: u64, output_path: impl Into<PathBuf>, format: OutputFormat) -> Self {
        let mut om = OutputModule::h264_default();
        om.format = format;
        om.output_path = output_path.into();
        Self {
            id,
            comp_id,
            status: RenderStatus::Queued,
            render_settings: RenderSettings::best_settings(),
            output_modules: vec![om],
            progress: 0.0,
            log_path: None,
            last_output: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Project Root & .ecproj Serialization
// ---------------------------------------------------------------------------

/// Top-level RattleFX project document serialized as versioned `.ecproj` JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub name: String,
    pub file_path: Option<PathBuf>,
    /// Working bit depth: `8`, `16`, or `32` (32-bit float linear HDR).
    pub bits_per_channel: u8,
    pub color_space: ColorSpace,
    pub items: Vec<ProjectItem>,
    pub active_comp_id: Option<u64>,
    pub render_queue: Vec<RenderQueueItem>,
    pub render_settings_templates: Vec<RenderSettings>,
    pub output_module_templates: Vec<OutputModule>,
    pub next_uid: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self::new("Untitled Project")
    }
}

impl Project {
    /// Creates an empty project with default templates and `schema_version == 1`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema_version: ECPROJ_SCHEMA_VERSION,
            name: name.into(),
            file_path: None,
            bits_per_channel: 8,
            color_space: ColorSpace::Srgb,
            items: Vec::new(),
            active_comp_id: None,
            render_queue: Vec::new(),
            render_settings_templates: vec![RenderSettings::best_settings(), RenderSettings::draft_settings()],
            output_module_templates: vec![OutputModule::h264_default(), OutputModule::lossless_png_sequence(), OutputModule::linear_exr_sequence()],
            next_uid: 1,
        }
    }

    /// Sets working bit depth (`8`, `16`, or `32`), returning an error for invalid values.
    pub fn set_bits_per_channel(&mut self, bpc: u8) -> Result<(), String> {
        if matches!(bpc, 8 | 16 | 32) {
            self.bits_per_channel = bpc;
            Ok(())
        } else {
            Err(format!("Unsupported bits_per_channel {bpc}: expected 8, 16, or 32"))
        }
    }

    /// Allocates a strictly increasing project-wide unique identifier.
    pub fn alloc_uid(&mut self) -> u64 {
        let id = self.next_uid.max(1);
        self.next_uid = id + 1;
        id
    }

    /// Inserts a `ProjectItem` into the project and returns its ID.
    pub fn add_item(&mut self, item: ProjectItem) -> u64 {
        let id = item.id();
        if id >= self.next_uid {
            self.next_uid = id + 1;
        }
        if matches!(item, ProjectItem::Comp(_)) && self.active_comp_id.is_none() {
            self.active_comp_id = Some(id);
        }
        self.items.push(item);
        id
    }

    /// Adds a composition to the project and returns its ID.
    pub fn add_comp(&mut self, comp: Comp) -> u64 {
        self.add_item(ProjectItem::Comp(comp))
    }

    /// Creates and adds a new composition, making it active if no active comp is set.
    pub fn create_comp(&mut self, name: impl Into<String>, width: u32, height: u32, fps: FrameRate, duration: f64) -> u64 {
        let id = self.alloc_uid();
        let comp = Comp::new(id, name, width, height, fps, duration);
        self.add_comp(comp)
    }

    pub fn item_by_id(&self, id: u64) -> Option<&ProjectItem> {
        self.items.iter().find(|it| it.id() == id)
    }

    pub fn item_by_id_mut(&mut self, id: u64) -> Option<&mut ProjectItem> {
        self.items.iter_mut().find(|it| it.id() == id)
    }

    pub fn remove_item(&mut self, id: u64) -> Option<ProjectItem> {
        let idx = self.items.iter().position(|it| it.id() == id)?;
        let removed = self.items.remove(idx);
        if self.active_comp_id == Some(id) {
            let next_active = self.comps().next().map(|c| c.id);
            self.active_comp_id = next_active;
        }
        Some(removed)
    }

    pub fn comps(&self) -> impl Iterator<Item = &Comp> {
        self.items.iter().filter_map(|it| match it {
            ProjectItem::Comp(c) => Some(c),
            _ => None,
        })
    }

    pub fn comp_by_id(&self, id: u64) -> Option<&Comp> {
        self.items.iter().find_map(|it| match it {
            ProjectItem::Comp(c) if c.id == id => Some(c),
            _ => None,
        })
    }

    pub fn comp_by_id_mut(&mut self, id: u64) -> Option<&mut Comp> {
        self.items.iter_mut().find_map(|it| match it {
            ProjectItem::Comp(c) if c.id == id => Some(c),
            _ => None,
        })
    }

    pub fn comp_by_name(&self, name: &str) -> Option<&Comp> {
        self.items.iter().find_map(|it| match it {
            ProjectItem::Comp(c) if c.name == name => Some(c),
            _ => None,
        })
    }

    pub fn comp_by_name_mut(&mut self, name: &str) -> Option<&mut Comp> {
        self.items.iter_mut().find_map(|it| match it {
            ProjectItem::Comp(c) if c.name == name => Some(c),
            _ => None,
        })
    }

    pub fn active_comp(&self) -> Option<&Comp> {
        self.active_comp_id.and_then(|id| self.comp_by_id(id)).or_else(|| self.comps().next())
    }

    pub fn active_comp_mut(&mut self) -> Option<&mut Comp> {
        let id = self.active_comp_id.or_else(|| self.comps().next().map(|c| c.id))?;
        self.comp_by_id_mut(id)
    }

    pub fn footage_by_id(&self, id: u64) -> Option<&FootageItem> {
        self.items.iter().find_map(|it| match it {
            ProjectItem::Footage(f) if f.id == id => Some(f),
            _ => None,
        })
    }

    pub fn footage_by_id_mut(&mut self, id: u64) -> Option<&mut FootageItem> {
        self.items.iter_mut().find_map(|it| match it {
            ProjectItem::Footage(f) if f.id == id => Some(f),
            _ => None,
        })
    }

    /// Returns all protected source file paths (footage, proxies, and project file) that
    /// the render queue must never overwrite.
    pub fn protected_source_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(ref p) = self.file_path {
            out.push(p.clone());
        }
        for item in &self.items {
            if let ProjectItem::Footage(f) = item {
                if !f.path.as_os_str().is_empty() {
                    out.push(f.path.clone());
                }
                if let Some(ref proxy) = f.proxy_path
                    && !proxy.as_os_str().is_empty()
                {
                    out.push(proxy.clone());
                }
            }
        }
        out
    }

    /// Serializes the project to pretty-printed versioned `.ecproj` JSON.
    pub fn save_ecproj_str(&self) -> Result<String, String> {
        let mut snapshot = self.clone();
        snapshot.schema_version = ECPROJ_SCHEMA_VERSION;
        for item in &mut snapshot.items {
            if let ProjectItem::Footage(f) = item
                && f.path.to_str().is_some_and(|s| s.starts_with("mem://"))
                && f.embedded_png_b64.is_none()
                && let Some(ref img) = f.cached_image
                && let Ok(png) = crate::export::encode_png(img)
            {
                f.embedded_png_b64 = Some(b64_encode_bytes(&png));
            }
        }
        serde_json::to_string_pretty(&snapshot).map_err(|e| format!("Failed to serialize .ecproj JSON: {e}"))
    }

    /// Selects the active composition by exact name, case-insensitive name, or numeric ID.
    pub fn select_comp(&mut self, selector: &str) -> Result<u64, String> {
        let trimmed = selector.trim();
        let found = self
            .comps()
            .find(|c| c.name == trimmed)
            .or_else(|| self.comps().find(|c| c.name.eq_ignore_ascii_case(trimmed)))
            .map(|c| c.id)
            .or_else(|| trimmed.parse::<u64>().ok().filter(|&id| self.comp_by_id(id).is_some()));
        if let Some(id) = found {
            self.active_comp_id = Some(id);
            return Ok(id);
        }
        let available: Vec<String> = self.comps().map(|c| format!("{} ({})", c.name, c.id)).collect();
        Err(format!("Composition '{trimmed}' not found; available: {}", available.join(", ")))
    }

    /// Preloads video and still footage transitively referenced by `comp_id` in parallel.
    pub fn preload_comp_footage(&mut self, comp_id: u64) {
        crate::ecproj_v2::preload_footage_for_comp(self, comp_id);
    }

    /// Preloads video and still footage transitively referenced by `comp_id` while enforcing `io`.
    pub fn preload_comp_footage_with_io(&mut self, comp_id: u64, io: &crate::io_policy::IoPolicy) {
        crate::ecproj_v2::preload_footage_for_comp_with_io(self, comp_id, io);
    }

    /// Deserializes a versioned `.ecproj` JSON string, applying schema migrations when needed.
    pub fn load_ecproj_str(json: &str) -> Result<Self, String> {
        Self::load_ecproj_str_with_base(json, None)
    }

    /// Deserializes a `.ecproj` JSON string (v0/v1 RattleFX or schema 2 EffectCraft), resolving
    /// relative footage paths against `base_dir` when provided.
    pub fn load_ecproj_str_with_base(json: &str, base_dir: Option<&Path>) -> Result<Self, String> {
        Self::load_ecproj_str_with_base_for_comp(json, base_dir, None)
    }

    /// Deserializes a `.ecproj` JSON string with an optional composition selector (`name` or `id`)
    /// applied before preloading referenced footage.
    pub fn load_ecproj_str_with_base_for_comp(
        json: &str,
        base_dir: Option<&Path>,
        comp_selector: Option<&str>,
    ) -> Result<Self, String> {
        Self::load_ecproj_str_with_io(json, base_dir, comp_selector, &crate::io_policy::IoPolicy::unrestricted())
    }

    /// Deserializes a `.ecproj` JSON string while enforcing [`crate::io_policy::IoPolicy`] on
    /// referenced footage resolution and preloading.
    pub fn load_ecproj_str_with_io(
        json: &str,
        base_dir: Option<&Path>,
        comp_selector: Option<&str>,
        io: &crate::io_policy::IoPolicy,
    ) -> Result<Self, String> {
        let mut val: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("Invalid .ecproj JSON: {e}"))?;
        if val.get("schema").and_then(|v| v.as_u64()) == Some(2) {
            let mut project = crate::ecproj_v2::parse_ecproj_v2_with_io(&val, base_dir, comp_selector, io)?;
            project.recompute_next_uid();
            return Ok(project);
        }
        let version = val.get("schema_version").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        if version > ECPROJ_SCHEMA_VERSION {
            return Err(format!("Unsupported .ecproj schema_version {version} (this build supports up to v{ECPROJ_SCHEMA_VERSION})"));
        }
        migrate_ecproj_value(&mut val, version)?;
        let mut project: Project = serde_json::from_value(val).map_err(|e| format!("Failed to decode .ecproj project: {e}"))?;
        const MAX_COMP_PIXELS: u64 = 67_108_864;
        for item in &mut project.items {
            match item {
                ProjectItem::Comp(c) => {
                    if c.width == 0
                        || c.height == 0
                        || c.width > 16_384
                        || c.height > 16_384
                        || (c.width as u64).saturating_mul(c.height as u64) > MAX_COMP_PIXELS
                    {
                        return Err(format!(
                            "Composition '{}' dimensions {}x{} exceed safety limit",
                            c.name, c.width, c.height
                        ));
                    }
                }
                ProjectItem::Footage(f) => {
                    let is_mem = f.path.to_str().is_some_and(|s| s.starts_with("mem://"));
                    if is_mem {
                        if f.cached_image.is_none()
                            && let Some(ref b64) = f.embedded_png_b64
                            && b64.len() <= 48 * 1024 * 1024
                            && let Some(bytes) = b64_decode_bytes(b64)
                            && let Ok(img) = crate::export::decode_image_bytes(&bytes)
                        {
                            f.width = img.width;
                            f.height = img.height;
                            f.cached_image = Some(img);
                        }
                    } else if io.is_confined() && !f.path.as_os_str().is_empty() {
                        let candidate = if f.path.is_absolute() {
                            f.path.clone()
                        } else if let Some(b) = base_dir {
                            b.join(&f.path)
                        } else {
                            f.path.clone()
                        };
                        io.check_read(&candidate)?;
                    }
                }
                _ => {}
            }
        }
        if !matches!(project.bits_per_channel, 8 | 16 | 32) {
            project.bits_per_channel = 8;
        }
        if let Some(selector) = comp_selector {
            project.select_comp(selector)?;
        }
        project.recompute_next_uid();
        Ok(project)
    }

    /// Ensures `next_uid` is strictly greater than all existing item, layer, and render queue IDs.
    fn recompute_next_uid(&mut self) {
        let mut max_id = self.next_uid.saturating_sub(1);
        for item in &self.items {
            max_id = max_id.max(item.id());
            if let ProjectItem::Comp(c) = item {
                for l in &c.layers {
                    max_id = max_id.max(l.uid);
                    for m in &l.masks {
                        max_id = max_id.max(m.uid);
                    }
                    for e in &l.effects {
                        max_id = max_id.max(e.uid);
                    }
                    for s in &l.shapes {
                        max_id = max_id.max(s.uid());
                    }
                }
            }
        }
        for rq in &self.render_queue {
            max_id = max_id.max(rq.id);
        }
        self.next_uid = max_id.saturating_add(1);
    }
}

/// Forward-migrates legacy `.ecproj` JSON payloads up to [`ECPROJ_SCHEMA_VERSION`].
fn migrate_ecproj_value(val: &mut serde_json::Value, from_version: u32) -> Result<(), String> {
    let Some(obj) = val.as_object_mut() else {
        return Err("Invalid .ecproj root: expected JSON object".to_string());
    };
    let mut ver = from_version;
    if ver == 0 {
        // Legacy unversioned v0 -> v1 migration: fill in defaults introduced in v1.
        obj.entry("schema_version".to_string()).or_insert_with(|| serde_json::json!(1));
        obj.insert("schema_version".to_string(), serde_json::json!(1));
        obj.entry("bits_per_channel".to_string()).or_insert_with(|| serde_json::json!(8));
        obj.entry("color_space".to_string()).or_insert_with(|| serde_json::json!("sRGB"));
        obj.entry("items".to_string()).or_insert_with(|| serde_json::json!([]));
        obj.entry("render_queue".to_string()).or_insert_with(|| serde_json::json!([]));
        obj.entry("render_settings_templates".to_string()).or_insert_with(|| serde_json::json!([]));
        obj.entry("output_module_templates".to_string()).or_insert_with(|| serde_json::json!([]));
        obj.entry("next_uid".to_string()).or_insert_with(|| serde_json::json!(1));
        ver = 1;
    }
    let _ = ver;
    Ok(())
}

// ---------------------------------------------------------------------------
// Snapshot-based Undo/Redo History with Nested Undo Grouping
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct HistoryEntry {
    label: String,
    snapshot: Project,
}

/// Snapshot-based undo/redo history supporting labeled actions and nested undo groups.
#[derive(Clone, Debug)]
pub struct History {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    max_entries: usize,
    group_depth: usize,
    group_label: Option<String>,
    group_captured: bool,
}

impl Default for History {
    fn default() -> Self {
        Self::new(200)
    }
}

impl History {
    /// Creates an empty undo/redo history holding up to `max_entries` snapshots.
    pub fn new(max_entries: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_entries: max_entries.max(1),
            group_depth: 0,
            group_label: None,
            group_captured: false,
        }
    }

    /// Begins an undo group (nestable). All edits inside the outermost group coalesce into
    /// a single undo step labeled with the outermost `label`.
    pub fn begin_undo_group(&mut self, label: impl Into<String>) {
        if self.group_depth == 0 {
            self.group_label = Some(label.into());
            self.group_captured = false;
        }
        self.group_depth += 1;
    }

    /// Ends the current undo group.
    pub fn end_undo_group(&mut self) {
        if self.group_depth > 0 {
            self.group_depth -= 1;
            if self.group_depth == 0 {
                self.group_label = None;
                self.group_captured = false;
            }
        }
    }

    /// True if currently inside an open `begin_undo_group` / `end_undo_group` block.
    #[inline]
    pub fn in_undo_group(&self) -> bool {
        self.group_depth > 0
    }

    /// Records a pre-mutation `snapshot` for `label`.
    ///
    /// Inside an active undo group, only the first snapshot is captured so all subsequent edits
    /// in the group roll back together in one undo step.
    pub fn push_snapshot(&mut self, label: impl Into<String>, snapshot: Project) {
        if self.group_depth > 0 {
            if self.group_captured {
                return;
            }
            self.group_captured = true;
            let eff_label = self.group_label.clone().unwrap_or_else(|| label.into());
            self.push_internal(eff_label, snapshot);
        } else {
            self.push_internal(label.into(), snapshot);
        }
    }

    fn push_internal(&mut self, label: String, snapshot: Project) {
        self.redo_stack.clear();
        self.undo_stack.push(HistoryEntry { label, snapshot });
        if self.undo_stack.len() > self.max_entries {
            let overflow = self.undo_stack.len() - self.max_entries;
            self.undo_stack.drain(0..overflow);
        }
    }

    /// Undoes the most recent edit, moving `current` onto the redo stack and returning the restored project.
    pub fn undo(&mut self, current: Project) -> Option<Project> {
        let entry = self.undo_stack.pop()?;
        self.redo_stack.push(HistoryEntry { label: entry.label, snapshot: current });
        Some(entry.snapshot)
    }

    /// Redoes the most recently undone edit, moving `current` back onto the undo stack.
    pub fn redo(&mut self, current: Project) -> Option<Project> {
        let entry = self.redo_stack.pop()?;
        self.undo_stack.push(HistoryEntry { label: entry.label, snapshot: current });
        Some(entry.snapshot)
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|e| e.label.as_str())
    }

    #[inline]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    #[inline]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.group_depth = 0;
        self.group_label = None;
        self.group_captured = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecproj_roundtrip_and_v0_migration() {
        let mut proj = Project::new("Demo Show");
        proj.set_bits_per_channel(32).unwrap();
        proj.color_space = ColorSpace::AcesCg;
        let comp_id = proj.create_comp("Main", 1920, 1080, FrameRate::FPS_24, 5.0);
        let layer_uid = proj.alloc_uid();
        proj.comp_by_id_mut(comp_id).unwrap().layers.push(Layer::new_solid(layer_uid, "Red BG", 1920, 1080, [1.0, 0.0, 0.0, 1.0], 5.0));
        let rq_id = proj.alloc_uid();
        proj.render_queue.push(RenderQueueItem::new(rq_id, comp_id, "/tmp/out.mp4", OutputFormat::H264Mp4));

        let json = proj.save_ecproj_str().unwrap();
        let loaded = Project::load_ecproj_str(&json).unwrap();
        assert_eq!(loaded.schema_version, ECPROJ_SCHEMA_VERSION);
        assert_eq!(loaded.bits_per_channel, 32);
        assert_eq!(loaded.color_space, ColorSpace::AcesCg);
        assert_eq!(loaded.comp_by_id(comp_id).unwrap().layers.len(), 1);

        // v0 legacy migration
        let v0 = r#"{"name":"Legacy"}"#;
        let migrated = Project::load_ecproj_str(v0).unwrap();
        assert_eq!(migrated.schema_version, 1);
        assert_eq!(migrated.name, "Legacy");
        assert_eq!(migrated.bits_per_channel, 8);

        // Reject future schema versions
        let future = r#"{"schema_version":999,"name":"Future"}"#;
        assert!(Project::load_ecproj_str(future).is_err());
    }

    #[test]
    fn history_undo_redo_and_nested_groups() {
        let mut proj = Project::new("Initial");
        let mut history = History::default();

        history.begin_undo_group("Batch Rename");
        history.push_snapshot("Step 1", proj.clone());
        proj.name = "Mid".to_string();
        history.begin_undo_group("Nested");
        history.push_snapshot("Step 2", proj.clone());
        proj.name = "Final".to_string();
        history.end_undo_group();
        history.end_undo_group();

        assert_eq!(history.undo_len(), 1);
        assert_eq!(history.undo_label(), Some("Batch Rename"));

        proj = history.undo(proj).unwrap();
        assert_eq!(proj.name, "Initial");
        assert!(history.can_redo());

        proj = history.redo(proj).unwrap();
        assert_eq!(proj.name, "Final");
    }

    #[test]
    fn all_17_output_formats_parse_and_have_extensions() {
        assert_eq!(OutputFormat::ALL.len(), 17);
        for &fmt in &OutputFormat::ALL {
            assert_eq!(OutputFormat::from_name(fmt.name()), Some(fmt));
            assert!(!fmt.extension().is_empty());
        }
    }
}

fn b64_encode_bytes(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode_bytes(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}
