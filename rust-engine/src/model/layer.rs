//! Complete layer model: all 38 blend modes, 10 layer kinds, track mattes, 2D/3D transforms,
//! materials, cameras, lights, masks, all 19 vector shape items, text documents & animators,
//! all 9 layer styles + global light, puppet mesh/pins, effect instances, and property-path lookup.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::property::{BezierPath, PropValue, Property};
use super::time::Marker;

/// All 38 EffectCraft / After Effects compositing blend modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Dissolve,
    DancingDissolve,
    Darken,
    Multiply,
    ColorBurn,
    ClassicColorBurn,
    LinearBurn,
    DarkerColor,
    Add,
    Lighten,
    Screen,
    ColorDodge,
    ClassicColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    LinearLight,
    VividLight,
    PinLight,
    HardMix,
    Difference,
    ClassicDifference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
    StencilAlpha,
    StencilLuma,
    SilhouetteAlpha,
    SilhouetteLuma,
    AlphaAdd,
    LuminescentPremul,
}

impl BlendMode {
    /// Complete ordered list of all 38 blend modes.
    pub const ALL: [Self; 38] = [
        Self::Normal,
        Self::Dissolve,
        Self::DancingDissolve,
        Self::Darken,
        Self::Multiply,
        Self::ColorBurn,
        Self::ClassicColorBurn,
        Self::LinearBurn,
        Self::DarkerColor,
        Self::Add,
        Self::Lighten,
        Self::Screen,
        Self::ColorDodge,
        Self::ClassicColorDodge,
        Self::LinearDodge,
        Self::LighterColor,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::HardMix,
        Self::Difference,
        Self::ClassicDifference,
        Self::Exclusion,
        Self::Subtract,
        Self::Divide,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::StencilAlpha,
        Self::StencilLuma,
        Self::SilhouetteAlpha,
        Self::SilhouetteLuma,
        Self::AlphaAdd,
        Self::LuminescentPremul,
    ];

    /// Returns a slice containing all 38 blend modes.
    pub fn all() -> &'static [Self] {
        &Self::ALL
    }

    /// Display name matching EffectCraft / After Effects menus.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Dissolve => "Dissolve",
            Self::DancingDissolve => "Dancing Dissolve",
            Self::Darken => "Darken",
            Self::Multiply => "Multiply",
            Self::ColorBurn => "Color Burn",
            Self::ClassicColorBurn => "Classic Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::DarkerColor => "Darker Color",
            Self::Add => "Add",
            Self::Lighten => "Lighten",
            Self::Screen => "Screen",
            Self::ColorDodge => "Color Dodge",
            Self::ClassicColorDodge => "Classic Color Dodge",
            Self::LinearDodge => "Linear Dodge",
            Self::LighterColor => "Lighter Color",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::LinearLight => "Linear Light",
            Self::VividLight => "Vivid Light",
            Self::PinLight => "Pin Light",
            Self::HardMix => "Hard Mix",
            Self::Difference => "Difference",
            Self::ClassicDifference => "Classic Difference",
            Self::Exclusion => "Exclusion",
            Self::Subtract => "Subtract",
            Self::Divide => "Divide",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
            Self::StencilAlpha => "Stencil Alpha",
            Self::StencilLuma => "Stencil Luma",
            Self::SilhouetteAlpha => "Silhouette Alpha",
            Self::SilhouetteLuma => "Silhouette Luma",
            Self::AlphaAdd => "Alpha Add",
            Self::LuminescentPremul => "Luminescent Premul",
        }
    }

    /// Blend mode UI category group.
    pub const fn category(self) -> &'static str {
        match self {
            Self::Normal | Self::Dissolve | Self::DancingDissolve => "Normal",
            Self::Darken | Self::Multiply | Self::ColorBurn | Self::ClassicColorBurn | Self::LinearBurn | Self::DarkerColor => "Darken",
            Self::Add | Self::Lighten | Self::Screen | Self::ColorDodge | Self::ClassicColorDodge | Self::LinearDodge | Self::LighterColor => {
                "Lighten"
            }
            Self::Overlay | Self::SoftLight | Self::HardLight | Self::LinearLight | Self::VividLight | Self::PinLight | Self::HardMix => "Contrast",
            Self::Difference | Self::ClassicDifference | Self::Exclusion | Self::Subtract | Self::Divide => "Inversion",
            Self::Hue | Self::Saturation | Self::Color | Self::Luminosity => "Component",
            Self::StencilAlpha | Self::StencilLuma | Self::SilhouetteAlpha | Self::SilhouetteLuma | Self::AlphaAdd | Self::LuminescentPremul => {
                "Alpha"
            }
        }
    }

    /// Parses a blend mode by display name or identifier (case-insensitive, ignoring spaces/underscores/hyphens).
    pub fn from_name(name: &str) -> Option<Self> {
        let key = normalize_key(name);
        Self::ALL.iter().copied().find(|m| normalize_key(m.name()) == key)
    }
}

/// All 10 supported layer kinds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayerKind {
    #[default]
    Solid,
    Shape,
    Text,
    Footage,
    Precomp,
    Null,
    Adjustment,
    Camera,
    Light,
    Guide,
}

impl LayerKind {
    pub const ALL: [Self; 10] =
        [Self::Solid, Self::Shape, Self::Text, Self::Footage, Self::Precomp, Self::Null, Self::Adjustment, Self::Camera, Self::Light, Self::Guide];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Shape => "Shape",
            Self::Text => "Text",
            Self::Footage => "Footage",
            Self::Precomp => "Precomp",
            Self::Null => "Null",
            Self::Adjustment => "Adjustment",
            Self::Camera => "Camera",
            Self::Light => "Light",
            Self::Guide => "Guide",
        }
    }
}

/// Track matte compositing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackMatteType {
    #[default]
    None,
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

/// Full 2D/3D layer transform with optional separated X/Y/Z Position channels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub anchor_point: Property,
    pub position: Property,
    pub position_x: Option<Property>,
    pub position_y: Option<Property>,
    pub position_z: Option<Property>,
    pub scale: Property,
    pub orientation: Property,
    pub x_rotation: Property,
    pub y_rotation: Property,
    pub z_rotation: Property,
    pub opacity: Property,
}

impl Default for Transform {
    fn default() -> Self {
        Self::new_centered(960.0, 540.0)
    }
}

impl Transform {
    /// Creates a default transform positioned at `(pos_x, pos_y, 0)` with 100% scale & opacity.
    pub fn new_centered(pos_x: f64, pos_y: f64) -> Self {
        Self {
            anchor_point: Property::new(1, "Anchor Point", "ADBE Anchor Point", PropValue::Vec3([0.0, 0.0, 0.0])),
            position: Property::new(2, "Position", "ADBE Position", PropValue::Vec3([pos_x, pos_y, 0.0])),
            position_x: None,
            position_y: None,
            position_z: None,
            scale: Property::new(3, "Scale", "ADBE Scale", PropValue::Vec3([100.0, 100.0, 100.0])),
            orientation: Property::new(4, "Orientation", "ADBE Orientation", PropValue::Vec3([0.0, 0.0, 0.0])),
            x_rotation: Property::new(5, "X Rotation", "ADBE Rotate X", PropValue::Scalar(0.0)),
            y_rotation: Property::new(6, "Y Rotation", "ADBE Rotate Y", PropValue::Scalar(0.0)),
            z_rotation: Property::new(7, "Rotation", "ADBE Rotate Z", PropValue::Scalar(0.0)),
            opacity: Property::new(8, "Opacity", "ADBE Opacity", PropValue::Scalar(100.0)),
        }
    }

    /// Separates Position into independent X, Y, Z scalar properties.
    pub fn separate_dimensions(&mut self) {
        if self.position.dimensions_separated {
            return;
        }
        let base = self.position.value.as_vec3().unwrap_or([0.0; 3]);
        let mut px = Property::new(self.position.uid.wrapping_add(101), "X Position", "ADBE Position_0", PropValue::Scalar(base[0]));
        let mut py = Property::new(self.position.uid.wrapping_add(102), "Y Position", "ADBE Position_1", PropValue::Scalar(base[1]));
        let mut pz = Property::new(self.position.uid.wrapping_add(103), "Z Position", "ADBE Position_2", PropValue::Scalar(base[2]));
        for kf in &self.position.keyframes {
            let v = kf.value.as_vec3().unwrap_or([0.0; 3]);
            px.add_keyframe(kf.time, PropValue::Scalar(v[0]));
            py.add_keyframe(kf.time, PropValue::Scalar(v[1]));
            pz.add_keyframe(kf.time, PropValue::Scalar(v[2]));
        }
        self.position.dimensions_separated = true;
        self.position_x = Some(px);
        self.position_y = Some(py);
        self.position_z = Some(pz);
    }

    /// Combines separated X/Y/Z Position properties back into `position`.
    pub fn combine_dimensions(&mut self) {
        if !self.position.dimensions_separated {
            return;
        }
        let pos = self.eval_position(0.0);
        self.position.value = PropValue::Vec3(pos);
        self.position.dimensions_separated = false;
        self.position_x = None;
        self.position_y = None;
        self.position_z = None;
    }

    /// Evaluates effective 3D position at `time`, respecting separated X/Y/Z dimensions.
    pub fn eval_position(&self, time: f64) -> [f64; 3] {
        if self.position.dimensions_separated {
            let x = self.position_x.as_ref().and_then(|p| p.eval_at(time).as_f64()).unwrap_or(0.0);
            let y = self.position_y.as_ref().and_then(|p| p.eval_at(time).as_f64()).unwrap_or(0.0);
            let z = self.position_z.as_ref().and_then(|p| p.eval_at(time).as_f64()).unwrap_or(0.0);
            [x, y, z]
        } else {
            self.position.eval_at(time).as_vec3().unwrap_or([0.0; 3])
        }
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "anchorpoint" | "anchor" => Some(&self.anchor_point),
            "position" | "pos" => Some(&self.position),
            "xposition" | "positionx" | "posx" => self.position_x.as_ref(),
            "yposition" | "positiony" | "posy" => self.position_y.as_ref(),
            "zposition" | "positionz" | "posz" => self.position_z.as_ref(),
            "scale" => Some(&self.scale),
            "orientation" => Some(&self.orientation),
            "xrotation" | "rotationx" | "rotx" => Some(&self.x_rotation),
            "yrotation" | "rotationy" | "roty" => Some(&self.y_rotation),
            "zrotation" | "rotationz" | "rotz" | "rotation" => Some(&self.z_rotation),
            "opacity" => Some(&self.opacity),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "anchorpoint" | "anchor" => Some(&mut self.anchor_point),
            "position" | "pos" => Some(&mut self.position),
            "xposition" | "positionx" | "posx" => self.position_x.as_mut(),
            "yposition" | "positiony" | "posy" => self.position_y.as_mut(),
            "zposition" | "positionz" | "posz" => self.position_z.as_mut(),
            "scale" => Some(&mut self.scale),
            "orientation" => Some(&mut self.orientation),
            "xrotation" | "rotationx" | "rotx" => Some(&mut self.x_rotation),
            "yrotation" | "rotationy" | "roty" => Some(&mut self.y_rotation),
            "zrotation" | "rotationz" | "rotz" | "rotation" => Some(&mut self.z_rotation),
            "opacity" => Some(&mut self.opacity),
            _ => None,
        }
    }
}

