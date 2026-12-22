//! Layer, Mask, Shape, Text, Camera, Light, Puppet, and LayerStyle commands.

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

use crate::model::{
    BezierPath, BezierVertex, BlendMode, CameraKind, Comp, FillRule, GradientKind, GradientStop,
    IrisShape, Layer, LayerKind, LayerStyle, LightFalloff, LightKind, LineCap, LineJoin, Mask,
    MergePathsMode, PolystarKind, PropValue, Property, PuppetMesh, PuppetPin, PuppetPinKind,
    RepeaterComposite, ShapeItem, ShapeTransform, StrokePosition, TextAlign, TextAnimator,
    TrimMultipleShapes, WigglePoints, ZigZagPoints,
};
use crate::render3d::{dolly_camera, orbit_camera, pan_camera};
use crate::session::StudioSession;

use super::{
    CommandSpec, cmd, empty_schema, get_bool, get_f64, get_str, get_u64, get_usize,
    json_to_prop_value, parse_bezier_path, parse_blend_mode, parse_color, parse_mask_mode,
    parse_track_matte, parse_vec2, parse_vec3, prop_value_to_json,
};

pub fn catalog() -> Vec<CommandSpec> {
    vec![
        // Layer (66)
        cmd("layer.newSolid", "New Solid", "Layer", "Ctrl+Y", "Create a new Solid layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"},"width":{"type":"integer"},"height":{"type":"integer"},"color":{}}})),
        cmd("layer.newText", "New Text Layer", "Layer", "Ctrl+Alt+Shift+T", "Create a new Text layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"},"text":{"type":"string"},"fontSize":{"type":"number"},"color":{}}})),
        cmd("layer.newShape", "New Shape Layer", "Layer", "Ctrl+Alt+Shift+S", "Create a new Shape layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"}}})),
        cmd("layer.newNull", "New Null Object", "Layer", "Ctrl+Alt+Shift+Y", "Create a new Null controller layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"}}})),
        cmd("layer.newAdjustment", "New Adjustment Layer", "Layer", "Ctrl+Alt+Y", "Create a new Adjustment layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"}}})),
        cmd("layer.newCamera", "New Camera", "Layer", "Ctrl+Alt+Shift+C", "Create a new 3D Camera layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"},"kind":{"type":"string"},"zoom":{"type":"number"}}})),
        cmd("layer.newLight", "New Light", "Layer", "Ctrl+Alt+Shift+L", "Create a new 3D Light layer (Parallel|Spot|Point|Ambient).", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"},"kind":{"type":"string"},"intensity":{"type":"number"},"color":{},"castsShadows":{"type":"boolean"}}})),
        cmd("layer.newGuide", "New Guide Layer", "Layer", "", "Create a new Guide layer.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"}}})),
        cmd("layer.addFootage", "Add Footage to Comp", "Layer", "Ctrl+/", "Insert an existing Footage item as a layer.", json!({"type":"object","required":["sourceId"],"properties":{"comp":{},"sourceId":{"type":"integer"},"name":{"type":"string"}}})),
        cmd("layer.addPrecomp", "Add Precomp to Comp", "Layer", "", "Nest an existing composition as a Precomp layer.", json!({"type":"object","required":["sourceId"],"properties":{"comp":{},"sourceId":{"type":"integer"},"name":{"type":"string"}}})),
        cmd("layer.delete", "Delete Layer", "Layer", "", "Remove a layer from the composition.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("layer.duplicate", "Duplicate Layer", "Layer", "", "Duplicate a layer in place.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("layer.rename", "Rename Layer", "Layer", "Enter", "Rename a layer.", json!({"type":"object","required":["name"],"properties":{"comp":{},"layer":{},"name":{"type":"string"}}})),
        cmd("layer.reorder", "Reorder Layer", "Layer", "", "Move a layer to a 0-based stack index.", json!({"type":"object","required":["index"],"properties":{"comp":{},"layer":{},"index":{"type":"integer"}}})),
        cmd("layer.bringToFront", "Bring Layer to Front", "Layer", "Ctrl+Shift+]", "Move layer to top of stack (index 0).", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("layer.bringForward", "Bring Layer Forward", "Layer", "Ctrl+]", "Move layer one slot closer to top.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("layer.sendBackward", "Send Layer Backward", "Layer", "Ctrl+[", "Move layer one slot closer to bottom.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("layer.sendToBack", "Send Layer to Back", "Layer", "Ctrl+Shift+[", "Move layer to bottom of stack.", json!({"type":"object","properties":{"comp":{},"layer":{}}})),
        cmd("layer.tree", "Inspect Layer Property Tree", "Layer", "", "Return complete hierarchical property tree with paths and evaluated values.", json!({"type":"object","required":["layer"],"properties":{"layer":{},"comp":{},"depth":{"type":"integer"},"time":{"type":"number"}}})),
        cmd("layer.info", "Layer Info", "Layer", "", "Return metadata and switches for a layer.", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("layer.list", "List Layers", "Layer", "", "List all layers in a composition.", json!({"type":"object","properties":{"comp":{}}})),
        cmd("layer.select", "Select Layer", "Layer", "", "Select a layer by uid, index, or name.", json!({"type":"object","required":["layer"],"properties":{"layer":{},"comp":{},"add":{"type":"boolean"}}})),
        cmd("layer.toggleEnabled", "Toggle Video Switch", "Layer", "", "Toggle layer eyeball visibility.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleAudio", "Toggle Audio Switch", "Layer", "", "Toggle layer audio enabled switch.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleSolo", "Toggle Solo Switch", "Layer", "", "Toggle layer solo switch.", json!({"type":"object","properties":{"layer":{},"solo":{"type":"boolean"}}})),
        cmd("layer.toggleLock", "Toggle Lock Switch", "Layer", "Ctrl+L", "Toggle layer lock switch.", json!({"type":"object","properties":{"layer":{},"locked":{"type":"boolean"}}})),
        cmd("layer.toggleShy", "Toggle Shy Switch", "Layer", "", "Toggle layer shy switch.", json!({"type":"object","properties":{"layer":{},"shy":{"type":"boolean"}}})),
        cmd("layer.toggleCollapseTransform", "Toggle Collapse Transformations", "Layer", "", "Toggle Collapse Transformations / Continuously Rasterize.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleQuality", "Toggle Best/Draft Quality", "Layer", "", "Toggle layer quality switch.", json!({"type":"object","properties":{"layer":{},"best":{"type":"boolean"}}})),
        cmd("layer.toggleEffects", "Toggle Effects Active", "Layer", "", "Enable or bypass all effects on a layer.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleFrameBlending", "Toggle Frame Blending", "Layer", "", "Toggle layer frame blending.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleMotionBlur", "Toggle Motion Blur Switch", "Layer", "", "Toggle layer motion blur switch.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleAdjustment", "Toggle Adjustment Layer", "Layer", "", "Toggle adjustment layer flag.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggle3d", "Toggle 3D Layer Switch", "Layer", "", "Enable or disable 3D layer rendering.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.toggleGuide", "Toggle Guide Layer", "Layer", "", "Toggle guide layer switch.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("layer.setBlendMode", "Set Blend Mode", "Layer", "", "Set layer compositing blend mode (any of 38 AE modes).", json!({"type":"object","required":["mode"],"properties":{"layer":{},"mode":{"type":"string"}}})),
        cmd("layer.setTrackMatte", "Set Track Matte", "Layer", "", "Set layer track matte type and optional matte source layer.", json!({"type":"object","required":["matte"],"properties":{"layer":{},"matte":{"type":"string"},"matteLayer":{}}})),
        cmd("layer.setParent", "Set Parent Layer", "Layer", "", "Parent a layer to another layer (with cycle rejection).", json!({"type":"object","required":["parent"],"properties":{"layer":{},"parent":{}}})),
        cmd("layer.clearParent", "Clear Parent Layer", "Layer", "", "Remove parent link from a layer.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.setLabel", "Set Layer Label Color", "Layer", "", "Set layer label color index (0..16).", json!({"type":"object","required":["label"],"properties":{"layer":{},"label":{"type":"integer"}}})),
        cmd("layer.setComment", "Set Layer Comment", "Layer", "", "Set layer comment text.", json!({"type":"object","required":["comment"],"properties":{"layer":{},"comment":{"type":"string"}}})),
        cmd("layer.timing", "Set Layer Timing", "Layer", "", "Set layer inPoint, outPoint, and/or startTime in comp seconds.", json!({"type":"object","properties":{"layer":{},"inPoint":{"type":"number"},"outPoint":{"type":"number"},"start":{"type":"number"},"startTime":{"type":"number"}}})),
        cmd("layer.setInPoint", "Set Layer In Point", "Layer", "", "Set layer in point in seconds.", json!({"type":"object","required":["time"],"properties":{"layer":{},"time":{"type":"number"}}})),
        cmd("layer.setOutPoint", "Set Layer Out Point", "Layer", "", "Set layer out point in seconds.", json!({"type":"object","required":["time"],"properties":{"layer":{},"time":{"type":"number"}}})),
        cmd("layer.trimInToCti", "Trim Layer In Point to CTI", "Layer", "Alt+[", "Trim layer in point to the current time indicator.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.trimOutToCti", "Trim Layer Out Point to CTI", "Layer", "Alt+]", "Trim layer out point to the current time indicator.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.split", "Split Layer at Time", "Layer", "", "Split a layer into two layers at time or CTI.", json!({"type":"object","properties":{"layer":{},"time":{"type":"number"}}})),
        cmd("layer.precompose", "Pre-compose", "Layer", "Ctrl+Shift+C", "Move selected or specified layers into a nested Precomp.", json!({"type":"object","properties":{"name":{"type":"string"},"layers":{"type":"array"}}})),
        cmd("layer.centerInView", "Center in View", "Layer", "Ctrl+Home", "Center layer position in composition.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.centerAnchorPoint", "Center Anchor Point in Layer Content", "Layer", "Ctrl+Alt+Home", "Center layer anchor point.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.fitToComp", "Fit to Comp", "Layer", "Ctrl+Alt+F", "Scale layer to fit composition dimensions.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.fitToCompWidth", "Fit to Comp Width", "Layer", "Ctrl+Alt+Shift+H", "Scale layer proportionally to comp width.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.fitToCompHeight", "Fit to Comp Height", "Layer", "Ctrl+Alt+Shift+G", "Scale layer proportionally to comp height.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.flipHorizontal", "Flip Horizontal", "Layer", "", "Negate layer X scale.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.flipVertical", "Flip Vertical", "Layer", "", "Negate layer Y scale.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.resetTransform", "Reset Transform", "Layer", "", "Reset layer transform properties to defaults.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.autoOrient", "Auto-Orient", "Layer", "Ctrl+Alt+O", "Configure auto-orientation metadata.", json!({"type":"object","properties":{"layer":{},"mode":{"type":"string"}}})),
        cmd("layer.sequenceLayers", "Sequence Layers", "Layer", "", "Arrange selected layers sequentially end-to-end.", json!({"type":"object","properties":{"overlap":{"type":"number"}}})),
        cmd("layer.solidSettings", "Solid Settings", "Layer", "Ctrl+Shift+Y", "Update Solid layer width, height, and color.", json!({"type":"object","properties":{"layer":{},"width":{"type":"integer"},"height":{"type":"integer"},"color":{}}})),
        cmd("layer.separateDimensions", "Separate Position Dimensions", "Layer", "", "Split layer Position into independent X, Y, Z properties.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.combineDimensions", "Combine Position Dimensions", "Layer", "", "Recombine X, Y, Z Position into unified Vec3 Position.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.alignLeft", "Align Left", "Align", "", "Align layer to left edge of comp.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.alignCenterH", "Align Horizontal Center", "Align", "", "Align layer horizontally to comp center.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.alignRight", "Align Right", "Align", "", "Align layer to right edge of comp.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.alignTop", "Align Top", "Align", "", "Align layer to top edge of comp.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.alignCenterV", "Align Vertical Center", "Align", "", "Align layer vertically to comp center.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.alignBottom", "Align Bottom", "Align", "", "Align layer to bottom edge of comp.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layer.distributeH", "Distribute Horizontally", "Align", "", "Evenly space selected layers horizontally.", empty_schema()),
        cmd("layer.distributeV", "Distribute Vertically", "Align", "", "Evenly space selected layers vertically.", empty_schema()),

        // Mask (16)
        cmd("mask.new", "New Mask", "Layer", "Ctrl+Shift+N", "Add a new Bezier mask covering the layer.", json!({"type":"object","properties":{"layer":{},"name":{"type":"string"},"path":{},"mode":{"type":"string"}}})),
        cmd("mask.newRect", "New Rectangular Mask", "Layer", "", "Add a rectangular mask to a layer.", json!({"type":"object","properties":{"layer":{},"name":{"type":"string"},"x":{"type":"number"},"y":{"type":"number"},"width":{"type":"number"},"height":{"type":"number"}}})),
        cmd("mask.newEllipse", "New Elliptical Mask", "Layer", "", "Add an elliptical mask to a layer.", json!({"type":"object","properties":{"layer":{},"name":{"type":"string"},"cx":{"type":"number"},"cy":{"type":"number"},"rx":{"type":"number"},"ry":{"type":"number"}}})),
        cmd("mask.delete", "Delete Mask", "Layer", "", "Delete a mask by index or name.", json!({"type":"object","properties":{"layer":{},"mask":{}}})),
        cmd("mask.deleteAll", "Delete All Masks", "Layer", "", "Remove all masks from a layer.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("mask.setMode", "Set Mask Mode", "Layer", "", "Set mask boolean mode (Add|Subtract|Intersect|Lighten|Darken|Difference|None).", json!({"type":"object","required":["mode"],"properties":{"layer":{},"mask":{},"mode":{"type":"string"}}})),
        cmd("mask.toggleInverted", "Invert Mask", "Layer", "", "Toggle mask inverted flag.", json!({"type":"object","properties":{"layer":{},"mask":{},"inverted":{"type":"boolean"}}})),
        cmd("mask.toggleLocked", "Lock Mask", "Layer", "", "Toggle mask locked flag.", json!({"type":"object","properties":{"layer":{},"mask":{},"locked":{"type":"boolean"}}})),
        cmd("mask.setFeather", "Set Mask Feather", "Layer", "", "Set mask feather [x, y] pixels.", json!({"type":"object","required":["feather"],"properties":{"layer":{},"mask":{},"feather":{}}})),
        cmd("mask.setOpacity", "Set Mask Opacity", "Layer", "", "Set mask opacity percentage (0..100).", json!({"type":"object","required":["opacity"],"properties":{"layer":{},"mask":{},"opacity":{"type":"number"}}})),
        cmd("mask.setExpansion", "Set Mask Expansion", "Layer", "", "Set mask expansion in pixels.", json!({"type":"object","required":["expansion"],"properties":{"layer":{},"mask":{},"expansion":{"type":"number"}}})),
        cmd("mask.setPath", "Set Mask Path", "Layer", "", "Replace mask BezierPath.", json!({"type":"object","required":["path"],"properties":{"layer":{},"mask":{},"path":{}}})),
        cmd("mask.insertVertex", "Insert Mask Vertex", "Layer", "", "Insert a vertex into a mask path.", json!({"type":"object","required":["pos"],"properties":{"layer":{},"mask":{},"index":{"type":"integer"},"pos":{"type":"array"}}})),
        cmd("mask.convertVertex", "Convert Mask Vertex", "Layer", "", "Toggle corner/smooth tangents on a mask vertex.", json!({"type":"object","required":["index"],"properties":{"layer":{},"mask":{},"index":{"type":"integer"},"smooth":{"type":"boolean"}}})),
        cmd("mask.deleteVertices", "Delete Mask Vertices", "Layer", "", "Remove vertices by index from a mask path.", json!({"type":"object","required":["indices"],"properties":{"layer":{},"mask":{},"indices":{"type":"array"}}})),
        cmd("mask.reset", "Reset Mask", "Layer", "", "Reset mask to full composition rectangle.", json!({"type":"object","properties":{"layer":{},"mask":{}}})),

        // Shape (24)
        cmd("shape.newShape", "New Shape", "Shape", "", "Add a shape group to selected shape layer or create a new shape layer.", json!({"type":"object","properties":{"kind":{"type":"string"},"size":{"type":"array"},"fillColor":{},"strokeColor":{},"strokeWidth":{"type":"number"}}})),
        cmd("shape.newPath", "New Bezier Shape Path", "Shape", "", "Create a freeform Bezier path on a shape layer.", json!({"type":"object","properties":{"layer":{},"path":{},"name":{"type":"string"}}})),
        cmd("shape.addGroup", "Add Shape Group", "Shape", "", "Add a ShapeItem::Group.", json!({"type":"object","properties":{"layer":{},"name":{"type":"string"}}})),
        cmd("shape.addRect", "Add Rectangle", "Shape", "", "Add a ShapeItem::Rect.", json!({"type":"object","properties":{"layer":{},"size":{"type":"array"},"roundness":{"type":"number"}}})),
        cmd("shape.addEllipse", "Add Ellipse", "Shape", "", "Add a ShapeItem::Ellipse.", json!({"type":"object","properties":{"layer":{},"size":{"type":"array"}}})),
        cmd("shape.addPolystar", "Add Polystar", "Shape", "", "Add a ShapeItem::Polystar (Star or Polygon).", json!({"type":"object","properties":{"layer":{},"kind":{"type":"string"},"points":{"type":"number"},"outerRadius":{"type":"number"},"innerRadius":{"type":"number"}}})),
        cmd("shape.addPath", "Add Path", "Shape", "", "Add a ShapeItem::Path.", json!({"type":"object","properties":{"layer":{},"path":{}}})),
        cmd("shape.addFill", "Add Fill", "Shape", "", "Add a ShapeItem::Fill.", json!({"type":"object","properties":{"layer":{},"color":{},"opacity":{"type":"number"}}})),
        cmd("shape.addStroke", "Add Stroke", "Shape", "", "Add a ShapeItem::Stroke.", json!({"type":"object","properties":{"layer":{},"color":{},"width":{"type":"number"},"opacity":{"type":"number"}}})),
        cmd("shape.addGradientFill", "Add Gradient Fill", "Shape", "", "Add a ShapeItem::GradientFill.", json!({"type":"object","properties":{"layer":{},"kind":{"type":"string"}}})),
        cmd("shape.addGradientStroke", "Add Gradient Stroke", "Shape", "", "Add a ShapeItem::GradientStroke.", json!({"type":"object","properties":{"layer":{},"width":{"type":"number"}}})),
        cmd("shape.addTrimPaths", "Add Trim Paths", "Shape", "", "Add a ShapeItem::TrimPaths modifier.", json!({"type":"object","properties":{"layer":{},"start":{"type":"number"},"end":{"type":"number"},"offset":{"type":"number"}}})),
        cmd("shape.addRepeater", "Add Repeater", "Shape", "", "Add a ShapeItem::Repeater modifier.", json!({"type":"object","properties":{"layer":{},"copies":{"type":"number"}}})),
        cmd("shape.addRoundCorners", "Add Round Corners", "Shape", "", "Add a ShapeItem::RoundCorners modifier.", json!({"type":"object","properties":{"layer":{},"radius":{"type":"number"}}})),
        cmd("shape.addOffsetPaths", "Add Offset Paths", "Shape", "", "Add a ShapeItem::OffsetPaths modifier.", json!({"type":"object","properties":{"layer":{},"amount":{"type":"number"}}})),
        cmd("shape.addZigZag", "Add Zig Zag", "Shape", "", "Add a ShapeItem::ZigZag modifier.", json!({"type":"object","properties":{"layer":{},"size":{"type":"number"},"ridges":{"type":"number"}}})),
        cmd("shape.addTwist", "Add Twist", "Shape", "", "Add a ShapeItem::Twist modifier.", json!({"type":"object","properties":{"layer":{},"angle":{"type":"number"}}})),
        cmd("shape.addWigglePaths", "Add Wiggle Paths", "Shape", "", "Add a ShapeItem::WigglePaths modifier.", json!({"type":"object","properties":{"layer":{},"size":{"type":"number"}}})),
        cmd("shape.addWiggleTransform", "Add Wiggle Transform", "Shape", "", "Add a ShapeItem::WiggleTransform modifier.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("shape.addPuckerBloat", "Add Pucker & Bloat", "Shape", "", "Add a ShapeItem::PuckerBloat modifier.", json!({"type":"object","properties":{"layer":{},"amount":{"type":"number"}}})),
        cmd("shape.addMergePaths", "Add Merge Paths", "Shape", "", "Add a ShapeItem::MergePaths modifier.", json!({"type":"object","properties":{"layer":{},"mode":{"type":"string"}}})),
        cmd("shape.deleteItem", "Delete Shape Item", "Shape", "", "Remove a shape item by index.", json!({"type":"object","required":["index"],"properties":{"layer":{},"index":{"type":"integer"}}})),
        cmd("shape.toolOptions", "Shape Tool Options", "Shape", "", "Toggle Tool Creates Shape vs Tool Creates Mask.", json!({"type":"object","properties":{"createsShape":{"type":"boolean"}}})),
        cmd("path.freeTransform", "Free Transform Path", "Shape", "Ctrl+T", "Scale and translate vertices of a mask or shape path.", json!({"type":"object","properties":{"layer":{},"mask":{},"scale":{"type":"array"},"translate":{"type":"array"}}})),

        // Text (18)
        cmd("text.setText", "Set Source Text", "Text", "", "Update a Text layer's text string.", json!({"type":"object","required":["text"],"properties":{"layer":{},"text":{"type":"string"}}})),
        cmd("text.setFont", "Set Font Family & Style", "Text", "", "Set font family and optional style.", json!({"type":"object","required":["family"],"properties":{"layer":{},"family":{"type":"string"},"style":{"type":"string"}}})),
        cmd("text.setFontSize", "Set Font Size", "Text", "", "Set font size in pixels.", json!({"type":"object","required":["size"],"properties":{"layer":{},"size":{"type":"number"}}})),
        cmd("text.setFillColor", "Set Text Fill Color", "Text", "", "Set text fill RGBA color.", json!({"type":"object","required":["color"],"properties":{"layer":{},"color":{}}})),
        cmd("text.setStrokeColor", "Set Text Stroke Color", "Text", "", "Set text stroke RGBA color and enable stroke.", json!({"type":"object","required":["color"],"properties":{"layer":{},"color":{}}})),
        cmd("text.setStrokeWidth", "Set Text Stroke Width", "Text", "", "Set text stroke width in pixels.", json!({"type":"object","required":["width"],"properties":{"layer":{},"width":{"type":"number"}}})),
        cmd("text.setTracking", "Set Text Tracking", "Text", "", "Set letter spacing tracking.", json!({"type":"object","required":["tracking"],"properties":{"layer":{},"tracking":{"type":"number"}}})),
        cmd("text.setLeading", "Set Text Leading", "Text", "", "Set line height leading (null for auto).", json!({"type":"object","properties":{"layer":{},"leading":{"type":["number","null"]}}})),
        cmd("text.setBaselineShift", "Set Baseline Shift", "Text", "", "Set baseline vertical offset.", json!({"type":"object","required":["shift"],"properties":{"layer":{},"shift":{"type":"number"}}})),
        cmd("text.setAlign", "Set Paragraph Alignment", "Text", "", "Set text alignment (left|center|right|justifyLeft|justifyCenter|justifyRight|justifyAll).", json!({"type":"object","required":["align"],"properties":{"layer":{},"align":{"type":"string"}}})),
        cmd("text.setFauxBold", "Toggle Faux Bold", "Text", "", "Set faux bold flag.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("text.setFauxItalic", "Toggle Faux Italic", "Text", "", "Set faux italic flag.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("text.setAllCaps", "Toggle All Caps", "Text", "", "Set all caps flag.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("text.addAnimator", "Add Text Animator", "Text", "", "Attach a new per-character Text Animator with Range Selector.", json!({"type":"object","properties":{"layer":{},"name":{"type":"string"}}})),
        cmd("text.removeAnimator", "Remove Text Animator", "Text", "", "Remove a text animator by index.", json!({"type":"object","required":["index"],"properties":{"layer":{},"index":{"type":"integer"}}})),
        cmd("text.addAnimatorProperty", "Add Animator Property", "Text", "", "Add Position, Scale, Rotation, Opacity, FillColor, Tracking, or Blur to a Text Animator.", json!({"type":"object","required":["property"],"properties":{"layer":{},"animator":{"type":"integer"},"property":{"type":"string"},"value":{}}})),
        cmd("text.setPathMask", "Attach Text to Mask Path", "Text", "", "Bind text path options to a layer mask index.", json!({"type":"object","properties":{"layer":{},"maskIndex":{"type":["integer","null"]}}})),
        cmd("text.convertToShapes", "Create Shapes from Text", "Text", "", "Create a companion shape layer from text bounds.", json!({"type":"object","properties":{"layer":{}}})),

        // Camera (10)
        cmd("camera.orbit", "Orbit Camera", "Camera", "", "Orbit active 3D camera around cursor/target pivot.", json!({"type":"object","properties":{"layer":{},"dx":{"type":"number"},"dy":{"type":"number"},"mode":{"type":"string"}}})),
        cmd("camera.pan", "Pan Camera", "Camera", "", "Pan active 3D camera.", json!({"type":"object","properties":{"layer":{},"dx":{"type":"number"},"dy":{"type":"number"}}})),
        cmd("camera.dolly", "Dolly Camera", "Camera", "", "Dolly active 3D camera forward/backward.", json!({"type":"object","properties":{"layer":{},"dz":{"type":"number"}}})),
        cmd("camera.reset", "Reset Camera", "Camera", "", "Reset camera position and POI to comp default.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("camera.setZoom", "Set Camera Zoom", "Camera", "", "Set camera optical zoom in pixels.", json!({"type":"object","required":["zoom"],"properties":{"layer":{},"zoom":{"type":"number"}}})),
        cmd("camera.setDof", "Toggle Depth of Field", "Camera", "", "Enable or disable camera Depth of Field.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("camera.setFocusDistance", "Set Focus Distance", "Camera", "", "Set camera DoF focus distance.", json!({"type":"object","required":["distance"],"properties":{"layer":{},"distance":{"type":"number"}}})),
        cmd("camera.setAperture", "Set Camera Aperture", "Camera", "", "Set camera DoF aperture diameter.", json!({"type":"object","required":["aperture"],"properties":{"layer":{},"aperture":{"type":"number"}}})),
        cmd("camera.setIrisShape", "Set Iris Bokeh Shape", "Camera", "", "Set polygonal bokeh iris shape.", json!({"type":"object","required":["shape"],"properties":{"layer":{},"shape":{"type":"string"}}})),
        cmd("camera.setKind", "Set Camera Node Mode", "Camera", "", "Switch between OneNode and TwoNode camera.", json!({"type":"object","required":["kind"],"properties":{"layer":{},"kind":{"type":"string"}}})),

        // Light (10)
        cmd("light.setKind", "Set Light Type", "Light", "", "Set light type (Parallel|Spot|Point|Ambient).", json!({"type":"object","required":["kind"],"properties":{"layer":{},"kind":{"type":"string"}}})),
        cmd("light.setColor", "Set Light Color", "Light", "", "Set light RGBA color.", json!({"type":"object","required":["color"],"properties":{"layer":{},"color":{}}})),
        cmd("light.setIntensity", "Set Light Intensity", "Light", "", "Set light intensity percentage.", json!({"type":"object","required":["intensity"],"properties":{"layer":{},"intensity":{"type":"number"}}})),
        cmd("light.setConeAngle", "Set Light Cone Angle", "Light", "", "Set spotlight cone angle in degrees.", json!({"type":"object","required":["angle"],"properties":{"layer":{},"angle":{"type":"number"}}})),
        cmd("light.setConeFeather", "Set Light Cone Feather", "Light", "", "Set spotlight cone feather percentage.", json!({"type":"object","required":["feather"],"properties":{"layer":{},"feather":{"type":"number"}}})),
        cmd("light.setFalloff", "Set Light Falloff", "Light", "", "Set light distance falloff (None|Smooth|InverseSquareClamped).", json!({"type":"object","required":["falloff"],"properties":{"layer":{},"falloff":{"type":"string"}}})),
        cmd("light.setCastsShadows", "Toggle Light Casts Shadows", "Light", "", "Enable or disable ray-traced shadow casting on light.", json!({"type":"object","properties":{"layer":{},"enabled":{"type":"boolean"}}})),
        cmd("light.setShadowDarkness", "Set Shadow Darkness", "Light", "", "Set shadow darkness percentage (0..100).", json!({"type":"object","required":["darkness"],"properties":{"layer":{},"darkness":{"type":"number"}}})),
        cmd("light.setShadowDiffusion", "Set Shadow Diffusion", "Light", "", "Set soft penumbra shadow diffusion radius.", json!({"type":"object","required":["diffusion"],"properties":{"layer":{},"diffusion":{"type":"number"}}})),
        cmd("light.settings", "Light Settings", "Light", "", "Batch-update light properties.", json!({"type":"object","properties":{"layer":{},"kind":{"type":"string"},"intensity":{"type":"number"},"color":{},"castsShadows":{"type":"boolean"},"shadowDarkness":{"type":"number"},"shadowDiffusion":{"type":"number"}}})),

        // Puppet (8)
        cmd("puppet.enable", "Enable Puppet Mesh", "Puppet", "", "Initialize Puppet deformation mesh on a layer.", json!({"type":"object","properties":{"layer":{},"density":{"type":"integer"},"expansion":{"type":"number"}}})),
        cmd("puppet.disable", "Disable Puppet Mesh", "Puppet", "", "Disable Puppet deformation mesh on a layer.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("puppet.addPin", "Add Puppet Pin", "Puppet", "", "Add a Position, Starch, Bend, Advanced, or Overlap puppet pin.", json!({"type":"object","required":["pos"],"properties":{"layer":{},"pos":{"type":"array"},"kind":{"type":"string"},"name":{"type":"string"}}})),
        cmd("puppet.removePin", "Remove Puppet Pin", "Puppet", "", "Remove a puppet pin by index.", json!({"type":"object","required":["index"],"properties":{"layer":{},"index":{"type":"integer"}}})),
        cmd("puppet.movePin", "Move Puppet Pin", "Puppet", "", "Move a puppet pin to a new [x, y] position (optionally keyframed).", json!({"type":"object","required":["index","pos"],"properties":{"layer":{},"index":{"type":"integer"},"pos":{"type":"array"},"time":{"type":"number"}}})),
        cmd("puppet.setDensity", "Set Puppet Mesh Density", "Puppet", "", "Set puppet triangulation density.", json!({"type":"object","required":["density"],"properties":{"layer":{},"density":{"type":"integer"}}})),
        cmd("puppet.setExpansion", "Set Puppet Mesh Expansion", "Puppet", "", "Set puppet mesh expansion pixels.", json!({"type":"object","required":["expansion"],"properties":{"layer":{},"expansion":{"type":"number"}}})),
        cmd("puppet.clearPins", "Clear All Puppet Pins", "Puppet", "", "Remove all pins from a layer's puppet mesh.", json!({"type":"object","properties":{"layer":{}}})),

        // Layer Styles (14)
        cmd("layerStyle.addDropShadow", "Add Drop Shadow Style", "Layer Styles", "", "Attach Drop Shadow layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addInnerShadow", "Add Inner Shadow Style", "Layer Styles", "", "Attach Inner Shadow layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addOuterGlow", "Add Outer Glow Style", "Layer Styles", "", "Attach Outer Glow layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addInnerGlow", "Add Inner Glow Style", "Layer Styles", "", "Attach Inner Glow layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addBevelEmboss", "Add Bevel and Emboss Style", "Layer Styles", "", "Attach Bevel and Emboss layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addSatin", "Add Satin Style", "Layer Styles", "", "Attach Satin layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addColorOverlay", "Add Color Overlay Style", "Layer Styles", "", "Attach Color Overlay layer style.", json!({"type":"object","properties":{"layer":{},"color":{}}})),
        cmd("layerStyle.addGradientOverlay", "Add Gradient Overlay Style", "Layer Styles", "", "Attach Gradient Overlay layer style.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.addStroke", "Add Stroke Style", "Layer Styles", "", "Attach Stroke layer style.", json!({"type":"object","properties":{"layer":{},"color":{},"size":{"type":"number"}}})),
        cmd("layerStyle.remove", "Remove Layer Style", "Layer Styles", "", "Remove a layer style by index.", json!({"type":"object","required":["index"],"properties":{"layer":{},"index":{"type":"integer"}}})),
        cmd("layerStyle.removeAll", "Remove All Layer Styles", "Layer Styles", "", "Remove all layer styles from a layer.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("layerStyle.toggle", "Toggle Layer Style", "Layer Styles", "", "Enable or disable a layer style by index.", json!({"type":"object","required":["index"],"properties":{"layer":{},"index":{"type":"integer"},"enabled":{"type":"boolean"}}})),
        cmd("layerStyle.setParam", "Set Layer Style Parameter", "Layer Styles", "", "Update a parameter on a layer style.", json!({"type":"object","required":["style","param","value"],"properties":{"layer":{},"style":{},"param":{"type":"string"},"value":{}}})),
        cmd("layerStyle.setGlobalLight", "Set Layer Styles Global Light", "Layer Styles", "", "Update composition Global Light angle and altitude.", json!({"type":"object","properties":{"comp":{},"angle":{"type":"number"},"altitude":{"type":"number"}}})),
    ]
}

pub fn dispatch(
    session: &mut StudioSession,
    id: &str,
    p: &Map<String, Value>,
) -> Option<Result<Value, String>> {
    let res = match id {
        // ---- NEW LAYERS ----
        "layer.newSolid" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let w = get_u64(p, "width").unwrap_or(cw as u64).clamp(1, 16384) as u32;
            let h = get_u64(p, "height").unwrap_or(ch as u64).clamp(1, 16384) as u32;
            let col = if let Some(cv) = p.get("color") { parse_color(cv)? } else { [0.2, 0.45, 0.85, 1.0] };
            let name = get_str(p, "name").unwrap_or("Solid 1").to_string();
            let uid = session.project.alloc_uid();
            let mut layer = Layer::new_solid(uid, name.clone(), w, h, col, dur);
            layer.transform.position.value = PropValue::Vec3([cw as f64 * 0.5, ch as f64 * 0.5, 0.0]);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Solid", "width": w, "height": h, "color": col }))
        })(),
        "layer.newText" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let text = get_str(p, "text").unwrap_or("RattleFX").to_string();
            let name = get_str(p, "name").map(String::from).unwrap_or_else(|| text.clone());
            let uid = session.project.alloc_uid();
            let mut layer = Layer::new_text(uid, name.clone(), text.clone(), cw, ch, dur);
            if let Some(ref mut doc) = layer.text {
                if let Some(sz) = get_f64(p, "fontSize") { doc.font_size = sz.max(1.0); }
                if let Some(cv) = p.get("color") { doc.fill_color = parse_color(cv)?; }
            }
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Text", "text": text }))
        })(),
        "layer.newShape" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let name = get_str(p, "name").unwrap_or("Shape Layer 1").to_string();
            let uid = session.project.alloc_uid();
            let layer = Layer::new_shape(uid, name.clone(), cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Shape" }))
        })(),
        "layer.newNull" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let name = get_str(p, "name").unwrap_or("Null 1").to_string();
            let uid = session.project.alloc_uid();
            let layer = Layer::new_null(uid, name.clone(), cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Null" }))
        })(),
        "layer.newAdjustment" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let name = get_str(p, "name").unwrap_or("Adjustment Layer 1").to_string();
            let uid = session.project.alloc_uid();
            let layer = Layer::new_adjustment(uid, name.clone(), cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Adjustment" }))
        })(),
        "layer.newCamera" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let name = get_str(p, "name").unwrap_or("Camera 1").to_string();
            let uid = session.project.alloc_uid();
            let mut layer = Layer::new_camera(uid, name.clone(), cw, ch, dur);
            if let Some(ref mut c) = layer.camera {
                if let Some(k) = get_str(p, "kind")
                    && k.to_ascii_lowercase().contains("one")
                {
                    c.kind = CameraKind::OneNode;
                }
                if let Some(z) = get_f64(p, "zoom") {
                    c.zoom.value = PropValue::Scalar(z.max(10.0));
                }
            }
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Camera" }))
        })(),
        "layer.newLight" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let name = get_str(p, "name").unwrap_or("Light 1").to_string();
            let kind = parse_light_kind(get_str(p, "kind").unwrap_or("spot"));
            let uid = session.project.alloc_uid();
            let mut layer = Layer::new_light(uid, name.clone(), kind, cw, ch, dur);
            if let Some(ref mut l) = layer.light {
                if let Some(inten) = get_f64(p, "intensity") { l.intensity.value = PropValue::Scalar(inten); }
                if let Some(cv) = p.get("color") { l.color.value = PropValue::Color(parse_color(cv)?); }
                if let Some(cs) = get_bool(p, "castsShadows") { l.casts_shadows.value = PropValue::Bool(cs); }
            }
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Light" }))
        })(),
        "layer.newGuide" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let name = get_str(p, "name").unwrap_or("Guide Layer 1").to_string();
            let uid = session.project.alloc_uid();
            let layer = Layer::new(uid, name.clone(), LayerKind::Guide, cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "kind": "Guide" }))
        })(),
        "layer.addFootage" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let sid = get_u64(p, "sourceId").ok_or("layer.addFootage requires 'sourceId'")?;
            let fname = session.project.footage_by_id(sid).ok_or("Footage not found")?.name.clone();
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let uid = session.project.alloc_uid();
            let name = get_str(p, "name").map(String::from).unwrap_or(fname);
            let layer = Layer::new_footage(uid, name.clone(), sid, cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "sourceId": sid }))
        })(),
        "layer.addPrecomp" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let sid = get_u64(p, "sourceId").ok_or("layer.addPrecomp requires 'sourceId'")?;
            if sid == cid { return Err("Cannot nest a composition inside itself".to_string()); }
            let cname = session.project.comp_by_id(sid).ok_or("Source composition not found")?.name.clone();
            let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
            let uid = session.project.alloc_uid();
            let name = get_str(p, "name").map(String::from).unwrap_or(cname);
            let layer = Layer::new_precomp(uid, name.clone(), sid, cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "sourceId": sid }))
        })(),

        // ---- LAYER MUTATIONS & QUERIES ----
        "layer.delete" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.layers.retain(|l| l.uid != uid);
            session.prune_selection();
            Ok(json!({ "deleted": uid }))
        })(),
        "layer.duplicate" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (idx, mut dup) = {
                let c = session.project.comp_by_id(cid).ok_or("Comp not found")?;
                let i = c.layers.iter().position(|l| l.uid == uid).ok_or("Layer not found")?;
                (i, c.layers[i].clone())
            };
            let new_uid = session.project.alloc_uid();
            dup.uid = new_uid;
            dup.name = format!("{} 2", dup.name);
            let name = dup.name.clone();
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(idx, dup);
            session.selected_layers = vec![new_uid];
            Ok(json!({ "uid": new_uid, "name": name }))
        })(),
        "layer.rename" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let name = get_str(p, "name").ok_or("layer.rename requires 'name'")?.to_string();
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.name = name.clone();
            Ok(json!({ "uid": uid, "name": name }))
        })(),
        "layer.reorder" | "layer.bringToFront" | "layer.bringForward" | "layer.sendBackward" | "layer.sendToBack" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let cur = c.layers.iter().position(|l| l.uid == uid).ok_or("Layer not found")?;
            let len = c.layers.len();
            let target = match id {
                "layer.bringToFront" => 0,
                "layer.bringForward" => cur.saturating_sub(1),
                "layer.sendBackward" => (cur + 1).min(len.saturating_sub(1)),
                "layer.sendToBack" => len.saturating_sub(1),
                _ => get_usize(p, "index").ok_or("layer.reorder requires 'index'")?.min(len.saturating_sub(1)),
            };
            let item = c.layers.remove(cur);
            c.layers.insert(target, item);
            Ok(json!({ "uid": uid, "index": target }))
        })(),
        "layer.tree" => build_layer_tree(session, p),
        "layer.info" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id(cid).and_then(|c| c.layer_by_id(uid)).ok_or("Layer not found")?;
            Ok(json!({
                "uid": l.uid, "name": l.name, "kind": l.kind.name(),
                "enabled": l.enabled, "audioEnabled": l.audio_enabled, "solo": l.solo, "locked": l.locked,
                "shy": l.shy, "is3d": l.is_3d, "adjustmentLayer": l.adjustment_layer, "guideLayer": l.guide_layer,
                "blendMode": l.blend_mode.name(), "trackMatte": format!("{:?}", l.track_matte),
                "parentId": l.parent_id, "label": l.label,
                "inPoint": l.in_point, "outPoint": l.out_point, "startTime": l.start_time,
                "timeStretch": l.time_stretch, "timeReversed": l.time_reversed,
                "effectCount": l.effects.len(), "maskCount": l.masks.len(), "shapeCount": l.shapes.len(),
                "comment": l.comment,
            }))
        })(),
        "layer.list" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id(cid).ok_or("Comp not found")?;
            let list: Vec<Value> = c.layers.iter().enumerate().map(|(i, l)| json!({
                "index": i + 1, "uid": l.uid, "name": l.name, "kind": l.kind.name(),
                "enabled": l.enabled, "is3d": l.is_3d, "blendMode": l.blend_mode.name()
            })).collect();
            Ok(json!({ "layers": list, "count": list.len() }))
        })(),
        "layer.select" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            if get_bool(p, "add").unwrap_or(false) {
                if !session.selected_layers.contains(&uid) {
                    session.selected_layers.push(uid);
                }
            } else {
                session.selected_layers = vec![uid];
            }
            Ok(json!({ "selectedLayers": session.selected_layers }))
        })(),
        "layer.toggleEnabled" => toggle_layer_bool(session, p, "enabled", |l, v| { l.enabled = v.unwrap_or(!l.enabled); l.enabled }),
        "layer.toggleAudio" => toggle_layer_bool(session, p, "enabled", |l, v| { l.audio_enabled = v.unwrap_or(!l.audio_enabled); l.audio_enabled }),
        "layer.toggleSolo" => toggle_layer_bool(session, p, "solo", |l, v| { l.solo = v.unwrap_or(!l.solo); l.solo }),
        "layer.toggleLock" => toggle_layer_bool(session, p, "locked", |l, v| { l.locked = v.unwrap_or(!l.locked); l.locked }),
        "layer.toggleShy" => toggle_layer_bool(session, p, "shy", |l, v| { l.shy = v.unwrap_or(!l.shy); l.shy }),
        "layer.toggleCollapseTransform" => toggle_layer_bool(session, p, "enabled", |l, v| { l.collapse_transform = v.unwrap_or(!l.collapse_transform); l.collapse_transform }),
        "layer.toggleQuality" => toggle_layer_bool(session, p, "best", |l, v| { l.quality_best = v.unwrap_or(!l.quality_best); l.quality_best }),
        "layer.toggleEffects" => toggle_layer_bool(session, p, "enabled", |l, v| { l.effects_active = v.unwrap_or(!l.effects_active); l.effects_active }),
        "layer.toggleFrameBlending" => toggle_layer_bool(session, p, "enabled", |l, v| { l.frame_blending = v.unwrap_or(!l.frame_blending); l.frame_blending }),
        "layer.toggleMotionBlur" => toggle_layer_bool(session, p, "enabled", |l, v| { l.motion_blur = v.unwrap_or(!l.motion_blur); l.motion_blur }),
        "layer.toggleAdjustment" => toggle_layer_bool(session, p, "enabled", |l, v| { l.adjustment_layer = v.unwrap_or(!l.adjustment_layer); l.adjustment_layer }),
        "layer.toggle3d" => toggle_layer_bool(session, p, "enabled", |l, v| { l.is_3d = v.unwrap_or(!l.is_3d); l.is_3d }),
        "layer.toggleGuide" => toggle_layer_bool(session, p, "enabled", |l, v| { l.guide_layer = v.unwrap_or(!l.guide_layer); l.guide_layer }),
        "layer.setBlendMode" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let mode = parse_blend_mode(get_str(p, "mode").ok_or("Requires 'mode'")?)?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.blend_mode = mode;
            Ok(json!({ "uid": uid, "blendMode": mode.name() }))
        })(),
        "layer.setTrackMatte" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let tm = parse_track_matte(get_str(p, "matte").ok_or("Requires 'matte'")?)?;
            let matte_uid = if p.contains_key("matteLayer") && !p.get("matteLayer").unwrap().is_null() {
                Some(session.resolve_layer_uid(cid, p.get("matteLayer"))?)
            } else {
                None
            };
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            l.track_matte = tm;
            l.track_matte_layer_id = matte_uid;
            Ok(json!({ "uid": uid, "trackMatte": format!("{tm:?}"), "matteLayer": matte_uid }))
        })(),
        "layer.setParent" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let parent_uid = session.resolve_layer_uid(cid, p.get("parent"))?;
            if parent_uid == uid {
                return Err("Cannot parent a layer to itself".to_string());
            }
            // Cycle check
            let comp = session.project.comp_by_id(cid).ok_or("Comp not found")?;
            let mut cur = Some(parent_uid);
            let mut guard = 0;
            while let Some(pid) = cur {
                if pid == uid { return Err("Parenting cycle detected".to_string()); }
                cur = comp.layer_by_id(pid).and_then(|l| l.parent_id);
                guard += 1;
                if guard > 256 { break; }
            }
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.parent_id = Some(parent_uid);
            Ok(json!({ "uid": uid, "parentId": parent_uid }))
        })(),
        "layer.clearParent" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.parent_id = None;
            Ok(json!({ "uid": uid, "parentId": Value::Null }))
        })(),
        "layer.setLabel" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let label = get_u64(p, "label").ok_or("Requires 'label'")?.min(16) as u8;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.label = label;
            Ok(json!({ "uid": uid, "label": label }))
        })(),
        "layer.setComment" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let comment = get_str(p, "comment").unwrap_or("").to_string();
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.comment = comment.clone();
            Ok(json!({ "uid": uid, "comment": comment }))
        })(),
        "layer.timing" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            if let Some(ip) = get_f64(p, "inPoint") { l.in_point = ip; }
            if let Some(op) = get_f64(p, "outPoint") { l.out_point = op; }
            if let Some(st) = get_f64(p, "start").or_else(|| get_f64(p, "startTime")) { l.start_time = st; }
            Ok(json!({ "uid": uid, "inPoint": l.in_point, "outPoint": l.out_point, "startTime": l.start_time }))
        })(),
        "layer.setInPoint" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let t = get_f64(p, "time").ok_or("Requires 'time'")?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.in_point = t;
            Ok(json!({ "uid": uid, "inPoint": t }))
        })(),
        "layer.setOutPoint" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let t = get_f64(p, "time").ok_or("Requires 'time'")?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.out_point = t;
            Ok(json!({ "uid": uid, "outPoint": t }))
        })(),
        "layer.trimInToCti" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let t = session.current_time;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.in_point = t;
            Ok(json!({ "uid": uid, "inPoint": t }))
        })(),
        "layer.trimOutToCti" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let t = session.current_time;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.out_point = t;
            Ok(json!({ "uid": uid, "outPoint": t }))
        })(),
        "layer.split" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let t = get_f64(p, "time").unwrap_or(session.current_time);
            let (idx, mut upper) = {
                let c = session.project.comp_by_id(cid).ok_or("Comp not found")?;
                let i = c.layers.iter().position(|l| l.uid == uid).ok_or("Layer not found")?;
                (i, c.layers[i].clone())
            };
            if t <= upper.in_point || t >= upper.out_point {
                return Err("Split time outside layer active range".to_string());
            }
            let new_uid = session.project.alloc_uid();
            upper.uid = new_uid;
            upper.in_point = t;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.layers[idx].out_point = t;
            c.layers.insert(idx, upper);
            Ok(json!({ "originalUid": uid, "newUid": new_uid, "time": t }))
        })(),
        "layer.precompose" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let targets: Vec<u64> = if let Some(arr) = p.get("layers").and_then(|v| v.as_array()) {
                arr.iter().filter_map(|x| x.as_u64()).collect()
            } else {
                session.selected_layers.clone()
            };
            if targets.is_empty() { return Err("No layers selected for precompose".to_string()); }
            let (cw, ch, fps, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.frame_rate, c.duration)).ok_or("Comp not found")?;
            let sub_id = session.project.alloc_uid();
            let pre_uid = session.project.alloc_uid();
            let name = get_str(p, "name").unwrap_or("Pre-comp 1").to_string();
            let mut moved = Vec::new();
            let comp = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            comp.layers.retain(|l| {
                if targets.contains(&l.uid) {
                    moved.push(l.clone());
                    false
                } else {
                    true
                }
            });
            let mut sub_comp = Comp::new(sub_id, name.clone(), cw, ch, fps, dur);
            sub_comp.layers = moved;
            let pre_layer = Layer::new_precomp(pre_uid, name.clone(), sub_id, cw, ch, dur);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, pre_layer);
            session.project.add_comp(sub_comp);
            session.selected_layers = vec![pre_uid];
            Ok(json!({ "precompId": sub_id, "layerUid": pre_uid, "name": name }))
        })(),
        "layer.centerInView" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            l.transform.position.value = PropValue::Vec3([cw * 0.5, ch * 0.5, 0.0]);
            Ok(json!({ "uid": uid, "position": [cw * 0.5, ch * 0.5, 0.0] }))
        })(),
        "layer.centerAnchorPoint" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let anc = if let Some([w, h]) = l.solid_size { [w as f64 * 0.5, h as f64 * 0.5, 0.0] } else { [0.0, 0.0, 0.0] };
            l.transform.anchor_point.value = PropValue::Vec3(anc);
            Ok(json!({ "uid": uid, "anchorPoint": anc }))
        })(),
        "layer.fitToComp" | "layer.fitToCompWidth" | "layer.fitToCompHeight" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let (lw, lh) = l.solid_size.map(|[w, h]| (w as f64, h as f64)).unwrap_or((cw, ch));
            let sx = (cw / lw.max(1.0)) * 100.0;
            let sy = (ch / lh.max(1.0)) * 100.0;
            let scale = match id {
                "layer.fitToCompWidth" => [sx, sx, 100.0],
                "layer.fitToCompHeight" => [sy, sy, 100.0],
                _ => [sx, sy, 100.0],
            };
            l.transform.scale.value = PropValue::Vec3(scale);
            l.transform.position.value = PropValue::Vec3([cw * 0.5, ch * 0.5, 0.0]);
            Ok(json!({ "uid": uid, "scale": scale }))
        })(),
        "layer.flipHorizontal" | "layer.flipVertical" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let mut s = l.transform.scale.value.as_vec3().unwrap_or([100.0, 100.0, 100.0]);
            if id == "layer.flipHorizontal" { s[0] = -s[0]; } else { s[1] = -s[1]; }
            l.transform.scale.value = PropValue::Vec3(s);
            Ok(json!({ "uid": uid, "scale": s }))
        })(),
        "layer.resetTransform" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            l.transform = crate::model::Transform::new_centered(cw * 0.5, ch * 0.5);
            Ok(json!({ "uid": uid, "reset": true }))
        })(),
        "layer.autoOrient" => Ok(json!({ "mode": get_str(p, "mode").unwrap_or("off") })),
        "layer.sequenceLayers" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let overlap = get_f64(p, "overlap").unwrap_or(0.0).max(0.0);
            let sel = session.selected_layers.clone();
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let mut cursor = 0.0;
            for l in &mut c.layers {
                if sel.is_empty() || sel.contains(&l.uid) {
                    let dur = (l.out_point - l.in_point).max(0.1);
                    l.in_point = cursor;
                    l.start_time = cursor;
                    l.out_point = cursor + dur;
                    cursor = (l.out_point - overlap).max(0.0);
                }
            }
            Ok(json!({ "sequenced": true }))
        })(),
        "layer.solidSettings" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            if let Some(cv) = p.get("color") { l.solid_color = Some(parse_color(cv)?); }
            let [mut w, mut h] = l.solid_size.unwrap_or([1920, 1080]);
            if let Some(nw) = get_u64(p, "width") { w = nw.clamp(1, 16384) as u32; }
            if let Some(nh) = get_u64(p, "height") { h = nh.clamp(1, 16384) as u32; }
            l.solid_size = Some([w, h]);
            Ok(json!({ "uid": uid, "width": w, "height": h, "color": l.solid_color }))
        })(),
        "layer.separateDimensions" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.transform.separate_dimensions();
            Ok(json!({ "uid": uid, "separated": true }))
        })(),
        "layer.combineDimensions" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.transform.combine_dimensions();
            Ok(json!({ "uid": uid, "separated": false }))
        })(),
        "layer.alignLeft" | "layer.alignCenterH" | "layer.alignRight" | "layer.alignTop" | "layer.alignCenterV" | "layer.alignBottom" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let mut pos = l.transform.position.value.as_vec3().unwrap_or([cw * 0.5, ch * 0.5, 0.0]);
            match id {
                "layer.alignLeft" => pos[0] = 0.0,
                "layer.alignCenterH" => pos[0] = cw * 0.5,
                "layer.alignRight" => pos[0] = cw,
                "layer.alignTop" => pos[1] = 0.0,
                "layer.alignCenterV" => pos[1] = ch * 0.5,
                "layer.alignBottom" => pos[1] = ch,
                _ => {}
            }
            l.transform.position.value = PropValue::Vec3(pos);
            Ok(json!({ "uid": uid, "position": pos }))
        })(),
        "layer.distributeH" | "layer.distributeV" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let sel = session.selected_layers.clone();
            if sel.len() < 3 { return Ok(json!({ "distributed": 0 })); }
            let horizontal = id == "layer.distributeH";
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let mut vals: Vec<(u64, f64)> = sel.iter().filter_map(|&u| {
                c.layer_by_id(u).map(|l| {
                    let pos = l.transform.position.value.as_vec3().unwrap_or([0.0; 3]);
                    (u, if horizontal { pos[0] } else { pos[1] })
                })
            }).collect();
            vals.sort_by(|a, b| a.1.total_cmp(&b.1));
            let min_v = vals.first().map(|x| x.1).unwrap_or(0.0);
            let max_v = vals.last().map(|x| x.1).unwrap_or(0.0);
            let count = vals.len();
            for (i, (u, _)) in vals.into_iter().enumerate() {
                let target = min_v + (max_v - min_v) * (i as f64 / (count - 1) as f64);
                if let Some(l) = c.layer_by_id_mut(u) {
                    let mut pos = l.transform.position.value.as_vec3().unwrap_or([0.0; 3]);
                    if horizontal { pos[0] = target; } else { pos[1] = target; }
                    l.transform.position.value = PropValue::Vec3(pos);
                }
            }
            Ok(json!({ "distributed": count }))
        })(),

        // ---- MASKS ----
        "mask.new" | "mask.newRect" | "mask.newEllipse" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let path = if let Some(pv) = p.get("path") {
                parse_bezier_path(pv)?
            } else if id == "mask.newEllipse" {
                BezierPath::ellipse(
                    get_f64(p, "cx").unwrap_or(cw * 0.5),
                    get_f64(p, "cy").unwrap_or(ch * 0.5),
                    get_f64(p, "rx").unwrap_or(cw * 0.25),
                    get_f64(p, "ry").unwrap_or(ch * 0.25),
                )
            } else {
                BezierPath::rect(
                    get_f64(p, "x").unwrap_or(0.0),
                    get_f64(p, "y").unwrap_or(0.0),
                    get_f64(p, "width").unwrap_or(cw),
                    get_f64(p, "height").unwrap_or(ch),
                )
            };
            let muid = session.project.alloc_uid();
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let name = get_str(p, "name").map(String::from).unwrap_or_else(|| format!("Mask {}", l.masks.len() + 1));
            let mut m = Mask::new(muid, name.clone(), path);
            if let Some(ms) = get_str(p, "mode") { m.mode = parse_mask_mode(ms)?; }
            l.masks.push(m);
            Ok(json!({ "uid": muid, "name": name, "count": l.masks.len() }))
        })(),
        "mask.delete" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks.remove(idx);
            Ok(json!({ "removed": idx, "remaining": l.masks.len() }))
        })(),
        "mask.deleteAll" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.masks.clear();
            Ok(json!({ "remaining": 0 }))
        })(),
        "mask.setMode" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let mode = parse_mask_mode(get_str(p, "mode").ok_or("Requires 'mode'")?)?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].mode = mode;
            Ok(json!({ "index": idx, "mode": format!("{mode:?}") }))
        })(),
        "mask.toggleInverted" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].inverted = get_bool(p, "inverted").unwrap_or(!l.masks[idx].inverted);
            Ok(json!({ "index": idx, "inverted": l.masks[idx].inverted }))
        })(),
        "mask.toggleLocked" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].locked = get_bool(p, "locked").unwrap_or(!l.masks[idx].locked);
            Ok(json!({ "index": idx, "locked": l.masks[idx].locked }))
        })(),
        "mask.setFeather" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let f = parse_vec2(p.get("feather").ok_or("Requires 'feather'")?)?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].feather.value = PropValue::Vec2(f);
            Ok(json!({ "index": idx, "feather": f }))
        })(),
        "mask.setOpacity" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let op = get_f64(p, "opacity").ok_or("Requires 'opacity'")?.clamp(0.0, 100.0);
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].opacity.value = PropValue::Scalar(op);
            Ok(json!({ "index": idx, "opacity": op }))
        })(),
        "mask.setExpansion" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let exp = get_f64(p, "expansion").ok_or("Requires 'expansion'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].expansion.value = PropValue::Scalar(exp);
            Ok(json!({ "index": idx, "expansion": exp }))
        })(),
        "mask.setPath" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let path = parse_bezier_path(p.get("path").ok_or("Requires 'path'")?)?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].path.value = PropValue::Path(path);
            Ok(json!({ "index": idx, "updated": true }))
        })(),
        "mask.insertVertex" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let pos = parse_vec2(p.get("pos").ok_or("Requires 'pos'")?)?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            if let PropValue::Path(ref mut path) = l.masks[idx].path.value {
                let at = get_usize(p, "index").unwrap_or(path.vertices.len()).min(path.vertices.len());
                path.vertices.insert(at, BezierVertex::corner(pos[0], pos[1]));
                Ok(json!({ "vertices": path.vertices.len() }))
            } else {
                Err("Mask path is not a BezierPath".to_string())
            }
        })(),
        "mask.convertVertex" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let vi = get_usize(p, "index").ok_or("Requires 'index'")?;
            let smooth = get_bool(p, "smooth").unwrap_or(true);
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            if let PropValue::Path(ref mut path) = l.masks[idx].path.value
                && let Some(v) = path.vertices.get_mut(vi)
            {
                if smooth {
                    v.in_tangent = [-25.0, 0.0];
                    v.out_tangent = [25.0, 0.0];
                } else {
                    v.in_tangent = [0.0, 0.0];
                    v.out_tangent = [0.0, 0.0];
                }
                Ok(json!({ "vertex": vi, "smooth": smooth }))
            } else {
                Err("Vertex index out of range".to_string())
            }
        })(),
        "mask.deleteVertices" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let mut indices: Vec<usize> = p.get("indices").and_then(|v| v.as_array()).ok_or("Requires 'indices'")?.iter().filter_map(|x| x.as_u64().map(|u| u as usize)).collect();
            indices.sort_unstable();
            indices.dedup();
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            if let PropValue::Path(ref mut path) = l.masks[idx].path.value {
                for vi in indices.into_iter().rev() {
                    if vi < path.vertices.len() { path.vertices.remove(vi); }
                }
                Ok(json!({ "remaining": path.vertices.len() }))
            } else {
                Err("Invalid mask path".to_string())
            }
        })(),
        "mask.reset" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            l.masks[idx].path.value = PropValue::Path(BezierPath::rect(0.0, 0.0, cw, ch));
            Ok(json!({ "reset": true }))
        })(),

        // ---- SHAPES ----
        "shape.newShape" | "shape.newPath" | "shape.addGroup" | "shape.addRect" | "shape.addEllipse"
        | "shape.addPolystar" | "shape.addPath" | "shape.addFill" | "shape.addStroke"
        | "shape.addGradientFill" | "shape.addGradientStroke" | "shape.addTrimPaths"
        | "shape.addRepeater" | "shape.addRoundCorners" | "shape.addOffsetPaths" | "shape.addZigZag"
        | "shape.addTwist" | "shape.addWigglePaths" | "shape.addWiggleTransform"
        | "shape.addPuckerBloat" | "shape.addMergePaths" => handle_shape_add(session, id, p),
        "shape.deleteItem" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            if idx >= l.shapes.len() { return Err("Shape item index out of range".to_string()); }
            l.shapes.remove(idx);
            Ok(json!({ "removed": idx }))
        })(),
        "shape.toolOptions" => {
            if let Some(v) = get_bool(p, "createsShape") { session.ui_state.shape_tool_creates_shape = v; }
            Ok(json!({ "createsShape": session.ui_state.shape_tool_creates_shape }))
        }
        "path.freeTransform" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let scale = p.get("scale").map(parse_vec2).transpose()?.unwrap_or([1.0, 1.0]);
            let trans = p.get("translate").map(parse_vec2).transpose()?.unwrap_or([0.0, 0.0]);
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let idx = resolve_mask_idx(l, p.get("mask"))?;
            if let PropValue::Path(ref mut path) = l.masks[idx].path.value {
                for v in &mut path.vertices {
                    v.pos[0] = v.pos[0] * scale[0] + trans[0];
                    v.pos[1] = v.pos[1] * scale[1] + trans[1];
                }
            }
            Ok(json!({ "transformed": true }))
        })(),

        // ---- TEXT ----
        "text.setText" => update_text(session, p, |doc, p| {
            let t = get_str(p, "text").ok_or("Requires 'text'")?.to_string();
            doc.text = t.clone();
            doc.source_text.value = PropValue::Text(t.clone());
            Ok(json!({ "text": t }))
        }),
        "text.setFont" => update_text(session, p, |doc, p| {
            let fam = get_str(p, "family").ok_or("Requires 'family'")?.to_string();
            doc.font_family = fam.clone();
            if let Some(st) = get_str(p, "style") { doc.font_style = st.to_string(); }
            Ok(json!({ "fontFamily": fam, "fontStyle": doc.font_style }))
        }),
        "text.setFontSize" => update_text(session, p, |doc, p| {
            let sz = get_f64(p, "size").ok_or("Requires 'size'")?.max(1.0);
            doc.font_size = sz;
            Ok(json!({ "fontSize": sz }))
        }),
        "text.setFillColor" => update_text(session, p, |doc, p| {
            let c = parse_color(p.get("color").ok_or("Requires 'color'")?)?;
            doc.fill_color = c;
            doc.apply_fill = true;
            Ok(json!({ "fillColor": c }))
        }),
        "text.setStrokeColor" => update_text(session, p, |doc, p| {
            let c = parse_color(p.get("color").ok_or("Requires 'color'")?)?;
            doc.stroke_color = c;
            doc.apply_stroke = true;
            Ok(json!({ "strokeColor": c }))
        }),
        "text.setStrokeWidth" => update_text(session, p, |doc, p| {
            let w = get_f64(p, "width").ok_or("Requires 'width'")?.max(0.0);
            doc.stroke_width = w;
            doc.apply_stroke = w > 0.0;
            Ok(json!({ "strokeWidth": w }))
        }),
        "text.setTracking" => update_text(session, p, |doc, p| {
            let tr = get_f64(p, "tracking").ok_or("Requires 'tracking'")?;
            doc.tracking = tr;
            Ok(json!({ "tracking": tr }))
        }),
        "text.setLeading" => update_text(session, p, |doc, p| {
            doc.leading = get_f64(p, "leading");
            Ok(json!({ "leading": doc.leading }))
        }),
        "text.setBaselineShift" => update_text(session, p, |doc, p| {
            let sh = get_f64(p, "shift").ok_or("Requires 'shift'")?;
            doc.baseline_shift = sh;
            Ok(json!({ "baselineShift": sh }))
        }),
        "text.setAlign" => update_text(session, p, |doc, p| {
            let a = get_str(p, "align").ok_or("Requires 'align'")?;
            doc.align = match a.to_ascii_lowercase().as_str() {
                "center" => TextAlign::Center,
                "right" => TextAlign::Right,
                "justifyleft" => TextAlign::JustifyLeft,
                "justifycenter" => TextAlign::JustifyCenter,
                "justifyright" => TextAlign::JustifyRight,
                "justifyall" => TextAlign::JustifyAll,
                _ => TextAlign::Left,
            };
            Ok(json!({ "align": format!("{:?}", doc.align) }))
        }),
        "text.setFauxBold" => update_text(session, p, |doc, p| {
            doc.faux_bold = get_bool(p, "enabled").unwrap_or(!doc.faux_bold);
            Ok(json!({ "fauxBold": doc.faux_bold }))
        }),
        "text.setFauxItalic" => update_text(session, p, |doc, p| {
            doc.faux_italic = get_bool(p, "enabled").unwrap_or(!doc.faux_italic);
            Ok(json!({ "fauxItalic": doc.faux_italic }))
        }),
        "text.setAllCaps" => update_text(session, p, |doc, p| {
            doc.all_caps = get_bool(p, "enabled").unwrap_or(!doc.all_caps);
            Ok(json!({ "allCaps": doc.all_caps }))
        }),
        "text.addAnimator" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let auid = session.project.alloc_uid();
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let doc = l.text.as_mut().ok_or("Layer is not a Text layer")?;
            let name = get_str(p, "name").map(String::from).unwrap_or_else(|| format!("Animator {}", doc.animators.len() + 1));
            doc.animators.push(TextAnimator::new(auid, name.clone()));
            Ok(json!({ "uid": auid, "name": name, "count": doc.animators.len() }))
        })(),
        "text.removeAnimator" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let doc = l.text.as_mut().ok_or("Layer is not a Text layer")?;
            if idx >= doc.animators.len() { return Err("Animator index out of range".to_string()); }
            doc.animators.remove(idx);
            Ok(json!({ "removed": idx }))
        })(),
        "text.addAnimatorProperty" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let prop_kind = get_str(p, "property").ok_or("Requires 'property'")?;
            let anim_idx = get_usize(p, "animator").unwrap_or(0);
            let puid = session.project.alloc_uid();
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let doc = l.text.as_mut().ok_or("Layer is not a Text layer")?;
            if doc.animators.is_empty() {
                doc.animators.push(TextAnimator::new(puid.wrapping_add(100), "Animator 1"));
            }
            let anim = doc.animators.get_mut(anim_idx).ok_or("Animator not found")?;
            match prop_kind.to_ascii_lowercase().as_str() {
                "position" => anim.position = Some(Property::new(puid, "Position", "ADBE Text Position 3D", PropValue::Vec3(p.get("value").map(parse_vec3).transpose()?.unwrap_or([0.0, -40.0, 0.0])))),
                "scale" => anim.scale = Some(Property::new(puid, "Scale", "ADBE Text Scale 3D", PropValue::Vec3(p.get("value").map(parse_vec3).transpose()?.unwrap_or([120.0, 120.0, 100.0])))),
                "rotation" => anim.rotation = Some(Property::new(puid, "Rotation", "ADBE Text Rotation", PropValue::Scalar(p.get("value").and_then(|v| v.as_f64()).unwrap_or(15.0)))),
                "opacity" => anim.opacity = Some(Property::new(puid, "Opacity", "ADBE Text Opacity", PropValue::Scalar(p.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0)))),
                "fillcolor" => anim.fill_color = Some(Property::new(puid, "Fill Color", "ADBE Text Fill Color", PropValue::Color(p.get("value").map(parse_color).transpose()?.unwrap_or([1.0, 0.5, 0.2, 1.0])))),
                "tracking" => anim.tracking = Some(Property::new(puid, "Tracking Amount", "ADBE Text Tracking Amount", PropValue::Scalar(p.get("value").and_then(|v| v.as_f64()).unwrap_or(20.0)))),
                "blur" => anim.blur = Some(Property::new(puid, "Blur", "ADBE Text Blur", PropValue::Vec2(p.get("value").map(parse_vec2).transpose()?.unwrap_or([12.0, 12.0])))),
                _ => return Err(format!("Unsupported text animator property '{prop_kind}'")),
            }
            Ok(json!({ "animator": anim_idx, "property": prop_kind }))
        })(),
        "text.setPathMask" => update_text(session, p, |doc, p| {
            doc.path_mask_index = get_usize(p, "maskIndex");
            Ok(json!({ "pathMaskIndex": doc.path_mask_index }))
        }),
        "text.convertToShapes" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let (cw, ch, dur, tname) = {
                let c = session.project.comp_by_id(cid).ok_or("Comp not found")?;
                let l = c.layer_by_id(uid).ok_or("Layer not found")?;
                (c.width, c.height, c.duration, l.name.clone())
            };
            let new_uid = session.project.alloc_uid();
            let mut shape = Layer::new_shape(new_uid, format!("{tname} Outlines"), cw, ch, dur);
            shape.shapes.push(ShapeItem::Rect {
                uid: session.project.alloc_uid(),
                name: "Text Bounds".into(),
                enabled: true,
                size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Vec2([400.0, 120.0])),
                position: Property::new(session.project.alloc_uid(), "Position", "position", PropValue::Vec2([0.0, 0.0])),
                roundness: Property::new(session.project.alloc_uid(), "Roundness", "roundness", PropValue::Scalar(0.0)),
                reversed: false,
            });
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, shape);
            Ok(json!({ "uid": new_uid }))
        })(),

        // ---- CAMERA ----
        "camera.orbit" | "camera.pan" | "camera.dolly" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = resolve_camera_uid(session, cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Camera not found")?;
            let dx = get_f64(p, "dx").unwrap_or(0.0) as f32;
            let dy = get_f64(p, "dy").unwrap_or(0.0) as f32;
            let dz = get_f64(p, "dz").unwrap_or(0.0) as f32;
            let pos_d = l.transform.position.value.as_vec3().unwrap_or([960.0, 540.0, -1500.0]);
            let poi_d = l
                .camera
                .as_ref()
                .and_then(|c| c.point_of_interest.value.as_vec3())
                .unwrap_or([960.0, 540.0, 0.0]);
            let pos = [pos_d[0] as f32, pos_d[1] as f32, pos_d[2] as f32];
            let poi = [poi_d[0] as f32, poi_d[1] as f32, poi_d[2] as f32];
            let (new_pos, new_poi) = match id {
                "camera.orbit" => (orbit_camera(pos, poi, dx, dy), poi),
                "camera.pan" => pan_camera(pos, poi, dx, dy),
                _ => {
                    let factor = (1.0 - dz * 0.01).clamp(0.1, 4.0);
                    (dolly_camera(pos, poi, factor), poi)
                }
            };
            l.transform.position.value = PropValue::Vec3([new_pos[0] as f64, new_pos[1] as f64, new_pos[2] as f64]);
            if let Some(ref mut cam) = l.camera {
                cam.point_of_interest.value = PropValue::Vec3([new_poi[0] as f64, new_poi[1] as f64, new_poi[2] as f64]);
            }
            let out_pos = l.transform.position.value.as_vec3().unwrap_or([0.0; 3]);
            let out_poi = l.camera.as_ref().and_then(|c| c.point_of_interest.value.as_vec3());
            Ok(json!({ "uid": uid, "position": out_pos, "pivot": out_poi }))
        })(),
        "camera.reset" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = resolve_camera_uid(session, cid, p.get("layer"))?;
            let (cw, ch) = session.project.comp_by_id(cid).map(|c| (c.width as f64, c.height as f64)).ok_or("Comp not found")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Camera not found")?;
            let zoom = cw * (50.0 / 36.0);
            l.transform.position.value = PropValue::Vec3([cw * 0.5, ch * 0.5, -zoom]);
            if let Some(ref mut cam) = l.camera {
                cam.point_of_interest.value = PropValue::Vec3([cw * 0.5, ch * 0.5, 0.0]);
                cam.zoom.value = PropValue::Scalar(zoom);
            }
            Ok(json!({ "uid": uid, "reset": true }))
        })(),
        "camera.setZoom" => update_camera(session, p, |cam, p| {
            let z = get_f64(p, "zoom").ok_or("Requires 'zoom'")?.max(10.0);
            cam.zoom.value = PropValue::Scalar(z);
            Ok(json!({ "zoom": z }))
        }),
        "camera.setDof" => update_camera(session, p, |cam, p| {
            let cur = cam.depth_of_field.value.as_bool().unwrap_or(false);
            let en = get_bool(p, "enabled").unwrap_or(!cur);
            cam.depth_of_field.value = PropValue::Bool(en);
            Ok(json!({ "depthOfField": en }))
        }),
        "camera.setFocusDistance" => update_camera(session, p, |cam, p| {
            let d = get_f64(p, "distance").ok_or("Requires 'distance'")?.max(1.0);
            cam.focus_distance.value = PropValue::Scalar(d);
            Ok(json!({ "focusDistance": d }))
        }),
        "camera.setAperture" => update_camera(session, p, |cam, p| {
            let a = get_f64(p, "aperture").ok_or("Requires 'aperture'")?.max(0.0);
            cam.aperture.value = PropValue::Scalar(a);
            Ok(json!({ "aperture": a }))
        }),
        "camera.setIrisShape" => update_camera(session, p, |cam, p| {
            let s = get_str(p, "shape").ok_or("Requires 'shape'")?;
            cam.iris_shape = match s.to_ascii_lowercase().as_str() {
                "triangle" => IrisShape::Triangle,
                "square" => IrisShape::Square,
                "pentagon" => IrisShape::Pentagon,
                "hexagon" => IrisShape::Hexagon,
                "heptagon" => IrisShape::Heptagon,
                "octagon" => IrisShape::Octagon,
                "nonagon" => IrisShape::Nonagon,
                "decagon" => IrisShape::Decagon,
                _ => IrisShape::FastRectangle,
            };
            Ok(json!({ "irisShape": format!("{:?}", cam.iris_shape) }))
        }),
        "camera.setKind" => update_camera(session, p, |cam, p| {
            let k = get_str(p, "kind").ok_or("Requires 'kind'")?;
            cam.kind = if k.to_ascii_lowercase().contains("one") { CameraKind::OneNode } else { CameraKind::TwoNode };
            Ok(json!({ "kind": format!("{:?}", cam.kind) }))
        }),

        // ---- LIGHT ----
        "light.setKind" => update_light(session, p, |l, p| {
            l.kind = parse_light_kind(get_str(p, "kind").ok_or("Requires 'kind'")?);
            Ok(json!({ "kind": format!("{:?}", l.kind) }))
        }),
        "light.setColor" => update_light(session, p, |l, p| {
            let c = parse_color(p.get("color").ok_or("Requires 'color'")?)?;
            l.color.value = PropValue::Color(c);
            Ok(json!({ "color": c }))
        }),
        "light.setIntensity" => update_light(session, p, |l, p| {
            let i = get_f64(p, "intensity").ok_or("Requires 'intensity'")?;
            l.intensity.value = PropValue::Scalar(i);
            Ok(json!({ "intensity": i }))
        }),
        "light.setConeAngle" => update_light(session, p, |l, p| {
            let a = get_f64(p, "angle").ok_or("Requires 'angle'")?.clamp(0.0, 180.0);
            l.cone_angle.value = PropValue::Scalar(a);
            Ok(json!({ "coneAngle": a }))
        }),
        "light.setConeFeather" => update_light(session, p, |l, p| {
            let f = get_f64(p, "feather").ok_or("Requires 'feather'")?.clamp(0.0, 100.0);
            l.cone_feather.value = PropValue::Scalar(f);
            Ok(json!({ "coneFeather": f }))
        }),
        "light.setFalloff" => update_light(session, p, |l, p| {
            let s = get_str(p, "falloff").ok_or("Requires 'falloff'")?;
            l.falloff = match s.to_ascii_lowercase().as_str() {
                "smooth" => LightFalloff::Smooth,
                "inversesquareclamped" | "inverse" => LightFalloff::InverseSquareClamped,
                _ => LightFalloff::None,
            };
            Ok(json!({ "falloff": format!("{:?}", l.falloff) }))
        }),
        "light.setCastsShadows" => update_light(session, p, |l, p| {
            let cur = l.casts_shadows.value.as_bool().unwrap_or(false);
            let en = get_bool(p, "enabled").unwrap_or(!cur);
            l.casts_shadows.value = PropValue::Bool(en);
            Ok(json!({ "castsShadows": en }))
        }),
        "light.setShadowDarkness" => update_light(session, p, |l, p| {
            let d = get_f64(p, "darkness").ok_or("Requires 'darkness'")?.clamp(0.0, 100.0);
            l.shadow_darkness.value = PropValue::Scalar(d);
            Ok(json!({ "shadowDarkness": d }))
        }),
        "light.setShadowDiffusion" => update_light(session, p, |l, p| {
            let d = get_f64(p, "diffusion").ok_or("Requires 'diffusion'")?.max(0.0);
            l.shadow_diffusion.value = PropValue::Scalar(d);
            Ok(json!({ "shadowDiffusion": d }))
        }),
        "light.settings" => update_light(session, p, |l, p| {
            if let Some(k) = get_str(p, "kind") { l.kind = parse_light_kind(k); }
            if let Some(i) = get_f64(p, "intensity") { l.intensity.value = PropValue::Scalar(i); }
            if let Some(cv) = p.get("color") { l.color.value = PropValue::Color(parse_color(cv)?); }
            if let Some(cs) = get_bool(p, "castsShadows") { l.casts_shadows.value = PropValue::Bool(cs); }
            if let Some(sd) = get_f64(p, "shadowDarkness") { l.shadow_darkness.value = PropValue::Scalar(sd); }
            if let Some(df) = get_f64(p, "shadowDiffusion") { l.shadow_diffusion.value = PropValue::Scalar(df); }
            Ok(json!({ "updated": true }))
        }),

        // ---- PUPPET ----
        "puppet.enable" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let mesh = l.puppet.get_or_insert_with(|| PuppetMesh { enabled: true, expansion: 3.0, density: 8, ..Default::default() });
            mesh.enabled = true;
            if let Some(d) = get_u64(p, "density") { mesh.density = d.clamp(2, 64) as u32; }
            if let Some(e) = get_f64(p, "expansion") { mesh.expansion = e.max(0.0); }
            Ok(json!({ "uid": uid, "enabled": true, "density": mesh.density }))
        })(),
        "puppet.disable" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            if let Some(ref mut m) = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.puppet {
                m.enabled = false;
            }
            Ok(json!({ "uid": uid, "enabled": false }))
        })(),
        "puppet.addPin" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let pos = parse_vec2(p.get("pos").ok_or("Requires 'pos'")?)?;
            let kind = match get_str(p, "kind").unwrap_or("position").to_ascii_lowercase().as_str() {
                "starch" => PuppetPinKind::Starch,
                "bend" => PuppetPinKind::Bend,
                "advanced" => PuppetPinKind::Advanced,
                "overlap" => PuppetPinKind::Overlap,
                _ => PuppetPinKind::Position,
            };
            let pin_uid = session.project.alloc_uid();
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let mesh = l.puppet.get_or_insert_with(|| PuppetMesh { enabled: true, expansion: 3.0, density: 8, ..Default::default() });
            mesh.enabled = true;
            let name = get_str(p, "name").map(String::from).unwrap_or_else(|| format!("Puppet Pin {}", mesh.pins.len() + 1));
            mesh.pins.push(PuppetPin::new(pin_uid, name.clone(), kind, pos));
            Ok(json!({ "uid": pin_uid, "name": name, "count": mesh.pins.len() }))
        })(),
        "puppet.removePin" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let mesh = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).and_then(|l| l.puppet.as_mut()).ok_or("Puppet mesh not enabled")?;
            if idx >= mesh.pins.len() { return Err("Pin index out of range".to_string()); }
            mesh.pins.remove(idx);
            Ok(json!({ "removed": idx }))
        })(),
        "puppet.movePin" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let pos = parse_vec2(p.get("pos").ok_or("Requires 'pos'")?)?;
            let mesh = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).and_then(|l| l.puppet.as_mut()).ok_or("Puppet mesh not enabled")?;
            let pin = mesh.pins.get_mut(idx).ok_or("Pin not found")?;
            if let Some(t) = get_f64(p, "time") {
                pin.position.add_keyframe(t, PropValue::Vec2(pos));
            } else {
                pin.position.value = PropValue::Vec2(pos);
            }
            Ok(json!({ "index": idx, "pos": pos }))
        })(),
        "puppet.setDensity" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let d = get_u64(p, "density").ok_or("Requires 'density'")?.clamp(2, 64) as u32;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let mesh = l.puppet.get_or_insert_with(|| PuppetMesh { enabled: true, expansion: 3.0, density: d, ..Default::default() });
            mesh.density = d;
            Ok(json!({ "density": d }))
        })(),
        "puppet.setExpansion" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let e = get_f64(p, "expansion").ok_or("Requires 'expansion'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let mesh = l.puppet.get_or_insert_with(|| PuppetMesh { enabled: true, expansion: e, density: 8, ..Default::default() });
            mesh.expansion = e;
            Ok(json!({ "expansion": e }))
        })(),
        "puppet.clearPins" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            if let Some(ref mut m) = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.puppet {
                m.pins.clear();
            }
            Ok(json!({ "pins": 0 }))
        })(),

        // ---- LAYER STYLES ----
        "layerStyle.addDropShadow" | "layerStyle.addInnerShadow" | "layerStyle.addOuterGlow"
        | "layerStyle.addInnerGlow" | "layerStyle.addBevelEmboss" | "layerStyle.addSatin"
        | "layerStyle.addColorOverlay" | "layerStyle.addGradientOverlay" | "layerStyle.addStroke" => {
            handle_add_layer_style(session, id, p)
        }
        "layerStyle.remove" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            if idx >= l.layer_styles.len() { return Err("Layer style index out of range".to_string()); }
            l.layer_styles.remove(idx);
            Ok(json!({ "removed": idx }))
        })(),
        "layerStyle.removeAll" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.layer_styles.clear();
            Ok(json!({ "remaining": 0 }))
        })(),
        "layerStyle.toggle" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let st = l.layer_styles.get_mut(idx).ok_or("Layer style not found")?;
            let cur = st.enabled();
            let next = get_bool(p, "enabled").unwrap_or(!cur);
            set_style_enabled(st, next);
            Ok(json!({ "index": idx, "enabled": next }))
        })(),
        "layerStyle.setParam" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let param_name = get_str(p, "param").ok_or("Requires 'param'")?;
            let val_json = p.get("value").ok_or("Requires 'value'")?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            let style = if let Some(idx) = p.get("style").and_then(|v| v.as_u64()) {
                l.layer_styles.get_mut(idx as usize)
            } else if let Some(name) = get_str(p, "style") {
                l.layer_styles.iter_mut().find(|s| s.name().eq_ignore_ascii_case(name))
            } else {
                l.layer_styles.first_mut()
            }.ok_or("Layer style not found")?;
            let prop = style.property_by_name_mut(param_name).ok_or_else(|| format!("Style param '{param_name}' not found"))?;
            let coerced = json_to_prop_value(val_json, &prop.value)?;
            prop.value = coerced.clone();
            Ok(json!({ "param": param_name, "value": prop_value_to_json(&coerced) }))
        })(),
        "layerStyle.setGlobalLight" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            if let Some(a) = get_f64(p, "angle") { c.global_light.angle = a; }
            if let Some(alt) = get_f64(p, "altitude") { c.global_light.altitude = alt.clamp(0.0, 90.0); }
            Ok(json!({ "angle": c.global_light.angle, "altitude": c.global_light.altitude }))
        })(),
        _ => return None,
    };
    Some(res)
}

