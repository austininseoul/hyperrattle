//! Complete RattleFX UI state model shared across shell, panels, tools, widgets, and dialogs.

use std::cell::Cell;
use std::collections::HashSet;

use rattlefx_engine::model::{Comp, Layer, OutputFormat, RenderFrame};
use rattlefx_engine::render3d::CameraView;
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;
use rune::{Icon, Pixels};

use crate::shell::menus::MenuState;
use crate::ui::icons;
use crate::ui::kit::{ControlState, TextEditBox};
use crate::ui::tokens::Palette;

/// Axis-aligned rectangle in logical window coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    pub fn intersect(self, other: &Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 > x0 + 0.01 && y1 > y0 + 0.01 {
            Some(Self::new(x0, y0, x1 - x0, y1 - y0))
        } else {
            None
        }
    }
}

/// All 10 EffectCraft / After Effects workspace presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkspaceKind {
    #[default]
    Default,
    Standard,
    Animation,
    Effects,
    EssentialGraphics,
    Text,
    Paint,
    ThreeD,
    Render,
    Minimal,
}

impl WorkspaceKind {
    pub const ALL: [Self; 10] = [
        Self::Default,
        Self::Standard,
        Self::Animation,
        Self::Effects,
        Self::EssentialGraphics,
        Self::Text,
        Self::Paint,
        Self::ThreeD,
        Self::Render,
        Self::Minimal,
    ];

    /// Featured workspaces shown directly in the titlebar workspace strip.
    pub const STRIP: [Self; 5] = [Self::Default, Self::Animation, Self::Effects, Self::ThreeD, Self::Render];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Standard => "Standard",
            Self::Animation => "Animation",
            Self::Effects => "Effects",
            Self::EssentialGraphics => "Essential Graphics",
            Self::Text => "Text",
            Self::Paint => "Paint",
            Self::ThreeD => "3D",
            Self::Render => "Render",
            Self::Minimal => "Minimal",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Default => "workspace.Default",
            Self::Standard => "workspace.Standard",
            Self::Animation => "workspace.Animation",
            Self::Effects => "workspace.Effects",
            Self::EssentialGraphics => "workspace.EssentialGraphics",
            Self::Text => "workspace.Text",
            Self::Paint => "workspace.Paint",
            Self::ThreeD => "workspace.ThreeD",
            Self::Render => "workspace.Render",
            Self::Minimal => "workspace.Minimal",
        }
    }
}

/// All 18 RattleFX studio panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelId {
    Project,
    Composition,
    Timeline,
    EffectControls,
    EffectsPresets,
    LayerViewer,
    FootageViewer,
    Preview,
    RenderQueue,
    Audio,
    Info,
    Character,
    Paragraph,
    Align,
    Flowchart,
    Console,
    Progress,
    Tools,
}

impl PanelId {
    pub const ALL: [Self; 18] = [
        Self::Project,
        Self::Composition,
        Self::Timeline,
        Self::EffectControls,
        Self::EffectsPresets,
        Self::LayerViewer,
        Self::FootageViewer,
        Self::Preview,
        Self::RenderQueue,
        Self::Audio,
        Self::Info,
        Self::Character,
        Self::Paragraph,
        Self::Align,
        Self::Flowchart,
        Self::Console,
        Self::Progress,
        Self::Tools,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Composition => "Composition",
            Self::Timeline => "Timeline",
            Self::EffectControls => "Effect Controls",
            Self::EffectsPresets => "Effects & Presets",
            Self::LayerViewer => "Layer",
            Self::FootageViewer => "Footage",
            Self::Preview => "Preview",
            Self::RenderQueue => "Render Queue",
            Self::Audio => "Audio",
            Self::Info => "Info",
            Self::Character => "Character",
            Self::Paragraph => "Paragraph",
            Self::Align => "Align",
            Self::Flowchart => "Flowchart",
            Self::Console => "Console",
            Self::Progress => "Progress",
            Self::Tools => "Tools",
        }
    }

    /// Stable automation key (`panel.<Name>`).
    pub const fn key(self) -> &'static str {
        match self {
            Self::Project => "panel.Project",
            Self::Composition => "panel.Composition",
            Self::Timeline => "panel.Timeline",
            Self::EffectControls => "panel.EffectControls",
            Self::EffectsPresets => "panel.EffectsPresets",
            Self::LayerViewer => "panel.LayerViewer",
            Self::FootageViewer => "panel.FootageViewer",
            Self::Preview => "panel.Preview",
            Self::RenderQueue => "panel.RenderQueue",
            Self::Audio => "panel.Audio",
            Self::Info => "panel.Info",
            Self::Character => "panel.Character",
            Self::Paragraph => "panel.Paragraph",
            Self::Align => "panel.Align",
            Self::Flowchart => "panel.Flowchart",
            Self::Console => "panel.Console",
            Self::Progress => "panel.Progress",
            Self::Tools => "panel.Tools",
        }
    }

    pub fn icon(self) -> &'static Icon {
        match self {
            Self::Project => &icons::PROJECT,
            Self::Composition => &icons::COMP,
            Self::Timeline => &icons::TIMELINE,
            Self::EffectControls => &icons::FX,
            Self::EffectsPresets => &icons::EFFECTS,
            Self::LayerViewer => &icons::LAYERS,
            Self::FootageViewer => &icons::COMP,
            Self::Preview => &icons::PLAY,
            Self::RenderQueue => &icons::RENDER_QUEUE,
            Self::Audio => &icons::AUDIO,
            Self::Info => &icons::INFO,
            Self::Character => &icons::CHARACTER,
            Self::Paragraph => &icons::PARAGRAPH,
            Self::Align => &icons::ALIGN,
            Self::Flowchart => &icons::FLOWCHART,
            Self::Console => &icons::CONSOLE,
            Self::Progress => &icons::RAM_PREVIEW,
            Self::Tools => &icons::SELECT,
        }
    }
}