/// 3D layer shading and shadow material properties.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialOptions {
    /// `0` = Off, `1` = On, `2` = Only.
    pub casts_shadows: Property,
    pub light_transmission: Property,
    pub accepts_shadows: Property,
    pub accepts_lights: Property,
    pub ambient: Property,
    pub diffuse: Property,
    pub specular_intensity: Property,
    pub specular_shininess: Property,
    pub metal: Property,
}

impl Default for MaterialOptions {
    fn default() -> Self {
        Self {
            casts_shadows: Property::new(10, "Casts Shadows", "ADBE Casts Shadows", PropValue::Enum(0)),
            light_transmission: Property::new(11, "Light Transmission", "ADBE Light Transmission", PropValue::Scalar(0.0)),
            accepts_shadows: Property::new(12, "Accepts Shadows", "ADBE Accepts Shadows", PropValue::Bool(true)),
            accepts_lights: Property::new(13, "Accepts Lights", "ADBE Accepts Lights", PropValue::Bool(true)),
            ambient: Property::new(14, "Ambient", "ADBE Ambient Coefficient", PropValue::Scalar(100.0)),
            diffuse: Property::new(15, "Diffuse", "ADBE Diffuse Coefficient", PropValue::Scalar(50.0)),
            specular_intensity: Property::new(16, "Specular Intensity", "ADBE Specular Coefficient", PropValue::Scalar(50.0)),
            specular_shininess: Property::new(17, "Specular Shininess", "ADBE Shininess Coefficient", PropValue::Scalar(5.0)),
            metal: Property::new(18, "Metal", "ADBE Metal Coefficient", PropValue::Scalar(100.0)),
        }
    }
}

impl MaterialOptions {
    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "castsshadows" => Some(&self.casts_shadows),
            "lighttransmission" => Some(&self.light_transmission),
            "acceptsshadows" => Some(&self.accepts_shadows),
            "acceptslights" => Some(&self.accepts_lights),
            "ambient" => Some(&self.ambient),
            "diffuse" => Some(&self.diffuse),
            "specularintensity" => Some(&self.specular_intensity),
            "specularshininess" => Some(&self.specular_shininess),
            "metal" => Some(&self.metal),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "castsshadows" => Some(&mut self.casts_shadows),
            "lighttransmission" => Some(&mut self.light_transmission),
            "acceptsshadows" => Some(&mut self.accepts_shadows),
            "acceptslights" => Some(&mut self.accepts_lights),
            "ambient" => Some(&mut self.ambient),
            "diffuse" => Some(&mut self.diffuse),
            "specularintensity" => Some(&mut self.specular_intensity),
            "specularshininess" => Some(&mut self.specular_shininess),
            "metal" => Some(&mut self.metal),
            _ => None,
        }
    }
}

/// Camera node mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CameraKind {
    OneNode,
    #[default]
    TwoNode,
}

/// Camera aperture bokeh iris shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IrisShape {
    #[default]
    FastRectangle,
    Triangle,
    Square,
    Pentagon,
    Hexagon,
    Heptagon,
    Octagon,
    Nonagon,
    Decagon,
}

/// 3D Camera layer options (optics, depth of field, and iris bokeh).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraOptions {
    pub kind: CameraKind,
    pub point_of_interest: Property,
    pub zoom: Property,
    pub depth_of_field: Property,
    pub focus_distance: Property,
    pub aperture: Property,
    pub blur_level: Property,
    pub iris_shape: IrisShape,
    pub iris_rotation: Property,
    pub iris_roundness: Property,
    pub iris_aspect_ratio: Property,
    pub iris_diffraction_fringe: Property,
    pub highlight_gain: Property,
    pub highlight_threshold: Property,
    pub highlight_saturation: Property,
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self::new_for_comp(1920.0, 1080.0)
    }
}

impl CameraOptions {
    /// Creates a standard 50mm-equivalent camera aimed at the center of a `(width x height)` comp.
    pub fn new_for_comp(width: f64, height: f64) -> Self {
        let zoom = width * (50.0 / 36.0);
        Self {
            kind: CameraKind::TwoNode,
            point_of_interest: Property::new(20, "Point of Interest", "ADBE Anchor Point", PropValue::Vec3([width * 0.5, height * 0.5, 0.0])),
            zoom: Property::new(21, "Zoom", "ADBE Camera Zoom", PropValue::Scalar(zoom)),
            depth_of_field: Property::new(22, "Depth of Field", "ADBE Camera Depth of Field", PropValue::Bool(false)),
            focus_distance: Property::new(23, "Focus Distance", "ADBE Camera Focus Distance", PropValue::Scalar(zoom)),
            aperture: Property::new(24, "Aperture", "ADBE Camera Aperture", PropValue::Scalar(50.0)),
            blur_level: Property::new(25, "Blur Level", "ADBE Camera Blur Level", PropValue::Scalar(100.0)),
            iris_shape: IrisShape::FastRectangle,
            iris_rotation: Property::new(26, "Iris Rotation", "ADBE Iris Rotation", PropValue::Scalar(0.0)),
            iris_roundness: Property::new(27, "Iris Roundness", "ADBE Iris Roundness", PropValue::Scalar(0.0)),
            iris_aspect_ratio: Property::new(28, "Iris Aspect Ratio", "ADBE Iris Aspect Ratio", PropValue::Scalar(1.0)),
            iris_diffraction_fringe: Property::new(29, "Iris Diffraction Fringe", "ADBE Iris Diffraction Fringe", PropValue::Scalar(0.0)),
            highlight_gain: Property::new(30, "Highlight Gain", "ADBE Highlight Gain", PropValue::Scalar(0.0)),
            highlight_threshold: Property::new(31, "Highlight Threshold", "ADBE Highlight Threshold", PropValue::Scalar(1.0)),
            highlight_saturation: Property::new(32, "Highlight Saturation", "ADBE Highlight Saturation", PropValue::Scalar(0.0)),
        }
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "pointofinterest" | "poi" => Some(&self.point_of_interest),
            "zoom" => Some(&self.zoom),
            "depthoffield" | "dof" => Some(&self.depth_of_field),
            "focusdistance" => Some(&self.focus_distance),
            "aperture" => Some(&self.aperture),
            "blurlevel" => Some(&self.blur_level),
            "irisrotation" => Some(&self.iris_rotation),
            "irisroundness" => Some(&self.iris_roundness),
            "irisaspectratio" => Some(&self.iris_aspect_ratio),
            "irisdiffractionfringe" => Some(&self.iris_diffraction_fringe),
            "highlightgain" => Some(&self.highlight_gain),
            "highlightthreshold" => Some(&self.highlight_threshold),
            "highlightsaturation" => Some(&self.highlight_saturation),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "pointofinterest" | "poi" => Some(&mut self.point_of_interest),
            "zoom" => Some(&mut self.zoom),
            "depthoffield" | "dof" => Some(&mut self.depth_of_field),
            "focusdistance" => Some(&mut self.focus_distance),
            "aperture" => Some(&mut self.aperture),
            "blurlevel" => Some(&mut self.blur_level),
            "irisrotation" => Some(&mut self.iris_rotation),
            "irisroundness" => Some(&mut self.iris_roundness),
            "irisaspectratio" => Some(&mut self.iris_aspect_ratio),
            "irisdiffractionfringe" => Some(&mut self.iris_diffraction_fringe),
            "highlightgain" => Some(&mut self.highlight_gain),
            "highlightthreshold" => Some(&mut self.highlight_threshold),
            "highlightsaturation" => Some(&mut self.highlight_saturation),
            _ => None,
        }
    }
}

/// 3D light source type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LightKind {
    Parallel,
    #[default]
    Spot,
    Point,
    Ambient,
}

/// 3D light distance attenuation falloff model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LightFalloff {
    #[default]
    None,
    Smooth,
    InverseSquareClamped,
}

/// 3D Light layer options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightOptions {
    pub kind: LightKind,
    pub point_of_interest: Property,
    pub color: Property,
    pub intensity: Property,
    pub cone_angle: Property,
    pub cone_feather: Property,
    pub falloff: LightFalloff,
    pub radius: Property,
    pub falloff_distance: Property,
    pub casts_shadows: Property,
    pub shadow_darkness: Property,
    pub shadow_diffusion: Property,
}

impl Default for LightOptions {
    fn default() -> Self {
        Self::new(LightKind::Spot)
    }
}

impl LightOptions {
    pub fn new(kind: LightKind) -> Self {
        Self {
            kind,
            point_of_interest: Property::new(40, "Point of Interest", "ADBE Anchor Point", PropValue::Vec3([960.0, 540.0, 0.0])),
            color: Property::new(41, "Color", "ADBE Light Color", PropValue::Color([1.0, 1.0, 1.0, 1.0])),
            intensity: Property::new(42, "Intensity", "ADBE Light Intensity", PropValue::Scalar(100.0)),
            cone_angle: Property::new(43, "Cone Angle", "ADBE Light Cone Angle", PropValue::Scalar(90.0)),
            cone_feather: Property::new(44, "Cone Feather", "ADBE Light Cone Feather 2", PropValue::Scalar(50.0)),
            falloff: LightFalloff::None,
            radius: Property::new(45, "Radius", "ADBE Light Falloff Start Distance", PropValue::Scalar(500.0)),
            falloff_distance: Property::new(46, "Falloff Distance", "ADBE Light Falloff Distance", PropValue::Scalar(500.0)),
            casts_shadows: Property::new(47, "Casts Shadows", "ADBE Light Casts Shadows", PropValue::Bool(false)),
            shadow_darkness: Property::new(48, "Shadow Darkness", "ADBE Light Shadow Darkness", PropValue::Scalar(100.0)),
            shadow_diffusion: Property::new(49, "Shadow Diffusion", "ADBE Light Shadow Diffusion", PropValue::Scalar(0.0)),
        }
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "pointofinterest" | "poi" => Some(&self.point_of_interest),
            "color" => Some(&self.color),
            "intensity" => Some(&self.intensity),
            "coneangle" => Some(&self.cone_angle),
            "conefeather" => Some(&self.cone_feather),
            "radius" => Some(&self.radius),
            "falloffdistance" => Some(&self.falloff_distance),
            "castsshadows" => Some(&self.casts_shadows),
            "shadowdarkness" => Some(&self.shadow_darkness),
            "shadowdiffusion" => Some(&self.shadow_diffusion),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "pointofinterest" | "poi" => Some(&mut self.point_of_interest),
            "color" => Some(&mut self.color),
            "intensity" => Some(&mut self.intensity),
            "coneangle" => Some(&mut self.cone_angle),
            "conefeather" => Some(&mut self.cone_feather),
            "radius" => Some(&mut self.radius),
            "falloffdistance" => Some(&mut self.falloff_distance),
            "castsshadows" => Some(&mut self.casts_shadows),
            "shadowdarkness" => Some(&mut self.shadow_darkness),
            "shadowdiffusion" => Some(&mut self.shadow_diffusion),
            _ => None,
        }
    }
}

/// Mask boolean combination mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaskMode {
    None,
    #[default]
    Add,
    Subtract,
    Intersect,
    Lighten,
    Darken,
    Difference,
}