fn toggle_layer_bool(
    session: &mut StudioSession,
    p: &Map<String, Value>,
    key: &str,
    f: impl FnOnce(&mut Layer, Option<bool>) -> bool,
) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
    let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
    let new_val = f(l, get_bool(p, key));
    Ok(json!({ "uid": uid, key: new_val }))
}

fn resolve_mask_idx(layer: &Layer, mask_ref: Option<&Value>) -> Result<usize, String> {
    match mask_ref {
        None | Some(Value::Null) => {
            if layer.masks.is_empty() { Err("Layer has no masks".to_string()) } else { Ok(0) }
        }
        Some(Value::Number(n)) => {
            let idx = n.as_u64().ok_or("Invalid mask index")? as usize;
            if idx < layer.masks.len() { Ok(idx) } else { Err("Mask index out of range".to_string()) }
        }
        Some(Value::String(name)) => layer
            .masks
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("Mask '{name}' not found")),
        _ => Err("Invalid mask reference".to_string()),
    }
}

fn resolve_camera_uid(session: &StudioSession, cid: u64, layer_ref: Option<&Value>) -> Result<u64, String> {
    if layer_ref.is_some() {
        return session.resolve_layer_uid(cid, layer_ref);
    }
    let c = session.project.comp_by_id(cid).ok_or("Comp not found")?;
    c.layers.iter().find(|l| l.kind == LayerKind::Camera).map(|l| l.uid).ok_or_else(|| "No camera layer in composition".to_string())
}