/// All 16 After Effects / EffectCraft tool groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToolId {
    #[default]
    Selection,
    Hand,
    Zoom,
    Rotation,
    CameraOrbit,
    PanBehind,
    Shape,
    Pen,
    Type,
    Brush,
    CloneStamp,
    Eraser,
    RotoBrush,
    PuppetPin,
    RefineEdge,
    TrackPoints,
}

impl ToolId {
    pub const ALL: [Self; 16] = [
        Self::Selection,
        Self::Hand,
        Self::Zoom,
        Self::Rotation,
        Self::CameraOrbit,
        Self::PanBehind,
        Self::Shape,
        Self::Pen,
        Self::Type,
        Self::Brush,
        Self::CloneStamp,
        Self::Eraser,
        Self::RotoBrush,
        Self::PuppetPin,
        Self::RefineEdge,
        Self::TrackPoints,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Selection => "Selection",
            Self::Hand => "Hand",
            Self::Zoom => "Zoom",
            Self::Rotation => "Rotation",
            Self::CameraOrbit => "Unified Camera",
            Self::PanBehind => "Pan Behind (Anchor Point)",
            Self::Shape => "Shape",
            Self::Pen => "Pen",
            Self::Type => "Type",
            Self::Brush => "Brush",
            Self::CloneStamp => "Clone Stamp",
            Self::Eraser => "Eraser",
            Self::RotoBrush => "Roto Brush",
            Self::PuppetPin => "Puppet Position Pin",
            Self::RefineEdge => "Refine Edge",
            Self::TrackPoints => "Track Points",
        }
    }

    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::Selection => "V",
            Self::Hand => "H",
            Self::Zoom => "Z",
            Self::Rotation => "W",
            Self::CameraOrbit => "C",
            Self::PanBehind => "Y",
            Self::Shape => "Q",
            Self::Pen => "G",
            Self::Type => "Ctrl+T",
            Self::Brush => "Ctrl+B",
            Self::CloneStamp => "Ctrl+B",
            Self::Eraser => "Ctrl+B",
            Self::RotoBrush => "Alt+W",
            Self::PuppetPin => "Ctrl+P",
            Self::RefineEdge => "Alt+W",
            Self::TrackPoints => "",
        }
    }

    /// Stable automation key (`tools.<Name>`).
    pub const fn key(self) -> &'static str {
        match self {
            Self::Selection => "tools.Selection",
            Self::Hand => "tools.Hand",
            Self::Zoom => "tools.Zoom",
            Self::Rotation => "tools.Rotation",
            Self::CameraOrbit => "tools.CameraOrbit",
            Self::PanBehind => "tools.PanBehind",
            Self::Shape => "tools.Shape",
            Self::Pen => "tools.Pen",
            Self::Type => "tools.Type",
            Self::Brush => "tools.Brush",
            Self::CloneStamp => "tools.CloneStamp",
            Self::Eraser => "tools.Eraser",
            Self::RotoBrush => "tools.RotoBrush",
            Self::PuppetPin => "tools.PuppetPin",
            Self::RefineEdge => "tools.RefineEdge",
            Self::TrackPoints => "tools.TrackPoints",
        }
    }

    pub fn icon(self) -> &'static Icon {
        match self {
            Self::Selection => &icons::SELECT,
            Self::Hand => &icons::HAND,
            Self::Zoom => &icons::ZOOM,
            Self::Rotation => &icons::ROTATE,
            Self::CameraOrbit => &icons::CAMERA_ORBIT,
            Self::PanBehind => &icons::PAN_BEHIND,
            Self::Shape => &icons::RECT,
            Self::Pen => &icons::PEN,
            Self::Type => &icons::TYPE,
            Self::Brush => &icons::BRUSH,
            Self::CloneStamp => &icons::CLONE,
            Self::Eraser => &icons::ERASER,
            Self::RotoBrush => &icons::ROTO_BRUSH,
            Self::PuppetPin => &icons::PUPPET_PIN,
            Self::RefineEdge => &icons::REFINE_EDGE,
            Self::TrackPoints => &icons::TRACK_POINTS,
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Self::Selection => "Drag layer to move, drag handles to scale, double-click to edit",
            Self::Hand => "Drag to pan the composition viewer (Spacebar temporary hand)",
            Self::Zoom => "Click to zoom in, Alt+click to zoom out, drag to marquee zoom",
            Self::Rotation => "Drag around anchor point to rotate selected layer",
            Self::CameraOrbit => "Drag to orbit 3D camera; press C to cycle Orbit / Pan / Dolly",
            Self::PanBehind => "Drag to reposition layer anchor point without moving the layer",
            Self::Shape => "Drag on stage to create a vector Shape or Mask; Q cycles shape type",
            Self::Pen => "Click to add Bezier vertices, drag to pull smooth tangent handles",
            Self::Type => "Click stage to place a new text layer",
            Self::Brush => "Paint strokes directly onto the active layer",
            Self::CloneStamp => "Alt+click source point, drag to clone pixels",
            Self::Eraser => "Drag to erase paint strokes or alpha",
            Self::RotoBrush => "Stroke foreground (Alt for background) to segment subject",
            Self::PuppetPin => "Click layer to place Puppet Deform pins, drag pins to deform mesh",
            Self::RefineEdge => "Brush along matte boundaries to refine hair and soft edges",
            Self::TrackPoints => "Click to place 2D motion tracker points on footage",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeToolKind {
    #[default]
    Rect,
    RoundedRect,
    Ellipse,
    Polygon,
    Star,
}

impl ShapeToolKind {
    pub const ALL: [Self; 5] = [Self::Rect, Self::RoundedRect, Self::Ellipse, Self::Polygon, Self::Star];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rect => "Rectangle",
            Self::RoundedRect => "Rounded Rect",
            Self::Ellipse => "Ellipse",
            Self::Polygon => "Polygon",
            Self::Star => "Star",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Rect => Self::RoundedRect,
            Self::RoundedRect => Self::Ellipse,
            Self::Ellipse => Self::Polygon,
            Self::Polygon => Self::Star,
            Self::Star => Self::Rect,
        }
    }

    pub fn icon(self) -> &'static Icon {
        match self {
            Self::Rect => &icons::RECT,
            Self::RoundedRect => &icons::ROUND_RECT,
            Self::Ellipse => &icons::ELLIPSE,
            Self::Polygon => &icons::POLYGON,
            Self::Star => &icons::STAR,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraToolKind {
    #[default]
    Orbit,
    Pan,
    Dolly,
}

impl CameraToolKind {
    pub fn next(self) -> Self {
        match self {
            Self::Orbit => Self::Pan,
            Self::Pan => Self::Dolly,
            Self::Dolly => Self::Orbit,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Orbit => "Orbit",
            Self::Pan => "Track XY",
            Self::Dolly => "Track Z",
        }
    }

    pub fn icon(self) -> &'static Icon {
        match self {
            Self::Orbit => &icons::CAMERA_ORBIT,
            Self::Pan => &icons::CAMERA_PAN,
            Self::Dolly => &icons::CAMERA_DOLLY,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolCreates {
    #[default]
    Shape,
    Mask,
}

/// Persistent tool bar options (shape kind, fill/stroke, type, brush, camera mode).
pub struct ToolOptionsState {
    pub shape_kind: ShapeToolKind,
    pub camera_kind: CameraToolKind,
    pub creates: ToolCreates,
    pub fill_enabled: bool,
    pub fill_color: [f64; 4],
    pub stroke_enabled: bool,
    pub stroke_color: [f64; 4],
    pub stroke_width: f32,
    pub font_family: String,
    pub font_size: f32,
    pub font_color: [f64; 4],
    pub brush_size: f32,
    pub brush_hardness: f32,
    pub brush_opacity: f32,
}

impl Default for ToolOptionsState {
    fn default() -> Self {
        Self {
            shape_kind: ShapeToolKind::Rect,
            camera_kind: CameraToolKind::Orbit,
            creates: ToolCreates::Shape,
            fill_enabled: true,
            fill_color: [0.29, 0.62, 1.0, 1.0],
            stroke_enabled: true,
            stroke_color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 4.0,
            font_family: "Inter".to_string(),
            font_size: 72.0,
            font_color: [1.0, 1.0, 1.0, 1.0],
            brush_size: 24.0,
            brush_hardness: 80.0,
            brush_opacity: 100.0,
        }
    }
}

/// All 15 modal & utility dialogs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogKind {
    NewComp,
    CompSettings,
    SolidSettings,
    KeyframeVelocity,
    KeyframeInterpolation,
    CameraSettings,
    LightSettings,
    LayerStyle,
    Export,
    LottieExport,
    Shortcuts,
    Preferences,
    CommandPalette,
    Workspaces,
    About,
}

impl DialogKind {
    pub const fn title(self) -> &'static str {
        match self {
            Self::NewComp => "New Composition",
            Self::CompSettings => "Composition Settings",
            Self::SolidSettings => "Solid Settings",
            Self::KeyframeVelocity => "Keyframe Velocity",
            Self::KeyframeInterpolation => "Keyframe Interpolation",
            Self::CameraSettings => "Camera Settings",
            Self::LightSettings => "Light Settings",
            Self::LayerStyle => "Layer Styles",
            Self::Export => "Export / Render Composition",
            Self::LottieExport => "Export Lottie / dotLottie",
            Self::Shortcuts => "Keyboard Shortcuts",
            Self::Preferences => "Preferences",
            Self::CommandPalette => "Quick Apply & Commands",
            Self::Workspaces => "Workspaces",
            Self::About => "About RattleFX",
        }
    }

    pub const fn size(self) -> [f32; 2] {
        match self {
            Self::NewComp | Self::CompSettings => [440.0, 390.0],
            Self::SolidSettings => [400.0, 290.0],
            Self::KeyframeVelocity | Self::KeyframeInterpolation => [420.0, 300.0],
            Self::CameraSettings | Self::LightSettings => [440.0, 360.0],
            Self::LayerStyle => [460.0, 420.0],
            Self::Export | Self::LottieExport => [480.0, 400.0],
            Self::Shortcuts => [620.0, 480.0],
            Self::Preferences => [500.0, 380.0],
            Self::CommandPalette => [520.0, 420.0],
            Self::Workspaces => [420.0, 360.0],
            Self::About => [400.0, 280.0],
        }
    }
}

/// Form backing state for modal dialogs so dialogs remain stateless pure view functions.
pub struct DialogFormState {
    pub comp_name: TextEditBox,
    pub comp_width: u32,
    pub comp_height: u32,
    pub comp_fps: f32,
    pub comp_duration: f32,
    pub comp_bg: [f64; 4],

    pub solid_name: TextEditBox,
    pub solid_width: u32,
    pub solid_height: u32,
    pub solid_color: [f64; 4],

    pub in_speed: f32,
    pub in_influence: f32,
    pub out_speed: f32,
    pub out_influence: f32,
    pub interp_temporal: usize,
    pub interp_spatial: usize,
    pub interp_roving: bool,

    pub camera_name: TextEditBox,
    pub camera_two_node: bool,
    pub camera_focal_mm: f32,
    pub camera_dof: bool,
    pub camera_aperture: f32,

    pub light_name: TextEditBox,
    pub light_kind: usize,
    pub light_intensity: f32,
    pub light_cone_angle: f32,
    pub light_casts_shadows: bool,
    pub light_color: [f64; 4],

    pub export_path: TextEditBox,
    pub export_format: OutputFormat,
    pub export_quality: u8,
    pub lottie_path: TextEditBox,
    pub lottie_pretty: bool,
    pub lottie_dotlottie: bool,
}

impl Default for DialogFormState {
    fn default() -> Self {
        Self {
            comp_name: TextEditBox(rune::TextEdit::new("Comp 1")),
            comp_width: 1920,
            comp_height: 1080,
            comp_fps: 30.0,
            comp_duration: 10.0,
            comp_bg: [0.04, 0.05, 0.08, 1.0],
            solid_name: TextEditBox(rune::TextEdit::new("Royal Blue Solid 1")),
            solid_width: 1920,
            solid_height: 1080,
            solid_color: [0.14, 0.28, 0.58, 1.0],
            in_speed: 0.0,
            in_influence: 33.33,
            out_speed: 0.0,
            out_influence: 33.33,
            interp_temporal: 1,
            interp_spatial: 1,
            interp_roving: false,
            camera_name: TextEditBox(rune::TextEdit::new("Camera 1")),
            camera_two_node: true,
            camera_focal_mm: 50.0,
            camera_dof: false,
            camera_aperture: 18.0,
            light_name: TextEditBox(rune::TextEdit::new("Spot Light 1")),
            light_kind: 1,
            light_intensity: 120.0,
            light_cone_angle: 65.0,
            light_casts_shadows: true,
            light_color: [1.0, 0.96, 0.90, 1.0],
            export_path: TextEditBox(rune::TextEdit::new("/tmp/rattlefx_render.mp4")),
            export_format: OutputFormat::H264Mp4,
            export_quality: 90,
            lottie_path: TextEditBox(rune::TextEdit::new("/tmp/rattlefx_badge.json")),
            lottie_pretty: true,
            lottie_dotlottie: false,
        }
    }
}

/// Property reveal filter triggered by AE shortcuts (`A`, `P`, `S`, `R`, `T`, `M`, `F`, `E`, `L`, `U`, `UU`, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RevealKind {
    Anchor,
    Position,
    Scale,
    Rotation,
    Opacity,
    MaskPath,
    MaskFeather,
    MaskAll,
    Effects,
    EffectsModified,
    AudioLevels,
    AudioWaveform,
    Animated,
    Modified,
    MaterialOptions,
    Expressions,
}

