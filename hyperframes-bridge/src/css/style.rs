//! Typed computed-style model shared by the cascade, layout solver, parser, and compiler.

use std::collections::BTreeMap;

/// Straight-alpha sRGB-encoded colour, components `0.0..=1.0`.
pub type Rgba = [f64; 4];

/// Linear combination of absolute pixels and a percentage of the containing size.
/// `em`/`rem`/`vw`/`vh`/`calc()` are resolved into this form during cascade.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LenPct {
    pub px: f64,
    /// Fraction, `1.0 == 100%`.
    pub pct: f64,
}

impl LenPct {
    pub const ZERO: Self = Self { px: 0.0, pct: 0.0 };
    pub const fn px(px: f64) -> Self {
        Self { px, pct: 0.0 }
    }
    pub const fn pct(pct: f64) -> Self {
        Self { px: 0.0, pct }
    }
    pub fn resolve(self, basis: f64) -> f64 {
        self.px + self.pct * basis
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Dim {
    #[default]
    Auto,
    Len(LenPct),
    MinContent,
    MaxContent,
    FitContent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Display {
    None,
    #[default]
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Contents,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexDirection {
    #[default]
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

/// Shared keyword set for `justify-*` / `align-*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// `normal` / `auto`.
    #[default]
    Normal,
    Start,
    End,
    Center,
    Stretch,
    Baseline,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackSize {
    Len(LenPct),
    Fr(f64),
    Auto,
    MinContent,
    MaxContent,
    /// `minmax(min px/%, fr)` with a definite minimum.
    MinMaxFr(LenPct, f64),
    MinMaxLen(LenPct, LenPct),
}

/// `grid-column` / `grid-row` placement. Lines are 1-based, negative counts from the end; 0 = auto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridPlacement {
    pub start: i32,
    pub end: i32,
    /// `span n` (0 = unspecified, treated as 1).
    pub span: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlignCss {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhiteSpace {
    #[default]
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    pub color: Rgba,
    /// Position along the gradient line; `None` = evenly distributed (normalise before painting).
    pub pos: Option<LenPct>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BgImage {
    /// CSS angle in degrees (`0 = to top`, `90 = to right`). `corner` is set for `to top right` etc.
    /// as `[x, y]` signs so the renderer can apply the magic-corner rule for non-square boxes.
    Linear { angle_deg: f64, corner: Option<[f64; 2]>, stops: Vec<ColorStop>, repeating: bool },
    /// `size` holds explicit radii; `None` means farthest-corner (or the keyword in `extent`).
    Radial {
        circle: bool,
        extent: String,
        size: Option<[LenPct; 2]>,
        center: [LenPct; 2],
        stops: Vec<ColorStop>,
        repeating: bool,
    },
    Conic { from_deg: f64, center: [LenPct; 2], stops: Vec<ColorStop> },
    Url(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BgLayer {
    pub image: BgImage,
    /// Raw `background-size` for this layer (`"cover"`, `"40px 40px"`, ...).
    pub size: String,
    pub position: [LenPct; 2],
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub dx: f64,
    pub dy: f64,
    pub blur: f64,
    pub spread: f64,
    pub color: Rgba,
    pub inset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterFn {
    /// Standard deviation in px.
    Blur(f64),
    Brightness(f64),
    Contrast(f64),
    Saturate(f64),
    /// Degrees.
    HueRotate(f64),
    Grayscale(f64),
    Sepia(f64),
    Invert(f64),
    Opacity(f64),
    DropShadow(Shadow),
}

/// Decomposed 2D/3D transform using GSAP semantics. Translation is `x + xPercent * width`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformParts {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// `100.0 == 100%` of the element's own border box.
    pub x_percent: f64,
    pub y_percent: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation: f64,
    pub rotation_x: f64,
    pub rotation_y: f64,
    pub skew_x: f64,
    pub skew_y: f64,
    pub perspective: f64,
}

impl Default for TransformParts {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            x_percent: 0.0,
            y_percent: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation: 0.0,
            rotation_x: 0.0,
            rotation_y: 0.0,
            skew_x: 0.0,
            skew_y: 0.0,
            perspective: 0.0,
        }
    }
}

/// One entry of the `animation` property (longhands already merged).
#[derive(Clone, Debug, PartialEq)]
pub struct CssAnimation {
    pub name: String,
    pub duration: f64,
    pub delay: f64,
    /// `f64::INFINITY` for `infinite`.
    pub iterations: f64,
    /// `normal | reverse | alternate | alternate-reverse`.
    pub direction: String,
    /// `none | forwards | backwards | both`.
    pub fill: String,
    pub timing: String,
    pub paused: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    /// Every cascaded + inherited declaration after `var()` substitution (kebab-case longhands and
    /// authored shorthands). Custom properties are included under their `--name`.
    pub raw: BTreeMap<String, String>,
    pub display: Display,
    pub position: Position,
    /// top, right, bottom, left.
    pub inset: [Dim; 4],
    pub width: Dim,
    pub height: Dim,
    pub min_width: Dim,
    pub min_height: Dim,
    pub max_width: Dim,
    pub max_height: Dim,
    pub aspect_ratio: Option<f64>,
    pub border_box: bool,
    pub margin: [Dim; 4],
    pub padding: [LenPct; 4],
    /// Used widths (0 when `border-style: none`).
    pub border_width: [f64; 4],
    pub border_color: [Rgba; 4],
    /// `solid | dashed | dotted | double | none ...`
    pub border_style: [String; 4],
    /// top-left, top-right, bottom-right, bottom-left.
    pub border_radius: [LenPct; 4],
    pub outline_width: f64,
    pub outline_color: Rgba,
    pub outline_style: String,
    pub outline_offset: f64,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f64,
    pub flex_shrink: f64,
    pub flex_basis: Dim,
    pub order: i32,
    /// row-gap, column-gap.
    pub gap: [LenPct; 2],
    pub justify_content: Align,
    pub align_items: Align,
    pub align_content: Align,
    pub align_self: Align,
    pub justify_items: Align,
    pub justify_self: Align,
    pub grid_columns: Vec<TrackSize>,
    pub grid_rows: Vec<TrackSize>,
    pub grid_auto_rows: TrackSize,
    pub grid_auto_columns: TrackSize,
    pub grid_flow_column: bool,
    pub grid_column: GridPlacement,
    pub grid_row: GridPlacement,
    pub object_fit: ObjectFit,
    pub object_position: [LenPct; 2],
    pub overflow_hidden: bool,
    pub z_index: Option<i32>,
    pub opacity: f64,
    pub visible: bool,
    pub font_family: String,
    pub font_size: f64,
    pub font_weight: u32,
    pub italic: bool,
    /// Used line height in px.
    pub line_height: f64,
    pub letter_spacing: f64,
    pub word_spacing: f64,
    pub float_right: bool,
    pub text_align: TextAlignCss,
    pub text_transform: TextTransform,
    pub white_space: WhiteSpace,
    pub text_decoration: String,
    /// `-webkit-text-stroke`: width px + colour.
    pub text_stroke: Option<(f64, Rgba)>,
    pub color: Rgba,
    /// `background-clip: text` / `-webkit-background-clip: text`.
    pub background_clip_text: bool,
    pub background_color: Rgba,
    /// First entry is topmost, as in CSS.
    pub background_layers: Vec<BgLayer>,
    pub box_shadow: Vec<Shadow>,
    pub text_shadow: Vec<Shadow>,
    pub filter: Vec<FilterFn>,
    pub backdrop_filter: Vec<FilterFn>,
    /// Raw `clip-path` value (`None` when `none`).
    pub clip_path: Option<String>,
    /// CSS `mask-image` / `-webkit-mask` gradient alpha mask.
    pub mask_image: Option<BgImage>,
    pub transform: TransformParts,
    pub transform_origin: [LenPct; 2],
    pub mix_blend_mode: String,
    pub animations: Vec<CssAnimation>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        const BLACK: Rgba = [0.0, 0.0, 0.0, 1.0];
        let zero = Dim::Len(LenPct::ZERO);
        Self {
            raw: BTreeMap::new(),
            display: Display::Inline,
            position: Position::Static,
            inset: [Dim::Auto; 4],
            width: Dim::Auto,
            height: Dim::Auto,
            min_width: Dim::Auto,
            min_height: Dim::Auto,
            max_width: Dim::Auto,
            max_height: Dim::Auto,
            aspect_ratio: None,
            border_box: false,
            margin: [zero; 4],
            padding: [LenPct::ZERO; 4],
            border_width: [0.0; 4],
            border_color: [BLACK; 4],
            border_style: std::array::from_fn(|_| "none".to_string()),
            border_radius: [LenPct::ZERO; 4],
            outline_width: 0.0,
            outline_color: BLACK,
            outline_style: "none".to_string(),
            outline_offset: 0.0,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dim::Auto,
            order: 0,
            gap: [LenPct::ZERO; 2],
            justify_content: Align::Normal,
            align_items: Align::Normal,
            align_content: Align::Normal,
            align_self: Align::Normal,
            justify_items: Align::Normal,
            justify_self: Align::Normal,
            grid_columns: Vec::new(),
            grid_rows: Vec::new(),
            grid_auto_rows: TrackSize::Auto,
            grid_auto_columns: TrackSize::Auto,
            grid_flow_column: false,
            grid_column: GridPlacement::default(),
            grid_row: GridPlacement::default(),
            object_fit: ObjectFit::Fill,
            object_position: [LenPct::pct(0.5); 2],
            overflow_hidden: false,
            z_index: None,
            opacity: 1.0,
            visible: true,
            font_family: "Inter".to_string(),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            line_height: 19.2,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            float_right: false,
            text_align: TextAlignCss::Left,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            text_decoration: "none".to_string(),
            text_stroke: None,
            color: BLACK,
            background_clip_text: false,
            background_color: [0.0; 4],
            background_layers: Vec::new(),
            box_shadow: Vec::new(),
            text_shadow: Vec::new(),
            filter: Vec::new(),
            backdrop_filter: Vec::new(),
            clip_path: None,
            mask_image: None,
            transform: TransformParts::default(),
            transform_origin: [LenPct::pct(0.5); 2],
            mix_blend_mode: "normal".to_string(),
            animations: Vec::new(),
        }
    }
}