fn update_text(
    session: &mut StudioSession,
    p: &Map<String, Value>,
    f: impl FnOnce(&mut crate::model::TextDocument, &Map<String, Value>) -> Result<Value, String>,
) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
    let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
    let doc = l.text.as_mut().ok_or("Target layer is not a Text layer")?;
    f(doc, p)
}

fn update_camera(
    session: &mut StudioSession,
    p: &Map<String, Value>,
    f: impl FnOnce(&mut crate::model::CameraOptions, &Map<String, Value>) -> Result<Value, String>,
) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let uid = resolve_camera_uid(session, cid, p.get("layer"))?;
    let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Camera not found")?;
    let cam = l.camera.as_mut().ok_or("Target layer is not a Camera")?;
    f(cam, p)
}

fn update_light(
    session: &mut StudioSession,
    p: &Map<String, Value>,
    f: impl FnOnce(&mut crate::model::LightOptions, &Map<String, Value>) -> Result<Value, String>,
) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let uid = if p.contains_key("layer") {
        session.resolve_layer_uid(cid, p.get("layer"))?
    } else {
        session
            .project
            .comp_by_id(cid)
            .and_then(|c| c.layers.iter().find(|l| l.kind == LayerKind::Light).map(|l| l.uid))
            .ok_or("No light layer in composition")?
    };
    let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Light not found")?;
    let light = l.light.as_mut().ok_or("Target layer is not a Light")?;
    f(light, p)
}