impl RevealKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Anchor => "Anchor Point (A)",
            Self::Position => "Position (P)",
            Self::Scale => "Scale (S)",
            Self::Rotation => "Rotation (R)",
            Self::Opacity => "Opacity (T)",
            Self::MaskPath => "Mask Path (M)",
            Self::MaskFeather => "Mask Feather (F)",
            Self::MaskAll => "All Mask Properties (MM)",
            Self::Effects => "Effects (E)",
            Self::EffectsModified => "Expressions (EE)",
            Self::AudioLevels => "Audio Levels (L)",
            Self::AudioWaveform => "Audio Waveform (LL)",
            Self::Animated => "Animated Properties (U)",
            Self::Modified => "Modified Properties (UU)",
            Self::MaterialOptions => "Material Options (AA)",
            Self::Expressions => "Expressions (EE)",
        }
    }
}

/// Graph Editor display mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphEditorMode {
    #[default]
    Value,
    Speed,
}

/// Timeline and inline Graph Editor UI state.
pub struct TimelineUiState {
    pub scroll_x: f32,
    pub scroll_y: f32,
    /// Zoom scale in pixels per second.
    pub pps: f32,
    pub graph_editor: bool,
    pub graph_mode: GraphEditorMode,
    pub graph_auto_zoom: bool,
    pub graph_snap: bool,
    pub open_layers: HashSet<u64>,
    pub open_groups: HashSet<String>,
    pub revealed_filter: Option<RevealKind>,
    pub revealed_extra: HashSet<RevealKind>,
    pub show_switches: bool,
    pub show_modes: bool,
    pub show_parent: bool,
    pub show_in_out: bool,
    pub search_query: TextEditBox,
    pub rename_layer: Option<u64>,
    pub rename_edit: TextEditBox,
    /// Selected keyframes as `(property_uid, keyframe_id)`.
    pub selected_keyframes: HashSet<(u64, u64)>,
    /// Active keyframe/property shown prominently in Graph Editor.
    pub active_graph_prop: Option<(u64, String)>,
}

