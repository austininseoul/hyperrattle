//! Static catalog of all 16 RattleFX / After Effects interactive stage tools.

use rune::Icon;

use crate::state::ToolId;
use crate::ui::icons;

/// Metadata for one tool button in the top tool bar and Tools panel.
pub struct ToolSpec {
    pub id: ToolId,
    pub key: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub icon: &'static Icon,
    pub hint: &'static str,
}

/// Complete ordered list of all 16 After Effects / EffectCraft stage tools.
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        id: ToolId::Selection,
        key: "tools.Selection",
        label: "Selection",
        shortcut: "V",
        icon: &icons::SELECT,
        hint: "Drag layer to move, drag handles to scale, double-click to edit",
    },
    ToolSpec {
        id: ToolId::Hand,
        key: "tools.Hand",
        label: "Hand",
        shortcut: "H",
        icon: &icons::HAND,
        hint: "Drag to pan the composition viewer (Spacebar temporary hand)",
    },
    ToolSpec {
        id: ToolId::Zoom,
        key: "tools.Zoom",
        label: "Zoom",
        shortcut: "Z",
        icon: &icons::ZOOM,
        hint: "Click to zoom in, Alt+click to zoom out, drag right/left to scrub zoom",
    },
    ToolSpec {
        id: ToolId::Rotation,
        key: "tools.Rotation",
        label: "Rotation",
        shortcut: "W",
        icon: &icons::ROTATE,
        hint: "Drag around anchor point to rotate selected layer",
    },
    ToolSpec {
        id: ToolId::CameraOrbit,
        key: "tools.CameraOrbit",
        label: "Unified Camera",
        shortcut: "C",
        icon: &icons::CAMERA_ORBIT,
        hint: "Drag to orbit 3D camera; press C to cycle Orbit / Track XY / Track Z",
    },
    ToolSpec {
        id: ToolId::PanBehind,
        key: "tools.PanBehind",
        label: "Pan Behind (Anchor Point)",
        shortcut: "Y",
        icon: &icons::PAN_BEHIND,
        hint: "Drag to reposition layer anchor point without moving the layer visually",
    },
    ToolSpec {
        id: ToolId::Shape,
        key: "tools.Shape",
        label: "Shape (Rect / Ellipse / Star)",
        shortcut: "Q",
        icon: &icons::RECT,
        hint: "Drag on stage to create a vector Shape or Mask; Q cycles Rect/Rounded/Ellipse/Polygon/Star",
    },
    ToolSpec {
        id: ToolId::Pen,
        key: "tools.Pen",
        label: "Pen",
        shortcut: "G",
        icon: &icons::PEN,
        hint: "Click to add Bezier vertices, drag to pull smooth tangent handles",
    },
    ToolSpec {
        id: ToolId::Type,
        key: "tools.Type",
        label: "Type",
        shortcut: "Ctrl+T",
        icon: &icons::TYPE,
        hint: "Click on stage to place a new editable Text layer",
    },
    ToolSpec {
        id: ToolId::Brush,
        key: "tools.Brush",
        label: "Brush",
        shortcut: "Ctrl+B",
        icon: &icons::BRUSH,
        hint: "Paint vector brush strokes onto the active layer",
    },
    ToolSpec {
        id: ToolId::CloneStamp,
        key: "tools.CloneStamp",
        label: "Clone Stamp",
        shortcut: "Ctrl+B",
        icon: &icons::CLONE,
        hint: "Alt+click source point, drag to clone pixels onto active layer",
    },
    ToolSpec {
        id: ToolId::Eraser,
        key: "tools.Eraser",
        label: "Eraser",
        shortcut: "Ctrl+B",
        icon: &icons::ERASER,
        hint: "Drag to erase paint strokes or subtract alpha mask",
    },
    ToolSpec {
        id: ToolId::RotoBrush,
        key: "tools.RotoBrush",
        label: "Roto Brush",
        shortcut: "Alt+W",
        icon: &icons::ROTO_BRUSH,
        hint: "Stroke foreground (Alt for background) to segment subject matte",
    },
    ToolSpec {
        id: ToolId::PuppetPin,
        key: "tools.PuppetPin",
        label: "Puppet Position Pin",
        shortcut: "Ctrl+P",
        icon: &icons::PUPPET_PIN,
        hint: "Click layer to place Puppet Deform pins, drag existing pins to deform mesh",
    },
    ToolSpec {
        id: ToolId::RefineEdge,
        key: "tools.RefineEdge",
        label: "Refine Edge",
        shortcut: "Alt+W",
        icon: &icons::REFINE_EDGE,
        hint: "Brush along matte boundaries to refine soft hair & feather edges",
    },
    ToolSpec {
        id: ToolId::TrackPoints,
        key: "tools.TrackPoints",
        label: "Track Points",
        shortcut: "",
        icon: &icons::TRACK_POINTS,
        hint: "Click to place 2D motion tracker points on the active layer",
    },
];

/// Looks up a [`ToolSpec`] by [`ToolId`].
pub fn spec_for(id: ToolId) -> &'static ToolSpec {
    TOOLS.iter().find(|t| t.id == id).unwrap_or(&TOOLS[0])
}