fn parse_light_kind(s: &str) -> LightKind {
    match s.to_ascii_lowercase().as_str() {
        "parallel" => LightKind::Parallel,
        "point" => LightKind::Point,
        "ambient" => LightKind::Ambient,
        _ => LightKind::Spot,
    }
}

fn handle_shape_add(session: &mut StudioSession, id: &str, p: &Map<String, Value>) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = if p.contains_key("layer") {
        session.resolve_layer_uid(cid, p.get("layer"))?
    } else if let Some(&sel) = session.selected_layers.first()
        && session.project.comp_by_id(cid).and_then(|c| c.layer_by_id(sel)).is_some_and(|l| l.kind == LayerKind::Shape)
    {
        sel
    } else {
        let (cw, ch, dur) = session.project.comp_by_id(cid).map(|c| (c.width, c.height, c.duration)).ok_or("Comp not found")?;
        let new_uid = session.project.alloc_uid();
        let shape_layer = Layer::new_shape(new_uid, "Shape Layer", cw, ch, dur);
        session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.layers.insert(0, shape_layer);
        session.selected_layers = vec![new_uid];
        new_uid
    };

    let uid = session.project.alloc_uid();
    let item = match id {
        "shape.newShape" => {
            let kind = get_str(p, "kind").unwrap_or("rect");
            let sz = p.get("size").map(parse_vec2).transpose()?.unwrap_or([240.0, 240.0]);
            let fill_col = p.get("fillColor").map(parse_color).transpose()?.unwrap_or([0.24, 0.62, 0.98, 1.0]);
            let stroke_col = p.get("strokeColor").map(parse_color).transpose()?.unwrap_or([1.0, 1.0, 1.0, 1.0]);
            let stroke_w = get_f64(p, "strokeWidth").unwrap_or(0.0);
            let geom = if kind.eq_ignore_ascii_case("ellipse") {
                ShapeItem::Ellipse {
                    uid: session.project.alloc_uid(),
                    name: "Ellipse 1".into(),
                    enabled: true,
                    size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Vec2(sz)),
                    position: Property::new(session.project.alloc_uid(), "Position", "position", PropValue::Vec2([0.0, 0.0])),
                    reversed: false,
                }
            } else {
                ShapeItem::Rect {
                    uid: session.project.alloc_uid(),
                    name: "Rectangle 1".into(),
                    enabled: true,
                    size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Vec2(sz)),
                    position: Property::new(session.project.alloc_uid(), "Position", "position", PropValue::Vec2([0.0, 0.0])),
                    roundness: Property::new(session.project.alloc_uid(), "Roundness", "roundness", PropValue::Scalar(0.0)),
                    reversed: false,
                }
            };
            let mut items = vec![
                geom,
                ShapeItem::Fill {
                    uid: session.project.alloc_uid(),
                    name: "Fill 1".into(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color(fill_col)),
                    opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
                    fill_rule: FillRule::NonZero,
                },
            ];
            if stroke_w > 0.0 {
                items.push(ShapeItem::Stroke {
                    uid: session.project.alloc_uid(),
                    name: "Stroke 1".into(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color(stroke_col)),
                    opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
                    width: Property::new(session.project.alloc_uid(), "Stroke Width", "width", PropValue::Scalar(stroke_w)),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    miter_limit: Property::new(session.project.alloc_uid(), "Miter Limit", "miter_limit", PropValue::Scalar(4.0)),
                    dashes: Vec::new(),
                    dash_offset: Property::new(session.project.alloc_uid(), "Dash Offset", "dash_offset", PropValue::Scalar(0.0)),
                });
            }
            ShapeItem::Group {
                uid,
                name: "Shape Group 1".into(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                items,
                transform: ShapeTransform::default(),
            }
        }
        "shape.addGroup" => ShapeItem::Group {
            uid,
            name: get_str(p, "name").unwrap_or("Group 1").into(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            items: Vec::new(),
            transform: ShapeTransform::default(),
        },
        "shape.addRect" => ShapeItem::Rect {
            uid,
            name: "Rectangle 1".into(),
            enabled: true,
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Vec2(p.get("size").map(parse_vec2).transpose()?.unwrap_or([200.0, 200.0]))),
            position: Property::new(session.project.alloc_uid(), "Position", "position", PropValue::Vec2([0.0, 0.0])),
            roundness: Property::new(session.project.alloc_uid(), "Roundness", "roundness", PropValue::Scalar(get_f64(p, "roundness").unwrap_or(0.0))),
            reversed: false,
        },
        "shape.addEllipse" => ShapeItem::Ellipse {
            uid,
            name: "Ellipse 1".into(),
            enabled: true,
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Vec2(p.get("size").map(parse_vec2).transpose()?.unwrap_or([200.0, 200.0]))),
            position: Property::new(session.project.alloc_uid(), "Position", "position", PropValue::Vec2([0.0, 0.0])),
            reversed: false,
        },
        "shape.addPolystar" => ShapeItem::Polystar {
            uid,
            name: "Polystar 1".into(),
            enabled: true,
            kind: if get_str(p, "kind").is_some_and(|k| k.eq_ignore_ascii_case("polygon")) { PolystarKind::Polygon } else { PolystarKind::Star },
            points: Property::new(session.project.alloc_uid(), "Points", "points", PropValue::Scalar(get_f64(p, "points").unwrap_or(5.0))),
            position: Property::new(session.project.alloc_uid(), "Position", "position", PropValue::Vec2([0.0, 0.0])),
            rotation: Property::new(session.project.alloc_uid(), "Rotation", "rotation", PropValue::Scalar(0.0)),
            inner_radius: Property::new(session.project.alloc_uid(), "Inner Radius", "inner_radius", PropValue::Scalar(get_f64(p, "innerRadius").unwrap_or(50.0))),
            outer_radius: Property::new(session.project.alloc_uid(), "Outer Radius", "outer_radius", PropValue::Scalar(get_f64(p, "outerRadius").unwrap_or(110.0))),
            inner_roundness: Property::new(session.project.alloc_uid(), "Inner Roundness", "inner_roundness", PropValue::Scalar(0.0)),
            outer_roundness: Property::new(session.project.alloc_uid(), "Outer Roundness", "outer_roundness", PropValue::Scalar(0.0)),
            reversed: false,
        },
        "shape.newPath" | "shape.addPath" => ShapeItem::Path {
            uid,
            name: get_str(p, "name").unwrap_or("Path 1").into(),
            enabled: true,
            path: Property::new(session.project.alloc_uid(), "Path", "path", PropValue::Path(p.get("path").map(parse_bezier_path).transpose()?.unwrap_or_else(|| BezierPath::rect(-100.0, -100.0, 200.0, 200.0)))),
            reversed: false,
        },
        "shape.addFill" => ShapeItem::Fill {
            uid,
            name: "Fill 1".into(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color(p.get("color").map(parse_color).transpose()?.unwrap_or([1.0, 0.25, 0.35, 1.0]))),
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(get_f64(p, "opacity").unwrap_or(100.0))),
            fill_rule: FillRule::NonZero,
        },
        "shape.addStroke" => ShapeItem::Stroke {
            uid,
            name: "Stroke 1".into(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color(p.get("color").map(parse_color).transpose()?.unwrap_or([1.0, 1.0, 1.0, 1.0]))),
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(get_f64(p, "opacity").unwrap_or(100.0))),
            width: Property::new(session.project.alloc_uid(), "Stroke Width", "width", PropValue::Scalar(get_f64(p, "width").unwrap_or(6.0))),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            miter_limit: Property::new(session.project.alloc_uid(), "Miter Limit", "miter_limit", PropValue::Scalar(4.0)),
            dashes: Vec::new(),
            dash_offset: Property::new(session.project.alloc_uid(), "Dash Offset", "dash_offset", PropValue::Scalar(0.0)),
        },
        "shape.addGradientFill" => ShapeItem::GradientFill {
            uid,
            name: "Gradient Fill 1".into(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            kind: if get_str(p, "kind").is_some_and(|k| k.eq_ignore_ascii_case("radial")) { GradientKind::Radial } else { GradientKind::Linear },
            start_point: Property::new(session.project.alloc_uid(), "Start Point", "start_point", PropValue::Vec2([-100.0, 0.0])),
            end_point: Property::new(session.project.alloc_uid(), "End Point", "end_point", PropValue::Vec2([100.0, 0.0])),
            highlight_length: Property::new(session.project.alloc_uid(), "Highlight Length", "highlight_length", PropValue::Scalar(0.0)),
            highlight_angle: Property::new(session.project.alloc_uid(), "Highlight Angle", "highlight_angle", PropValue::Scalar(0.0)),
            stops: vec![GradientStop { offset: 0.0, color: [0.2, 0.6, 1.0, 1.0] }, GradientStop { offset: 1.0, color: [0.85, 0.25, 0.75, 1.0] }],
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
            fill_rule: FillRule::NonZero,
        },
        "shape.addGradientStroke" => ShapeItem::GradientStroke {
            uid,
            name: "Gradient Stroke 1".into(),
            enabled: true,
            blend_mode: BlendMode::Normal,
            kind: GradientKind::Linear,
            start_point: Property::new(session.project.alloc_uid(), "Start Point", "start_point", PropValue::Vec2([-100.0, 0.0])),
            end_point: Property::new(session.project.alloc_uid(), "End Point", "end_point", PropValue::Vec2([100.0, 0.0])),
            highlight_length: Property::new(session.project.alloc_uid(), "Highlight Length", "highlight_length", PropValue::Scalar(0.0)),
            highlight_angle: Property::new(session.project.alloc_uid(), "Highlight Angle", "highlight_angle", PropValue::Scalar(0.0)),
            stops: vec![GradientStop { offset: 0.0, color: [1.0, 0.8, 0.2, 1.0] }, GradientStop { offset: 1.0, color: [0.2, 0.9, 1.0, 1.0] }],
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
            width: Property::new(session.project.alloc_uid(), "Stroke Width", "width", PropValue::Scalar(get_f64(p, "width").unwrap_or(6.0))),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            miter_limit: Property::new(session.project.alloc_uid(), "Miter Limit", "miter_limit", PropValue::Scalar(4.0)),
            dashes: Vec::new(),
            dash_offset: Property::new(session.project.alloc_uid(), "Dash Offset", "dash_offset", PropValue::Scalar(0.0)),
        },
        "shape.addTrimPaths" => ShapeItem::TrimPaths {
            uid,
            name: "Trim Paths 1".into(),
            enabled: true,
            start: Property::new(session.project.alloc_uid(), "Start", "start", PropValue::Scalar(get_f64(p, "start").unwrap_or(0.0))),
            end: Property::new(session.project.alloc_uid(), "End", "end", PropValue::Scalar(get_f64(p, "end").unwrap_or(100.0))),
            offset: Property::new(session.project.alloc_uid(), "Offset", "offset", PropValue::Scalar(get_f64(p, "offset").unwrap_or(0.0))),
            mode: TrimMultipleShapes::Simultaneously,
        },
        "shape.addRepeater" => ShapeItem::Repeater {
            uid,
            name: "Repeater 1".into(),
            enabled: true,
            copies: Property::new(session.project.alloc_uid(), "Copies", "copies", PropValue::Scalar(get_f64(p, "copies").unwrap_or(3.0))),
            offset: Property::new(session.project.alloc_uid(), "Offset", "offset", PropValue::Scalar(0.0)),
            composite: RepeaterComposite::Below,
            transform: ShapeTransform::default(),
            start_opacity: Property::new(session.project.alloc_uid(), "Start Opacity", "start_opacity", PropValue::Scalar(100.0)),
            end_opacity: Property::new(session.project.alloc_uid(), "End Opacity", "end_opacity", PropValue::Scalar(100.0)),
        },
        "shape.addRoundCorners" => ShapeItem::RoundCorners {
            uid,
            name: "Round Corners 1".into(),
            enabled: true,
            radius: Property::new(session.project.alloc_uid(), "Radius", "radius", PropValue::Scalar(get_f64(p, "radius").unwrap_or(12.0))),
        },
        "shape.addOffsetPaths" => ShapeItem::OffsetPaths {
            uid,
            name: "Offset Paths 1".into(),
            enabled: true,
            amount: Property::new(session.project.alloc_uid(), "Amount", "amount", PropValue::Scalar(get_f64(p, "amount").unwrap_or(10.0))),
            line_join: LineJoin::Miter,
            miter_limit: Property::new(session.project.alloc_uid(), "Miter Limit", "miter_limit", PropValue::Scalar(4.0)),
            copies: Property::new(session.project.alloc_uid(), "Copies", "copies", PropValue::Scalar(1.0)),
            copy_offset: Property::new(session.project.alloc_uid(), "Copy Offset", "copy_offset", PropValue::Scalar(0.0)),
        },
        "shape.addZigZag" => ShapeItem::ZigZag {
            uid,
            name: "Zig Zag 1".into(),
            enabled: true,
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(get_f64(p, "size").unwrap_or(10.0))),
            ridges_per_segment: Property::new(session.project.alloc_uid(), "Ridges per segment", "ridges_per_segment", PropValue::Scalar(get_f64(p, "ridges").unwrap_or(5.0))),
            points: ZigZagPoints::Corner,
        },
        "shape.addTwist" => ShapeItem::Twist {
            uid,
            name: "Twist 1".into(),
            enabled: true,
            angle: Property::new(session.project.alloc_uid(), "Angle", "angle", PropValue::Scalar(get_f64(p, "angle").unwrap_or(45.0))),
            center: Property::new(session.project.alloc_uid(), "Center", "center", PropValue::Vec2([0.0, 0.0])),
        },
        "shape.addWigglePaths" => ShapeItem::WigglePaths {
            uid,
            name: "Wiggle Paths 1".into(),
            enabled: true,
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(get_f64(p, "size").unwrap_or(10.0))),
            detail: Property::new(session.project.alloc_uid(), "Detail", "detail", PropValue::Scalar(10.0)),
            points: WigglePoints::Corner,
            wiggles_per_second: Property::new(session.project.alloc_uid(), "Wiggles/Second", "wiggles_per_second", PropValue::Scalar(2.0)),
            correlation: Property::new(session.project.alloc_uid(), "Correlation", "correlation", PropValue::Scalar(50.0)),
            temporal_phase: Property::new(session.project.alloc_uid(), "Temporal Phase", "temporal_phase", PropValue::Scalar(0.0)),
            spatial_phase: Property::new(session.project.alloc_uid(), "Spatial Phase", "spatial_phase", PropValue::Scalar(0.0)),
            random_seed: Property::new(session.project.alloc_uid(), "Random Seed", "random_seed", PropValue::Scalar(1.0)),
        },
        "shape.addWiggleTransform" => ShapeItem::WiggleTransform {
            uid,
            name: "Wiggle Transform 1".into(),
            enabled: true,
            wiggles_per_second: Property::new(session.project.alloc_uid(), "Wiggles/Second", "wiggles_per_second", PropValue::Scalar(2.0)),
            correlation: Property::new(session.project.alloc_uid(), "Correlation", "correlation", PropValue::Scalar(50.0)),
            temporal_phase: Property::new(session.project.alloc_uid(), "Temporal Phase", "temporal_phase", PropValue::Scalar(0.0)),
            spatial_phase: Property::new(session.project.alloc_uid(), "Spatial Phase", "spatial_phase", PropValue::Scalar(0.0)),
            lock_dimensions: false,
            random_seed: Property::new(session.project.alloc_uid(), "Random Seed", "random_seed", PropValue::Scalar(1.0)),
            transform: ShapeTransform::default(),
        },
        "shape.addPuckerBloat" => ShapeItem::PuckerBloat {
            uid,
            name: "Pucker & Bloat 1".into(),
            enabled: true,
            amount: Property::new(session.project.alloc_uid(), "Amount", "amount", PropValue::Scalar(get_f64(p, "amount").unwrap_or(20.0))),
        },
        _ => ShapeItem::MergePaths {
            uid,
            name: "Merge Paths 1".into(),
            enabled: true,
            mode: match get_str(p, "mode").unwrap_or("merge").to_ascii_lowercase().as_str() {
                "add" => MergePathsMode::Add,
                "subtract" => MergePathsMode::Subtract,
                "intersect" => MergePathsMode::Intersect,
                "exclude" => MergePathsMode::ExcludeIntersections,
                _ => MergePathsMode::Merge,
            },
        },
    };
    let name = item.name().to_string();
    let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(layer_uid)).ok_or("Layer not found")?;
    l.shapes.push(item);
    Ok(json!({ "layer": layer_uid, "uid": uid, "name": name, "count": l.shapes.len() }))
}