impl Default for TimelineUiState {
    fn default() -> Self {
        Self {
            scroll_x: 0.0,
            scroll_y: 0.0,
            pps: 88.0,
            graph_editor: false,
            graph_mode: GraphEditorMode::Value,
            graph_auto_zoom: true,
            graph_snap: true,
            open_layers: HashSet::new(),
            open_groups: HashSet::new(),
            revealed_filter: None,
            revealed_extra: HashSet::new(),
            show_switches: true,
            show_modes: true,
            show_parent: true,
            show_in_out: false,
            search_query: TextEditBox::default(),
            rename_layer: None,
            rename_edit: TextEditBox::default(),
            selected_keyframes: HashSet::new(),
            active_graph_prop: None,
        }
    }
}

/// Viewer color channel isolation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewerChannel {
    #[default]
    Rgb,
    Red,
    Green,
    Blue,
    Alpha,
}

impl ViewerChannel {
    pub const ALL: [Self; 5] = [Self::Rgb, Self::Red, Self::Green, Self::Blue, Self::Alpha];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Alpha => "Alpha",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Rgb => Self::Alpha,
            Self::Alpha => Self::Red,
            Self::Red => Self::Green,
            Self::Green => Self::Blue,
            Self::Blue => Self::Rgb,
        }
    }
}