/// Vector Bezier mask attached to a layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mask {
    pub uid: u64,
    pub name: String,
    pub mode: MaskMode,
    pub inverted: bool,
    pub locked: bool,
    pub path: Property,
    pub feather: Property,
    pub opacity: Property,
    pub expansion: Property,
    pub color: [f32; 4],
}

impl Mask {
    /// Creates a new mask with the given Bezier contour.
    pub fn new(uid: u64, name: impl Into<String>, path: BezierPath) -> Self {
        Self {
            uid,
            name: name.into(),
            mode: MaskMode::Add,
            inverted: false,
            locked: false,
            path: Property::new(uid.wrapping_add(1), "Mask Path", "ADBE Mask Shape", PropValue::Path(path)),
            feather: Property::new(uid.wrapping_add(2), "Mask Feather", "ADBE Mask Feather", PropValue::Vec2([0.0, 0.0])),
            opacity: Property::new(uid.wrapping_add(3), "Mask Opacity", "ADBE Mask Opacity", PropValue::Scalar(100.0)),
            expansion: Property::new(uid.wrapping_add(4), "Mask Expansion", "ADBE Mask Offset", PropValue::Scalar(0.0)),
            color: [0.95, 0.78, 0.2, 1.0],
        }
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "maskpath" | "path" | "shape" => Some(&self.path),
            "maskfeather" | "feather" => Some(&self.feather),
            "maskopacity" | "opacity" => Some(&self.opacity),
            "maskexpansion" | "expansion" | "offset" => Some(&self.expansion),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "maskpath" | "path" | "shape" => Some(&mut self.path),
            "maskfeather" | "feather" => Some(&mut self.feather),
            "maskopacity" | "opacity" => Some(&mut self.opacity),
            "maskexpansion" | "expansion" | "offset" => Some(&mut self.expansion),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Shape Layer Contents (all 19 items)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Projecting,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub offset: f64,
    pub color: [f64; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PolystarKind {
    #[default]
    Star,
    Polygon,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrimMultipleShapes {
    #[default]
    Simultaneously,
    Individually,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MergePathsMode {
    #[default]
    Merge,
    Add,
    Subtract,
    Intersect,
    ExcludeIntersections,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZigZagPoints {
    #[default]
    Corner,
    Smooth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WigglePoints {
    #[default]
    Corner,
    Smooth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RepeaterComposite {
    #[default]
    Below,
    Above,
}

/// 2D transform shared by shape groups, repeaters, and wiggle transform modifiers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeTransform {
    pub anchor_point: Property,
    pub position: Property,
    pub scale: Property,
    pub skew: Property,
    pub skew_axis: Property,
    pub rotation: Property,
    pub opacity: Property,
}

impl Default for ShapeTransform {
    fn default() -> Self {
        Self {
            anchor_point: Property::new(1, "Anchor Point", "ADBE Vector Anchor", PropValue::Vec2([0.0, 0.0])),
            position: Property::new(2, "Position", "ADBE Vector Position", PropValue::Vec2([0.0, 0.0])),
            scale: Property::new(3, "Scale", "ADBE Vector Scale", PropValue::Vec2([100.0, 100.0])),
            skew: Property::new(4, "Skew", "ADBE Vector Skew", PropValue::Scalar(0.0)),
            skew_axis: Property::new(5, "Skew Axis", "ADBE Vector Skew Axis", PropValue::Scalar(0.0)),
            rotation: Property::new(6, "Rotation", "ADBE Vector Rotation", PropValue::Scalar(0.0)),
            opacity: Property::new(7, "Opacity", "ADBE Vector Group Opacity", PropValue::Scalar(100.0)),
        }
    }
}

impl ShapeTransform {
    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "anchorpoint" | "anchor" => Some(&self.anchor_point),
            "position" | "pos" => Some(&self.position),
            "scale" => Some(&self.scale),
            "skew" => Some(&self.skew),
            "skewaxis" => Some(&self.skew_axis),
            "rotation" => Some(&self.rotation),
            "opacity" => Some(&self.opacity),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "anchorpoint" | "anchor" => Some(&mut self.anchor_point),
            "position" | "pos" => Some(&mut self.position),
            "scale" => Some(&mut self.scale),
            "skew" => Some(&mut self.skew),
            "skewaxis" => Some(&mut self.skew_axis),
            "rotation" => Some(&mut self.rotation),
            "opacity" => Some(&mut self.opacity),
            _ => None,
        }
    }
}

/// All 19 vector shape layer items (groups, generators, paints, and path modifiers).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeItem {
    Group {
        uid: u64,
        name: String,
        enabled: bool,
        blend_mode: BlendMode,
        items: Vec<ShapeItem>,
        transform: ShapeTransform,
    },
    Rect {
        uid: u64,
        name: String,
        enabled: bool,
        size: Property,
        position: Property,
        roundness: Property,
        reversed: bool,
    },
    Ellipse {
        uid: u64,
        name: String,
        enabled: bool,
        size: Property,
        position: Property,
        reversed: bool,
    },
    Polystar {
        uid: u64,
        name: String,
        enabled: bool,
        kind: PolystarKind,
        points: Property,
        position: Property,
        rotation: Property,
        inner_radius: Property,
        outer_radius: Property,
        inner_roundness: Property,
        outer_roundness: Property,
        reversed: bool,
    },
    Path {
        uid: u64,
        name: String,
        enabled: bool,
        path: Property,
        reversed: bool,
    },
    Fill {
        uid: u64,
        name: String,
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        opacity: Property,
        fill_rule: FillRule,
    },
    Stroke {
        uid: u64,
        name: String,
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        opacity: Property,
        width: Property,
        line_cap: LineCap,
        line_join: LineJoin,
        miter_limit: Property,
        dashes: Vec<Property>,
        dash_offset: Property,
    },
    GradientFill {
        uid: u64,
        name: String,
        enabled: bool,
        blend_mode: BlendMode,
        kind: GradientKind,
        start_point: Property,
        end_point: Property,
        highlight_length: Property,
        highlight_angle: Property,
        stops: Vec<GradientStop>,
        opacity: Property,
        fill_rule: FillRule,
    },
    GradientStroke {
        uid: u64,
        name: String,
        enabled: bool,
        blend_mode: BlendMode,
        kind: GradientKind,
        start_point: Property,
        end_point: Property,
        highlight_length: Property,
        highlight_angle: Property,
        stops: Vec<GradientStop>,
        opacity: Property,
        width: Property,
        line_cap: LineCap,
        line_join: LineJoin,
        miter_limit: Property,
        dashes: Vec<Property>,
        dash_offset: Property,
    },
    TrimPaths {
        uid: u64,
        name: String,
        enabled: bool,
        start: Property,
        end: Property,
        offset: Property,
        mode: TrimMultipleShapes,
    },
    Repeater {
        uid: u64,
        name: String,
        enabled: bool,
        copies: Property,
        offset: Property,
        composite: RepeaterComposite,
        transform: ShapeTransform,
        start_opacity: Property,
        end_opacity: Property,
    },
    RoundCorners {
        uid: u64,
        name: String,
        enabled: bool,
        radius: Property,
    },
    OffsetPaths {
        uid: u64,
        name: String,
        enabled: bool,
        amount: Property,
        line_join: LineJoin,
        miter_limit: Property,
        copies: Property,
        copy_offset: Property,
    },
    ZigZag {
        uid: u64,
        name: String,
        enabled: bool,
        size: Property,
        ridges_per_segment: Property,
        points: ZigZagPoints,
    },
    Twist {
        uid: u64,
        name: String,
        enabled: bool,
        angle: Property,
        center: Property,
    },
    WigglePaths {
        uid: u64,
        name: String,
        enabled: bool,
        size: Property,
        detail: Property,
        points: WigglePoints,
        wiggles_per_second: Property,
        correlation: Property,
        temporal_phase: Property,
        spatial_phase: Property,
        random_seed: Property,
    },
    WiggleTransform {
        uid: u64,
        name: String,
        enabled: bool,
        wiggles_per_second: Property,
        correlation: Property,
        temporal_phase: Property,
        spatial_phase: Property,
        lock_dimensions: bool,
        random_seed: Property,
        transform: ShapeTransform,
    },
    PuckerBloat {
        uid: u64,
        name: String,
        enabled: bool,
        amount: Property,
    },
    MergePaths {
        uid: u64,
        name: String,
        enabled: bool,
        mode: MergePathsMode,
    },
}

impl ShapeItem {
    pub fn uid(&self) -> u64 {
        match self {
            Self::Group { uid, .. }
            | Self::Rect { uid, .. }
            | Self::Ellipse { uid, .. }
            | Self::Polystar { uid, .. }
            | Self::Path { uid, .. }
            | Self::Fill { uid, .. }
            | Self::Stroke { uid, .. }
            | Self::GradientFill { uid, .. }
            | Self::GradientStroke { uid, .. }
            | Self::TrimPaths { uid, .. }
            | Self::Repeater { uid, .. }
            | Self::RoundCorners { uid, .. }
            | Self::OffsetPaths { uid, .. }
            | Self::ZigZag { uid, .. }
            | Self::Twist { uid, .. }
            | Self::WigglePaths { uid, .. }
            | Self::WiggleTransform { uid, .. }
            | Self::PuckerBloat { uid, .. }
            | Self::MergePaths { uid, .. } => *uid,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Group { name, .. }
            | Self::Rect { name, .. }
            | Self::Ellipse { name, .. }
            | Self::Polystar { name, .. }
            | Self::Path { name, .. }
            | Self::Fill { name, .. }
            | Self::Stroke { name, .. }
            | Self::GradientFill { name, .. }
            | Self::GradientStroke { name, .. }
            | Self::TrimPaths { name, .. }
            | Self::Repeater { name, .. }
            | Self::RoundCorners { name, .. }
            | Self::OffsetPaths { name, .. }
            | Self::ZigZag { name, .. }
            | Self::Twist { name, .. }
            | Self::WigglePaths { name, .. }
            | Self::WiggleTransform { name, .. }
            | Self::PuckerBloat { name, .. }
            | Self::MergePaths { name, .. } => name.as_str(),
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::Group { enabled, .. }
            | Self::Rect { enabled, .. }
            | Self::Ellipse { enabled, .. }
            | Self::Polystar { enabled, .. }
            | Self::Path { enabled, .. }
            | Self::Fill { enabled, .. }
            | Self::Stroke { enabled, .. }
            | Self::GradientFill { enabled, .. }
            | Self::GradientStroke { enabled, .. }
            | Self::TrimPaths { enabled, .. }
            | Self::Repeater { enabled, .. }
            | Self::RoundCorners { enabled, .. }
            | Self::OffsetPaths { enabled, .. }
            | Self::ZigZag { enabled, .. }
            | Self::Twist { enabled, .. }
            | Self::WigglePaths { enabled, .. }
            | Self::WiggleTransform { enabled, .. }
            | Self::PuckerBloat { enabled, .. }
            | Self::MergePaths { enabled, .. } => *enabled,
        }
    }

    /// Walks sub-path segments inside this shape item (e.g. `["Size"]`, `["Transform", "Scale"]`, or nested group items).
    pub fn property_by_segments(&self, segs: &[&str]) -> Option<&Property> {
        let first = *segs.first()?;
        let k = normalize_key(first);
        match self {
            Self::Group { items, transform, .. } => {
                if k == "transform" {
                    return segs.get(1).and_then(|n| transform.property_by_name(n));
                }
                if k == "contents" {
                    return find_shape_item_prop(items, &segs[1..]);
                }
                if let Some(p) = find_shape_item_prop(items, segs) {
                    return Some(p);
                }
                transform.property_by_name(first)
            }
            Self::Rect { size, position, roundness, .. } => match k.as_str() {
                "size" => Some(size),
                "position" => Some(position),
                "roundness" => Some(roundness),
                _ => None,
            },
            Self::Ellipse { size, position, .. } => match k.as_str() {
                "size" => Some(size),
                "position" => Some(position),
                _ => None,
            },
            Self::Polystar { points, position, rotation, inner_radius, outer_radius, inner_roundness, outer_roundness, .. } => match k.as_str() {
                "points" => Some(points),
                "position" => Some(position),
                "rotation" => Some(rotation),
                "innerradius" => Some(inner_radius),
                "outerradius" => Some(outer_radius),
                "innerroundness" => Some(inner_roundness),
                "outerroundness" => Some(outer_roundness),
                _ => None,
            },
            Self::Path { path, .. } => match k.as_str() {
                "path" => Some(path),
                _ => None,
            },
            Self::Fill { color, opacity, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                _ => None,
            },
            Self::Stroke { color, opacity, width, miter_limit, dash_offset, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "width" | "strokewidth" => Some(width),
                "miterlimit" => Some(miter_limit),
                "dashoffset" => Some(dash_offset),
                _ => None,
            },
            Self::GradientFill { start_point, end_point, highlight_length, highlight_angle, opacity, .. } => match k.as_str() {
                "startpoint" => Some(start_point),
                "endpoint" => Some(end_point),
                "highlightlength" => Some(highlight_length),
                "highlightangle" => Some(highlight_angle),
                "opacity" => Some(opacity),
                _ => None,
            },
            Self::GradientStroke { start_point, end_point, highlight_length, highlight_angle, opacity, width, miter_limit, dash_offset, .. } => {
                match k.as_str() {
                    "startpoint" => Some(start_point),
                    "endpoint" => Some(end_point),
                    "highlightlength" => Some(highlight_length),
                    "highlightangle" => Some(highlight_angle),
                    "opacity" => Some(opacity),
                    "width" | "strokewidth" => Some(width),
                    "miterlimit" => Some(miter_limit),
                    "dashoffset" => Some(dash_offset),
                    _ => None,
                }
            }
            Self::TrimPaths { start, end, offset, .. } => match k.as_str() {
                "start" => Some(start),
                "end" => Some(end),
                "offset" => Some(offset),
                _ => None,
            },
            Self::Repeater { copies, offset, transform, start_opacity, end_opacity, .. } => match k.as_str() {
                "copies" => Some(copies),
                "offset" => Some(offset),
                "startopacity" => Some(start_opacity),
                "endopacity" => Some(end_opacity),
                "transform" => segs.get(1).and_then(|n| transform.property_by_name(n)),
                _ => transform.property_by_name(first),
            },
            Self::RoundCorners { radius, .. } => match k.as_str() {
                "radius" => Some(radius),
                _ => None,
            },
            Self::OffsetPaths { amount, miter_limit, copies, copy_offset, .. } => match k.as_str() {
                "amount" => Some(amount),
                "miterlimit" => Some(miter_limit),
                "copies" => Some(copies),
                "copyoffset" => Some(copy_offset),
                _ => None,
            },
            Self::ZigZag { size, ridges_per_segment, .. } => match k.as_str() {
                "size" => Some(size),
                "ridgespersegment" => Some(ridges_per_segment),
                _ => None,
            },
            Self::Twist { angle, center, .. } => match k.as_str() {
                "angle" => Some(angle),
                "center" => Some(center),
                _ => None,
            },
            Self::WigglePaths { size, detail, wiggles_per_second, correlation, temporal_phase, spatial_phase, random_seed, .. } => match k.as_str() {
                "size" => Some(size),
                "detail" => Some(detail),
                "wigglespersecond" | "wigglessec" => Some(wiggles_per_second),
                "correlation" => Some(correlation),
                "temporalphase" => Some(temporal_phase),
                "spatialphase" => Some(spatial_phase),
                "randomseed" => Some(random_seed),
                _ => None,
            },
            Self::WiggleTransform { wiggles_per_second, correlation, temporal_phase, spatial_phase, random_seed, transform, .. } => {
                match k.as_str() {
                    "wigglespersecond" | "wigglessec" => Some(wiggles_per_second),
                    "correlation" => Some(correlation),
                    "temporalphase" => Some(temporal_phase),
                    "spatialphase" => Some(spatial_phase),
                    "randomseed" => Some(random_seed),
                    "transform" => segs.get(1).and_then(|n| transform.property_by_name(n)),
                    _ => transform.property_by_name(first),
                }
            }
            Self::PuckerBloat { amount, .. } => match k.as_str() {
                "amount" => Some(amount),
                _ => None,
            },
            Self::MergePaths { .. } => None,
        }
    }

    pub fn property_by_segments_mut(&mut self, segs: &[&str]) -> Option<&mut Property> {
        let first = *segs.first()?;
        let k = normalize_key(first);
        match self {
            Self::Group { items, transform, .. } => {
                if k == "transform" {
                    return segs.get(1).and_then(|n| transform.property_by_name_mut(n));
                }
                if k == "contents" {
                    return find_shape_item_prop_mut(items, &segs[1..]);
                }
                if find_shape_item_prop(items, segs).is_some() {
                    return find_shape_item_prop_mut(items, segs);
                }
                transform.property_by_name_mut(first)
            }
            Self::Rect { size, position, roundness, .. } => match k.as_str() {
                "size" => Some(size),
                "position" => Some(position),
                "roundness" => Some(roundness),
                _ => None,
            },
            Self::Ellipse { size, position, .. } => match k.as_str() {
                "size" => Some(size),
                "position" => Some(position),
                _ => None,
            },
            Self::Polystar { points, position, rotation, inner_radius, outer_radius, inner_roundness, outer_roundness, .. } => match k.as_str() {
                "points" => Some(points),
                "position" => Some(position),
                "rotation" => Some(rotation),
                "innerradius" => Some(inner_radius),
                "outerradius" => Some(outer_radius),
                "innerroundness" => Some(inner_roundness),
                "outerroundness" => Some(outer_roundness),
                _ => None,
            },
            Self::Path { path, .. } => match k.as_str() {
                "path" => Some(path),
                _ => None,
            },
            Self::Fill { color, opacity, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                _ => None,
            },
            Self::Stroke { color, opacity, width, miter_limit, dash_offset, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "width" | "strokewidth" => Some(width),
                "miterlimit" => Some(miter_limit),
                "dashoffset" => Some(dash_offset),
                _ => None,
            },
            Self::GradientFill { start_point, end_point, highlight_length, highlight_angle, opacity, .. } => match k.as_str() {
                "startpoint" => Some(start_point),
                "endpoint" => Some(end_point),
                "highlightlength" => Some(highlight_length),
                "highlightangle" => Some(highlight_angle),
                "opacity" => Some(opacity),
                _ => None,
            },
            Self::GradientStroke { start_point, end_point, highlight_length, highlight_angle, opacity, width, miter_limit, dash_offset, .. } => {
                match k.as_str() {
                    "startpoint" => Some(start_point),
                    "endpoint" => Some(end_point),
                    "highlightlength" => Some(highlight_length),
                    "highlightangle" => Some(highlight_angle),
                    "opacity" => Some(opacity),
                    "width" | "strokewidth" => Some(width),
                    "miterlimit" => Some(miter_limit),
                    "dashoffset" => Some(dash_offset),
                    _ => None,
                }
            }
            Self::TrimPaths { start, end, offset, .. } => match k.as_str() {
                "start" => Some(start),
                "end" => Some(end),
                "offset" => Some(offset),
                _ => None,
            },
            Self::Repeater { copies, offset, transform, start_opacity, end_opacity, .. } => match k.as_str() {
                "copies" => Some(copies),
                "offset" => Some(offset),
                "startopacity" => Some(start_opacity),
                "endopacity" => Some(end_opacity),
                "transform" => segs.get(1).and_then(|n| transform.property_by_name_mut(n)),
                _ => transform.property_by_name_mut(first),
            },
            Self::RoundCorners { radius, .. } => match k.as_str() {
                "radius" => Some(radius),
                _ => None,
            },
            Self::OffsetPaths { amount, miter_limit, copies, copy_offset, .. } => match k.as_str() {
                "amount" => Some(amount),
                "miterlimit" => Some(miter_limit),
                "copies" => Some(copies),
                "copyoffset" => Some(copy_offset),
                _ => None,
            },
            Self::ZigZag { size, ridges_per_segment, .. } => match k.as_str() {
                "size" => Some(size),
                "ridgespersegment" => Some(ridges_per_segment),
                _ => None,
            },
            Self::Twist { angle, center, .. } => match k.as_str() {
                "angle" => Some(angle),
                "center" => Some(center),
                _ => None,
            },
            Self::WigglePaths { size, detail, wiggles_per_second, correlation, temporal_phase, spatial_phase, random_seed, .. } => match k.as_str() {
                "size" => Some(size),
                "detail" => Some(detail),
                "wigglespersecond" | "wigglessec" => Some(wiggles_per_second),
                "correlation" => Some(correlation),
                "temporalphase" => Some(temporal_phase),
                "spatialphase" => Some(spatial_phase),
                "randomseed" => Some(random_seed),
                _ => None,
            },
            Self::WiggleTransform { wiggles_per_second, correlation, temporal_phase, spatial_phase, random_seed, transform, .. } => {
                match k.as_str() {
                    "wigglespersecond" | "wigglessec" => Some(wiggles_per_second),
                    "correlation" => Some(correlation),
                    "temporalphase" => Some(temporal_phase),
                    "spatialphase" => Some(spatial_phase),
                    "randomseed" => Some(random_seed),
                    "transform" => segs.get(1).and_then(|n| transform.property_by_name_mut(n)),
                    _ => transform.property_by_name_mut(first),
                }
            }
            Self::PuckerBloat { amount, .. } => match k.as_str() {
                "amount" => Some(amount),
                _ => None,
            },
            Self::MergePaths { .. } => None,
        }
    }
}

fn find_shape_item_prop<'a>(items: &'a [ShapeItem], segs: &[&str]) -> Option<&'a Property> {
    let target = *segs.first()?;
    let rest = &segs[1..];
    if rest.is_empty() {
        return None;
    }
    if let Ok(idx) = target.parse::<usize>()
        && let Some(item) = items.get(idx)
    {
        return item.property_by_segments(rest);
    }
    let key = normalize_key(target);
    items.iter().find(|it| normalize_key(it.name()) == key).and_then(|it| it.property_by_segments(rest))
}

fn find_shape_item_prop_mut<'a>(items: &'a mut [ShapeItem], segs: &[&str]) -> Option<&'a mut Property> {
    let target = *segs.first()?;
    let rest = &segs[1..];
    if rest.is_empty() {
        return None;
    }
    if let Ok(idx) = target.parse::<usize>()
        && idx < items.len()
    {
        return items[idx].property_by_segments_mut(rest);
    }
    let key = normalize_key(target);
    items.iter_mut().find(|it| normalize_key(it.name()) == key).and_then(|it| it.property_by_segments_mut(rest))
}