fn handle_add_layer_style(session: &mut StudioSession, id: &str, p: &Map<String, Value>) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
    let style = match id {
        "layerStyle.addDropShadow" => LayerStyle::DropShadow {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(75.0)),
            use_global_light: true,
            angle: Property::new(session.project.alloc_uid(), "Angle", "angle", PropValue::Scalar(120.0)),
            distance: Property::new(session.project.alloc_uid(), "Distance", "distance", PropValue::Scalar(12.0)),
            spread: Property::new(session.project.alloc_uid(), "Spread", "spread", PropValue::Scalar(0.0)),
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(16.0)),
            noise: Property::new(session.project.alloc_uid(), "Noise", "noise", PropValue::Scalar(0.0)),
            layer_knocks_out: true,
        },
        "layerStyle.addInnerShadow" => LayerStyle::InnerShadow {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(75.0)),
            use_global_light: true,
            angle: Property::new(session.project.alloc_uid(), "Angle", "angle", PropValue::Scalar(120.0)),
            distance: Property::new(session.project.alloc_uid(), "Distance", "distance", PropValue::Scalar(8.0)),
            choke: Property::new(session.project.alloc_uid(), "Choke", "choke", PropValue::Scalar(0.0)),
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(10.0)),
            noise: Property::new(session.project.alloc_uid(), "Noise", "noise", PropValue::Scalar(0.0)),
        },
        "layerStyle.addOuterGlow" => LayerStyle::OuterGlow {
            enabled: true,
            blend_mode: BlendMode::Screen,
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(75.0)),
            noise: Property::new(session.project.alloc_uid(), "Noise", "noise", PropValue::Scalar(0.0)),
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color([1.0, 0.9, 0.4, 1.0])),
            technique: crate::model::GlowTechnique::Softer,
            spread: Property::new(session.project.alloc_uid(), "Spread", "spread", PropValue::Scalar(0.0)),
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(18.0)),
            range: Property::new(session.project.alloc_uid(), "Range", "range", PropValue::Scalar(50.0)),
            jitter: Property::new(session.project.alloc_uid(), "Jitter", "jitter", PropValue::Scalar(0.0)),
        },
        "layerStyle.addInnerGlow" => LayerStyle::InnerGlow {
            enabled: true,
            blend_mode: BlendMode::Screen,
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(75.0)),
            noise: Property::new(session.project.alloc_uid(), "Noise", "noise", PropValue::Scalar(0.0)),
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color([1.0, 0.9, 0.5, 1.0])),
            technique: crate::model::GlowTechnique::Softer,
            source: crate::model::GlowSource::Edge,
            choke: Property::new(session.project.alloc_uid(), "Choke", "choke", PropValue::Scalar(0.0)),
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(12.0)),
            range: Property::new(session.project.alloc_uid(), "Range", "range", PropValue::Scalar(50.0)),
            jitter: Property::new(session.project.alloc_uid(), "Jitter", "jitter", PropValue::Scalar(0.0)),
        },
        "layerStyle.addBevelEmboss" => LayerStyle::BevelEmboss {
            enabled: true,
            style: crate::model::BevelStyle::InnerBevel,
            technique: crate::model::BevelTechnique::Smooth,
            depth: Property::new(session.project.alloc_uid(), "Depth", "depth", PropValue::Scalar(100.0)),
            direction_up: true,
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(8.0)),
            soften: Property::new(session.project.alloc_uid(), "Soften", "soften", PropValue::Scalar(0.0)),
            use_global_light: true,
            angle: Property::new(session.project.alloc_uid(), "Angle", "angle", PropValue::Scalar(120.0)),
            altitude: Property::new(session.project.alloc_uid(), "Altitude", "altitude", PropValue::Scalar(30.0)),
            highlight_mode: BlendMode::Screen,
            highlight_color: Property::new(session.project.alloc_uid(), "Highlight Color", "highlight_color", PropValue::Color([1.0, 1.0, 1.0, 1.0])),
            highlight_opacity: Property::new(session.project.alloc_uid(), "Highlight Opacity", "highlight_opacity", PropValue::Scalar(75.0)),
            shadow_mode: BlendMode::Multiply,
            shadow_color: Property::new(session.project.alloc_uid(), "Shadow Color", "shadow_color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            shadow_opacity: Property::new(session.project.alloc_uid(), "Shadow Opacity", "shadow_opacity", PropValue::Scalar(75.0)),
        },
        "layerStyle.addSatin" => LayerStyle::Satin {
            enabled: true,
            blend_mode: BlendMode::Multiply,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color([0.0, 0.0, 0.0, 1.0])),
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(50.0)),
            angle: Property::new(session.project.alloc_uid(), "Angle", "angle", PropValue::Scalar(19.0)),
            distance: Property::new(session.project.alloc_uid(), "Distance", "distance", PropValue::Scalar(11.0)),
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(14.0)),
            invert: true,
        },
        "layerStyle.addColorOverlay" => LayerStyle::ColorOverlay {
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color(p.get("color").map(parse_color).transpose()?.unwrap_or([1.0, 0.2, 0.3, 1.0]))),
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
        },
        "layerStyle.addGradientOverlay" => LayerStyle::GradientOverlay {
            enabled: true,
            blend_mode: BlendMode::Normal,
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
            stops: vec![GradientStop { offset: 0.0, color: [0.1, 0.4, 0.95, 1.0] }, GradientStop { offset: 1.0, color: [0.95, 0.3, 0.6, 1.0] }],
            kind: GradientKind::Linear,
            angle: Property::new(session.project.alloc_uid(), "Angle", "angle", PropValue::Scalar(90.0)),
            scale: Property::new(session.project.alloc_uid(), "Scale", "scale", PropValue::Scalar(100.0)),
            offset: Property::new(session.project.alloc_uid(), "Offset", "offset", PropValue::Vec2([0.0, 0.0])),
            reverse: false,
            align_with_layer: true,
        },
        _ => LayerStyle::Stroke {
            enabled: true,
            blend_mode: BlendMode::Normal,
            color: Property::new(session.project.alloc_uid(), "Color", "color", PropValue::Color(p.get("color").map(parse_color).transpose()?.unwrap_or([1.0, 1.0, 1.0, 1.0]))),
            size: Property::new(session.project.alloc_uid(), "Size", "size", PropValue::Scalar(get_f64(p, "size").unwrap_or(4.0))),
            position: StrokePosition::Outside,
            opacity: Property::new(session.project.alloc_uid(), "Opacity", "opacity", PropValue::Scalar(100.0)),
        },
    };
    let name = style.name().to_string();
    let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
    l.layer_styles.push(style);
    Ok(json!({ "layer": uid, "style": name, "count": l.layer_styles.len() }))
}