/// Composition Viewer UI state.
pub struct ViewerUiState {
    pub zoom: f32,
    pub fit: bool,
    pub pan: [f32; 2],
    pub channel: ViewerChannel,
    pub exposure: f32,
    pub grid: bool,
    pub rulers: bool,
    pub percentage_guides: bool,
    pub safe_margins: bool,
    pub transparency_grid: bool,
    pub roi_enabled: bool,
    /// Normalized `[x, y, w, h]` region of interest in `0..=1`.
    pub roi: [f32; 4],
    pub show_snapshot: bool,
    pub snapshot_pixels: Option<Pixels>,
    pub camera_view: CameraView,
    pub show_wireframes: bool,
    pub show_motion_paths: bool,
    pub show_masks: bool,
    pub show_handles: bool,
    /// Last pointer coordinate inside composition pixels (for Info panel).
    pub last_pointer_comp: Option<[f32; 2]>,
    /// Last sampled RGBA pixel at pointer (for Info panel).
    pub last_sample_rgba: Option<[f32; 4]>,
}

impl Default for ViewerUiState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            fit: true,
            pan: [0.0, 0.0],
            channel: ViewerChannel::Rgb,
            exposure: 0.0,
            grid: false,
            rulers: false,
            percentage_guides: false,
            safe_margins: false,
            transparency_grid: false,
            roi_enabled: false,
            roi: [0.15, 0.15, 0.70, 0.70],
            show_snapshot: false,
            snapshot_pixels: None,
            camera_view: CameraView::ActiveCamera,
            show_wireframes: false,
            show_motion_paths: true,
            show_masks: true,
            show_handles: true,
            last_pointer_comp: None,
            last_sample_rgba: None,
        }
    }
}