// ---------------------------------------------------------------------------
// Text Document & Text Animators
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    JustifyLeft,
    JustifyCenter,
    JustifyRight,
    JustifyAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RangeSelectorMode {
    #[default]
    Add,
    Subtract,
    Intersect,
    Min,
    Max,
    Difference,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RangeSelectorShape {
    #[default]
    Square,
    RampUp,
    RampDown,
    Triangle,
    Round,
    Smooth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RangeSelectorUnits {
    #[default]
    Percentage,
    Index,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RangeSelectorBasedOn {
    #[default]
    Characters,
    CharactersExcludingSpaces,
    Words,
    Lines,
}

/// Text animator range selector with all 6 falloff shapes, ease high/low, and random order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RangeSelector {
    pub uid: u64,
    pub name: String,
    pub start: Property,
    pub end: Property,
    pub offset: Property,
    pub units: RangeSelectorUnits,
    pub based_on: RangeSelectorBasedOn,
    pub mode: RangeSelectorMode,
    pub amount: Property,
    pub shape: RangeSelectorShape,
    pub smoothness: Property,
    pub ease_high: Property,
    pub ease_low: Property,
    pub randomize_order: bool,
    pub random_seed: Property,
}

impl Default for RangeSelector {
    fn default() -> Self {
        Self::new(1, "Range Selector 1")
    }
}

impl RangeSelector {
    pub fn new(uid: u64, name: impl Into<String>) -> Self {
        Self {
            uid,
            name: name.into(),
            start: Property::new(uid.wrapping_add(1), "Start", "ADBE Text Percent Start", PropValue::Scalar(0.0)),
            end: Property::new(uid.wrapping_add(2), "End", "ADBE Text Percent End", PropValue::Scalar(100.0)),
            offset: Property::new(uid.wrapping_add(3), "Offset", "ADBE Text Percent Offset", PropValue::Scalar(0.0)),
            units: RangeSelectorUnits::Percentage,
            based_on: RangeSelectorBasedOn::Characters,
            mode: RangeSelectorMode::Add,
            amount: Property::new(uid.wrapping_add(4), "Amount", "ADBE Text Selector Max Amount", PropValue::Scalar(100.0)),
            shape: RangeSelectorShape::Square,
            smoothness: Property::new(uid.wrapping_add(5), "Smoothness", "ADBE Text Selector Smoothness", PropValue::Scalar(100.0)),
            ease_high: Property::new(uid.wrapping_add(6), "Ease High", "ADBE Text Levels Max Ease", PropValue::Scalar(0.0)),
            ease_low: Property::new(uid.wrapping_add(7), "Ease Low", "ADBE Text Levels Min Ease", PropValue::Scalar(0.0)),
            randomize_order: false,
            random_seed: Property::new(uid.wrapping_add(8), "Random Seed", "ADBE Text Random Seed", PropValue::Scalar(0.0)),
        }
    }

    /// Evaluates the selector weight in `[-1.0, 1.0]` for element `index` out of `total` at `time`.
    pub fn weight_for_index(&self, index: usize, total: usize, time: f64) -> f64 {
        if total == 0 {
            return 0.0;
        }
        let eff_idx = if self.randomize_order {
            let seed = self.random_seed.eval_at(time).as_f64().unwrap_or(0.0) as u64;
            let mut h = (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            h ^= h >> 30;
            h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            h ^= h >> 27;
            (h as usize) % total
        } else {
            index
        };

        let mut start = self.start.eval_at(time).as_f64().unwrap_or(0.0);
        let mut end = self.end.eval_at(time).as_f64().unwrap_or(100.0);
        let offset = self.offset.eval_at(time).as_f64().unwrap_or(0.0);
        if self.units == RangeSelectorUnits::Percentage {
            start = (start + offset) * 0.01;
            end = (end + offset) * 0.01;
        } else {
            let inv = 1.0 / total as f64;
            start = (start + offset) * inv;
            end = (end + offset) * inv;
        }
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        let pos = (eff_idx as f64 + 0.5) / total as f64;
        let span = end - start;
        let raw = if span <= 1e-9 || pos < start || pos > end {
            0.0
        } else {
            let u = ((pos - start) / span).clamp(0.0, 1.0);
            match self.shape {
                RangeSelectorShape::Square => 1.0,
                RangeSelectorShape::RampUp => u,
                RangeSelectorShape::RampDown => 1.0 - u,
                RangeSelectorShape::Triangle => 1.0 - (2.0 * u - 1.0).abs(),
                RangeSelectorShape::Round => (1.0 - (2.0 * u - 1.0).powi(2)).max(0.0).sqrt(),
                RangeSelectorShape::Smooth => 0.5 * (1.0 - (std::f64::consts::TAU * u).cos()),
            }
        };

        let eh = (self.ease_high.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(-1.0, 1.0);
        let el = (self.ease_low.eval_at(time).as_f64().unwrap_or(0.0) * 0.01).clamp(-1.0, 1.0);
        let eased = if (eh.abs() > 1e-6 || el.abs() > 1e-6) && raw > 0.0 && raw < 1.0 {
            let p_low = (1.0 + el).max(0.1);
            let p_high = (1.0 - eh).max(0.1);
            raw.powf(p_low / p_high).clamp(0.0, 1.0)
        } else {
            raw
        };
        let amount = self.amount.eval_at(time).as_f64().unwrap_or(100.0) * 0.01;
        eased * amount
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "start" => Some(&self.start),
            "end" => Some(&self.end),
            "offset" => Some(&self.offset),
            "amount" => Some(&self.amount),
            "smoothness" => Some(&self.smoothness),
            "easehigh" => Some(&self.ease_high),
            "easelow" => Some(&self.ease_low),
            "randomseed" => Some(&self.random_seed),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "start" => Some(&mut self.start),
            "end" => Some(&mut self.end),
            "offset" => Some(&mut self.offset),
            "amount" => Some(&mut self.amount),
            "smoothness" => Some(&mut self.smoothness),
            "easehigh" => Some(&mut self.ease_high),
            "easelow" => Some(&mut self.ease_low),
            "randomseed" => Some(&mut self.random_seed),
            _ => None,
        }
    }
}

/// Per-character text animator holding one or more range selectors and animated transform/color/tracking/blur deltas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextAnimator {
    pub uid: u64,
    pub name: String,
    pub enabled: bool,
    pub selectors: Vec<RangeSelector>,
    pub anchor_point: Option<Property>,
    pub position: Option<Property>,
    pub scale: Option<Property>,
    pub skew: Option<Property>,
    pub skew_axis: Option<Property>,
    pub rotation: Option<Property>,
    pub opacity: Option<Property>,
    pub fill_color: Option<Property>,
    pub fill_opacity: Option<Property>,
    pub stroke_color: Option<Property>,
    pub stroke_width: Option<Property>,
    pub tracking: Option<Property>,
    pub line_spacing: Option<Property>,
    pub character_offset: Option<Property>,
    pub blur: Option<Property>,
}

impl TextAnimator {
    pub fn new(uid: u64, name: impl Into<String>) -> Self {
        Self {
            uid,
            name: name.into(),
            enabled: true,
            selectors: vec![RangeSelector::new(uid.wrapping_add(10), "Range Selector 1")],
            ..Self::default()
        }
    }

    pub fn property_by_segments(&self, segs: &[&str]) -> Option<&Property> {
        let first = *segs.first()?;
        let k = normalize_key(first);
        if k == "rangeselector" || k == "selector" || k == "selectors" {
            let rest = &segs[1..];
            if rest.is_empty() {
                return None;
            }
            if let Ok(idx) = rest[0].parse::<usize>() {
                return self.selectors.get(idx).and_then(|s| rest.get(1).and_then(|n| s.property_by_name(n)));
            }
            return self.selectors.first().and_then(|s| s.property_by_name(rest[0]));
        }
        match k.as_str() {
            "anchorpoint" => self.anchor_point.as_ref(),
            "position" => self.position.as_ref(),
            "scale" => self.scale.as_ref(),
            "skew" => self.skew.as_ref(),
            "skewaxis" => self.skew_axis.as_ref(),
            "rotation" => self.rotation.as_ref(),
            "opacity" => self.opacity.as_ref(),
            "fillcolor" => self.fill_color.as_ref(),
            "fillopacity" => self.fill_opacity.as_ref(),
            "strokecolor" => self.stroke_color.as_ref(),
            "strokewidth" => self.stroke_width.as_ref(),
            "tracking" | "trackingamount" => self.tracking.as_ref(),
            "linespacing" => self.line_spacing.as_ref(),
            "characteroffset" => self.character_offset.as_ref(),
            "blur" => self.blur.as_ref(),
            _ => None,
        }
    }

    pub fn property_by_segments_mut(&mut self, segs: &[&str]) -> Option<&mut Property> {
        let first = *segs.first()?;
        let k = normalize_key(first);
        if k == "rangeselector" || k == "selector" || k == "selectors" {
            let rest = &segs[1..];
            if rest.is_empty() {
                return None;
            }
            if let Ok(idx) = rest[0].parse::<usize>() {
                return self.selectors.get_mut(idx).and_then(|s| rest.get(1).and_then(|n| s.property_by_name_mut(n)));
            }
            return self.selectors.first_mut().and_then(|s| s.property_by_name_mut(rest[0]));
        }
        match k.as_str() {
            "anchorpoint" => self.anchor_point.as_mut(),
            "position" => self.position.as_mut(),
            "scale" => self.scale.as_mut(),
            "skew" => self.skew.as_mut(),
            "skewaxis" => self.skew_axis.as_mut(),
            "rotation" => self.rotation.as_mut(),
            "opacity" => self.opacity.as_mut(),
            "fillcolor" => self.fill_color.as_mut(),
            "fillopacity" => self.fill_opacity.as_mut(),
            "strokecolor" => self.stroke_color.as_mut(),
            "strokewidth" => self.stroke_width.as_mut(),
            "tracking" | "trackingamount" => self.tracking.as_mut(),
            "linespacing" => self.line_spacing.as_mut(),
            "characteroffset" => self.character_offset.as_mut(),
            "blur" => self.blur.as_mut(),
            _ => None,
        }
    }
}

/// Complete text layer typography, paragraph settings, source text property, and animators.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextDocument {
    pub text: String,
    pub font_family: String,
    pub font_style: String,
    pub font_size: f64,
    pub fill_color: [f64; 4],
    pub apply_fill: bool,
    pub stroke_color: [f64; 4],
    pub apply_stroke: bool,
    pub stroke_width: f64,
    pub stroke_over_fill: bool,
    pub tracking: f64,
    #[serde(default)]
    pub word_spacing: f64,
    pub leading: Option<f64>,
    pub baseline_shift: f64,
    pub horizontal_scale: f64,
    pub vertical_scale: f64,
    pub faux_bold: bool,
    pub faux_italic: bool,
    pub all_caps: bool,
    pub small_caps: bool,
    pub align: TextAlign,
    pub box_size: Option<[f64; 2]>,
    pub path_mask_index: Option<usize>,
    pub source_text: Property,
    pub animators: Vec<TextAnimator>,
}

impl Default for TextDocument {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextDocument {
    pub fn new(text: impl Into<String>) -> Self {
        let s = text.into();
        Self {
            source_text: Property::new(60, "Source Text", "ADBE Text Document", PropValue::Text(s.clone())),
            text: s,
            font_family: "Sans".to_string(),
            font_style: "Regular".to_string(),
            font_size: 72.0,
            fill_color: [1.0, 1.0, 1.0, 1.0],
            apply_fill: true,
            stroke_color: [0.0, 0.0, 0.0, 1.0],
            apply_stroke: false,
            stroke_width: 2.0,
            stroke_over_fill: false,
            tracking: 0.0,
            word_spacing: 0.0,
            leading: None,
            baseline_shift: 0.0,
            horizontal_scale: 100.0,
            vertical_scale: 100.0,
            faux_bold: false,
            faux_italic: false,
            all_caps: false,
            small_caps: false,
            align: TextAlign::Left,
            box_size: None,
            path_mask_index: None,
            animators: Vec::new(),
        }
    }

    /// Evaluates the active text string at `time` (checking animated `source_text` first).
    pub fn text_at(&self, time: f64) -> String {
        if self.source_text.is_animated()
            && let Some(s) = self.source_text.eval_at(time).as_str()
        {
            return s.to_string();
        }
        if !self.text.is_empty() { self.text.clone() } else { self.source_text.value.as_str().unwrap_or("").to_string() }
    }
}

// ---------------------------------------------------------------------------
// Layer Styles (all 9) + Global Light
// ---------------------------------------------------------------------------

/// Composition-level global light shared by Drop Shadow, Inner Shadow, and Bevel & Emboss styles.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlobalLight {
    pub angle: f64,
    pub altitude: f64,
}

impl Default for GlobalLight {
    fn default() -> Self {
        Self { angle: 120.0, altitude: 30.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BevelStyle {
    OuterBevel,
    #[default]
    InnerBevel,
    Emboss,
    PillowEmboss,
    StrokeEmboss,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BevelTechnique {
    #[default]
    Smooth,
    ChiselHard,
    ChiselSoft,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GlowTechnique {
    #[default]
    Softer,
    Precise,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GlowSource {
    #[default]
    Edge,
    Center,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StrokePosition {
    #[default]
    Outside,
    Inside,
    Center,
}

/// All 9 Photoshop / After Effects Layer Styles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LayerStyle {
    DropShadow {
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        opacity: Property,
        use_global_light: bool,
        angle: Property,
        distance: Property,
        spread: Property,
        size: Property,
        noise: Property,
        layer_knocks_out: bool,
    },
    InnerShadow {
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        opacity: Property,
        use_global_light: bool,
        angle: Property,
        distance: Property,
        choke: Property,
        size: Property,
        noise: Property,
    },
    OuterGlow {
        enabled: bool,
        blend_mode: BlendMode,
        opacity: Property,
        noise: Property,
        color: Property,
        technique: GlowTechnique,
        spread: Property,
        size: Property,
        range: Property,
        jitter: Property,
    },
    InnerGlow {
        enabled: bool,
        blend_mode: BlendMode,
        opacity: Property,
        noise: Property,
        color: Property,
        technique: GlowTechnique,
        source: GlowSource,
        choke: Property,
        size: Property,
        range: Property,
        jitter: Property,
    },
    BevelEmboss {
        enabled: bool,
        style: BevelStyle,
        technique: BevelTechnique,
        depth: Property,
        direction_up: bool,
        size: Property,
        soften: Property,
        use_global_light: bool,
        angle: Property,
        altitude: Property,
        highlight_mode: BlendMode,
        highlight_color: Property,
        highlight_opacity: Property,
        shadow_mode: BlendMode,
        shadow_color: Property,
        shadow_opacity: Property,
    },
    Satin {
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        opacity: Property,
        angle: Property,
        distance: Property,
        size: Property,
        invert: bool,
    },
    ColorOverlay {
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        opacity: Property,
    },
    GradientOverlay {
        enabled: bool,
        blend_mode: BlendMode,
        opacity: Property,
        kind: GradientKind,
        stops: Vec<GradientStop>,
        angle: Property,
        scale: Property,
        offset: Property,
        reverse: bool,
        align_with_layer: bool,
    },
    Stroke {
        enabled: bool,
        blend_mode: BlendMode,
        color: Property,
        size: Property,
        position: StrokePosition,
        opacity: Property,
    },
}

impl LayerStyle {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::DropShadow { .. } => "Drop Shadow",
            Self::InnerShadow { .. } => "Inner Shadow",
            Self::OuterGlow { .. } => "Outer Glow",
            Self::InnerGlow { .. } => "Inner Glow",
            Self::BevelEmboss { .. } => "Bevel and Emboss",
            Self::Satin { .. } => "Satin",
            Self::ColorOverlay { .. } => "Color Overlay",
            Self::GradientOverlay { .. } => "Gradient Overlay",
            Self::Stroke { .. } => "Stroke",
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::DropShadow { enabled, .. }
            | Self::InnerShadow { enabled, .. }
            | Self::OuterGlow { enabled, .. }
            | Self::InnerGlow { enabled, .. }
            | Self::BevelEmboss { enabled, .. }
            | Self::Satin { enabled, .. }
            | Self::ColorOverlay { enabled, .. }
            | Self::GradientOverlay { enabled, .. }
            | Self::Stroke { enabled, .. } => *enabled,
        }
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        let k = normalize_key(name);
        match self {
            Self::DropShadow { color, opacity, angle, distance, spread, size, noise, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "distance" => Some(distance),
                "spread" => Some(spread),
                "size" => Some(size),
                "noise" => Some(noise),
                _ => None,
            },
            Self::InnerShadow { color, opacity, angle, distance, choke, size, noise, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "distance" => Some(distance),
                "choke" => Some(choke),
                "size" => Some(size),
                "noise" => Some(noise),
                _ => None,
            },
            Self::OuterGlow { opacity, noise, color, spread, size, range, jitter, .. } => match k.as_str() {
                "opacity" => Some(opacity),
                "noise" => Some(noise),
                "color" => Some(color),
                "spread" => Some(spread),
                "size" => Some(size),
                "range" => Some(range),
                "jitter" => Some(jitter),
                _ => None,
            },
            Self::InnerGlow { opacity, noise, color, choke, size, range, jitter, .. } => match k.as_str() {
                "opacity" => Some(opacity),
                "noise" => Some(noise),
                "color" => Some(color),
                "choke" => Some(choke),
                "size" => Some(size),
                "range" => Some(range),
                "jitter" => Some(jitter),
                _ => None,
            },
            Self::BevelEmboss { depth, size, soften, angle, altitude, highlight_color, highlight_opacity, shadow_color, shadow_opacity, .. } => {
                match k.as_str() {
                    "depth" => Some(depth),
                    "size" => Some(size),
                    "soften" => Some(soften),
                    "angle" => Some(angle),
                    "altitude" => Some(altitude),
                    "highlightcolor" => Some(highlight_color),
                    "highlightopacity" => Some(highlight_opacity),
                    "shadowcolor" => Some(shadow_color),
                    "shadowopacity" => Some(shadow_opacity),
                    _ => None,
                }
            }
            Self::Satin { color, opacity, angle, distance, size, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "distance" => Some(distance),
                "size" => Some(size),
                _ => None,
            },
            Self::ColorOverlay { color, opacity, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                _ => None,
            },
            Self::GradientOverlay { opacity, angle, scale, offset, .. } => match k.as_str() {
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "scale" => Some(scale),
                "offset" => Some(offset),
                _ => None,
            },
            Self::Stroke { color, size, opacity, .. } => match k.as_str() {
                "color" => Some(color),
                "size" => Some(size),
                "opacity" => Some(opacity),
                _ => None,
            },
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        let k = normalize_key(name);
        match self {
            Self::DropShadow { color, opacity, angle, distance, spread, size, noise, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "distance" => Some(distance),
                "spread" => Some(spread),
                "size" => Some(size),
                "noise" => Some(noise),
                _ => None,
            },
            Self::InnerShadow { color, opacity, angle, distance, choke, size, noise, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "distance" => Some(distance),
                "choke" => Some(choke),
                "size" => Some(size),
                "noise" => Some(noise),
                _ => None,
            },
            Self::OuterGlow { opacity, noise, color, spread, size, range, jitter, .. } => match k.as_str() {
                "opacity" => Some(opacity),
                "noise" => Some(noise),
                "color" => Some(color),
                "spread" => Some(spread),
                "size" => Some(size),
                "range" => Some(range),
                "jitter" => Some(jitter),
                _ => None,
            },
            Self::InnerGlow { opacity, noise, color, choke, size, range, jitter, .. } => match k.as_str() {
                "opacity" => Some(opacity),
                "noise" => Some(noise),
                "color" => Some(color),
                "choke" => Some(choke),
                "size" => Some(size),
                "range" => Some(range),
                "jitter" => Some(jitter),
                _ => None,
            },
            Self::BevelEmboss { depth, size, soften, angle, altitude, highlight_color, highlight_opacity, shadow_color, shadow_opacity, .. } => {
                match k.as_str() {
                    "depth" => Some(depth),
                    "size" => Some(size),
                    "soften" => Some(soften),
                    "angle" => Some(angle),
                    "altitude" => Some(altitude),
                    "highlightcolor" => Some(highlight_color),
                    "highlightopacity" => Some(highlight_opacity),
                    "shadowcolor" => Some(shadow_color),
                    "shadowopacity" => Some(shadow_opacity),
                    _ => None,
                }
            }
            Self::Satin { color, opacity, angle, distance, size, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "distance" => Some(distance),
                "size" => Some(size),
                _ => None,
            },
            Self::ColorOverlay { color, opacity, .. } => match k.as_str() {
                "color" => Some(color),
                "opacity" => Some(opacity),
                _ => None,
            },
            Self::GradientOverlay { opacity, angle, scale, offset, .. } => match k.as_str() {
                "opacity" => Some(opacity),
                "angle" => Some(angle),
                "scale" => Some(scale),
                "offset" => Some(offset),
                _ => None,
            },
            Self::Stroke { color, size, opacity, .. } => match k.as_str() {
                "color" => Some(color),
                "size" => Some(size),
                "opacity" => Some(opacity),
                _ => None,
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Puppet Mesh Deformation
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PuppetPinKind {
    #[default]
    Position,
    Starch,
    Bend,
    Advanced,
    Overlap,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PuppetPin {
    pub uid: u64,
    pub name: String,
    pub kind: PuppetPinKind,
    pub rest_position: [f64; 2],
    pub position: Property,
    pub rotation: Property,
    pub scale: Property,
    pub starch_amount: Property,
    pub starch_extent: Property,
    pub overlap_in_front: Property,
    pub overlap_extent: Property,
}

impl PuppetPin {
    pub fn new(uid: u64, name: impl Into<String>, kind: PuppetPinKind, pos: [f64; 2]) -> Self {
        Self {
            uid,
            name: name.into(),
            kind,
            rest_position: pos,
            position: Property::new(uid.wrapping_add(1), "Position", "ADBE FreePin3 PosPin Position", PropValue::Vec2(pos)),
            rotation: Property::new(uid.wrapping_add(2), "Rotation", "ADBE FreePin3 PosPin Rotation", PropValue::Scalar(0.0)),
            scale: Property::new(uid.wrapping_add(3), "Scale", "ADBE FreePin3 PosPin Scale", PropValue::Scalar(100.0)),
            starch_amount: Property::new(uid.wrapping_add(4), "Amount", "ADBE FreePin3 StarchPin Amount", PropValue::Scalar(100.0)),
            starch_extent: Property::new(uid.wrapping_add(5), "Extent", "ADBE FreePin3 StarchPin Extent", PropValue::Scalar(50.0)),
            overlap_in_front: Property::new(uid.wrapping_add(6), "In Front", "ADBE FreePin3 OverlapPin InFront", PropValue::Scalar(50.0)),
            overlap_extent: Property::new(uid.wrapping_add(7), "Extent", "ADBE FreePin3 OverlapPin Extent", PropValue::Scalar(50.0)),
        }
    }

    pub fn property_by_name(&self, name: &str) -> Option<&Property> {
        match normalize_key(name).as_str() {
            "position" | "pos" => Some(&self.position),
            "rotation" => Some(&self.rotation),
            "scale" => Some(&self.scale),
            "amount" | "starchamount" => Some(&self.starch_amount),
            "extent" | "starchextent" => Some(&self.starch_extent),
            "infront" | "overlapinfront" => Some(&self.overlap_in_front),
            "overlapextent" => Some(&self.overlap_extent),
            _ => None,
        }
    }

    pub fn property_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        match normalize_key(name).as_str() {
            "position" | "pos" => Some(&mut self.position),
            "rotation" => Some(&mut self.rotation),
            "scale" => Some(&mut self.scale),
            "amount" | "starchamount" => Some(&mut self.starch_amount),
            "extent" | "starchextent" => Some(&mut self.starch_extent),
            "infront" | "overlapinfront" => Some(&mut self.overlap_in_front),
            "overlapextent" => Some(&mut self.overlap_extent),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PuppetMesh {
    pub enabled: bool,
    pub expansion: f64,
    pub density: u32,
    pub vertices: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    pub pins: Vec<PuppetPin>,
}

// ---------------------------------------------------------------------------
// Effect Instances
// ---------------------------------------------------------------------------

/// An instantiated effect attached to a layer's effect stack.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectInstance {
    pub uid: u64,
    pub effect_id: String,
    pub name: String,
    pub enabled: bool,
    pub label: u8,
    pub params: Vec<Property>,
}

impl EffectInstance {
    pub fn new(uid: u64, effect_id: impl Into<String>, name: impl Into<String>, params: Vec<Property>) -> Self {
        Self { uid, effect_id: effect_id.into(), name: name.into(), enabled: true, label: 0, params }
    }

    /// Finds a parameter by `name` or `match_name` (exact match first, then normalized case-insensitive).
    pub fn param_by_name(&self, name: &str) -> Option<&Property> {
        if let Some(p) = self.params.iter().find(|p| p.name == name || p.match_name == name) {
            return Some(p);
        }
        let key = normalize_key(name);
        self.params.iter().find(|p| normalize_key(&p.name) == key || normalize_key(&p.match_name) == key)
    }

    pub fn param_by_name_mut(&mut self, name: &str) -> Option<&mut Property> {
        if let Some(idx) = self.params.iter().position(|p| p.name == name || p.match_name == name) {
            return Some(&mut self.params[idx]);
        }
        let key = normalize_key(name);
        self.params.iter_mut().find(|p| normalize_key(&p.name) == key || normalize_key(&p.match_name) == key)
    }

    /// Evaluates a named parameter at `time`.
    pub fn param_value_at(&self, name: &str, time: f64) -> Option<PropValue> {
        self.param_by_name(name).map(|p| p.eval_at(time))
    }

    /// Evaluates all parameters into a `HashMap` keyed by both `match_name` (when non-empty) and `name`.
    pub fn eval_params_at(&self, time: f64) -> HashMap<String, PropValue> {
        let mut map = HashMap::with_capacity(self.params.len() * 2);
        for p in &self.params {
            let val = p.eval_at(time);
            if !p.match_name.is_empty() {
                map.insert(p.match_name.clone(), val.clone());
            }
            map.insert(p.name.clone(), val);
        }
        map
    }
}

// ---------------------------------------------------------------------------
// Layer
// ---------------------------------------------------------------------------

/// Complete composition layer with all AE/EffectCraft switches, timing, transforms, masks,
/// effects, layer styles, shapes, text, camera, light, material, puppet, and audio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub uid: u64,
    pub name: String,
    pub kind: LayerKind,
    /// Video (eyeball) switch.
    pub enabled: bool,
    pub audio_enabled: bool,
    pub solo: bool,
    pub locked: bool,
    pub shy: bool,
    /// Collapse Transformations / Continuously Rasterize switch.
    pub collapse_transform: bool,
    pub quality_best: bool,
    pub effects_active: bool,
    pub frame_blending: bool,
    pub motion_blur: bool,
    pub adjustment_layer: bool,
    pub is_3d: bool,
    pub guide_layer: bool,
    /// Label color index (`0..=16`).
    pub label: u8,
    pub parent_id: Option<u64>,
    pub track_matte: TrackMatteType,
    pub track_matte_layer_id: Option<u64>,
    pub blend_mode: BlendMode,
    pub in_point: f64,
    pub out_point: f64,
    pub start_time: f64,
    /// Time stretch percentage (default `100.0`; negative reverses playback).
    pub time_stretch: f64,
    pub time_remap: Option<Property>,
    pub time_reversed: bool,
    pub markers: Vec<Marker>,
    pub transform: Transform,
    pub masks: Vec<Mask>,
    pub effects: Vec<EffectInstance>,
    pub layer_styles: Vec<LayerStyle>,
    pub shapes: Vec<ShapeItem>,
    pub text: Option<TextDocument>,
    pub camera: Option<CameraOptions>,
    pub light: Option<LightOptions>,
    pub material: MaterialOptions,
    pub puppet: Option<PuppetMesh>,
    pub audio_levels: Property,
    /// Project item UID for `Footage`, `Precomp`, or `Solid` sources.
    pub source_id: Option<u64>,
    /// Optional direct RGBA color for `Solid` layers.
    pub solid_color: Option<[f64; 4]>,
    /// Optional explicit `[width, height]` for `Solid` layers.
    pub solid_size: Option<[u32; 2]>,
    pub comment: String,
}

impl Layer {
    /// Creates a base layer with standard defaults sized/centered for a composition.
    pub fn new(uid: u64, name: impl Into<String>, kind: LayerKind, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let cx = comp_w as f64 * 0.5;
        let cy = comp_h as f64 * 0.5;
        Self {
            uid,
            name: name.into(),
            kind,
            enabled: true,
            audio_enabled: true,
            solo: false,
            locked: false,
            shy: false,
            collapse_transform: matches!(kind, LayerKind::Shape | LayerKind::Text),
            quality_best: true,
            effects_active: true,
            frame_blending: false,
            motion_blur: false,
            adjustment_layer: matches!(kind, LayerKind::Adjustment),
            is_3d: matches!(kind, LayerKind::Camera | LayerKind::Light),
            guide_layer: matches!(kind, LayerKind::Guide),
            label: match kind {
                LayerKind::Solid => 1,
                LayerKind::Shape => 8,
                LayerKind::Text => 1,
                LayerKind::Footage => 3,
                LayerKind::Precomp => 4,
                LayerKind::Null => 1,
                LayerKind::Adjustment => 5,
                LayerKind::Camera => 6,
                LayerKind::Light => 2,
                LayerKind::Guide => 9,
            },
            parent_id: None,
            track_matte: TrackMatteType::None,
            track_matte_layer_id: None,
            blend_mode: BlendMode::Normal,
            in_point: 0.0,
            out_point: duration,
            start_time: 0.0,
            time_stretch: 100.0,
            time_remap: None,
            time_reversed: false,
            markers: Vec::new(),
            transform: Transform::new_centered(cx, cy),
            masks: Vec::new(),
            effects: Vec::new(),
            layer_styles: Vec::new(),
            shapes: Vec::new(),
            text: if kind == LayerKind::Text { Some(TextDocument::default()) } else { None },
            camera: if kind == LayerKind::Camera { Some(CameraOptions::new_for_comp(comp_w as f64, comp_h as f64)) } else { None },
            light: if kind == LayerKind::Light { Some(LightOptions::default()) } else { None },
            material: MaterialOptions::default(),
            puppet: None,
            audio_levels: Property::new(uid.wrapping_add(900), "Audio Levels", "ADBE Audio Levels", PropValue::Vec2([0.0, 0.0])),
            source_id: None,
            solid_color: None,
            solid_size: None,
            comment: String::new(),
        }
    }

    pub fn new_solid(uid: u64, name: impl Into<String>, width: u32, height: u32, color: [f64; 4], duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Solid, width, height, duration);
        layer.transform.anchor_point.value = PropValue::Vec3([width as f64 * 0.5, height as f64 * 0.5, 0.0]);
        layer.solid_color = Some(color);
        layer.solid_size = Some([width, height]);
        layer
    }

    pub fn new_shape(uid: u64, name: impl Into<String>, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        Self::new(uid, name, LayerKind::Shape, comp_w, comp_h, duration)
    }

    pub fn new_text(uid: u64, name: impl Into<String>, text: impl Into<String>, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Text, comp_w, comp_h, duration);
        layer.text = Some(TextDocument::new(text));
        layer
    }

    pub fn new_null(uid: u64, name: impl Into<String>, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Null, comp_w, comp_h, duration);
        layer.solid_size = Some([100, 100]);
        layer
    }

    pub fn new_adjustment(uid: u64, name: impl Into<String>, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Adjustment, comp_w, comp_h, duration);
        layer.adjustment_layer = true;
        layer
    }

    pub fn new_camera(uid: u64, name: impl Into<String>, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Camera, comp_w, comp_h, duration);
        let zoom = comp_w as f64 * (50.0 / 36.0);
        layer.transform.position.value = PropValue::Vec3([comp_w as f64 * 0.5, comp_h as f64 * 0.5, -zoom]);
        layer
    }

    pub fn new_light(uid: u64, name: impl Into<String>, kind: LightKind, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Light, comp_w, comp_h, duration);
        layer.light = Some(LightOptions::new(kind));
        layer.transform.position.value = PropValue::Vec3([comp_w as f64 * 0.5, comp_h as f64 * 0.5, -500.0]);
        layer
    }

    pub fn new_footage(uid: u64, name: impl Into<String>, source_id: u64, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Footage, comp_w, comp_h, duration);
        layer.source_id = Some(source_id);
        layer
    }

    pub fn new_precomp(uid: u64, name: impl Into<String>, comp_id: u64, comp_w: u32, comp_h: u32, duration: f64) -> Self {
        let mut layer = Self::new(uid, name, LayerKind::Precomp, comp_w, comp_h, duration);
        layer.source_id = Some(comp_id);
        layer
    }

    /// Returns `true` if the layer's active span `[in_point, out_point)` covers `time`.
    #[inline]
    pub fn is_active_at(&self, time: f64) -> bool {
        time >= self.in_point - 1e-9 && time < self.out_point + 1e-9
    }

    /// Maps composition time to source/footage time, respecting `time_remap`, `start_time`,
    /// `time_stretch`, and `time_reversed`.
    pub fn source_time_at(&self, comp_time: f64) -> f64 {
        if let Some(ref remap) = self.time_remap {
            return remap.eval_at(comp_time).as_f64().unwrap_or(0.0);
        }
        let stretch = if self.time_stretch.abs() < 1e-6 { 100.0 } else { self.time_stretch };
        let mut t = (comp_time - self.start_time) * (100.0 / stretch);
        if self.time_reversed {
            let dur = (self.out_point - self.in_point).max(0.0);
            t = dur - t;
        }
        t
    }

    /// Resolves any property on this layer by slash- or dot-separated path.
    ///
    /// Examples:
    /// - `"Transform.Position"`, `"Transform/Opacity"`, `"Position"`, `"Transform.X Position"`
    /// - `"Effects.Gaussian Blur.Blurriness"`, `"Effects.0.Radius"`
    /// - `"Masks.Mask 1.Mask Feather"`, `"Masks.0.opacity"`
    /// - `"Material Options.Specular Intensity"`, `"Camera Options.Zoom"`, `"Light Options.Intensity"`
    /// - `"Text.Source Text"`, `"Text.Animator.0.Position"`
    /// - `"Contents.Group 1.Rectangle 1.Size"`
    /// - `"Layer Styles.Drop Shadow.Distance"`
    /// - `"Puppet.Pin.0.Position"`, `"Time Remap"`, `"Audio.Audio Levels"`
    pub fn property_by_path(&self, path: &str) -> Option<&Property> {
        let segs: Vec<&str> = path.split(['/', '.']).map(str::trim).filter(|s| !s.is_empty()).collect();
        if segs.is_empty() {
            return None;
        }
        if segs.len() == 1 {
            let k = normalize_key(segs[0]);
            if k == "timeremap" {
                return self.time_remap.as_ref();
            }
            if k == "audiolevels" || k == "levels" {
                return Some(&self.audio_levels);
            }
            return self.transform.property_by_name(segs[0]);
        }

        match normalize_key(segs[0]).as_str() {
            "transform" => self.transform.property_by_name(segs[1]),
            "audio" => match normalize_key(segs[1]).as_str() {
                "audiolevels" | "levels" => Some(&self.audio_levels),
                _ => None,
            },
            "effects" | "effect" => {
                if segs.len() < 3 {
                    return None;
                }
                let eff = if let Ok(idx) = segs[1].parse::<usize>() {
                    self.effects.get(idx)
                } else {
                    let key = normalize_key(segs[1]);
                    self.effects.iter().find(|e| normalize_key(&e.name) == key || normalize_key(&e.effect_id) == key)
                }?;
                eff.param_by_name(segs[2])
            }
            "masks" | "mask" => {
                if segs.len() < 3 {
                    return None;
                }
                let mask = if let Ok(idx) = segs[1].parse::<usize>() {
                    self.masks.get(idx)
                } else {
                    let key = normalize_key(segs[1]);
                    self.masks.iter().find(|m| normalize_key(&m.name) == key)
                }?;
                mask.property_by_name(segs[2])
            }
            "material" | "materialoptions" => self.material.property_by_name(segs[1]),
            "camera" | "cameraoptions" => self.camera.as_ref()?.property_by_name(segs[1]),
            "light" | "lightoptions" => self.light.as_ref()?.property_by_name(segs[1]),
            "text" => {
                let doc = self.text.as_ref()?;
                let k1 = normalize_key(segs[1]);
                if k1 == "sourcetext" || k1 == "text" {
                    return Some(&doc.source_text);
                }
                if (k1 == "animator" || k1 == "animators") && segs.len() >= 4 {
                    let anim = if let Ok(idx) = segs[2].parse::<usize>() {
                        doc.animators.get(idx)
                    } else {
                        let key = normalize_key(segs[2]);
                        doc.animators.iter().find(|a| normalize_key(&a.name) == key)
                    }?;
                    return anim.property_by_segments(&segs[3..]);
                }
                None
            }
            "contents" | "shapes" | "shape" => find_shape_item_prop(&self.shapes, &segs[1..]),
            "layerstyles" | "styles" | "style" => {
                if segs.len() < 3 {
                    return None;
                }
                let style = if let Ok(idx) = segs[1].parse::<usize>() {
                    self.layer_styles.get(idx)
                } else {
                    let key = normalize_key(segs[1]);
                    self.layer_styles.iter().find(|s| normalize_key(s.name()) == key)
                }?;
                style.property_by_name(segs[2])
            }
            "puppet" => {
                let mesh = self.puppet.as_ref()?;
                let rest = if normalize_key(segs[1]) == "pin" || normalize_key(segs[1]) == "pins" { &segs[2..] } else { &segs[1..] };
                if rest.len() < 2 {
                    return None;
                }
                let pin = if let Ok(idx) = rest[0].parse::<usize>() {
                    mesh.pins.get(idx)
                } else {
                    let key = normalize_key(rest[0]);
                    mesh.pins.iter().find(|p| normalize_key(&p.name) == key)
                }?;
                pin.property_by_name(rest[1])
            }
            _ => None,
        }
    }

    /// Mutable counterpart to [`Layer::property_by_path`].
    pub fn property_by_path_mut(&mut self, path: &str) -> Option<&mut Property> {
        let segs: Vec<&str> = path.split(['/', '.']).map(str::trim).filter(|s| !s.is_empty()).collect();
        if segs.is_empty() {
            return None;
        }
        if segs.len() == 1 {
            let k = normalize_key(segs[0]);
            if k == "timeremap" {
                return self.time_remap.as_mut();
            }
            if k == "audiolevels" || k == "levels" {
                return Some(&mut self.audio_levels);
            }
            return self.transform.property_by_name_mut(segs[0]);
        }

        match normalize_key(segs[0]).as_str() {
            "transform" => self.transform.property_by_name_mut(segs[1]),
            "audio" => match normalize_key(segs[1]).as_str() {
                "audiolevels" | "levels" => Some(&mut self.audio_levels),
                _ => None,
            },
            "effects" | "effect" => {
                if segs.len() < 3 {
                    return None;
                }
                let eff = if let Ok(idx) = segs[1].parse::<usize>() {
                    self.effects.get_mut(idx)
                } else {
                    let key = normalize_key(segs[1]);
                    self.effects.iter_mut().find(|e| normalize_key(&e.name) == key || normalize_key(&e.effect_id) == key)
                }?;
                eff.param_by_name_mut(segs[2])
            }
            "masks" | "mask" => {
                if segs.len() < 3 {
                    return None;
                }
                let mask = if let Ok(idx) = segs[1].parse::<usize>() {
                    self.masks.get_mut(idx)
                } else {
                    let key = normalize_key(segs[1]);
                    self.masks.iter_mut().find(|m| normalize_key(&m.name) == key)
                }?;
                mask.property_by_name_mut(segs[2])
            }
            "material" | "materialoptions" => self.material.property_by_name_mut(segs[1]),
            "camera" | "cameraoptions" => self.camera.as_mut()?.property_by_name_mut(segs[1]),
            "light" | "lightoptions" => self.light.as_mut()?.property_by_name_mut(segs[1]),
            "text" => {
                let doc = self.text.as_mut()?;
                let k1 = normalize_key(segs[1]);
                if k1 == "sourcetext" || k1 == "text" {
                    return Some(&mut doc.source_text);
                }
                if (k1 == "animator" || k1 == "animators") && segs.len() >= 4 {
                    let anim = if let Ok(idx) = segs[2].parse::<usize>() {
                        doc.animators.get_mut(idx)
                    } else {
                        let key = normalize_key(segs[2]);
                        doc.animators.iter_mut().find(|a| normalize_key(&a.name) == key)
                    }?;
                    return anim.property_by_segments_mut(&segs[3..]);
                }
                None
            }
            "contents" | "shapes" | "shape" => find_shape_item_prop_mut(&mut self.shapes, &segs[1..]),
            "layerstyles" | "styles" | "style" => {
                if segs.len() < 3 {
                    return None;
                }
                let style = if let Ok(idx) = segs[1].parse::<usize>() {
                    self.layer_styles.get_mut(idx)
                } else {
                    let key = normalize_key(segs[1]);
                    self.layer_styles.iter_mut().find(|s| normalize_key(s.name()) == key)
                }?;
                style.property_by_name_mut(segs[2])
            }
            "puppet" => {
                let mesh = self.puppet.as_mut()?;
                let rest = if normalize_key(segs[1]) == "pin" || normalize_key(segs[1]) == "pins" { &segs[2..] } else { &segs[1..] };
                if rest.len() < 2 {
                    return None;
                }
                let pin = if let Ok(idx) = rest[0].parse::<usize>() {
                    mesh.pins.get_mut(idx)
                } else {
                    let key = normalize_key(rest[0]);
                    mesh.pins.iter_mut().find(|p| normalize_key(&p.name) == key)
                }?;
                pin.property_by_name_mut(rest[1])
            }
            _ => None,
        }
    }
}

fn normalize_key(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_38_blend_modes_roundtrip_by_name() {
        assert_eq!(BlendMode::all().len(), 38);
        for &mode in BlendMode::all() {
            assert_eq!(BlendMode::from_name(mode.name()), Some(mode));
            assert!(!mode.category().is_empty());
        }
        assert_eq!(BlendMode::from_name("color_burn"), Some(BlendMode::ColorBurn));
        assert_eq!(BlendMode::from_name("LuminescentPremul"), Some(BlendMode::LuminescentPremul));
    }

    #[test]
    fn layer_property_paths_resolve_across_subsystems() {
        let mut layer = Layer::new_solid(1, "BG", 1920, 1080, [0.1, 0.2, 0.3, 1.0], 10.0);
        layer.masks.push(Mask::new(100, "Mask 1", BezierPath::rect(0.0, 0.0, 100.0, 100.0)));
        layer.effects.push(EffectInstance::new(
            200,
            "ec.blur.gaussian",
            "Gaussian Blur",
            vec![Property::new(201, "Blurriness", "blurriness", PropValue::Scalar(12.0))],
        ));
        layer.shapes.push(ShapeItem::Rect {
            uid: 300,
            name: "Rectangle 1".to_string(),
            enabled: true,
            size: Property::new(301, "Size", "size", PropValue::Vec2([200.0, 100.0])),
            position: Property::new(302, "Position", "position", PropValue::Vec2([0.0, 0.0])),
            roundness: Property::new(303, "Roundness", "roundness", PropValue::Scalar(10.0)),
            reversed: false,
        });

        assert_eq!(layer.property_by_path("Transform.Opacity").unwrap().value.as_f64(), Some(100.0));
        assert_eq!(layer.property_by_path("Effects/Gaussian Blur/Blurriness").unwrap().value.as_f64(), Some(12.0));
        assert_eq!(layer.property_by_path("Masks.Mask 1.Mask Opacity").unwrap().value.as_f64(), Some(100.0));
        assert_eq!(layer.property_by_path("Contents.Rectangle 1.Roundness").unwrap().value.as_f64(), Some(10.0));

        layer.property_by_path_mut("Effects.0.Blurriness").unwrap().value = PropValue::Scalar(24.0);
        assert_eq!(layer.effects[0].param_value_at("Blurriness", 0.0), Some(PropValue::Scalar(24.0)));
    }

    #[test]
    fn range_selector_weights_behave_smoothly() {
        let mut sel = RangeSelector::default();
        sel.shape = RangeSelectorShape::Triangle;
        let w_mid = sel.weight_for_index(5, 10, 0.0);
        let w_edge = sel.weight_for_index(0, 10, 0.0);
        assert!(w_mid > w_edge);
        assert!(w_mid <= 1.0);
    }
}