fn set_style_enabled(st: &mut LayerStyle, val: bool) {
    match st {
        LayerStyle::DropShadow { enabled, .. }
        | LayerStyle::InnerShadow { enabled, .. }
        | LayerStyle::OuterGlow { enabled, .. }
        | LayerStyle::InnerGlow { enabled, .. }
        | LayerStyle::BevelEmboss { enabled, .. }
        | LayerStyle::Satin { enabled, .. }
        | LayerStyle::ColorOverlay { enabled, .. }
        | LayerStyle::GradientOverlay { enabled, .. }
        | LayerStyle::Stroke { enabled, .. } => *enabled = val,
    }
}

fn prop_node(path: &str, prop: &Property, time: f64, options: Option<&[String]>) -> Value {
    let mut obj = Map::new();
    obj.insert("uid".into(), json!(prop.uid));
    obj.insert("name".into(), json!(prop.name));
    obj.insert("path".into(), json!(path));
    obj.insert("value".into(), prop_value_to_json(&prop.eval_at(time)));
    obj.insert("animated".into(), json!(prop.is_animated()));
    obj.insert("keyCount".into(), json!(prop.keyframes.len()));
    if let Some(ref expr) = prop.expression {
        obj.insert("expression".into(), json!(expr));
        obj.insert("expressionEnabled".into(), json!(prop.expression_enabled));
    }
    if let Some(opts) = options
        && !opts.is_empty()
    {
        let arr: Vec<Value> = opts.iter().enumerate().map(|(i, lbl)| json!({"value": i, "label": lbl})).collect();
        obj.insert("options".into(), Value::Array(arr));
    }
    Value::Object(obj)
}