/// Dock panel slot layout matching After Effects / EffectCraft (Left / Center / Right + Bottom Timeline).
#[derive(Clone, Debug)]
pub struct DockLayout {
    pub left_tabs: Vec<PanelId>,
    pub left_active: PanelId,
    pub left_open: bool,
    pub center_tabs: Vec<PanelId>,
    pub center_active: PanelId,
    pub right_tabs: Vec<PanelId>,
    pub right_active: PanelId,
    pub right_open: bool,
    pub right_lower_tabs: Vec<PanelId>,
    pub right_lower_active: PanelId,
    pub right_lower_open: bool,
    pub bottom_open: bool,
    pub bottom_h: f32,
}

impl DockLayout {
    pub fn for_workspace(kind: WorkspaceKind) -> Self {
        match kind {
            WorkspaceKind::Default | WorkspaceKind::Standard => Self {
                left_tabs: vec![PanelId::Project, PanelId::EffectControls],
                left_active: PanelId::Project,
                left_open: true,
                center_tabs: vec![PanelId::Composition, PanelId::LayerViewer, PanelId::FootageViewer, PanelId::RenderQueue, PanelId::Flowchart],
                center_active: PanelId::Composition,
                right_tabs: vec![PanelId::Preview, PanelId::Info, PanelId::Audio, PanelId::Align],
                right_active: PanelId::Preview,
                right_open: true,
                right_lower_tabs: vec![PanelId::EffectsPresets, PanelId::Character, PanelId::Paragraph, PanelId::Console],
                right_lower_active: PanelId::EffectsPresets,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 286.0,
            },
            WorkspaceKind::Animation => Self {
                left_tabs: vec![PanelId::Project, PanelId::EffectControls],
                left_active: PanelId::Project,
                left_open: true,
                center_tabs: vec![PanelId::Composition, PanelId::Flowchart, PanelId::RenderQueue],
                center_active: PanelId::Composition,
                right_tabs: vec![PanelId::Preview, PanelId::Info, PanelId::Align],
                right_active: PanelId::Preview,
                right_open: true,
                right_lower_tabs: vec![PanelId::EffectsPresets, PanelId::Audio, PanelId::Console],
                right_lower_active: PanelId::EffectsPresets,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 340.0,
            },
            WorkspaceKind::Effects => Self {
                left_tabs: vec![PanelId::EffectControls, PanelId::Project],
                left_active: PanelId::EffectControls,
                left_open: true,
                center_tabs: vec![PanelId::Composition, PanelId::LayerViewer, PanelId::RenderQueue],
                center_active: PanelId::Composition,
                right_tabs: vec![PanelId::EffectsPresets, PanelId::Info],
                right_active: PanelId::EffectsPresets,
                right_open: true,
                right_lower_tabs: vec![PanelId::Preview, PanelId::Console],
                right_lower_active: PanelId::Preview,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 260.0,
            },
            WorkspaceKind::Text | WorkspaceKind::EssentialGraphics => Self {
                left_tabs: vec![PanelId::Project, PanelId::EffectControls],
                left_active: PanelId::Project,
                left_open: true,
                center_tabs: vec![PanelId::Composition, PanelId::RenderQueue],
                center_active: PanelId::Composition,
                right_tabs: vec![PanelId::Character, PanelId::Paragraph, PanelId::Align],
                right_active: PanelId::Character,
                right_open: true,
                right_lower_tabs: vec![PanelId::Preview, PanelId::EffectsPresets],
                right_lower_active: PanelId::Preview,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 260.0,
            },
            WorkspaceKind::Paint => Self {
                left_tabs: vec![PanelId::EffectControls, PanelId::Project],
                left_active: PanelId::EffectControls,
                left_open: true,
                center_tabs: vec![PanelId::LayerViewer, PanelId::Composition],
                center_active: PanelId::LayerViewer,
                right_tabs: vec![PanelId::Info, PanelId::Preview],
                right_active: PanelId::Info,
                right_open: true,
                right_lower_tabs: vec![PanelId::EffectsPresets, PanelId::Console],
                right_lower_active: PanelId::EffectsPresets,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 240.0,
            },
            WorkspaceKind::ThreeD => Self {
                left_tabs: vec![PanelId::Project, PanelId::EffectControls],
                left_active: PanelId::EffectControls,
                left_open: true,
                center_tabs: vec![PanelId::Composition, PanelId::Flowchart, PanelId::RenderQueue],
                center_active: PanelId::Composition,
                right_tabs: vec![PanelId::Preview, PanelId::Info, PanelId::Align],
                right_active: PanelId::Preview,
                right_open: true,
                right_lower_tabs: vec![PanelId::EffectsPresets, PanelId::Console],
                right_lower_active: PanelId::EffectsPresets,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 270.0,
            },
            WorkspaceKind::Render => Self {
                left_tabs: vec![PanelId::Project, PanelId::EffectControls],
                left_active: PanelId::Project,
                left_open: true,
                center_tabs: vec![PanelId::RenderQueue, PanelId::Composition, PanelId::Progress],
                center_active: PanelId::RenderQueue,
                right_tabs: vec![PanelId::Preview, PanelId::Audio, PanelId::Info],
                right_active: PanelId::Preview,
                right_open: true,
                right_lower_tabs: vec![PanelId::Console, PanelId::Progress],
                right_lower_active: PanelId::Console,
                right_lower_open: true,
                bottom_open: true,
                bottom_h: 240.0,
            },
            WorkspaceKind::Minimal => Self {
                left_tabs: vec![PanelId::Project, PanelId::EffectControls],
                left_active: PanelId::Project,
                left_open: false,
                center_tabs: vec![PanelId::Composition, PanelId::RenderQueue],
                center_active: PanelId::Composition,
                right_tabs: vec![PanelId::Preview],
                right_active: PanelId::Preview,
                right_open: false,
                right_lower_tabs: vec![PanelId::EffectsPresets],
                right_lower_active: PanelId::EffectsPresets,
                right_lower_open: false,
                bottom_open: true,
                bottom_h: 240.0,
            },
        }
    }
}