fn build_layer_tree(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let comp = session.project.comp_by_id(cid).ok_or("Comp not found")?;
    let layer = comp.layer_by_id(uid).ok_or("Layer not found")?;

    let mut groups = Vec::new();
    let mut tr_props = vec![
        prop_node("Transform.Anchor Point", &layer.transform.anchor_point, time, None),
        prop_node("Transform.Position", &layer.transform.position, time, None),
        prop_node("Transform.Scale", &layer.transform.scale, time, None),
        prop_node("Transform.Rotation", &layer.transform.z_rotation, time, None),
        prop_node("Transform.Opacity", &layer.transform.opacity, time, None),
    ];
    if layer.is_3d {
        tr_props.push(prop_node("Transform.Orientation", &layer.transform.orientation, time, None));
        tr_props.push(prop_node("Transform.X Rotation", &layer.transform.x_rotation, time, None));
        tr_props.push(prop_node("Transform.Y Rotation", &layer.transform.y_rotation, time, None));
    }
    groups.push(json!({ "name": "Transform", "path": "Transform", "children": tr_props }));

    if !layer.effects.is_empty() {
        let mut eff_nodes = Vec::new();
        for eff in &layer.effects {
            let spec = crate::effects::find_effect(&eff.effect_id);
            let params: Vec<Value> = eff.params.iter().map(|pr| {
                let opts = spec.and_then(|s| s.params.iter().find(|ps| ps.id == pr.match_name || ps.name == pr.name)).map(|ps| ps.options.as_slice());
                prop_node(&format!("Effects.{}.{}", eff.name, pr.name), pr, time, opts)
            }).collect();
            eff_nodes.push(json!({
                "uid": eff.uid,
                "name": eff.name,
                "effectId": eff.effect_id,
                "path": format!("Effects.{}", eff.name),
                "enabled": eff.enabled,
                "children": params,
            }));
        }
        groups.push(json!({ "name": "Effects", "path": "Effects", "children": eff_nodes }));
    }

    if !layer.masks.is_empty() {
        let mask_nodes: Vec<Value> = layer.masks.iter().map(|m| json!({
            "uid": m.uid,
            "name": m.name,
            "path": format!("Masks.{}", m.name),
            "mode": format!("{:?}", m.mode),
            "children": [
                prop_node(&format!("Masks.{}.Mask Path", m.name), &m.path, time, None),
                prop_node(&format!("Masks.{}.Mask Feather", m.name), &m.feather, time, None),
                prop_node(&format!("Masks.{}.Mask Opacity", m.name), &m.opacity, time, None),
                prop_node(&format!("Masks.{}.Mask Expansion", m.name), &m.expansion, time, None),
            ]
        })).collect();
        groups.push(json!({ "name": "Masks", "path": "Masks", "children": mask_nodes }));
    }

    if let Some(ref doc) = layer.text {
        groups.push(json!({
            "name": "Text",
            "path": "Text",
            "children": [prop_node("Text.Source Text", &doc.source_text, time, None)],
        }));
    }

    if let Some(ref cam) = layer.camera {
        groups.push(json!({
            "name": "Camera Options",
            "path": "Camera Options",
            "children": [
                prop_node("Camera Options.Point of Interest", &cam.point_of_interest, time, None),
                prop_node("Camera Options.Zoom", &cam.zoom, time, None),
                prop_node("Camera Options.Depth of Field", &cam.depth_of_field, time, None),
                prop_node("Camera Options.Focus Distance", &cam.focus_distance, time, None),
                prop_node("Camera Options.Aperture", &cam.aperture, time, None),
            ]
        }));
    }

    if let Some(ref light) = layer.light {
        groups.push(json!({
            "name": "Light Options",
            "path": "Light Options",
            "children": [
                prop_node("Light Options.Color", &light.color, time, None),
                prop_node("Light Options.Intensity", &light.intensity, time, None),
                prop_node("Light Options.Cone Angle", &light.cone_angle, time, None),
                prop_node("Light Options.Casts Shadows", &light.casts_shadows, time, None),
                prop_node("Light Options.Shadow Darkness", &light.shadow_darkness, time, None),
                prop_node("Light Options.Shadow Diffusion", &light.shadow_diffusion, time, None),
            ]
        }));
    }

    Ok(json!({
        "uid": layer.uid,
        "name": layer.name,
        "kind": layer.kind.name(),
        "path": layer.name,
        "time": time,
        "children": groups,
    }))
}