/// Active pointer drag operation across stage, timeline, or graph editor.
#[derive(Clone, Debug, Default)]
pub enum DragState {
    #[default]
    None,
    StagePan {
        start_pan: [f32; 2],
    },
    MoveLayer {
        layer_uid: u64,
        start_pos: [f64; 3],
    },
    ScaleLayer {
        layer_uid: u64,
        handle: usize,
        start_scale: [f64; 3],
    },
    RotateLayer {
        layer_uid: u64,
        start_rot: f64,
    },
    MoveAnchor {
        layer_uid: u64,
        start_anchor: [f64; 3],
    },
    DrawShape {
        start_comp: [f32; 2],
        cur_comp: [f32; 2],
    },
    ScrubCti {
        start_time: f64,
    },
    GraphKey {
        prop_uid: u64,
        key_idx: usize,
        start_time: f64,
        start_val: f64,
    },
    GraphTangent {
        prop_uid: u64,
        key_idx: usize,
        is_out: bool,
    },
}

/// Entry shown on the Home Screen's Recent Projects list.
#[derive(Clone, Debug)]
pub struct RecentProject {
    pub name: String,
    pub path: String,
    pub resolution: String,
    pub fps: String,
    pub showcase: Option<ShowcaseKind>,
}

/// 64-bin RGB + Luma histogram computed from the rendered composition frame.
#[derive(Clone, Debug)]
pub struct HistogramBins {
    pub r: [f32; 64],
    pub g: [f32; 64],
    pub b: [f32; 64],
    pub luma: [f32; 64],
}

impl Default for HistogramBins {
    fn default() -> Self {
        Self { r: [0.0; 64], g: [0.0; 64], b: [0.0; 64], luma: [0.0; 64] }
    }
}

/// Interactive Curves & Levels widget preview state.
#[derive(Clone, Debug)]
pub struct CurveWidgetState {
    pub channel: usize, // 0=RGB, 1=R, 2=G, 3=B
    pub points: Vec<[f32; 2]>,
    pub active_point: Option<usize>,
}

impl Default for CurveWidgetState {
    fn default() -> Self {
        Self { channel: 0, points: vec![[0.0, 0.0], [0.25, 0.22], [0.75, 0.80], [1.0, 1.0]], active_point: None }
    }
}

#[derive(Clone, Debug)]
pub struct LevelsWidgetState {
    pub channel: usize,
    pub input_black: f32,
    pub gamma: f32,
    pub input_white: f32,
    pub output_black: f32,
    pub output_white: f32,
}

impl Default for LevelsWidgetState {
    fn default() -> Self {
        Self { channel: 0, input_black: 0.0, gamma: 1.0, input_white: 1.0, output_black: 0.0, output_white: 1.0 }
    }
}

#[derive(Clone, Debug)]
pub struct GradientStop {
    pub pos: f32,
    pub color: [f64; 4],
}

#[derive(Clone, Debug)]
pub struct GradientWidgetState {
    pub stops: Vec<GradientStop>,
    pub selected: usize,
}

impl Default for GradientWidgetState {
    fn default() -> Self {
        Self {
            stops: vec![
                GradientStop { pos: 0.0, color: [0.08, 0.14, 0.32, 1.0] },
                GradientStop { pos: 0.5, color: [0.29, 0.62, 1.0, 1.0] },
                GradientStop { pos: 1.0, color: [0.96, 0.42, 0.84, 1.0] },
            ],
            selected: 1,
        }
    }
}

/// Root RattleFX application state passed into Rune's `AppSpec` and every UI handler.
pub struct AppState {
    pub session: StudioSession,
    pub hyperframes: crate::hyperframes::HfState,
    pub palette: Palette,
    pub workspace: WorkspaceKind,
    pub dock: DockLayout,
    pub tool: ToolId,
    pub tool_opts: ToolOptionsState,
    pub dialog: Option<DialogKind>,
    pub dialog_forms: DialogFormState,
    pub timeline: TimelineUiState,
    pub viewer: ViewerUiState,
    pub controls: ControlState,
    pub menus: MenuState,
    pub drag: DragState,
    pub home: bool,
    pub win: Cell<[f32; 2]>,

    // Cached rendered stage frame & histogram
    pub stage_pixels: Pixels,
    pub stage_size: [u32; 2],
    pub stage_frame: Option<RenderFrame>,
    pub stage_dirty: bool,
    pub stage_histogram: HistogramBins,

    // Interactive widget states
    pub curve_widget: CurveWidgetState,
    pub levels_widget: LevelsWidgetState,
    pub gradient_widget: GradientWidgetState,

    // Panel search/edit buffers
    pub effects_search: TextEditBox,
    pub project_search: TextEditBox,
    pub palette_search: TextEditBox,
    pub console_input: TextEditBox,

    // Playback, shortcuts & status
    pub status_message: String,
    pub toast: Option<(String, f64)>,
    pub recent_projects: Vec<RecentProject>,
    pub double_key: Option<(char, f64)>,
    pub clock: f64,
    pub last_playback_tick: f64,
    pub loop_playback: bool,
    pub preview_fps: f64,
    pub reduce_motion: bool,
    pub mini_flowchart: bool,
    pub active_layer_viewer_id: Option<u64>,
    pub active_footage_viewer_id: Option<u64>,
}

impl AppState {
    pub fn active_comp(&self) -> Option<&Comp> {
        self.session.active_comp()
    }

    pub fn active_comp_mut(&mut self) -> Option<&mut Comp> {
        self.session.active_comp_mut()
    }

    pub fn selected_layer(&self) -> Option<&Layer> {
        let uid = *self.session.selected_layers.first()?;
        self.active_comp()?.layer_by_id(uid)
    }

    pub fn selected_layer_mut(&mut self) -> Option<&mut Layer> {
        let uid = *self.session.selected_layers.first()?;
        self.active_comp_mut()?.layer_by_id_mut(uid)
    }
}
